//! A host's restart and what it waits for (restart_dialog, restart_said): ☰ → Restart Daemon,
//! ☰ → Mesh's Update, and Baude's Update with things running open "Waiting For": a row for each thing the restart
//! waits for (a chat running a command, a task's run, an agent, an attached terminal), See Thread on each, the
//! restart paused while it's open; Restart (once nothing's running), Force Restart (now). Restarting the app itself
//! (☰ → Restart Baude) puts every window back as it was, drafts too.

use std::{collections::BTreeMap, path::PathBuf};

use baude_wire::types::{
    Busy, Error as WireError, ErrorCode, Quit, QuitOp, Quitting, Restart, RestartBlocker, RestartBlockerKind,
    RestartDo, RestartOp, RestartPending, RestartState as WireRestartState,
};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde::{Deserialize, Serialize};

use crate::{
    connection::Client,
    copy::say,
    host_ask,
    panes::{LayoutSpec, Node, PaneId, PaneSpec, Side},
    state::HostItem,
};

/// The restart asked of a host: once nothing blocks it ("free"), or "now"; "pause" while Waiting For is open.
pub fn restart_msg(now: bool) -> Restart {
    Restart {
        op: RestartOp::Value,
        req: None,
        trace: None,
        r#do: if now {
            RestartDo::Now
        } else {
            RestartDo::Free
        },
    }
}

pub fn pause_msg() -> Restart {
    Restart {
        op: RestartOp::Value,
        req: None,
        trace: None,
        r#do: RestartDo::Pause,
    }
}

/// This head's pause let go of (a restart of its own is never asked by it).
pub fn free_msg() -> Restart {
    Restart {
        op: RestartOp::Value,
        req: None,
        trace: None,
        r#do: RestartDo::Free,
    }
}

/// A host on older code, which doesn't take restart: asked as it was then.
pub fn older_msg(now: bool) -> Quit {
    Quit {
        op: QuitOp::Value,
        req: None,
        trace: None,
        if_idle: (!now).then_some(true),
        restart: Some(true),
    }
}

/// The wire's "unsupported operation" code: an older host's answer to restart.
pub const UNSUPPORTED: ErrorCode = ErrorCode::UnsupportedOperation;

/// Typed reply to a `quit` request (either `quitting`, `busy`, or `error`).
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum QuitReply {
    Quitting(Quitting),
    Busy(Busy),
    Error(Box<WireError>),
}

/// How long till a busy host on older code, which keeps no pending restart, is asked again.
pub const OLDER_AGAIN: std::time::Duration = std::time::Duration::from_secs(5);

/// What a host did with a restart it was asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum Took {
    /// It's restarting now.
    Restarting,
    /// It keeps it till nothing blocks it.
    Kept(WireRestartState),
    /// It's busy with this many things and keeps nothing (older code): to be asked again, after OLDER_AGAIN.
    AskAgain(usize),
}

impl Took {
    fn older(reply: QuitReply) -> Result<Took, String> {
        match reply {
            QuitReply::Quitting(_) => Ok(Took::Restarting),
            QuitReply::Busy(busy) => Ok(Took::AskAgain(busy.sessions.map_or(1, |s| s.len().max(1)))),
            QuitReply::Error(error) => Err(error.error),
        }
    }

    /// What's said of it; host: its name, said first.
    pub fn said(&self, host: Option<&str>) -> String {
        let named = |said: String| match host {
            Some(host) => say("hosts.restart_on", &[("host", host.into()), ("said", said.into())]),
            None => said,
        };
        match self {
            Took::Kept(state) if state.paused || !state.blockers.is_empty() => named(waits(state.paused, state.blockers.len())),
            Took::AskAgain(n) => named(waits(false, *n)),
            _ => say("host_status.restarting", &[("host", host.map_or_else(|| say("host_menu.daemon", &[]), str::to_owned).into())]),
        }
    }
}

