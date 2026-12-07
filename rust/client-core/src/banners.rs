//! What's in the way of a chat from outside it (Banners.region): the chat banner, one message at a time, the first of
//! host gone (or stopping), chat missing, host error, active elsewhere, connection dropped, subscription disabled or
//! exhausted, API retrying, daemon/app older (windowremote.update_banner); the host state note over the sidebar's list
//! (sidebarmenu.show_host_state); a pending daemon restart's toast (meshui.RestartToasts); and Baude and its daemon on
//! different code (meshui.HostApart, baudelib.client.code_apart).

use std::{path::Path, process::Command};

use crate::copy::{Arg, say};
use crate::state::LinkState;

/// How a chat's host is reached, as the banner and the host state note say it.
#[derive(Clone, Debug, PartialEq)]
pub enum Reach {
    Alive,
    /// Being looked for (connecting).
    Looking,
    /// Can't be reached; why, when the last try said.
    Down(Option<String>),
    Deactivated,
}

impl Reach {
    pub fn of(link: &LinkState) -> Self {
        match link {
            LinkState::Connected => Self::Alive,
            LinkState::Connecting => Self::Looking,
            LinkState::Disconnected(why) if why.is_empty() => Self::Down(None),
            LinkState::Disconnected(why) => Self::Down(Some(why.clone())),
            LinkState::Deactivated => Self::Deactivated,
        }
    }
}

/// A host's last word as it stops (its stopping event): how many of its processes are left.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Stop {
    pub restart: bool,
    pub left: Option<i64>,
    pub procs: Option<i64>,
}

impl Stop {
    /// How a host stopping (or restarting) says it, under name (baudelib.client.stopping_line).
    pub fn said(&self, name: &str) -> String {
        let host = || ("host", Arg::from(name));
        let verb = if self.restart {
            "restarting"
        } else {
            "stopping"
        };
        match (self.left, self.procs) {
            (Some(left), total) if left > 0 => say(
                &format!("host_status.{verb}_left"),
                &[
                    host(),
                    ("left", left.into()),
                    ("total", total.unwrap_or(left).into()),
                ],
            ),
            (Some(_), Some(total)) if total > 0 => {
                say(&format!("host_status.{verb}_all_stopped"), &[host()])
            }
            _ => say(&format!("host_status.{verb}"), &[host()]),
        }
    }
}

/// The chat's host, as the banner names it.
#[derive(Clone, Debug, PartialEq)]
pub struct HostSaid {
    /// Its name, as the window lists it.
    pub name: String,
    /// This machine's: called the daemon.
    pub mine: bool,
    pub reach: Reach,
    pub stopping: Option<Stop>,
}

impl HostSaid {
    /// Mid-sentence: "daemon" for this machine's.
    fn lower(&self) -> String {
        if self.mine {
            "daemon".into()
        } else {
            self.name.clone()
        }
    }

    /// Leading a sentence: "Daemon" for this machine's.
    fn upper(&self) -> String {
        if self.mine {
            "Daemon".into()
        } else {
            self.name.clone()
        }
    }

    fn stopping_said(&self) -> Option<String> {
        self.stopping.as_ref().map(|stop| stop.said(&self.upper()))
    }
}

/// A daemon or host failure about the chat (an attach that failed, a host refusing an op, a wedged host process).
#[derive(Clone, Debug, PartialEq)]
pub struct HostError {
    pub text: String,
    /// Send stays off while it's there (a failed attach).
    pub gate: bool,
    pub action: Option<BannerAction>,
}

impl HostError {
    /// This machine's host process holding its lock but not answering, with Restart It (#518, #793).
    pub fn wedged(machine: &str, pid: i64) -> Self {
        Self {
            text: say(
                "hosts.wedged",
                &[("host", machine.into()), ("pid", pid.to_string().into())],
            ),
            gate: true,
            action: Some(BannerAction::RestartWedged(pid)),
        }
    }
}

/// The subscription the chat runs on, where it's out.
#[derive(Clone, Debug, PartialEq)]
pub struct SubscriptionOut {
    /// Its name; None: the CLI's own sign-in.
    pub name: Option<String>,
    pub disabled: bool,
    /// Exhausted; when it resets (epoch seconds), if known.
    pub exhausted: Option<Option<f64>>,
}

