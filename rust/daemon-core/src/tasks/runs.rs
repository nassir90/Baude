//! The runs going, and what waits on a Bot for them: each with a state of its own, said and waited for without the
//! host's lock (BaudeInternal#618). Which there are is the host's to say (Tasks); a run's script, its log's lines, its
//! time and an ask's wait only need these.

use std::sync::{Arc, MutexGuard, PoisonError};

use tokio::sync::Notify;

use super::*;

/// A run going: what it's held as.
pub(crate) struct Held {
    pub(super) sid: String,
    pub(super) task: String,
    pub(super) name: String,
    pub(super) started: f64,
    pub(super) token: String,
    /// Who ran it (a mesh member), if one did.
    pub(super) by: Option<crate::meta::StartedBy>,
    pub(super) waited: bool,
    pub(super) stop_on: Vec<String>,
    now: Mutex<Now>,
    changed: Notify,
}

#[derive(Default)]
struct Now {
    pid: Option<u32>,
    /// Why it's being stopped, once it is.
    stop: Option<String>,
    stopped_on: Option<wire::TaskRunStoppedOn>,
    /// It isn't going any more.
    ended: bool,
    asking: i64,
    asked_at: Option<Instant>,
    input_s: f64,
}

impl Now {
    /// How long it's waited for input, all told: what its timeout_s doesn't count.
    fn input_s(&self) -> f64 {
        self.input_s + self.asked_at.map_or(0.0, |at| at.elapsed().as_secs_f64())
    }
}

/// Why a run's script isn't waited for any more.
#[derive(Debug, PartialEq)]
pub(super) enum Over {
    Stopped,
    TimedOut,
}

impl Held {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        sid: String,
        task: String,
        name: String,
        started: f64,
        token: String,
        by: Option<crate::meta::StartedBy>,
        waited: bool,
        stop_on: Vec<String>,
    ) -> Self {
        Self { sid, task, name, started, token, by, waited, stop_on, now: Mutex::default(), changed: Notify::new() }
    }

    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn stop(&self) -> Option<String> {
        self.now().stop.clone()
    }

    pub(super) fn stopping(&self) -> bool {
        self.now().stop.is_some()
    }

    /// Being stopped, or not going any more: what waits for it needn't.
    pub(crate) fn ending(&self) -> bool {
        let now = self.now();
        now.ended || now.stop.is_some()
    }

    pub(super) fn ended(&self) {
        self.now().ended = true;
        self.changed.notify_waiters();
    }

    pub(super) fn stopped_on(&self) -> Option<wire::TaskRunStoppedOn> {
        self.now().stopped_on.clone()
    }

    pub(super) fn asking(&self) -> bool {
        self.now().asking > 0
    }

    pub(super) fn has_pid(&self, pid: u32) {
        self.now().pid = Some(pid);
    }

    /// To be stopped (why: said in it): its script's pid, if it has one yet.
    pub(super) fn to_stop(&self, why: &str) -> Option<u32> {
        let mut now = self.now();
        now.stop = Some(why.to_owned());
        self.changed.notify_waiters();
        now.pid
    }

    pub(super) fn at_line(&self, on: wire::TaskRunStoppedOn) {
        self.now().stopped_on = Some(on);
    }

    /// Waiting for input (on), its clock stopped meanwhile, or not any more. Is that new: the first wait of those it
    /// has now, or the last over?
    pub(super) fn waits(&self, on: bool) -> bool {
        let mut now = self.now();
        now.asking += if on { 1 } else { -1 };
        let first = on && now.asking == 1;
        let last = !on && now.asking == 0;
        if first {
            now.asked_at = Some(Instant::now());
        } else if last {
            now.input_s = now.input_s();
            now.asked_at = None;
        }
        self.changed.notify_waiters();
        first || last
    }

    /// The text of stop_on a line of its has, if it's to stop there.
    pub(super) fn hit(&self, line: &wire::TaskLogLine) -> Option<String> {
        if self.stop_on.is_empty() || !WATCHED.contains(&line.kind) || self.stopping() {
            return None;
        }
        let seen = cut(&line.text, STOP_ON_SEEN);
        self.stop_on.iter().find(|text| seen.contains(text.as_str())).cloned()
    }

    /// Waited for till it's to be stopped, or it's gone on timeout_s since begun, waits for input not counted.
    pub(super) async fn over(&self, begun: Instant, timeout_s: f64) -> Over {
        loop {
            let changed = self.changed.notified();
            let left = {
                let now = self.now();
                if now.stop.is_some() {
                    return Over::Stopped;
                }
                let left = timeout_s + now.input_s() - begun.elapsed().as_secs_f64();
                if left <= 0.0 {
                    return Over::TimedOut;
                }
                now.asked_at.is_none().then_some(left)
            };
            match left {
                Some(left) => {
                    let _ = tokio::time::timeout(Duration::from_secs_f64(left), changed).await;
                }
                None => changed.await,
            }
        }
    }
}

