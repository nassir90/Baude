//! Update (UpdateBar.region; Banners.region's update bar; update.py, baudelib.selfupdate): the app kept up to date
//! from the git checkout it was built from. Every CHECK_S the checkout is fetched (never asking for a password) and a
//! newer version is offered as Update at the foot of the sessions sidebar, whether Settings → Auto restart on update
//! is on or off (off by default: it runs whatever the upstream has). Clicked, the checkout is looked at again (with a
//! spinner), fast-forwarded, built, and the app restarts onto it, bringing this machine's daemon along (#731); if
//! things are running, Waiting For is shown first. Nothing would be stopped: straight away (#214). A newer version
//! that can't be restarted onto says why in place of the button.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use crate::banners::git;
use crate::copy::say;

/// How often git's asked.
pub const CHECK_S: u64 = 30;
/// The window you're in: this long with nothing typed, clicked or scrolled, and it's idle.
pub const QUIET_S: u64 = 60;

/// Why a newer version can't be restarted onto.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Why {
    /// Local changes in the checkout.
    Dirty,
    /// It won't fast-forward.
    Diverged,
    /// The new version didn't build.
    Broken,
}

impl Why {
    pub fn text(self) -> String {
        say(
            match self {
                Self::Dirty => "update_bar.why_dirty",
                Self::Diverged => "update_bar.why_diverged",
                Self::Broken => "update_bar.why_broken",
            },
            &[],
        )
    }
}

/// What a look at the checkout found: the commit to restart onto, or why not; (None, None): nothing newer.
pub type Look = (Option<String>, Option<Why>);

/// Not turned off for this process (BAUDE_UPDATE=0, off, no, false).
pub fn allowed() -> bool {
    !matches!(
        std::env::var("BAUDE_UPDATE")
            .unwrap_or_default()
            .to_lowercase()
            .as_str(),
        "0" | "off" | "no" | "false"
    )
}

/// Settings → Auto restart on update: on only once turned on.
pub fn auto_restart(settings: &crate::state::Settings) -> bool {
    allowed() && settings.0.get("auto_update").and_then(|v| v.as_bool()) == Some(true)
}

fn ahead_of(root: &Path, head: Option<&str>, up: Option<&str>) -> bool {
    matches!((head, up), (Some(head), Some(up)) if head != up)
        && git(
            root,
            &[
                "merge-base",
                "--is-ancestor",
                "HEAD",
                up.unwrap_or_default(),
            ],
        )
        .is_some()
}

fn clean(root: &Path) -> bool {
    git(root, &["status", "--porcelain", "--untracked-files=no"]).as_deref() == Some("")
}

/// (off the main loop: it fetches) One look that changes nothing, for Update with auto restart off: its upstream's
/// commit if it has commits the checkout hasn't (and it has none of its own), else, on main following an upstream,
/// the commit checked out if it isn't started; a branch that isn't main is offered only what its upstream moved
/// (#482).
pub fn offered(started: &str, root: &Path) -> Look {
    git(root, &["fetch", "--quiet"]);
    let head = git(root, &["rev-parse", "HEAD"]);
    let up = git(root, &["rev-parse", "@{upstream}"]);
    let commit = if ahead_of(root, head.as_deref(), up.as_deref()) {
        up
    } else if up.is_some()
        && git(root, &["rev-parse", "--abbrev-ref", "HEAD"]).as_deref() == Some("main")
    {
        head
    } else {
        return (None, None);
    };
    match commit {
        Some(commit) if commit != started => {
            if !clean(root) {
                (None, Some(Why::Dirty))
            } else {
                (Some(commit), None)
            }
        }
        _ => (None, None),
    }
}

