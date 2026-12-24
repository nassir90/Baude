//! What this machine says of its own network: its addresses changed (Wi-Fi joined, a cable, Tailscale come up), or it's
//! woken from sleep. The mesh tries its links again on either, rather than at their next retry (Mesh::network).
//!
//! The system tells of addresses as they change (netwatcher: the route socket on macOS, netlink on Linux, its own
//! callback on Windows): nothing's asked meanwhile. Sleep is seen by the clocks, looked at every TICK: the wall clock
//! goes on while the monotonic one stands still, or (where that one goes on too) a wait takes far longer than it was.

use std::{
    collections::BTreeSet,
    net::IpAddr,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

use tokio::sync::mpsc;

const TICK: Duration = Duration::from_secs(5);
/// The clocks this far apart, or a wait this much over: it slept.
const SLEPT_S: f64 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    /// It has other addresses than it had, and at least one.
    Network,
    Woke,
}

static SLEPT_IN_TEST: AtomicU64 = AtomicU64::new(0);

type Addresses = BTreeSet<IpAddr>;

/// Those that lead to other machines: not the loopback's, nor the ones each interface gives itself (which come and go
/// with every container).
fn leading_out(all: impl IntoIterator<Item = IpAddr>) -> Addresses {
    all.into_iter()
        .filter(|ip| match ip {
            IpAddr::V4(ip) => !ip.is_loopback() && !ip.is_link_local() && !ip.is_unspecified(),
            IpAddr::V6(ip) => !ip.is_loopback() && !ip.is_unicast_link_local() && !ip.is_unspecified(),
        })
        .collect()
}

/// Did it sleep between two looks a TICK apart, by how far the wall clock went on past the monotonic one, and how long
/// that one says it was?
fn slept(wall_past_monotonic: f64, between: Duration) -> bool {
    wall_past_monotonic.abs() > SLEPT_S || between.as_secs_f64() > TICK.as_secs_f64() + SLEPT_S
}

/// A test's network: a file of addresses, a line each, in place of this machine's; and "slept N", the seconds the wall
/// clock's gone on by while it was asleep.
fn given() -> Option<PathBuf> {
    std::env::var_os("BAUDE_NETWORK_FILE").filter(|p| !p.is_empty()).map(PathBuf::from)
}

/// Each change from now, for as long as they're listened for.
pub(crate) fn watch() -> mpsc::UnboundedReceiver<Change> {
    let (tell, changes) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let (now_at, mut addresses) = mpsc::unbounded_channel::<Addresses>();
        // (kept as long as this runs: dropped, nothing more is told)
        let mut _watching = None;
        if let Some(file) = given() {
            tokio::spawn(async move {
                while !now_at.is_closed() {
                    let text = std::fs::read_to_string(&file).unwrap_or_default();
                    let slept = text.lines().find_map(|l| l.strip_prefix("slept ")?.trim().parse().ok());
                    SLEPT_IN_TEST.store(slept.unwrap_or(0), Ordering::Relaxed);
                    let _ = now_at.send(leading_out(text.lines().filter_map(|l| l.trim().parse().ok())));
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            });
        } else {
            match netwatcher::watch_interfaces_with_callback(move |update| {
                let all = update.interfaces.values().flat_map(|i| i.ips.iter().map(|r| r.ip));
                let _ = now_at.send(leading_out(all));
            }) {
                Ok(handle) => _watching = Some(handle),
                Err(e) => eprintln!("mesh: this machine's network isn't watched: {e}"),
            }
        }
        let mut had: Option<Addresses> = None;
        let gap = || crate::state::now() - crate::backoff::uptime() + SLEPT_IN_TEST.load(Ordering::Relaxed) as f64;
        let (mut looked, mut was_gap) = (Instant::now(), gap());
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            let change = tokio::select! {
                Some(now) = addresses.recv() => {
                    let changed = had.as_ref().is_some_and(|had| *had != now) && !now.is_empty();
                    had = Some(now);
                    changed.then_some(Change::Network)
                }
                _ = tick.tick() => {
                    let woke = slept(gap() - was_gap, looked.elapsed());
                    (looked, was_gap) = (Instant::now(), gap());
                    woke.then_some(Change::Woke)
                }
                () = tell.closed() => return,
            };
            if let Some(change) = change
                && tell.send(change).is_err()
            {
                return;
            }
        }
    });
    changes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sleep_is_told_from_a_slow_moment() {
        assert!(!slept(0.2, TICK + Duration::from_secs(2)));
        assert!(slept(600.0, TICK), "the monotonic clock stood still");
        assert!(slept(0.0, TICK + Duration::from_secs(600)), "it went on, and the wait was far over");
    }

    #[test]
    fn only_addresses_that_lead_out_count() {
        let ips = ["127.0.0.1", "::1", "fe80::1", "169.254.3.4", "192.168.1.4", "100.101.102.103", "2001:db8::1"];
        let out = leading_out(ips.iter().map(|ip| ip.parse().unwrap()));
        let out: Vec<String> = out.iter().map(ToString::to_string).collect();
        assert_eq!(out, ["100.101.102.103", "192.168.1.4", "2001:db8::1"]);
    }

    /// The system's own watch starts here.
    #[tokio::test]
    async fn this_machines_network_is_watched() {
        assert!(netwatcher::watch_interfaces_with_callback(|_| ()).is_ok());
    }
}