#[test]
fn an_older_host_is_asked_only_to_quit_when_idle_and_again_while_busy() {
    let request = older_msg(false);
    assert_eq!((request.restart, request.if_idle), (Some(true), Some(true)));
    assert_eq!(older_msg(true).if_idle, None);
    let reply = |text: &str| Took::older(serde_json::from_str(text).unwrap());
    let busy = reply(r#"{"op":"busy","sessions":["a","b"]}"#).unwrap();
    assert_eq!(busy, Took::AskAgain(2));
    assert_eq!(busy.said(None), waits(false, 2));
    assert_eq!(reply(r#"{"op":"quitting"}"#), Ok(Took::Restarting));
}

#[test]
fn a_restart_kept_says_what_it_waits_for_and_one_with_nothing_to_wait_for_that_its_restarting() {
    let kept = |text: &str| Took::Kept(serde_json::from_str(text).unwrap()).said(Some("Studio"));
    let one = r#"{"by":"head","paused":false,"blockers":[{"kind":"chat","name":"a"}]}"#;
    assert!(kept(one).starts_with("Studio: "), "{}", kept(one));
    assert_eq!(kept(r#"{"by":"head","paused":false,"blockers":[]}"#), Took::Restarting.said(Some("Studio")));
}

/// Send a `quit` request and decode its typed reply (`Quitting`, `Busy`, or `Error`).
pub async fn send_quit(client: Option<Client>, request: &Quit) -> Result<QuitReply, String> {
    let Some(client) = client else {
        return Err(say("host_status.no_answer", &[]));
    };
    let answer = tokio::time::timeout(host_ask::ASK_TIMEOUT, async {
        let mut replies = client.stream(request).await?;
        let frame = replies.recv().await?;
        match frame.op.as_str() {
            "quitting" => Ok(QuitReply::Quitting(frame.decode()?)),
            "busy" => Ok(QuitReply::Busy(frame.decode()?)),
            "error" => Ok(QuitReply::Error(Box::new(frame.decode()?))),
            _ => Err(frame.into_error()),
        }
    })
    .await;
    match answer {
        Ok(Ok(reply)) => Ok(reply),
        Ok(Err(error)) => Err(host_ask::conn_error(error)),
        Err(_) => Err(say("host_status.no_answer", &[])),
    }
}

/// Send a `restart` request and return either `RestartPending`, a typed `WireError`, or transport error text.
pub async fn send_restart(
    client: Option<Client>,
    request: &Restart,
) -> Result<Result<RestartPending, Box<WireError>>, String> {
    host_ask::call_or_error::<Restart, RestartPending>(client, request).await
}

/// A pending restart, said: how many things it waits for, or that it's paused.
pub fn waits(paused: bool, n: usize) -> String {
    if paused { say("hosts.restart_paused", &[]) } else { say("hosts.restart_waiting", &[("n", n.into())]) }
}

/// A host asked to restart, now or once nothing's running (an older one as it takes it). Err: why it didn't take it.
pub async fn ask(client: Option<Client>, now: bool) -> Result<Took, String> {
    // (now: it stops at once, so its connection may go before its answer's through)
    let gone = |why: &String| now && *why == host_ask::conn_error(crate::connection::Error::Closed);
    let refused = if now {
        match host_ask::call_or_error::<Restart, Quitting>(client.clone(), &restart_msg(true)).await {
            Err(why) if gone(&why) => return Ok(Took::Restarting),
            answer => match answer? {
                Ok(_) => return Ok(Took::Restarting),
                Err(error) => error,
            },
        }
    } else {
        match send_restart(client.clone(), &restart_msg(false)).await? {
            Ok(pending) => return Ok(pending.restart.flatten().map_or(Took::Restarting, Took::Kept)),
            Err(error) => error,
        }
    };
    if refused.code != Some(UNSUPPORTED) {
        return Err(refused.error);
    }
    match send_quit(client, &older_msg(now)).await {
        Err(why) if gone(&why) => Ok(Took::Restarting),
        reply => Took::older(reply?),
    }
}

/// A row of the restart dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct Blocker {
    pub title: String,
    /// Its tooltip: its name, then what it runs.
    pub tip: String,
    pub icon: &'static str,
    /// A task's run waiting for input: drawn in the warning colour.
    pub waiting: bool,
    /// See Thread's target: the chat.
    pub session: Option<String>,
    /// The host that chat is on, by its id, where it's another's (an agent run's).
    pub host: Option<String>,
    /// A Bot's (the chat's own, or the Bot its subchat works for): (host key, chat id, name), drawn as its picture.
    pub bot: Option<(String, String, String)>,
}

/// The restart dialog's rows: what holds a restart, as the host says it. bot: the Bot a chat's is, by the chat's id.
pub fn blockers(
    blockers: &[RestartBlocker],
    bot: impl Fn(&str) -> Option<(String, String, String)>,
) -> Vec<Blocker> {
    blockers
        .iter()
        .map(|b| {
            let bot = b.session.as_deref().and_then(&bot);
            let title = bot
                .as_ref()
                .filter(|_| b.kind == RestartBlockerKind::Chat)
                .map(|(_, _, name)| name.clone())
                .into_iter()
                .chain([b.name.clone()])
                .chain(b.what.clone())
                .find(|t| !t.is_empty())
                .unwrap_or_else(|| say("hosts.restart_hidden", &[]));
            let tip = match b.what.as_deref().filter(|what| *what != title && !what.is_empty()) {
                Some(what) => format!("{title}\n{what}"),
                None => title.clone(),
            };
            let waiting = b.waiting == Some(true);
            Blocker {
                title,
                tip,
                icon: if waiting {
                    "baude-waiting-symbolic"
                } else {
                    match b.kind {
                        RestartBlockerKind::Task => "media-playback-start-symbolic",
                        RestartBlockerKind::Agent => "emblem-system-symbolic",
                        RestartBlockerKind::Terminal => "input-keyboard-symbolic",
                        RestartBlockerKind::Chat => "utilities-terminal-symbolic",
                    }
                },
                waiting,
                session: b.session.clone(),
                host: b.host.clone(),
                bot,
            }
        })
        .collect()
}

/// What the app keeps across ☰ → Restart Baude: each window as it was (its folder, chat, size, side panel), and
/// every chat's draft.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RestartState {
    pub windows: Vec<WindowState>,
    pub drafts: Vec<(Option<HostItem>, String)>,
    #[serde(default)]
    pub pending: Vec<(HostItem, i64, String)>,
    /// Messages given to their hosts, not answered for yet: sent again by the next process, by the ids they have.
    #[serde(default)]
    pub unanswered: Vec<Unanswered>,
}

/// A message its host may or may not have: as a draft it could be sent twice, so it's sent again as itself
/// (crate::resend, BaudeInternal#743).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Unanswered {
    pub id: String,
    pub to: SentTo,
    pub text: String,
    /// For its chat's queue (crate::outbox::Message::queued).
    #[serde(default)]
    pub queued: bool,
    /// A reply's: the chat whose box has its words if its ask won't take them.
    #[serde(default)]
    pub chat: Option<HostItem>,
    #[serde(default)]
    pub files: Vec<KeptFile>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum SentTo {
    Chat(HostItem),
    /// An ask in the Inbox.
    Ask(HostItem),
}

/// What's attached to one, kept with it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeptFile {
    name: String,
    media_type: String,
    /// Its bytes, base64.
    data: String,
}

impl From<crate::inboxask::Attachment> for KeptFile {
    fn from(a: crate::inboxask::Attachment) -> Self {
        Self { name: a.name, media_type: a.media_type, data: BASE64.encode(a.data) }
    }
}

impl KeptFile {
    pub fn attachment(self) -> Option<crate::inboxask::Attachment> {
        let data = BASE64.decode(self.data).ok()?;
        Some(crate::inboxask::Attachment { name: self.name, media_type: self.media_type, data })
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct WindowState {
    pub cwd: String,
    pub session: Option<String>,
    pub size: Option<(i32, i32)>,
    pub panel: bool,
    /// Its panes (None: its chat alone).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<LayoutSpec>,
    /// Its other chat wells as a version before layout kept them, each split beside another, and which was active (0:
    /// its first): read (layout()), never written.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wells: Vec<crate::wells::WellState>,
    #[serde(default)]
    pub active: crate::wells::WellId,
    /// Where its top-left corner was: screen points from the main screen's top-left, y down (None: the head can't
    /// tell, as GTK on Wayland and X11 can't; the window manager places it then). BaudeInternal#708.
    #[serde(default)]
    pub position: Option<(i32, i32)>,
    /// Whether it was maximized (its size then the one it has unmaximized).
    #[serde(default)]
    pub maximized: bool,
    /// Its Inbox (None: neither shown nor with an ask open in a tab).
    #[serde(default)]
    pub inbox: Option<InboxState>,
}

impl WindowState {
    /// Its panes: as kept, or as the wells an older version kept say.
    pub fn layout(&self) -> Option<LayoutSpec> {
        if self.layout.is_some() || self.wells.is_empty() {
            return self.layout.clone();
        }
        let node = self.wells.iter().fold(Node::Pane(PaneId::MAIN), |node, w| {
            let of = if node.has(PaneId::Chat(w.of)) { PaneId::Chat(w.of) } else { PaneId::MAIN };
            node.beside(of, PaneId::Chat(w.id), Side::parse(&w.side).unwrap_or(Side::Right))
        });
        Some(node.spec(&|id| PaneSpec {
            pane: (id == PaneId::MAIN).then_some(id),
            kind: Some(id.kind()),
            chat: self.wells.iter().find(|w| PaneId::Chat(w.id) == id).and_then(|w| w.session.clone()),
            focused: id == PaneId::Chat(self.active),
            ..PaneSpec::default()
        }))
    }
}

/// The Inbox as a restart found it (BaudeInternal#372, P626-1): whether its page was shown,
/// the asks open in its tabs in their order, and the one in front (None: its list).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct InboxState {
    pub shown: bool,
    pub asks: Vec<HostItem>,
    pub ask: Option<HostItem>,
}

fn state_path() -> Option<PathBuf> {
    let strategy = etcetera::choose_base_strategy().ok()?;
    use etcetera::BaseStrategy;
    Some(
        strategy
            .state_dir()
            .unwrap_or_else(|| strategy.data_dir())
            .join("baude/rust-restart.json"),
    )
}

/// The env var a restart tells the next process its state file by: each process's own (several windows are several
/// processes, each restarting itself: one file between them, the last to write won and the rest lost their drafts).
const STATE_VAR: &str = "BAUDE_RESTART_STATE";

/// This process's state file, as a restart writes it.
fn own_state_path() -> Option<PathBuf> {
    let path = state_path()?;
    Some(path.with_file_name(format!("rust-restart-{}.json", std::process::id())))
}

/// Kept for the next process (written whole, then it's exec'd, told the file by STATE_VAR).
pub fn keep(state: &RestartState) -> std::io::Result<()> {
    let path = own_state_path().ok_or_else(|| std::io::Error::other("no state folder"))?;
    // SAFETY: set on the window's thread just before this process execs itself; nothing else reads it meanwhile.
    unsafe { std::env::set_var(STATE_VAR, &path) };
    // (what's written and attached in it: its person's to read alone)
    crate::record::store::write_whole(&path, &serde_json::to_vec(state)?, Some(0o600))
}

/// What keep wrote let go of: this process goes on after all.
pub fn forget() {
    if let Some(path) = own_state_path() {
        let _ = std::fs::remove_file(path);
    }
    // SAFETY: as keep's.
    unsafe { std::env::remove_var(STATE_VAR) };
}

/// What the last process kept, taken (read once, then gone).
pub fn take() -> Option<RestartState> {
    // (the file the process before named, else the one place an older build kept it)
    let path = std::env::var_os(STATE_VAR).map(PathBuf::from).or_else(state_path)?;
    // SAFETY: read once as the window comes back, before any other thread looks at the environment.
    unsafe { std::env::remove_var(STATE_VAR) };
    let bytes = std::fs::read(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    serde_json::from_slice(&bytes).ok()
}

/// The arguments a window is started again with.
pub fn window_args(window: &WindowState) -> Vec<String> {
    let mut args = vec!["--cwd".to_owned(), window.cwd.clone()];
    if let Some(session) = &window.session {
        args.extend(["--session".to_owned(), session.clone()]);
    }
    if let Some((w, h)) = window.size {
        args.extend(["--size".to_owned(), format!("{w}x{h}")]);
    }
    if window.panel {
        args.push("--panel".to_owned());
    }
    args
}

/// Where a window kept by a restart goes back: its top-left as kept, if enough of its title bar (the strip a pointer
/// drags it by: its top MIN_SHOWN points, at least MIN_SHOWN of them wide) is still on one of the displays (each
/// (x, y, width, height) in the same points: the main screen's top-left, y down); else None, for the head to place it
/// (a display unplugged, or moved, since). BaudeInternal#708.
pub fn placed(window: &WindowState, displays: &[(i32, i32, i32, i32)]) -> Option<(i32, i32)> {
    const MIN_SHOWN: i32 = 40;
    let (x, y) = window.position?;
    let (w, h) = window.size.unwrap_or((MIN_SHOWN, MIN_SHOWN));
    if w <= 0 || h <= 0 {
        return None;
    }
    let shown = displays.iter().any(|&(dx, dy, dw, dh)| {
        let wide = (x + w).min(dx + dw) - x.max(dx);
        let top_in = y >= dy && y + MIN_SHOWN <= dy + dh;
        wide >= MIN_SHOWN.min(w) && top_in
    });
    shown.then_some((x, y))
}

/// The windows to open again after the first (it came back from the arguments the restart started it with): a
/// process's every window kept, not only the one the restart was done from.
pub fn others(state: &RestartState) -> &[WindowState] {
    state.windows.get(1..).unwrap_or_default()
}

/// Merge all windows before writing. A live composer, even one just
/// cleared, takes precedence over a previously cached copy in any window.
/// Unsaved edits win over clean views. Break ties in window order.
#[derive(Default)]
pub struct RestartDrafts {
    live: BTreeMap<Option<HostItem>, String>,
    pending: Vec<(HostItem, i64, String)>,
    cached: BTreeMap<Option<HostItem>, String>,
    /// Messages sent whose hosts hadn't said they have them, in order; with each, its chat's draft as its host last
    /// told it.
    unsent: Vec<(Option<HostItem>, String, (i64, String))>,
    pub unanswered: Vec<Unanswered>,
}

impl RestartDrafts {
    /// A message on its way as the app restarts: nothing's left to send it, so it's put back in its chat's box, before
    /// what's written there.
    pub fn unsent(&mut self, chat: Option<HostItem>, text: &str, seen: (i64, String)) {
        if !text.trim().is_empty() {
            self.unsent.push((chat, text.to_owned(), seen));
        }
    }

    pub fn window(
        &mut self,
        open: Option<HostItem>,
        text: String,
        pending: Option<(i64, String)>,
        cached: impl IntoIterator<Item = (HostItem, String)>,
    ) {
        if let (Some(chat), Some((epoch, base))) = (&open, pending)
            && !self.pending.iter().any(|(item, _, _)| item == chat)
        {
            self.pending.push((chat.clone(), epoch, base));
            self.live.insert(open, text);
        } else if open.is_some() || !text.trim().is_empty() {
            self.live.entry(open).or_insert(text);
        }
        for (chat, text) in cached {
            self.cached.entry(Some(chat)).or_insert(text);
        }
    }

    pub fn finish(mut self, windows: Vec<WindowState>) -> RestartState {
        self.cached.extend(self.live);
        for (chat, text, seen) in self.unsent.into_iter().rev() {
            let draft = self.cached.entry(chat.clone()).or_default();
            *draft = if draft.trim().is_empty() { text } else { format!("{text}\n\n{draft}") };
            // (as typed there and not saved yet: its host's draft doesn't replace it)
            if let Some(chat) = chat && !self.pending.iter().any(|(item, _, _)| *item == chat) {
                self.pending.push((chat, seen.0, seen.1));
            }
        }
        let drafts = self.cached.into_iter().filter(|(_, text)| !text.trim().is_empty()).collect();
        RestartState { windows, drafts, pending: self.pending, unanswered: self.unanswered }
    }
}

#[test]
fn messages_on_their_way_come_back_before_the_draft_in_order() {
    let chat = HostItem { host: "h".into(), id: "c".into() };
    let mut kept = RestartDrafts::default();
    kept.unsent(Some(chat.clone()), "one", (3, String::new()));
    kept.unsent(Some(chat.clone()), "two", (3, String::new()));
    kept.unsent(None, "new", Default::default());
    kept.unsent(None, " ", Default::default());
    kept.window(Some(chat.clone()), "typing".into(), None, []);
    let state = kept.finish(vec![]);
    assert_eq!(state.drafts, vec![(None, "new".into()), (Some(chat.clone()), "one\n\ntwo\n\ntyping".into())]);
    assert_eq!(state.pending, vec![(chat, 3, String::new())]);
}

#[test]
fn live_composers_win_over_cached_drafts_in_either_window_order() {
    let chat = |host: &str| HostItem { host: host.into(), id: "same".into() };
    for reverse in [false, true] {
        let mut kept = RestartDrafts::default();
        for host in if reverse { ["b", "a"] } else { ["a", "b"] } {
            let text = if host == "a" { "" } else { "fresh" };
            kept.window(Some(chat(host)), text.into(), None, [
                (chat("a"), "cleared".into()), (chat("b"), "outdated".into()), (chat("c"), "saved".into()),
            ]);
        }
        kept.window(Some(chat("b")), "second".into(), None, []);
        assert_eq!(kept.finish(vec![]).drafts, vec![(Some(chat("b")), "fresh".into()), (Some(chat("c")), "saved".into())]);
    }
}

#[test]
fn pending_live_edit_or_clear_beats_a_clean_window_in_either_order() {
    let chat = HostItem { host: "h".into(), id: "c".into() };
    for text in ["edited", ""] {
        for first in [true, false] {
            let mut kept = RestartDrafts::default();
            for dirty in [first, !first] {
                kept.window(Some(chat.clone()), if dirty { text } else { "old" }.into(),
                    dirty.then(|| (2, "old".into())), []);
            }
            let state = kept.finish(vec![]);
            assert_eq!(state.pending, vec![(chat.clone(), 2, "old".into())]);
            assert_eq!(drafts(&state).get(&Some(chat.clone())).map(String::as_str).unwrap_or(""), text);
        }
    }
}

#[test]
fn cleared_cached_and_pending_drafts_suppress_older_windows() {
    let chat = HostItem { host: "h".into(), id: "c".into() };
    let mut kept = RestartDrafts::default();
    kept.window(None, String::new(), None, [(chat.clone(), String::new())]);
    kept.window(None, String::new(), None, [(chat.clone(), "old".into())]);
    assert!(kept.finish(vec![]).drafts.is_empty());
    let mut kept = RestartDrafts::default();
    kept.window(Some(chat.clone()), String::new(), Some((3, "old".into())), []);
    let state = kept.finish(vec![]);
    assert_eq!(state.pending, vec![(chat, 3, "old".into())]);
}

/// Put pending edits and this window's launch session into a bounded cache
/// last, even if several windows saved more than one cache can hold.
pub fn window_drafts<'a>(state: &'a RestartState, session: Option<&str>) -> Vec<(&'a HostItem, &'a str)> {
    let mut entries: Vec<_> = state.drafts.iter().filter_map(|(chat, text)| {
        Some((chat.as_ref()?, text.as_str()))
    }).collect();
    entries.sort_by_key(|(chat, _)| (
        Some(chat.id.as_str()) == session,
        state.pending.iter().any(|(item, _, _)| item == *chat),
    ));
    entries
}

#[test]
fn restored_window_keeps_its_live_and_pending_drafts_before_cached_copies() {
    let chat = |n: usize| HostItem { host: "here".into(), id: n.to_string() };
    let state = RestartState {
        windows: vec![],
        drafts: (0..205).map(|n| (Some(chat(n)), n.to_string())).collect(),
        pending: vec![(chat(1), 2, "base".into())],
        ..Default::default()
    };
    let mut cache = crate::chat::DraftCache::default();
    for (chat, text) in window_drafts(&state, Some("0")) {
        cache.insert(chat.clone(), text);
    }
    assert_eq!(cache.get(&chat(0)), Some(&"0"));
    assert_eq!(cache.get(&chat(1)), Some(&"1"));
    assert_eq!(cache.iter().count(), 200);
}

/// Drafts by chat, as kept.
pub fn drafts(state: &RestartState) -> BTreeMap<Option<HostItem>, String> {
    state.drafts.iter().cloned().collect()
}

/// This process replaced by a fresh one with args (Unix: exec; elsewhere a new one started and this one gone).
pub fn exec_self(args: &[String]) -> std::io::Error {
    let Some(exe) = program_path() else {
        return std::io::Error::other("no executable");
    };
    exec_at(&exe, args)
}

/// This process replaced by program (an update's) with args, the way exec_self does it.
pub fn exec_at(exe: &std::path::Path, args: &[String]) -> std::io::Error {
    exec_command(std::process::Command::new(exe).args(args))
}

/// Replace this process, applying any extra environment only to the replacement.
pub fn exec_command(command: &mut std::process::Command) -> std::io::Error {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.exec()
    }
    #[cfg(not(unix))]
    {
        match command.spawn() {
            Ok(_) => std::process::exit(0),
            Err(error) => error,
        }
    }
}

/// ☰ → Quit Baude's last step: every Emission running here asked to quit (Baude's own socket left alone).
#[cfg(unix)]
pub fn quit_emissions() {
    use sha1::{Digest, Sha1};
    use std::io::Write;
    let Ok(runtime) = crate::connection::runtime_dir() else {
        return;
    };
    let data = crate::folders::data().join("baude/emission");
    let home: String = Sha1::digest(format!("{}\0home", data.display()).as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()[..20]
        .to_owned()
        + ".sock";
    let Ok(entries) = std::fs::read_dir(runtime.join("emission")) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".sock") || name == home {
            continue;
        }
        if let Ok(mut s) = std::os::unix::net::UnixStream::connect(entry.path()) {
            let _ = s.set_write_timeout(Some(std::time::Duration::from_secs(3)));
            let _ = s.write_all(b"{\"op\": \"quit\"}\n");
        }
    }
}

#[cfg(not(unix))]
pub fn quit_emissions() {}

/// Quit's ask of this machine's host: stop once idle, or now (confirmed).
pub fn quit_msg(confirmed: bool) -> Quit {
    Quit {
        op: QuitOp::Value,
        req: None,
        trace: None,
        if_idle: (!confirmed).then_some(true),
        restart: None,
    }
}

/// What a busy answer to quit says it would stop.
pub fn quit_blockers(reply: &Busy, this_machine: &str) -> Vec<String> {
    let said: Vec<String> = reply
        .commands
        .iter()
        .flatten()
        .map(|c| {
            let what = c.what.as_deref().unwrap_or("a command");
            format!("{this_machine}'s host process: {what}")
        })
        .collect();
    if said.is_empty() {
        vec![format!("{this_machine}'s host process")]
    } else {
        said
    }
}

/// This app's own program file as it is now: (modified, size). None if it can't be read (mid-write, say).
pub fn program_stamp() -> Option<(std::time::SystemTime, u64)> {
    let meta = std::fs::metadata(program_path()?).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// This app's program file's path, as it was started (on Linux the running file's link reads "… (deleted)" once a
/// build has put a new file in its place: the path's what's looked at and exec'd, so the new one).
pub fn program_path() -> Option<PathBuf> {
    static PATH: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        let exe = std::env::current_exe().ok()?;
        let s = exe.to_string_lossy();
        Some(s.strip_suffix(" (deleted)").map(PathBuf::from).unwrap_or(exe))
    })
    .clone()
}