/// claude retrying the model's API (its api_retry).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Retry {
    pub status: Option<String>,
    pub attempt: Option<i64>,
    pub max: Option<i64>,
}

/// How this machine's host process and the app run different code (code_apart).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Apart {
    /// The app's behind its daemon's.
    App,
    /// The daemon's behind the app's.
    Daemon,
    /// Both apart from what's checked out.
    Both,
    /// The daemon runs another checkout's code.
    Elsewhere,
}

/// What a banner's button does.
#[derive(Clone, Debug, PartialEq)]
pub enum BannerAction {
    /// A new chat on that host.
    NewChat,
    /// Settings → Subscriptions.
    Subscriptions,
    /// The restart that puts the app and its daemon on the same code (or, for another checkout's, dismissed).
    Apart(Apart),
    /// The wedged host process ended and another started.
    RestartWedged(i64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BannerKind {
    Gone,
    Missing,
    HostError,
    Live,
    Dropped,
    Subscription,
    Retrying,
    Apart,
}

/// What the chat banner's drawn from.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct BannerInputs {
    /// The chat's host; None for a chat not on a host yet (a new one).
    pub host: Option<HostSaid>,
    /// The chat's being shown from what its host last said, not attached (resume_pending).
    pub viewing: bool,
    /// Its host is there but has no such chat; the reason it couldn't take it up again, if it said.
    pub missing: Option<Option<String>>,
    pub host_error: Option<HostError>,
    /// A Claude Desktop chat Claude Desktop is writing now (only Desktop's chats: #125).
    pub live_elsewhere: bool,
    /// The chat's read-only, by choice or forced (read_only::read_only): no text box either.
    pub read_only: bool,
    /// Its connection to its host dropped, not reattached yet.
    pub dropped: bool,
    pub subscription: Option<SubscriptionOut>,
    pub retrying: Option<Retry>,
    /// The app and its daemon on different code (and nothing of the chat's in the way); the app's name and the
    /// daemon's checkout folder, as people say it.
    pub apart: Option<(Apart, String, Option<String>)>,
    pub now: f64,
}

/// The chat banner, as drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Banner {
    pub kind: BannerKind,
    pub text: String,
    /// Waited out here: three dots stepping after the text (every 0.35 s).
    pub dots: bool,
    pub button: Option<(String, BannerAction)>,
}

/// What the banner does to the box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub struct Gates {
    /// The send button's off.
    pub send_off: bool,
    /// The box is hidden (another program writes the chat).
    pub composer_hidden: bool,
}

/// How often the dots step (widgets.WorkingDots.STEP_MS).
pub const DOTS_STEP_MS: u64 = 350;