/// The Bots at a turn for a task's run (or a report told them): one at a time each.
#[derive(Default)]
pub(crate) struct Turns {
    taken: Mutex<BTreeSet<String>>,
    freed: Notify,
}

/// A Bot's turn, let go of as it's dropped.
pub(super) struct Turn {
    turns: Arc<Turns>,
    sid: String,
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.turns.taken().remove(&self.sid);
        self.turns.freed.notify_waiters();
    }
}

impl Turns {
    fn taken(&self) -> MutexGuard<'_, BTreeSet<String>> {
        self.taken.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn has(&self, sid: &str) -> bool {
        self.taken().contains(sid)
    }

    pub(super) fn take(self: &Arc<Self>, sid: &str) -> Option<Turn> {
        self.taken().insert(sid.to_owned()).then(|| Turn { turns: self.clone(), sid: sid.to_owned() })
    }

    /// The Bot's turn once it's free. None: its run's being stopped, or it's the end first.
    pub(super) async fn wait(self: &Arc<Self>, sid: &str, run: Option<&Held>, end: Instant) -> Option<Turn> {
        loop {
            let freed = self.freed.notified();
            if let Some(turn) = self.take(sid) {
                return Some(turn);
            }
            if run.is_some_and(Held::stopping) || Instant::now() > end {
                return None;
            }
            tokio::select! {
                () = freed => {}
                _ = stopped(run) => {}
                () = tokio::time::sleep_until(end.into()) => {}
            }
        }
    }
}

/// Waited for till a run's to be stopped (never, for none).
async fn stopped(run: Option<&Held>) {
    let Some(run) = run else { return std::future::pending().await };
    loop {
        let changed = run.changed.notified();
        if run.stopping() {
            return;
        }
        changed.await;
    }
}

/// An ask of a Bot, waiting on its answer (or its turn's end).
pub(super) struct Wait {
    pub run: String,
    pub name: String,
    pub live: bool,
    pub tool: bool,
    pub form: Vec<wire::TaskField>,
    now: Mutex<Asked>,
    changed: Notify,
}

/// How an ask stands.
#[derive(Clone, Default)]
pub(super) struct Asked {
    /// The id of what its Bot was sent last for it.
    pub said: String,
    pub done: bool,
    pub text: Option<String>,
    pub failed: bool,
    pub answered: bool,
    pub values: Option<forms::Values>,
    pub refused: Option<String>,
    /// In its Bot's queue still.
    pub queued: bool,
}

impl Asked {
    pub fn fail(&mut self, why: String) {
        self.text = Some(why);
        self.failed = true;
    }
}

impl Wait {
    pub fn new(run: String, name: String, live: bool, tool: bool, form: Vec<wire::TaskField>) -> Self {
        let now = Asked { said: new_id(), ..Default::default() };
        Self { run, name, live, tool, form, now: Mutex::new(now), changed: Notify::new() }
    }