/// (off the main loop) The look Update and auto restart make: fetched, fast-forwarded if it's behind its upstream
/// and has nothing of its own, then the commit checked out if it isn't started, nothing's changed but what's
/// committed, and it builds (builds(root)).
pub fn check(started: &str, root: &Path, builds: &dyn Fn(&Path) -> bool) -> Look {
    git(root, &["fetch", "--quiet"]);
    let head = git(root, &["rev-parse", "HEAD"]);
    let up = git(root, &["rev-parse", "@{upstream}"]);
    let ahead = ahead_of(root, head.as_deref(), up.as_deref());
    let Some(mut head) = head else {
        return (None, None);
    };
    if !clean(root) {
        return (None, (ahead || head != started).then_some(Why::Dirty));
    }
    if ahead {
        if git(
            root,
            &[
                "merge",
                "--ff-only",
                "--quiet",
                up.as_deref().unwrap_or_default(),
            ],
        )
        .is_none()
        {
            return (None, Some(Why::Diverged));
        }
        head = git(root, &["rev-parse", "HEAD"]).unwrap_or(head);
        if !clean(root) {
            return (None, Some(Why::Dirty));
        }
    }
    if head == started {
        return (None, None);
    }
    if builds(root) {
        (Some(head), None)
    } else {
        (None, Some(Why::Broken))
    }
}

/// The Rust frontend built again from the checkout (what a Rust head checks a version by, as the Python one checks it
/// imports): cargo, in the checkout's rust/ folder, for this package.
pub fn cargo_builds(package: &'static str, features: &'static str) -> impl Fn(&Path) -> bool {
    move |root: &Path| {
        std::process::Command::new("cargo")
            .current_dir(root.join("rust"))
            .args(["build", "--release", "-p", package, "--features", features])
            .env("BAUDE_UPDATE", "0")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }
}

/// How many commits new has that old hadn't.
pub fn new_commits(old: &str, new: &str, root: &Path) -> u64 {
    git(root, &["rev-list", "--count", &format!("{old}..{new}")])
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

/// The commit this process's code is (what it was built from), and the checkout it's kept up to date from.
pub fn started() -> (Option<String>, PathBuf) {
    let root = std::env::var_os("BAUDE_CHECKOUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."));
    let commit = option_env!("BAUDE_COMMIT")
        .map(str::to_owned)
        .filter(|c| !c.is_empty())
        .or_else(|| git(&root, &["rev-parse", "HEAD"]));
    (commit, root)
}

/// The updater's state (update.Updater), its looks run off the main loop by its frontend.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Updater {
    pub started: Option<String>,
    /// A commit found to restart onto (auto restart on), waiting on idle.
    pub ready: Option<String>,
    /// A commit there to update to, the checkout not touched (auto restart off).
    pub offered: Option<String>,
    /// A newer version's there but can't be restarted onto.
    pub why: Option<Why>,
    /// Update's clicked: the version being fetched in and checked.
    pub busy: bool,
    /// A version found waits on idle (auto restart on).
    pub waiting: bool,
    pub looking: bool,
}

/// What the updater wants done next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    Nothing,
    /// Run offered() off the main loop, then seen().
    LookOffered,
    /// Run check() off the main loop, then found() (auto restart) or applied() (clicked).
    LookCheck,
    /// Restart onto ready now.
    Restart,
}

impl Updater {
    pub fn new(started: Option<String>) -> Self {
        Self {
            started,
            ..Self::default()
        }
    }

    /// A new version Update would restart onto.
    pub fn pending(&self) -> bool {
        self.ready.is_some() || self.offered.is_some()
    }

    /// Every CHECK_S.
    pub fn tick(&mut self, auto: bool) -> Next {
        if self.started.is_none() || self.ready.is_some() || self.looking || !allowed() {
            return Next::Nothing;
        }
        self.looking = true;
        if auto {
            Next::LookCheck
        } else {
            Next::LookOffered
        }
    }

    /// (Auto restart off) what a look found.
    pub fn seen(&mut self, look: Look) -> Next {
        self.looking = false;
        if self.busy {
            self.looking = true;
            return Next::LookCheck;
        }
        if self.ready.is_none() {
            (self.offered, self.why) = look;
        }
        Next::Nothing
    }