/// The chat banner, if anything's in the way (update_banner's kind, then banner_text).
pub fn chat_banner(inputs: &BannerInputs) -> Option<Banner> {
    let host = inputs.host.as_ref();
    let stopping = host.and_then(HostSaid::stopping_said);
    let gone =
        host.is_some_and(|h| inputs.viewing && h.reach != Reach::Alive) || stopping.is_some();
    let banner = |kind, text: String, button| Banner {
        kind,
        dots: matches!(kind, BannerKind::Dropped | BannerKind::Retrying),
        text,
        button,
    };
    if gone {
        let host = host?;
        let text = stopping.unwrap_or_else(|| match &host.reach {
            Reach::Down(why) => match why.as_deref().filter(|_| !host.mine) {
                Some(why) => say(
                    "hosts.down_because",
                    &[("host", host.lower().into()), ("why", why.into())],
                ),
                None => say("hosts.down", &[("host", host.lower().into())]),
            },
            Reach::Deactivated => say("hosts.deactivated", &[("host", host.upper().into())]),
            _ if host.mine => LOOKING_FOR_DAEMON.into(),
            _ => say("hosts.looking", &[("host", host.lower().into())]),
        });
        return Some(banner(BannerKind::Gone, text, None));
    }
    if let (Some(host), Some(reason)) = (host, &inputs.missing) {
        let name = host.upper();
        let text = match reason {
            Some(reason) => say(
                "chat_banner.missing_because",
                &[("name", name.into()), ("reason", reason.as_str().into())],
            ),
            None => say("chat_banner.missing", &[("name", name.into())]),
        };
        return Some(banner(
            BannerKind::Missing,
            text,
            Some((say("chat_banner.new_chat", &[]), BannerAction::NewChat)),
        ));
    }
    if let Some(error) = &inputs.host_error {
        let button = error
            .action
            .clone()
            .map(|action| (action_label(&action), action));
        return Some(banner(BannerKind::HostError, error.text.clone(), button));
    }
    if inputs.live_elsewhere {
        return Some(banner(
            BannerKind::Live,
            say("chat_banner.active_elsewhere", &[]),
            None,
        ));
    }
    if inputs.dropped
        && let Some(host) = host
    {
        return Some(banner(
            BannerKind::Dropped,
            format!("Connection to {} dropped", host.lower()),
            None,
        ));
    }
    if let Some(out) = inputs
        .subscription
        .as_ref()
        .filter(|out| out.disabled || out.exhausted.is_some())
    {
        let name = out
            .name
            .clone()
            .unwrap_or_else(|| say("subscriptions.cli_default", &[]));
        let text = match out.exhausted {
            None => say("subscriptions.disabled_chat", &[("name", name.into())]),
            Some(resets) => match resets.and_then(|at| resets_in(at - inputs.now)) {
                Some(resets) => say(
                    "subscriptions.exhausted_chat",
                    &[("name", name.into()), ("resets", resets.into())],
                ),
                None => say(
                    "subscriptions.exhausted_chat_open",
                    &[("name", name.into())],
                ),
            },
        };
        return Some(banner(
            BannerKind::Subscription,
            text,
            Some((say("subscriptions.title", &[]), BannerAction::Subscriptions)),
        ));
    }
    if let Some(retry) = &inputs.retrying {
        let what = match &retry.status {
            Some(status) => say(
                "chat_banner.api_status",
                &[("status", status.as_str().into())],
            ),
            None => say("chat_banner.api_silent", &[]),
        };
        let text = match (retry.attempt, retry.max) {
            (Some(attempt), Some(max)) if attempt > 0 && max > 0 => say(
                "chat_banner.retrying_attempt",
                &[
                    ("what", what.into()),
                    ("attempt", attempt.to_string().into()),
                    ("max", max.to_string().into()),
                ],
            ),
            _ => say("chat_banner.retrying", &[("what", what.into())]),
        };
        return Some(banner(BannerKind::Retrying, text, None));
    }
    if let Some((apart, app, folder)) = &inputs.apart {
        let (text, label) = apart_said(*apart, app, folder.as_deref());
        return Some(banner(
            BannerKind::Apart,
            text,
            Some((label, BannerAction::Apart(*apart))),
        ));
    }
    None
}

/// What the box does while the banner's up (update_banner's gates).
pub fn gates(inputs: &BannerInputs) -> Gates {
    let host = inputs.host.as_ref();
    let gone =
        host.is_some_and(|h| inputs.viewing && h.reach != Reach::Alive || h.stopping.is_some());
    let missing = host.is_some() && inputs.missing.is_some();
    let error_gate = inputs.host_error.as_ref().is_some_and(|e| e.gate);
    let disabled = inputs.subscription.as_ref().is_some_and(|out| out.disabled);
    Gates {
        send_off: gone || missing || error_gate || inputs.dropped || disabled,
        composer_hidden: inputs.live_elsewhere || inputs.read_only,
    }
}

/// "Looking for daemon…", this machine's host being looked for (a literal of the schema's, not copy's).
pub const LOOKING_FOR_DAEMON: &str = "Looking for daemon…";

fn action_label(action: &BannerAction) -> String {
    match action {
        BannerAction::NewChat => say("chat_banner.new_chat", &[]),
        BannerAction::Subscriptions => say("subscriptions.title", &[]),
        BannerAction::Apart(apart) => apart_said(*apart, "Baude", None).1,
        BannerAction::RestartWedged(_) => say("hosts.restart_wedged", &[]),
    }
}

