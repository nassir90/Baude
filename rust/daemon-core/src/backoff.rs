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

/// A link made by hand that's dropped, or couldn't be made for want of a network there, is tried again after these
/// (seconds): never long after, however long it's been gone. A network that comes back says nothing where it was the
/// other end's, or a Wi-Fi that kept this machine's address: only trying tells.
pub(crate) const RETRY_S: &[f64] = &[1.0, 2.0, 5.0, 10.0, 15.0];
/// One turned down there for what waiting doesn't mend (settled).
pub(crate) const SETTLED_S: &[f64] = &[1.0, 2.0, 5.0, 10.0, 20.0, 30.0, 60.0, 60.0, 120.0, 300.0];
/// A link straight to a member that says where it can be linked to.
pub(crate) const STRAIGHT_S: &[f64] = &[1.0, 2.0, 5.0, 10.0, 20.0, 30.0, 60.0];
/// One to a member known only by names to guess at with ssh.
pub(crate) const FOUND_RETRY_S: &[f64] = &[1.0, 2.0, 5.0, 10.0, 20.0, 30.0, 60.0, 60.0, 120.0, 300.0, 600.0];
/// One the other end's deactivated this host on.
pub(crate) const OFF_S: &[f64] = &[30.0, 60.0, 120.0, 300.0];
/// Linked this long, then dropped: tried again soon, from the start of the waits.
const HELD_S: f64 = 60.0;
/// One tried this lately isn't hurried by what's asked of its member.
const JUST_TRIED_S: f64 = 3.0;

const UNRESOLVED: &[&str] = &[
    "could not resolve hostname",
    "nodename nor servname",
    "name or service not known",
    "temporary failure in name resolution",
    "no address associated",
];
/// What's said by a machine that was reached, and will say it again.
const SETTLED: &[&str] = &[
    "permission denied",
    "host key verification failed",
    "too many authentication failures",
    "aren't installed on",
    "isn't a baude host",
    "has another key than",
    "that's this host",
    "another host",
    "doesn't take links from this host",
    "it gave no id",
    "in no mesh",
    "nowhere ssh can go",
    "deactivated on",
    "unlinked on",
];

/// Is it ssh saying a name didn't resolve (a guess at a name, mostly: <name>.local)?
pub(crate) fn unresolved(error: &str) -> bool {
    let e = error.to_lowercase();
    UNRESOLVED.iter().any(|w| e.contains(w))
}