    /// (Auto restart on) what a look found; idle: the app is (no turn running, no dialog, nothing done in the window
    /// you're in for QUIET_S).
    pub fn found(&mut self, look: Look, idle: bool) -> Next {
        self.looking = false;
        if self.busy {
            self.looking = true;
            return Next::LookCheck;
        }
        match look {
            (Some(commit), _) if self.ready.is_none() => {
                (self.ready, self.offered, self.why) = (Some(commit), None, None);
                self.when_idle(true, idle)
            }
            (None, why) if self.ready.is_none() => {
                (self.offered, self.why) = (None, why);
                Next::Nothing
            }
            _ => Next::Nothing,
        }
    }

    /// Looked at every few seconds while a version waits: restarted onto once idle; auto restart turned off
    /// meanwhile, offered instead.
    pub fn when_idle(&mut self, auto: bool, idle: bool) -> Next {
        if self.ready.is_none() {
            self.waiting = false;
            Next::Nothing
        } else if !auto {
            self.offered = self.ready.take();
            self.waiting = false;
            Next::Nothing
        } else if !idle {
            self.waiting = true;
            Next::Nothing
        } else {
            Next::Restart
        }
    }

    /// Update clicked: looked at again (never the version found before), with a spinner; a look in flight waited for.
    pub fn apply(&mut self) -> Next {
        self.busy = true;
        if self.looking {
            Next::Nothing
        } else {
            self.looking = true;
            Next::LookCheck
        }
    }

    /// The clicked look's end: Restart if it's ready, else the reason's said.
    pub fn applied(&mut self, look: Look) -> Next {
        self.looking = false;
        self.busy = false;
        (self.ready, self.why) = look;
        self.offered = None;
        if self.ready.is_some() {
            self.waiting = false;
            Next::Restart
        } else {
            Next::Nothing
        }
    }
}

/// What a window's Update bar shows.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct UpdateShown {
    /// The Update button's there.
    pub button: bool,
    /// Its tooltip: "A new version is ready", or what an automatic restart waits for.
    pub tooltip: String,
    /// In place of the button: why a newer version can't be restarted onto.
    pub reason: Option<String>,
    pub busy: bool,
}

impl UpdateShown {
    pub fn visible(&self) -> bool {
        self.button || self.reason.is_some()
    }
}

/// "local's host process: <command>", each command this machine's daemon's update waits on.
pub fn daemon_blockers(machine: &str, waiting: Option<&[String]>) -> Vec<String> {
    match waiting {
        Some(commands) if !commands.is_empty() => commands
            .iter()
            .map(|what| format!("{machine}'s host process: {what}"))
            .collect(),
        _ => vec![format!("{machine}'s host process")],
    }
}

/// What a window's own restart waits for (BaudeWindow.restart_blockers): its own commands, a dialog open, you at it.
pub fn window_blockers(commands: &[String], dialog_open: bool, using: bool) -> Vec<String> {
    let mut why: Vec<String> = commands.iter().map(|c| format!("running: {c}")).collect();
    if dialog_open {
        why.push(say("window.blocker_dialog", &[]));
    }
    if using {
        why.push(say("window.blocker_using", &[]));
    }
    why
}