/// (title, button) for the app and its daemon on different code (HostApart.now).
pub fn apart_said(apart: Apart, app: &str, folder: Option<&str>) -> (String, String) {
    let app = || ("app", Arg::from(app));
    match apart {
        Apart::App => (
            say("code_apart.app_older", &[app()]),
            say("code_apart.restart_app", &[app()]),
        ),
        Apart::Daemon => (
            say("code_apart.daemon_older", &[app()]),
            say("code_apart.restart_daemon", &[]),
        ),
        Apart::Both => (
            say("code_apart.both_old", &[app()]),
            say("code_apart.restart_both", &[]),
        ),
        Apart::Elsewhere => (
            match folder {
                Some(folder) => say("code_apart.elsewhere_folder", &[("folder", folder.into())]),
                None => say("code_apart.elsewhere", &[]),
            },
            say("code_apart.dismiss", &[]),
        ),
    }
}

/// What's said of apart once the updates waiting are counted: nothing where an Update bar says it already (the app's
/// new version waiting, the daemon's update waiting), and Both narrowed to the one left (HostApart.now).
pub fn apart_shown(
    apart: Apart,
    app_update_waits: bool,
    daemon_update_waits: bool,
) -> Option<Apart> {
    let apart = match apart {
        Apart::Both if app_update_waits => Apart::Daemon,
        Apart::Both if daemon_update_waits => Apart::App,
        other => other,
    };
    match apart {
        Apart::App if app_update_waits => None,
        Apart::Daemon if daemon_update_waits => None,
        other => Some(other),
    }
}

/// How long the difference lasts before it's said (APART_S: three of the updater's looks), but at once for another
/// checkout's.
pub fn apart_after(apart: Apart) -> std::time::Duration {
    match apart {
        Apart::Elsewhere => std::time::Duration::ZERO,
        _ => std::time::Duration::from_secs(90),
    }
}

/// (git, off the main loop) How the app (its code at commit started, in the checkout root) and this machine's host
/// process (at commit, from checkout) run different code: None, the same or nothing to tell by
/// (baudelib.client.code_apart). Err: git couldn't tell.
pub fn code_apart(
    started: Option<&str>,
    commit: Option<&str>,
    checkout: Option<&str>,
    root: &Path,
) -> Result<Option<Apart>, String> {
    let (Some(started), Some(commit)) = (started, commit) else {
        return Ok(None);
    };
    if started.is_empty() || commit.is_empty() || started == commit {
        return Ok(None);
    }
    if let Some(checkout) = checkout {
        let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_owned());
        if real(Path::new(checkout)) != real(root) {
            return Ok(Some(Apart::Elsewhere));
        }
    }
    if !git_ok(root, &["cat-file", "-e", &format!("{commit}^{{commit}}")])? {
        return Ok(Some(Apart::Elsewhere));
    }
    if git_ok(root, &["merge-base", "--is-ancestor", started, commit])? {
        return Ok(Some(Apart::App));
    }
    if git_ok(root, &["merge-base", "--is-ancestor", commit, started])? {
        return Ok(Some(Apart::Daemon));
    }
    let head = git(root, &["rev-parse", "HEAD"]).ok_or("git couldn't say what's checked out")?;
    Ok(Some(if head == started {
        Apart::Daemon
    } else if head == commit {
        Apart::App
    } else {
        Apart::Both
    }))
}