/// Is it an error the network's coming back, or changing, can mend? Any but those a machine reached gives: one not
/// known of here is tried again soon rather than late.
pub(crate) fn network(error: &str) -> bool {
    let e = error.to_lowercase();
    !SETTLED.iter().any(|w| e.contains(w))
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
    /// Some way there turned it down for good: signs that the network's back are no reason to ask it again.
    settled: bool,
    until: f64,
    failed_at: Option<f64>,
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
            settled: false,
            until: 0.0,
            failed_at: None,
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
        let wait =
            steps[self.tries.min(steps.len() - 1)] * uniform(1.0 - self.spread, 1.0 + self.spread);
        (self.tries, self.net, self.until) = (self.tries + 1, net, monotonic() + wait);
        self.failed_at = Some(monotonic());
        self.resume = 0.0;
        self.errors.extend(errors);
        wait
    }

    /// Its last failure was one waiting doesn't mend, somewhere it was tried.
    pub(crate) fn turned_down(&mut self, settled: bool) {
        self.settled = settled;
    }

    /// A try of only the names a network change had it try failed: their errors kept, and how long's left of the
    /// waits it was in, the step not counted.
    pub(crate) fn partly(&mut self, errors: BTreeMap<String, Failure>) -> f64 {
        self.errors.extend(errors);
        self.until = self.resume;
        self.left()
    }

    /// What it was waiting out may have changed: from the start of the waits, and due now.
    pub(crate) fn soon(&mut self) {
        (self.tries, self.until) = (0, 0.0);
    }

    /// Something's asked of what it's to: tried now, if its last failure wasn't a moment ago, as may_be_back. Should
    /// it be?
    pub(crate) fn asked_for(&mut self) -> bool {
        self.failed_at.is_some_and(|at| monotonic() - at >= JUST_TRIED_S) && self.may_be_back()
    }

    /// There's a sign the network's back (another link's been made): tried now, if that's what it was down for, the
    /// waits after going on from where they were. Should it be?
    pub(crate) fn may_be_back(&mut self) -> bool {
        !self.settled && self.for_the_network(false)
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
    /// network's, tried now, from the start of the waits (or only those of its names that failed for the network, at
    /// once, the waits going on). Should it be tried now?
    pub(crate) fn network_changed(&mut self) -> bool {
        self.skip.clear();
        self.changes += 1;
        self.for_the_network(true)
    }

    /// Due now, if its last failure was the network's: all of it, or only its names that failed for that.
    fn for_the_network(&mut self, from_the_start: bool) -> bool {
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
            // (said twice before it's failed again: the wait it was in is still the one to go on with)
            self.resume = self.until.max(self.resume);
            self.only = Some(net);
        } else {
            self.only = None;
            if from_the_start {
                self.tries = 0;
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_network_mends_is_told_from_what_it_doesnt() {
        for e in [
            "ssh: connect to host x port 22: Network is unreachable",
            "ssh: connect to host x port 22: Operation timed out",
            "x didn't answer",
            "Connection closed by remote host",
            "ssh: Could not resolve hostname x: nodename nor servname provided, or not known",
            "the link to x dropped",
        ] {
            assert!(network(e), "{e}");
        }
        for e in ["me@x: Permission denied (publickey).", "Host key verification failed.", "Baude's commands aren't installed on x"] {
            assert!(!network(e), "{e}");
        }
    }

    /// However long it's been gone, a link made by hand is tried again within RETRY_S's last (and its spread).
    #[test]
    fn a_long_outage_doesnt_stretch_the_waits() {
        let mut b = Backoff::new(RETRY_S);
        let longest = (0..5000).map(|_| b.failed(true, None, BTreeMap::new())).fold(0.0, f64::max);
        assert!(longest <= 18.0, "{longest}");
        assert!(b.left() > 0.0 && b.network_changed(), "and at once when the network changes");
        assert_eq!((b.left(), b.tries), (0.0, 0));
    }

    #[test]
    fn a_settled_failure_isnt_hurried() {
        let mut b = Backoff::new(RETRY_S);
        b.failed(false, Some(SETTLED_S), BTreeMap::new());
        assert!(!b.network_changed() && !b.may_be_back() && !b.asked_for());
        b.failed(true, None, BTreeMap::new());
        assert!(!b.asked_for(), "tried a moment ago");
        b.failed_at = Some(monotonic() - JUST_TRIED_S);
        assert!(b.asked_for());
        assert_eq!(b.tries, 2, "the waits go on from where they were");
        b.turned_down(true);
        assert!(!b.may_be_back() && !b.asked_for(), "turned down one way, timed out another");
        assert!(b.network_changed(), "but another network is another matter");
    }

    /// Of a member's names, a sign of the network has only those that failed for it tried, and the wait kept.
    #[test]
    fn a_name_that_turned_it_down_isnt_asked_again() {
        let mut b = Backoff::new(FOUND_RETRY_S);
        let errors = [("a", "me@a: Permission denied"), ("b", "timed out")];
        for _ in 0..6 {
            b.failed(true, None, errors.iter().map(|(n, e)| ((*n).into(), ((*e).into(), false))).collect());
        }
        let left = b.left();
        assert!(b.may_be_back() && b.network_changed());
        assert_eq!(b.only.take(), Some(BTreeSet::from(["b".to_owned()])));
        assert!((b.partly(BTreeMap::new()) - left).abs() < 1.0);
    }
}