/// The Update bar, as things stand (BaudeApp.show_update_bars): whenever a newer version's there, auto restart on or
/// off, in every window (those opened after it too). daemon_update: this machine's daemon's update waiting (its info's
/// update), with what it waits for; blockers: every window's restart blockers.
pub fn shown(
    updater: &Updater,
    daemon_update: Option<&[String]>,
    machine: &str,
    blockers: &[String],
) -> UpdateShown {
    let held = daemon_update.is_some();
    if !held && !updater.pending() && updater.why.is_none() {
        return UpdateShown::default();
    }
    let mut waits: Vec<String> = Vec::new();
    if held || updater.waiting {
        if updater.pending() {
            waits.extend(blockers.iter().cloned());
        }
        if held {
            waits.extend(daemon_blockers(machine, daemon_update));
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    waits.retain(|w| seen.insert(w.clone()));
    let why = updater.why.filter(|_| !updater.pending());
    UpdateShown {
        button: why.is_none(),
        tooltip: if waits.is_empty() {
            say("update_bar.ready", &[])
        } else {
            say(
                "update_bar.waiting_for",
                &[(
                    "waits",
                    waits
                        .iter()
                        .map(|w| format!("• {w}"))
                        .collect::<Vec<_>>()
                        .join("\n")
                        .into(),
                )],
            )
        },
        reason: why.map(Why::text),
        busy: updater.busy,
    }
}

/// What a click on Update does (BaudeApp.update_now).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdatePlan {
    /// Nothing would be stopped: straight away.
    Now,
    /// Things are running: Waiting For first, listing them.
    WaitingFor(Vec<String>),
}

/// own: the app's own blockers (not you at it, not the daemon's); daemon_held: the daemon's update waits on commands.
pub fn update_plan(own: &[String], daemon_held: bool, daemon_waits: &[String]) -> UpdatePlan {
    let using = say("window.blocker_using", &[]);
    let own: Vec<String> = own.iter().filter(|w| **w != using).cloned().collect();
    if own.is_empty() && !daemon_held {
        UpdatePlan::Now
    } else {
        UpdatePlan::WaitingFor(
            own.into_iter()
                .chain(daemon_waits.iter().cloned())
                .collect(),
        )
    }
}

/// The input-quiet clock a window keeps for "you, using this window".
#[derive(Clone, Copy, Debug)]
pub struct Quiet {
    last_input: Instant,
}

impl Default for Quiet {
    fn default() -> Self {
        Self {
            last_input: Instant::now(),
        }
    }
}

impl Quiet {
    pub fn input(&mut self) {
        self.last_input = Instant::now();
    }

    /// Not the window you're in, or nothing done in it for QUIET_S.
    pub fn quiet(&self, active: bool) -> bool {
        !active || self.last_input.elapsed() >= Duration::from_secs(QUIET_S)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_shows_whenever_a_version_is_there() {
        let mut updater = Updater::new(Some("a".into()));
        assert!(!shown(&updater, None, "local", &[]).visible());
        assert_eq!(updater.tick(false), Next::LookOffered);
        updater.seen((Some("b".into()), None));
        let bar = shown(&updater, None, "local", &[]);
        assert!(bar.button);
        assert_eq!(bar.tooltip, "A new version is ready");
        updater.seen((None, Some(Why::Dirty)));
        let bar = shown(&updater, None, "local", &[]);
        assert!(!bar.button);
        assert_eq!(bar.reason.as_deref(), Some("Local changes in the checkout"));
    }

    #[test]
    fn daemon_update_lists_what_it_waits_for() {
        let updater = Updater::new(Some("a".into()));
        let bar = shown(&updater, Some(&["cargo test".into()]), "local", &[]);
        assert_eq!(
            bar.tooltip,
            "Waiting for:\n• local's host process: cargo test"
        );
    }

    #[test]
    fn click_relooks_with_a_spinner_then_restarts() {
        let mut updater = Updater::new(Some("a".into()));
        updater.seen((Some("b".into()), None));
        assert_eq!(updater.apply(), Next::LookCheck);
        assert!(shown(&updater, None, "local", &[]).busy);
        assert_eq!(updater.applied((Some("b".into()), None)), Next::Restart);
        assert_eq!(updater.applied((None, Some(Why::Broken))), Next::Nothing);
        assert_eq!(
            shown(&updater, None, "local", &[]).reason.as_deref(),
            Some("The new version didn't start")
        );
    }

    #[test]
    fn auto_restart_waits_on_idle() {
        let mut updater = Updater::new(Some("a".into()));
        updater.tick(true);
        assert_eq!(
            updater.found((Some("b".into()), None), false),
            Next::Nothing
        );
        assert!(updater.waiting);
        assert_eq!(updater.when_idle(true, true), Next::Restart);
        assert_eq!(updater.when_idle(false, true), Next::Nothing);
        assert_eq!(updater.offered.as_deref(), Some("b"));
    }

    #[test]
    fn nothing_running_restarts_straight_away() {
        let using = say("window.blocker_using", &[]);
        assert_eq!(update_plan(&[using], false, &[]), UpdatePlan::Now);
        assert!(matches!(
            update_plan(&["running: make".into()], false, &[]),
            UpdatePlan::WaitingFor(_)
        ));
    }
}