/// git in root, never asking for a password: what it printed, or None if it failed.
pub fn git(root: &Path, args: &[&str]) -> Option<String> {
    let out = git_command(root, args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn git_command(root: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env("GCM_INTERACTIVE", "never")
        .stdin(std::process::Stdio::null());
    command
}

/// Did git say yes (0) or no (1)? Err for anything else.
fn git_ok(root: &Path, args: &[&str]) -> Result<bool, String> {
    let out = git_command(root, args)
        .output()
        .map_err(|e| format!("git: {e}"))?;
    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(format!(
            "git {}: {}",
            args[0],
            String::from_utf8_lossy(&out.stderr).trim()
        )),
    }
}

/// "resets in 2h 5m" for a reset seconds from now; None if it's past (subscriptionparts.resets_in).
pub fn resets_in(seconds: f64) -> Option<String> {
    if !seconds.is_finite() || seconds <= 0.0 {
        return None;
    }
    let s = seconds.ceil() as i64;
    let (d, h, m) = (s / 86_400, s % 86_400 / 3600, s % 3600 / 60);
    let time = if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else if m > 0 {
        format!("{m}m")
    } else {
        format!("{s}s")
    };
    Some(say("subscriptions.resets_in", &[("time", time.into())]))
}

/// The banner's text with its dots at step n (1..=3): (what shows, the rest of the three, drawn see-through so the
/// text doesn't move).
pub fn dotted(text: &str, step: usize) -> (String, String) {
    let n = step.clamp(1, 3);
    (format!("{text}{}", ".".repeat(n)), ".".repeat(3 - n))
}

/// The host state note over the sidebar's list: why the host picked beside New session can't be reached, or None
/// while it's there (SidebarMenu.host_state).
pub fn host_state_note(host: &HostSaid) -> Option<String> {
    if let Some(said) = host.stopping_said() {
        return Some(said);
    }
    match &host.reach {
        Reach::Alive => None,
        Reach::Looking => Some(say("hosts.looking", &[("host", host.name.as_str().into())])),
        Reach::Down(Some(why)) => Some(say(
            "hosts.down_because",
            &[
                ("host", host.name.as_str().into()),
                ("why", why.as_str().into()),
            ],
        )),
        Reach::Down(None) => Some(say("hosts.down", &[("host", host.name.as_str().into())])),
        Reach::Deactivated => Some(say(
            "hosts.deactivated",
            &[("host", host.name.as_str().into())],
        )),
    }
}

/// A host's pending daemon restart, as its toast says it (meshui.restart_said): paused, or how many things it waits
/// for; named when more than one host keeps one.
pub fn restart_said(blockers: usize, paused: bool, host: Option<&str>) -> String {
    let said = if paused {
        say("hosts.restart_paused", &[])
    } else {
        say("hosts.restart_waiting", &[("n", blockers.into())])
    };
    match host {
        Some(host) => say(
            "hosts.restart_on",
            &[("host", host.into()), ("said", said.into())],
        ),
        None => said,
    }
}

/// How long a pending restart's toast stays (RESTART_TOAST_S).
pub const RESTART_TOAST_S: u64 = 10;

/// One host keeping a restart, for its toast.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RestartLine {
    pub key: String,
    pub said: String,
}

/// What's toasted for each host keeping a restart, this machine's first, each named when there's more than one
/// (meshui.restart_lines). hosts: (key, name, mine, blockers, paused).
pub fn restart_lines(hosts: &[(String, String, bool, usize, bool)]) -> Vec<RestartLine> {
    let mut pending: Vec<_> = hosts.iter().collect();
    pending.sort_by_key(|(_, name, mine, _, _)| (!*mine, name.to_lowercase()));
    let named = pending.len() > 1;
    pending
        .into_iter()
        .map(|(key, name, _, blockers, paused)| RestartLine {
            key: key.clone(),
            said: restart_said(*blockers, *paused, named.then_some(name.as_str())),
        })
        .collect()
}

/// The toasts a window keeps for pending restarts (meshui.RestartToasts): each toasted once, in one window, gone as
/// toasts go; after See Thread held, toasted again ("Daemon restart paused") till dismissed.
#[derive(Debug, Default)]
pub struct RestartToasts {
    /// Hosts whose restart's been toasted (in some window).
    toasted: std::collections::BTreeSet<String>,
    /// Hosts whose restart this head holds (See Thread from Waiting For).
    pub held: std::collections::BTreeSet<String>,
    /// What's showing now, by host.
    pub shown: std::collections::BTreeMap<String, String>,
}

impl RestartToasts {
    /// lines: each host keeping a restart; front: this window toasts one not toasted yet. Returns the toasts to show
    /// (new or with new words), by host.
    pub fn say(&mut self, lines: &[RestartLine], front: bool) -> Vec<RestartLine> {
        let keys: std::collections::BTreeSet<_> = lines.iter().map(|l| l.key.clone()).collect();
        self.toasted.retain(|k| keys.contains(k));
        self.held.retain(|k| keys.contains(k));
        self.shown.retain(|k, _| keys.contains(k));
        let mut out = Vec::new();
        for line in lines {
            let showing = self.shown.get(&line.key);
            if showing.is_some_and(|s| *s != line.said)
                || showing.is_none()
                    && (front && !self.toasted.contains(&line.key) || self.held.contains(&line.key))
            {
                self.toasted.insert(line.key.clone());
                self.shown.insert(line.key.clone(), line.said.clone());
                out.push(line.clone());
            }
        }
        out
    }