    pub fn now(&self) -> Asked {
        self.now.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn change<T>(&self, how: impl FnOnce(&mut Asked) -> T) -> T {
        let got = how(&mut self.now.lock().unwrap_or_else(PoisonError::into_inner));
        self.changed.notify_waiters();
        got
    }

    /// Waited for till it's done, its run's being stopped, it's the end, or it's gone from its Bot's queue unsent
    /// (there: is what was said, by its id, in the queue as last published?).
    pub async fn over(&self, run: Option<&Held>, end: Instant, there: impl Fn(&str) -> bool) {
        loop {
            let changed = self.changed.notified();
            let said = self.now().said;
            // (the queue first: it's sent from there under the one lock that says so here, and published after)
            let there = there(&said);
            let now = self.now();
            if now.done || run.is_some_and(Held::stopping) || Instant::now() > end {
                return;
            }
            if now.queued && !there {
                return self.change(|now| now.fail(copy("tasks.not_answered")));
            }
            let look = if now.queued { end.min(Instant::now() + TICK) } else { end };
            tokio::select! {
                () = changed => {}
                _ = stopped(run) => {}
                () = tokio::time::sleep_until(look.into()) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held() -> Held {
        Held::new("bot".into(), "task".into(), "Steep".into(), 0.0, "token".into(), None, false, vec!["scalded".into()])
    }

    #[tokio::test]
    async fn a_runs_time_stands_still_while_it_waits_for_input() {
        let run = held();
        let begun = Instant::now();
        assert!(run.waits(true));
        assert!(!run.waits(true), "it waited already");
        // (0.05 s its most, and 0.2 s waited for input)
        let wait = async {
            sleep(Duration::from_millis(200)).await;
            assert!(!run.waits(false), "one wait of two is left");
            assert!(run.waits(false));
        };
        let (over, ()) = tokio::join!(run.over(begun, 0.05), wait);
        assert_eq!(over, Over::TimedOut);
        assert!(begun.elapsed() >= Duration::from_millis(240), "{:?}", begun.elapsed());
    }

    #[tokio::test]
    async fn a_run_stopped_is_over_at_once() {
        let run = held();
        run.has_pid(7);
        let stop = async {
            tokio::task::yield_now().await;
            assert_eq!(run.to_stop("enough"), Some(7));
        };
        let over = tokio::time::timeout(Duration::from_secs(5), async { tokio::join!(run.over(Instant::now(), 60.0), stop).0 });
        assert_eq!(over.await.unwrap(), Over::Stopped);
        assert_eq!(run.stop().as_deref(), Some("enough"));
        let done = held();
        assert!(run.ending() && !done.ending());
        done.ended();
        assert!(done.ending() && !done.stopping());
        let line = log_line(LogKind::Out, "it's scalded");
        assert_eq!(run.hit(&line), None, "stopped already");
        assert_eq!(held().hit(&line).as_deref(), Some("scalded"));
    }

    #[tokio::test]
    async fn a_bots_turn_is_one_at_a_time_and_a_stopped_run_waits_no_more() {
        let turns = Arc::new(Turns::default());
        let end = Instant::now() + Duration::from_secs(5);
        let first = turns.take("bot").unwrap();
        assert!(turns.take("bot").is_none() && turns.take("other").is_some());
        let run = held();
        let stop = async {
            tokio::task::yield_now().await;
            run.to_stop("enough");
        };
        assert!(tokio::join!(turns.wait("bot", Some(&run), end), stop).0.is_none());
        let free = async {
            tokio::task::yield_now().await;
            drop(first);
        };
        assert!(tokio::join!(turns.wait("bot", None, end), free).0.is_some());
        assert!(!turns.has("bot"));
        assert!(Instant::now() < end);
    }

    #[tokio::test]
    async fn an_ask_gone_from_its_bots_queue_fails_and_one_sent_from_it_waits_on() {
        let wait = Wait::new("run".into(), "Steep".into(), true, false, Vec::new());
        wait.change(|now| now.queued = true);
        let end = Instant::now() + Duration::from_secs(5);
        wait.over(None, end, |_| false).await;
        assert!(wait.now().failed && !wait.now().done);
        // (taken from the queue as it's sent: what says so is said by the time the queue's seen without it)
        let wait = Wait::new("run".into(), "Steep".into(), true, false, Vec::new());
        wait.change(|now| now.queued = true);
        let sent = |_: &str| {
            wait.change(|now| (now.queued, now.done, now.text) = (false, true, Some("Assam".into())));
            false
        };
        wait.over(None, end, sent).await;
        assert_eq!((wait.now().failed, wait.now().text.as_deref()), (false, Some("Assam")));
        assert!(Instant::now() < end);
    }
}