/// Watching this app's program file for a rebuild: told each stamp as it's looked at, it says when the file has
/// changed from the one the app started from and stayed the same for one look since (the build done writing it).
#[derive(Debug, Default)]
pub struct Rebuilt {
    started: Option<(std::time::SystemTime, u64)>,
    last: Option<(std::time::SystemTime, u64)>,
    /// How many looks in a row it's been the same.
    same: u32,
}

impl Rebuilt {
    pub fn new(started: Option<(std::time::SystemTime, u64)>) -> Self {
        Self { started, last: started, same: 0 }
    }

    /// A restart onto now failed: not tried again till another build comes.
    pub fn gave_up(&mut self, now: Option<(std::time::SystemTime, u64)>) {
        self.started = now;
    }

    /// The stamp seen now: whether the app should restart onto the rebuilt file.
    pub fn seen(&mut self, now: Option<(std::time::SystemTime, u64)>) -> bool {
        // (the same for two looks after it changed: a link, then a signing, can each rewrite it a moment apart)
        self.same = if now.is_some() && now == self.last { self.same + 1 } else { 0 };
        self.last = now;
        self.same >= 2 && now != self.started && now.is_some_and(|(_, size)| size > 0)
    }
}

#[cfg(test)]
mod rebuilt_tests {
    use super::Rebuilt;
    use std::time::{Duration, SystemTime};