    /// The toast went (timed out or dismissed): a held restart let go of.
    pub fn gone(&mut self, key: &str) -> bool {
        self.shown.remove(key);
        self.held.remove(key)
    }

    /// See Thread from Waiting For: the restart held, toasted again as paused.
    pub fn hold(&mut self, key: &str) {
        self.held.insert(key.to_owned());
        self.shown.remove(key);
    }
}

/// What a window keeps of its chat for the banner, beside what the network says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatWatch {
    /// The chat it's watching.
    pub item: Option<crate::state::HostItem>,
    /// It was attached since it was opened (a lost connection is then "dropped", not "gone", for its first seconds).
    pub attached_once: bool,
    /// When its connection was lost, if it is.
    pub lost_at: Option<std::time::Instant>,
    /// A failed attach or a refused op about this chat (cleared on reattach or chat switch).
    pub host_error: Option<HostError>,
    /// Its host has no such chat (the reason it gave, if any).
    pub missing: Option<Option<String>>,
    /// This machine's daemon and the app on different code: (apart, its checkout).
    pub apart: Option<(Apart, Option<String>)>,
}

/// How long a dropped connection is said as dropped (retried about every 10 s) before it's said as the host gone.
pub const DROPPED_S: u64 = 30;

impl ChatWatch {
    /// Another chat opened: what was said of the last one forgotten.
    pub fn open(&mut self, item: Option<crate::state::HostItem>) {
        if self.item != item {
            let apart = self.apart.take();
            *self = Self {
                item,
                apart,
                ..Self::default()
            };
        }
    }

    /// Its host has no such chat, and taking it up again there failed: why, as it said (missing_because).
    pub fn take_up_failed(&mut self, why: &str) {
        self.missing = Some(Some(why.to_owned()));
    }

    /// An attach failed: its host doesn't have the chat, or another error (send gated).
    pub fn attach_failed(&mut self, error: &str) {
        if says_missing(error) {
            self.missing = Some(None);
        } else {
            self.host_error = Some(HostError {
                text: error.to_owned(),
                gate: true,
                action: None,
            });
        }
    }
}

/// Whether a refused attach says its host has no such chat (session_missing's).
pub fn says_missing(error: &str) -> bool {
    let lower = error.to_lowercase();
    lower.contains("no such session") || lower.contains("no session") || lower.contains("unknown session")
}

