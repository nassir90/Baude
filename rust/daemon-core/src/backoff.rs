//! How long something reached over the network waits after it fails, before it's tried again (Python's
//! backoff.Backoff): the mesh's links. The next of steps after each failure (the last, from then on), each spread a
//! fraction either way at random; from the start of them once it's held a while (held), or when this machine's
//! network changes, if its last failure was the network's (network_changed). Of one reached by several names (a link
//! straight to a member): each name's last error, names that didn't resolve skipped till the network or the names
//! change, and only those that failed for the network tried at once when the network changes and others failed
//! otherwise.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
    time::Instant,
};

/// A link that's dropped, or couldn't be made, is tried again after these (seconds).
pub(crate) const RETRY_S: &[f64] = &[2.0, 10.0, 30.0, 120.0, 300.0];
/// A link straight to a member, not made or dropped.
pub(crate) const FOUND_RETRY_S: &[f64] = &[2.0, 10.0, 30.0, 120.0, 300.0, 600.0];
/// One the other end's deactivated this host on.
pub(crate) const OFF_S: &[f64] = &[30.0, 60.0, 120.0, 300.0];
/// Linked this long, then dropped: tried again soon, from the start of the waits.
const HELD_S: f64 = 60.0;

const UNRESOLVED: &[&str] = &[
    "could not resolve hostname",
    "nodename nor servname",
    "name or service not known",
    "temporary failure in name resolution",
    "no address associated",
];
const NETWORK: &[&str] = &[
    "network is unreachable",
    "no route to host",
    "host is down",
    "host is unreachable",
    "timed out",
    "connection refused",
    "connection reset",
    "connection closed",
    "broken pipe",
    "kex_exchange_identification",
];

/// Is it ssh saying a name didn't resolve (a guess at a name, mostly: <name>.local)?
pub(crate) fn unresolved(error: &str) -> bool {
    let e = error.to_lowercase();
    UNRESOLVED.iter().any(|w| e.contains(w))
}

/// Is it an error a change of network can mend?
pub(crate) fn network(error: &str) -> bool {
    let e = error.to_lowercase();
    UNRESOLVED.iter().chain(NETWORK).any(|w| e.contains(w))
}

static START: LazyLock<Instant> = LazyLock::new(Instant::now);

/// Seconds since this process started, on the monotonic clock (for the wall clock's jumps past it: a sleep).
pub(crate) fn uptime() -> f64 {
    monotonic()
}

/// time.monotonic(), as seconds.
fn monotonic() -> f64 {
    START.elapsed().as_secs_f64()
}

/// random.uniform(a, b).
fn uniform(a: f64, b: f64) -> f64 {
    let mut bytes = [0u8; 8];
    let _ = ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut bytes);
    let unit = (u64::from_le_bytes(bytes) >> 11) as f64 / (1u64 << 53) as f64;
    a + (b - a) * unit
}

/// A name's last failure: (its error, whether a host process there answered).
pub(crate) type Failure = (String, bool);

pub(crate) struct Backoff {
    steps: &'static [f64],
    spread: f64,
    pub tries: usize,
    net: bool,
    until: f64,
    pub skip: BTreeMap<String, Failure>,
    names: Option<Vec<String>>,
    pub errors: BTreeMap<String, Failure>,
    pub only: Option<BTreeSet<String>>,
    pub changes: u64,
    resume: f64,
}

impl Backoff {
    pub(crate) fn new(steps: &'static [f64]) -> Self {
        Self {
            steps,
            spread: 0.2,
            tries: 0,
            net: false,
            until: 0.0,
            skip: BTreeMap::new(),
            names: None,
            errors: BTreeMap::new(),
            only: None,
            changes: 0,
            resume: 0.0,
        }
    }

    /// It failed (net: the network's fault; errors: each name's): how long to wait now, in seconds.
    pub(crate) fn failed(
        &mut self,
        net: bool,
        steps: Option<&'static [f64]>,
        errors: BTreeMap<String, Failure>,
    ) -> f64 {
        let steps = steps.unwrap_or(self.steps);
        let wait = steps[self.tries.min(steps.len() - 1)] * uniform(1.0 - self.spread, 1.0 + self.spread);
        (self.tries, self.net, self.until) = (self.tries + 1, net, monotonic() + wait);
        self.errors.extend(errors);
        wait
    }

    /// A try of only the names a network change had it try failed: their errors kept, and how long's left of the
    /// waits it was in, the step not counted.
    pub(crate) fn partly(&mut self, errors: BTreeMap<String, Failure>) -> f64 {
        self.errors.extend(errors);
        self.until = self.resume;
        self.left()
    }

    /// How long till it's due, if it's a new try at something that failed a moment ago.
    pub(crate) fn left(&self) -> f64 {
        (self.until - monotonic()).max(0.0)
    }

    /// It was linked seconds, and dropped: from the start of the waits, if that's a while.
    pub(crate) fn held(&mut self, seconds: f64) {
        if seconds > HELD_S {
            self.tries = 0;
        }
    }

    /// This machine's network changed: names that didn't resolve tried again; and if its last failure was the
    /// network's, tried now, from the start of the waits (or only those of its names that failed for the network,
    /// at once, the waits going on). Should it be tried now?
    pub(crate) fn network_changed(&mut self) -> bool {
        self.skip.clear();
        self.changes += 1;
        if !self.net {
            return false;
        }
        let net: BTreeSet<String> = self
            .errors
            .iter()
            .filter(|(_, (e, _))| network(e))
            .map(|(n, _)| n.clone())
            .collect();
        if !net.is_empty() && net.len() < self.errors.len() {
            self.resume = self.until.max(if self.only.is_some() { self.resume } else { 0.0 });
            self.only = Some(net);
        } else {
            (self.tries, self.only) = (0, None);
        }
        self.until = 0.0;
        true
    }

    /// What it's reached by now: names that didn't resolve tried again if that's changed. Should it be tried now?
    pub(crate) fn named(&mut self, names: Vec<String>) -> bool {
        if self.names.as_ref() == Some(&names) {
            return false;
        }
        let was = !self.skip.is_empty();
        self.skip.clear();
        self.errors.retain(|n, _| names.contains(n));
        self.names = Some(names);
        if was {
            (self.tries, self.until) = (0, 0.0);
        }
        was
    }
}

/// This machine's address on its network now (what its default route goes out from), or None with no network: only
/// the route's looked up, nothing's sent (mesh.local_address).
pub(crate) fn local_address() -> Option<std::net::IpAddr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    s.local_addr().ok().map(|a| a.ip())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_as_python() {
        let mut b = Backoff::new(RETRY_S);
        let w = b.failed(true, None, BTreeMap::new());
        assert!((1.6..=2.4).contains(&w));
        let w = b.failed(true, None, BTreeMap::new());
        assert!((8.0..=12.0).contains(&w));
        assert!(b.network_changed());
        assert_eq!(b.tries, 0);
        assert_eq!(b.left(), 0.0);
        b.failed(false, Some(OFF_S), BTreeMap::new());
        assert!(!b.network_changed());
        assert!(network("ssh: connect to host x port 22: Connection refused"));
        assert!(unresolved("ssh: Could not resolve hostname a.local: nodename nor servname provided"));
    }
}