    #[test]
    fn restarts_once_the_new_file_is_settled() {
        let t0 = SystemTime::UNIX_EPOCH;
        let t1 = t0 + Duration::from_secs(5);
        let mut w = Rebuilt::new(Some((t0, 100)));
        assert!(!w.seen(Some((t0, 100))), "unchanged");
        assert!(!w.seen(None), "mid-write: unreadable");
        assert!(!w.seen(Some((t1, 50))), "changed, still being written");
        assert!(!w.seen(Some((t1, 50))), "the same once: maybe signing's next");
        assert!(w.seen(Some((t1, 50))), "changed and settled");
        w.gave_up(Some((t1, 50)));
        assert!(!w.seen(Some((t1, 50))), "gave up on this build");
    }
}

#[test]
fn restart_round_trip_preserves_windows_and_their_host_specific_drafts() {
    let mut kept = RestartDrafts::default();
    let mut windows = Vec::new();
    for host in ["one", "two"] {
        let chat = HostItem { host: host.into(), id: "shared-id".into() };
        kept.window(Some(chat.clone()), format!("draft on {host}"), None, []);
        windows.push(WindowState { cwd: format!("/{host}"), ..Default::default() });
    }
    let bytes = serde_json::to_vec(&kept.finish(windows)).unwrap();
    let restored: RestartState = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(restored.windows[0].cwd, "/one");
    assert_eq!(others(&restored)[0].cwd, "/two");
    let restored_drafts = drafts(&restored);
    for host in ["one", "two"] {
        let chat = HostItem { host: host.into(), id: "shared-id".into() };
        assert_eq!(restored_drafts[&Some(chat)], format!("draft on {host}"));
    }
}