/// The banner's inputs for the chat a window shows, from the network's state and what the window keeps (update_banner).
pub fn inputs_for(
    app: &crate::state::AppState,
    watch: &mut ChatWatch,
    app_name: &str,
    now: f64,
) -> BannerInputs {
    let mut inputs = BannerInputs {
        now,
        ..Default::default()
    };
    if let Some((apart, checkout)) = &watch.apart {
        inputs.apart = Some((*apart, app_name.to_owned(), checkout.clone()));
    }
    let Some(item) = watch.item.clone() else {
        return inputs;
    };
    let Some(remote) = app.hosts.remotes.get(&item.host) else {
        return inputs;
    };
    let attached = remote.attached.contains_key(&item.id);
    if attached {
        watch.attached_once = true;
        watch.lost_at = None;
        watch.missing = None;
        if watch.host_error.as_ref().is_some_and(|e| e.gate) {
            watch.host_error = None;
        }
    }
    let alive = remote.alive();
    if !alive && watch.attached_once && watch.lost_at.is_none() {
        watch.lost_at = Some(std::time::Instant::now());
    }
    let dropped = !alive
        && watch.attached_once
        && remote.link == LinkState::Connecting
        && watch
            .lost_at
            .is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(DROPPED_S));
    let stopping = remote
        .stopping
        .as_ref()
        .filter(|_| !alive || remote.stopping.as_ref().is_some_and(|s| s.left.is_some()))
        .map(|s| Stop {
            restart: s.restart == Some(true),
            left: s.left.as_ref().and_then(|n| n.as_i64()),
            procs: s.procs.as_ref().and_then(|n| n.as_i64()),
        });
    inputs.host = Some(HostSaid {
        name: remote.label().unwrap_or(&remote.key).to_owned(),
        mine: remote.mine(),
        reach: if dropped {
            Reach::Alive
        } else {
            Reach::of(&remote.link)
        },
        stopping: stopping.filter(|_| !alive),
    });
    inputs.viewing = !attached;
    inputs.dropped = dropped;
    inputs.missing = watch.missing.clone().filter(|_| alive);
    inputs.host_error = watch.host_error.clone();
    let chat = remote.chats.iter().find(|c| c.id == item.id);
    if let Some(chat) = chat {
        inputs.live_elsewhere = chat.desktop == Some(true) && chat.elsewhere == Some(true);
        let exhausted = (chat.account_exhausted == Some(true)).then(|| {
            chat.account_resets
                .as_ref()
                .and_then(Option::as_ref)
                .and_then(serde_json::Number::as_f64)
                .filter(|at| *at > now)
        });
        if chat.account_disabled == Some(true) || exhausted.is_some() {
            inputs.subscription = Some(SubscriptionOut {
                name: chat
                    .account
                    .as_ref()
                    .and_then(Option::as_ref)
                    .and_then(|a| {
                        serde_json::to_value(a)
                            .ok()?
                            .get("name")?
                            .as_str()
                            .map(str::to_owned)
                    }),
                disabled: chat.account_disabled == Some(true),
                exhausted: exhausted.filter(|at| at.is_some() || chat.account_resets.is_none()),
            });
        }
    }
    if let Some(transcript) = remote.transcripts.get(&item.id) {
        inputs.retrying = retrying(&transcript.live);
    }
    inputs
}

/// claude retrying the model's API: its last live message, if that's an api_retry (gone once the next thing comes).
pub fn retrying(live: &[serde_json::Value]) -> Option<Retry> {
    let last = live.last()?;
    let msg = last.get("message").unwrap_or(last);
    (msg["type"] == "system" && msg["subtype"] == "api_retry").then(|| Retry {
        status: msg["error_status"]
            .as_i64()
            .map(|s| s.to_string())
            .or_else(|| msg["error_status"].as_str().map(str::to_owned)),
        attempt: msg["attempt"].as_i64(),
        max: msg["max_retries"].as_i64(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(reach: Reach, mine: bool) -> HostSaid {
        HostSaid {
            name: "box".into(),
            mine,
            reach,
            stopping: None,
        }
    }

    #[test]
    fn precedence_is_the_schemas() {
        let mut inputs = BannerInputs {
            host: Some(host(Reach::Alive, false)),
            missing: Some(None),
            host_error: Some(HostError {
                text: "refused".into(),
                gate: false,
                action: None,
            }),
            live_elsewhere: true,
            dropped: true,
            subscription: Some(SubscriptionOut {
                name: Some("Work".into()),
                disabled: true,
                exhausted: None,
            }),
            retrying: Some(Retry::default()),
            apart: Some((Apart::Daemon, "Baude".into(), None)),
            ..Default::default()
        };
        let order = [
            BannerKind::Missing,
            BannerKind::HostError,
            BannerKind::Live,
            BannerKind::Dropped,
            BannerKind::Subscription,
            BannerKind::Retrying,
            BannerKind::Apart,
        ];
        for kind in order {
            assert_eq!(chat_banner(&inputs).unwrap().kind, kind);
            match kind {
                BannerKind::Missing => inputs.missing = None,
                BannerKind::HostError => inputs.host_error = None,
                BannerKind::Live => inputs.live_elsewhere = false,
                BannerKind::Dropped => inputs.dropped = false,
                BannerKind::Subscription => inputs.subscription = None,
                BannerKind::Retrying => inputs.retrying = None,
                _ => inputs.apart = None,
            }
        }
        assert!(chat_banner(&inputs).is_none());
        inputs.viewing = true;
        inputs.host = Some(host(Reach::Looking, false));
        inputs.missing = Some(None);
        assert_eq!(chat_banner(&inputs).unwrap().kind, BannerKind::Gone);
    }

    #[test]
    fn host_gone_names_the_daemon() {
        let mut inputs = BannerInputs {
            host: Some(host(Reach::Looking, true)),
            viewing: true,
            ..Default::default()
        };
        assert_eq!(chat_banner(&inputs).unwrap().text, "Looking for daemon…");
        inputs.host = Some(host(Reach::Down(Some("refused".into())), true));
        assert_eq!(
            chat_banner(&inputs).unwrap().text,
            "Can't connect to daemon at the moment"
        );
        inputs.host = Some(host(Reach::Down(Some("refused".into())), false));
        assert_eq!(
            chat_banner(&inputs).unwrap().text,
            "Can't connect to box at the moment: refused"
        );
        inputs.host = Some(HostSaid {
            stopping: Some(Stop {
                restart: true,
                left: Some(2),
                procs: Some(3),
            }),
            ..host(Reach::Alive, true)
        });
        inputs.viewing = false;
        assert_eq!(
            chat_banner(&inputs).unwrap().text,
            "Daemon restarting — 2 of 3 processes to stop"
        );
        assert!(gates(&inputs).send_off);
    }

    #[test]
    fn dropped_steps_its_dots_and_gates_send() {
        let inputs = BannerInputs {
            host: Some(host(Reach::Alive, true)),
            dropped: true,
            ..Default::default()
        };
        let banner = chat_banner(&inputs).unwrap();
        assert!(banner.dots);
        assert_eq!(banner.text, "Connection to daemon dropped");
        assert_eq!(dotted(&banner.text, 1).1, "..");
        assert!(gates(&inputs).send_off);
    }

    #[test]
    fn subscription_words() {
        let mut inputs = BannerInputs {
            host: Some(host(Reach::Alive, false)),
            subscription: Some(SubscriptionOut {
                name: None,
                disabled: true,
                exhausted: None,
            }),
            now: 1000.0,
            ..Default::default()
        };
        let banner = chat_banner(&inputs).unwrap();
        assert_eq!(banner.text, "Subscription CLI default is disabled");
        assert_eq!(banner.button.unwrap().1, BannerAction::Subscriptions);
        inputs.subscription = Some(SubscriptionOut {
            name: Some("Work".into()),
            disabled: false,
            exhausted: Some(Some(1000.0 + 3600.0 * 2.0 + 300.0)),
        });
        assert_eq!(
            chat_banner(&inputs).unwrap().text,
            "Subscription Work is exhausted, resets in 2h 5m"
        );
        assert!(!gates(&inputs).send_off);
    }

    #[test]
    fn apart_defers_to_an_update_bar() {
        assert_eq!(apart_shown(Apart::Both, true, false), Some(Apart::Daemon));
        assert_eq!(apart_shown(Apart::App, true, false), None);
        assert_eq!(apart_shown(Apart::Daemon, false, true), None);
        assert_eq!(
            apart_said(Apart::Daemon, "Baude", None),
            ("Daemon is older than Baude".into(), "Restart Daemon".into())
        );
    }

    #[test]
    fn restart_toasts_once_then_held() {
        let lines = restart_lines(&[("h".into(), "here".into(), true, 2, false)]);
        assert_eq!(
            lines[0].said,
            "Restarting the daemon once 2 things are done"
        );
        let mut toasts = RestartToasts::default();
        assert_eq!(toasts.say(&lines, true).len(), 1);
        assert!(toasts.say(&lines, true).is_empty());
        toasts.gone("h");
        assert!(toasts.say(&lines, true).is_empty());
        toasts.hold("h");
        let paused = restart_lines(&[("h".into(), "here".into(), true, 2, true)]);
        assert_eq!(toasts.say(&paused, false)[0].said, "Daemon restart paused");
    }

    #[test]
    fn note_over_the_list() {
        assert_eq!(
            host_state_note(&host(Reach::Deactivated, false)).unwrap(),
            "box is deactivated"
        );
        assert!(host_state_note(&host(Reach::Alive, false)).is_none());
    }
}