#[test]
fn every_window_after_the_first_is_opened_again() {
    let window = |cwd: &str| WindowState { cwd: cwd.into(), session: None, size: Some((800, 600)), panel: false, ..Default::default() };
    let state = RestartState { windows: vec![window("/a"), window("/b"), window("/c")], ..Default::default() };
    let rest: Vec<_> = others(&state).iter().map(|w| w.cwd.as_str()).collect();
    assert_eq!(rest, ["/b", "/c"]);
    assert!(others(&RestartState::default()).is_empty());
    assert_eq!(window_args(&window("/a")), ["--cwd", "/a", "--size", "800x600"]);
}

#[test]
fn placed_on_a_display_only() {
    let at = |position: Option<(i32, i32)>| WindowState { size: Some((800, 600)), position, ..Default::default() };
    let main = (0, 0, 1440, 900);
    let right = (1440, 0, 1920, 1080);
    // (where it was, on the main screen or a second)
    assert_eq!(placed(&at(Some((100, 50))), &[main]), Some((100, 50)));
    assert_eq!(placed(&at(Some((2000, 100))), &[main, right]), Some((2000, 100)));
    // (the second screen unplugged: the head places it)
    assert_eq!(placed(&at(Some((2000, 100))), &[main]), None);
    // (its title bar above the screen's top, or only a sliver of it left on the screen)
    assert_eq!(placed(&at(Some((100, -20))), &[main]), None);
    assert_eq!(placed(&at(Some((1420, 100))), &[main]), None);
    // (mostly off to the left, its title bar's right end still showing)
    assert_eq!(placed(&at(Some((-700, 100))), &[main]), Some((-700, 100)));
    // (not kept, as GTK on Wayland; a size that's no size)
    assert_eq!(placed(&at(None), &[main]), None);
    assert_eq!(placed(&WindowState { size: Some((0, 600)), position: Some((10, 10)), ..Default::default() }, &[main]), None);
}

#[cfg(test)]
mod layout_tests {
    use super::*;
    use crate::wells::WellState;

    #[test]
    fn the_wells_an_older_version_kept_come_back_as_panes() {
        let well = |id, of, side: &str| WellState { id, session: Some(format!("chat {id}")), of, side: side.into() };
        // (beside one that's gone: beside the window's own)
        let old = WindowState { wells: vec![well(2, 0, "right"), well(5, 2, "below"), well(7, 4, "left")], active: 5, ..Default::default() };
        let layout = old.layout().unwrap();
        let said: Vec<_> = layout.panes().iter().map(|p| (p.pane, p.chat.clone(), p.focused)).collect();
        assert_eq!(said, [
            (None, Some("chat 7".into()), false),
            (Some(PaneId::MAIN), None, false),
            (None, Some("chat 2".into()), false),
            (None, Some("chat 5".into()), true),
        ]);
        assert_eq!(WindowState::default().layout(), None);
        // (written as a layout only, and read back the same)
        let new = WindowState { layout: Some(layout.clone()), ..Default::default() };
        let json = serde_json::to_string(&new).unwrap();
        assert!(!json.contains("wells"), "{json}");
        assert_eq!(serde_json::from_str::<WindowState>(&json).unwrap().layout(), Some(layout));
    }
}

#[test]
fn a_message_not_answered_for_is_kept_whole_and_is_no_draft() {
    let chat = HostItem { host: "h".into(), id: "c".into() };
    let file = crate::inboxask::Attachment { name: "a.png".into(), media_type: "image/png".into(), data: vec![0, 255, 7] };
    let sent = Unanswered { id: "m1".into(), to: SentTo::Chat(chat), text: "buy milk".into(), queued: true, chat: None, files: vec![file.clone().into()] };
    let mut kept = RestartDrafts::default();
    kept.unanswered.push(sent.clone());
    let state = kept.finish(vec![]);
    assert!(state.drafts.is_empty());
    let back: RestartState = serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
    assert_eq!(back.unanswered, vec![sent]);
    assert_eq!(back.unanswered[0].files[0].clone().attachment(), Some(file));
    // (an older build's file has none)
    assert!(serde_json::from_str::<RestartState>(r#"{"windows":[],"drafts":[]}"#).unwrap().unanswered.is_empty());
}
