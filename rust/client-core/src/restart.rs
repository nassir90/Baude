//! A host's restart and what it waits for (restart_dialog, restart_said): ☰ → Restart Daemon,
//! ☰ → Mesh's Update, and Baude's Update with things running open "Waiting For": a row for each thing the restart
//! waits for (a chat running a command, a task's run, an agent, an attached terminal), See Thread on each, the
//! restart paused while it's open; Restart (once nothing's running), Force Restart (now). Restarting the app itself
//! (☰ → Restart Baude) puts every window back as it was, drafts too.

use std::{collections::{BTreeMap, BTreeSet}, path::PathBuf};

use baude_wire::types::{
    Busy, Error as WireError, Quit, QuitOp, Quitting, Restart, RestartDo,
    RestartOp, RestartPending, RestartState as WireRestartState,
};
use serde::{Deserialize, Serialize};

pub use crate::resend::{Attached, KeptFile, SentTo, Unanswered};
use crate::{
    connection::Client,
    copy::say,
    host_ask,
    panes::{LayoutSpec, Node, PaneId, PaneSpec, Side},
    restart_status,
    side_panel::tasks::{AnswerKey, FormValue},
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
            Took::Kept(state) if state.paused || !state.blockers.is_empty() => named(restart_status::waits(state.paused, state.blockers.len())),
            Took::AskAgain(n) => named(restart_status::waits(false, *n)),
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
    assert_eq!(busy.said(None), restart_status::waits(false, 2));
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
    if refused.code != Some(restart_status::UNSUPPORTED) {
        return Err(refused.error);
    }
    match send_quit(client, &older_msg(now)).await {
        Err(why) if gone(&why) => Ok(Took::Restarting),
        reply => Took::older(reply?),
    }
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
    /// What was attached in the chats' boxes, or to a message put back in one, each box's in order (None: a new chat's).
    #[serde(default)]
    pub attached: Vec<(Option<HostItem>, KeptFile)>,
    /// The update an automatic restart isn't to go for: gone for already, or its person restarted without it. A newer
    /// one is another.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_update: Option<u64>,
}

impl RestartState {
    /// What's attached in the boxes that are this window's to have back, taken: those of its chat, and those of a chat no
    /// window's on (so none is in two windows).
    pub fn take_attached(&mut self, session: Option<&str>) -> Vec<(Option<HostItem>, KeptFile)> {
        let elsewhere = |chat: &HostItem| self.windows.iter().any(|w| w.session.as_deref() == Some(chat.id.as_str()));
        let (mine, left) = std::mem::take(&mut self.attached).into_iter()
            .partition(|(chat, _)| chat.as_ref().is_none_or(|c| Some(c.id.as_str()) == session || !elsewhere(c)));
        self.attached = left;
        mine
    }
}

/// Where a window was, as a restart keeps it, whichever app's (BaudeInternal#708).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    pub size: Option<(i32, i32)>,
    /// Where its top-left corner was: screen points from the main screen's top-left, y down (None: the head can't
    /// tell, as GTK on Wayland and X11 can't; the window manager places it then).
    pub position: Option<(i32, i32)>,
    /// Whether it was maximized (its size then the one it has unmaximized).
    pub maximized: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct WindowState {
    #[serde(flatten)]
    pub place: Place,
    pub cwd: String,
    pub session: Option<String>,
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
    /// Its Inbox (None: neither shown nor with an ask open in a tab).
    #[serde(default)]
    pub inbox: Option<InboxState>,
    /// The dictation going into a chat's box in it (None: its microphone was off).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dictation: Option<DictationState>,
    /// What's written or picked in it and not sent, besides its chats' drafts.
    #[serde(default, deserialize_with = "or_none")]
    pub unfinished: Unfinished,
    /// What's written in its box where that's a new session's: no chat's draft, so only this has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_session: Option<String>,
}

/// Nothing where it can't be read (another version's): the rest of what's kept isn't lost with it.
fn or_none<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Unfinished, D::Error> {
    let read = serde_json::Value::deserialize(from)?;
    Ok(serde_json::from_value(read).unwrap_or_default())
}

/// What a window has written or picked in it and not sent, besides its chats' drafts, which are every window's
/// (BaudeInternal#778).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Unfinished {
    /// Meta's box, where it was shown, and the forms Meta brought up, still open.
    pub meta: String,
    pub meta_shown: Option<MetaShown>,
    pub meta_forms: Vec<MetaFormKept>,
    /// The Inbox's replies, by ask, and what's attached to each.
    pub replies: Vec<(HostItem, String)>,
    pub reply_files: Vec<(HostItem, KeptFile)>,
    /// The Inbox's asks' forms: each field's value.
    pub answers: Vec<(AnswerKey, FormValue)>,
    /// The proposal each ask's form was last filled from, by ask: not filled again, over what was changed since.
    pub filled_from: BTreeMap<String, String>,
    /// The agents' questions being answered in their chats.
    pub questions: Vec<QuestionsKept>,
    /// The side questions, by chat.
    pub side_questions: Vec<(HostItem, crate::side_panel::side_questions::KeptQuestions)>,
}

/// Where Meta was shown: over the window's foot, or on its page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetaShown {
    Drawer,
    Page,
}

/// A form of Meta's, as a restart found it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MetaFormKept {
    pub id: String,
    pub name: String,
    pub values: crate::meta_forms::Values,
}

/// An agent's questions half answered: whose, the request that asked them, and each one's answer so far.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QuestionsKept {
    pub chat: HostItem,
    pub request: String,
    pub answers: Vec<QuestionKept>,
}

/// One question: its words, the places of the options picked, whether Other is, and what's written in Other's box.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QuestionKept {
    pub question: String,
    pub picked: BTreeSet<usize>,
    pub other: bool,
    pub own: String,
}

impl Unfinished {
    /// The answers kept for these questions of a request, taken. A request's ID may be used again by its agent started
    /// over: other questions than those kept get none of it.
    pub fn take_answers(&mut self, chat: &HostItem, request: &str, questions: &[String]) -> Option<Vec<QuestionKept>> {
        let at = self.questions.iter().position(|q| q.chat == *chat && q.request == request)?;
        let kept = self.questions.swap_remove(at).answers;
        kept.iter().map(|a| &a.question).eq(questions).then_some(kept)
    }
}

/// A dictation as a restart found it (BaudeInternal#773): the microphone was on, and comes back on by itself in the
/// same chat's box. Its words are that chat's draft's. Its models aren't kept: they're the chat's voice settings'.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DictationState {
    pub chat: HostItem,
    /// Dictate →: sent by itself after a pause.
    pub hands_free: bool,
    /// Paused on its card: it comes back paused.
    pub paused: bool,
    /// When the app went down, in seconds since the epoch.
    pub at: f64,
}

impl DictationState {
    /// The longest after the app went down that the microphone still comes on by itself: later, nobody's waiting on it.
    /// (Minutes, as macOS checks a program file it's not started before, an update's: 5 min seen on a busy Mac.)
    pub const SOON: f64 = 600.;

    /// Whether it may still come back on now (never by a clock set back since).
    pub fn due(&self, now: f64) -> bool {
        (0. ..=Self::SOON).contains(&(now - self.at))
    }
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
pub fn keep(state: &impl Serialize) -> std::io::Result<()> {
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

/// Whether this process is a restart's, what the last one kept not taken yet.
pub fn restarting() -> bool {
    std::env::var_os(STATE_VAR).is_some()
}

/// The state file a restart names, and the copy of it kept while a new version starts: that one takes the file.
fn copied() -> Option<(PathBuf, PathBuf)> {
    let path = PathBuf::from(std::env::var_os(STATE_VAR)?);
    let copy = path.with_extension("kept");
    Some((path, copy))
}

/// What was kept, copied for the version before should the new one not come up.
pub(crate) fn keep_copy() -> Option<PathBuf> {
    let (path, copy) = copied()?;
    // (its permissions copied too: its person's to read alone)
    std::fs::copy(path, &copy).ok().map(|_| copy)
}

/// The new version came up: the copy let go of.
pub(crate) fn drop_copy() {
    if let Some((_, copy)) = copied() {
        let _ = std::fs::remove_file(copy);
    }
}

/// The new version didn't come up: what was kept, there for the one before to take.
pub(crate) fn use_copy() {
    if let Some((path, copy)) = copied() {
        let _ = std::fs::rename(copy, path);
    }
}

/// What the last process kept, taken (read once, then gone).
pub fn take() -> Option<RestartState> {
    // (the file the process before named, else the one place an older build kept it)
    take_from(std::env::var_os(STATE_VAR).map(PathBuf::from).or_else(state_path)?)
}

/// What the last process of an app other than Baude kept, taken: only from the file it named.
pub fn take_named<T: serde::de::DeserializeOwned>() -> Option<T> {
    take_from(PathBuf::from(std::env::var_os(STATE_VAR)?))
}

fn take_from<T: serde::de::DeserializeOwned>(path: PathBuf) -> Option<T> {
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
    if let Some((w, h)) = window.place.size {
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
pub fn placed(window: &Place, displays: &[(i32, i32, i32, i32)]) -> Option<(i32, i32)> {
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
    /// (those of messages put back in a box before those attached there since)
    pub attached: Vec<(Option<HostItem>, KeptFile)>,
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

    pub fn finish(mut self, mut windows: Vec<WindowState>) -> RestartState {
        self.cached.extend(self.live);
        for (chat, text, seen) in self.unsent.into_iter().rev() {
            // (a new session's: the box of a window with one open)
            if chat.is_none() && let Some(window) = windows.iter_mut().find(|w| w.session.is_none()) {
                let written = window.new_session.get_or_insert_default();
                *written = if written.trim().is_empty() { text.clone() } else { format!("{text}\n\n{written}") };
            }
            let draft = self.cached.entry(chat.clone()).or_default();
            *draft = if draft.trim().is_empty() { text } else { format!("{text}\n\n{draft}") };
            // (as typed there and not saved yet: its host's draft doesn't replace it)
            if let Some(chat) = chat && !self.pending.iter().any(|(item, _, _)| *item == chat) {
                self.pending.push((chat, seen.0, seen.1));
            }
        }
        let drafts = self.cached.into_iter().filter(|(_, text)| !text.trim().is_empty()).collect();
        RestartState { windows, drafts, pending: self.pending, unanswered: self.unanswered, attached: self.attached, held_update: None }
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
fn whats_attached_comes_back_once_in_its_chats_window() {
    let chat = |id: &str| Some(HostItem { host: "h".into(), id: id.into() });
    let file = |name: &str| {
        let file = crate::filesend::GivenFile::new(name.into(), 5_000_000_000, PathBuf::from("/films").join(name));
        KeptFile::from(Attached::File(file))
    };
    let mut kept = RestartDrafts::default();
    kept.attached = vec![(chat("a"), file("a.mp4")), (chat("b"), file("b.mp4")), (chat("c"), file("c.mp4")), (None, file("new.mp4"))];
    let window = |id: &str| WindowState { session: Some(id.into()), ..Default::default() };
    let state = kept.finish(vec![window("a"), window("b")]);
    let mut state: RestartState = serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
    let mut names = |session| state.take_attached(Some(session)).into_iter().map(|(_, f)| f.attached().unwrap().name().to_owned()).collect::<Vec<_>>();
    assert_eq!(names("a"), ["a.mp4", "c.mp4", "new.mp4"]);
    assert_eq!(names("b"), ["b.mp4"]);
    assert_eq!(names("b"), [""; 0]);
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

/// This process replaced by program (an update's: watched as it starts, app_start.rs) with args, the way exec_self
/// does it.
pub fn exec_at(exe: &std::path::Path, args: &[String]) -> std::io::Error {
    // (restarted because it was asked to, or left alone for a minute: this one works)
    crate::app_start::confirm(crate::app_update::this_app());
    crate::app_start::replace_with(exe, &args.iter().map(Into::into).collect::<Vec<_>>())
}

/// Replace this process, applying any extra environment only to the replacement.
pub fn exec_command(command: &mut std::process::Command) -> std::io::Error {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // (a test's restarts into a test's)
        crate::dock::hand_on(command);
        let _off = crate::dock::OffDock::take(command.get_program().as_ref());
        command.exec()
    }
    #[cfg(not(unix))]
    {
        crate::app_start::hand_over(command)
    }
}

/// ☰ → Quit Baude's last step: every Emission running here asked to quit, all at once, a second at most waited for
/// their answers. Not what this Baude serves itself (its home socket, the browsers in its own windows): they go with it.
pub fn quit_emissions() {
    let data = crate::folders::data().join("baude/emission");
    let own: Vec<String> = crate::emission::profiles::held()
        .iter()
        .map(String::as_str)
        .chain(["home"])
        .map(|pid| baude_pipe::profile_key(&data, pid))
        .collect();
    #[cfg(windows)]
    let sockets = baude_pipe::profile_pipes().unwrap_or_default().into_iter();
    #[cfg(unix)]
    let sockets = {
        let Ok(entries) = crate::connection::runtime_dir().and_then(|runtime| std::fs::read_dir(runtime.join("emission"))) else {
            return;
        };
        entries.flatten().map(|entry| entry.path()).filter(|p| p.extension().is_some_and(|x| x == "sock"))
    };
    let others: Vec<PathBuf> = sockets
        .filter(|p| !p.file_stem().is_some_and(|name| own.iter().any(|key| name.to_string_lossy().ends_with(key))))
        .collect();
    std::thread::scope(|threads| {
        for socket in &others {
            threads.spawn(|| baude_pipe::ask_line(socket, b"{\"op\": \"quit\"}\n", std::time::Duration::from_secs(1)));
        }
    });
}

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
fn a_dictation_comes_back_with_its_window_and_only_soon() {
    let chat = HostItem { host: "h".into(), id: "c".into() };
    let dictation = DictationState { chat, hands_free: true, paused: false, at: 1000. };
    let on = WindowState { dictation: Some(dictation.clone()), ..Default::default() };
    let state = RestartState { windows: vec![WindowState::default(), on], ..Default::default() };
    let json = serde_json::to_string(&state).unwrap();
    assert_eq!(json.matches("dictation").count(), 1, "{json}");
    let back: RestartState = serde_json::from_str(&json).unwrap();
    assert_eq!(back.windows[0].dictation, None);
    assert_eq!(back.windows[1].dictation.as_ref(), Some(&dictation));
    for (now, due) in [(999., false), (1000., true), (1600., true), (1601., false), (90_000., false)] {
        assert_eq!(dictation.due(now), due, "{now}");
    }
}

#[test]
fn whats_unfinished_comes_back_with_its_window_and_only_for_the_same_questions() {
    let chat = HostItem { host: "h".into(), id: "c".into() };
    let field = crate::side_panel::tasks::Field { name: "when".into(), label: None, kind: "text".into(), choices: None, default: None, required: None };
    let answer = |question: &str| QuestionKept { question: question.into(), picked: [1].into(), other: true, own: "both".into() };
    let questions = |request: &str| QuestionsKept { chat: chat.clone(), request: request.into(), answers: vec![answer("Where?"), answer("When?")] };
    let unfinished = Unfinished {
        meta: "Which chats".into(),
        meta_shown: Some(MetaShown::Drawer),
        meta_forms: vec![MetaFormKept { id: "f1".into(), name: "new_group".into(), values: [("name".to_owned(), "Rel".to_owned())].into() }],
        replies: vec![(chat.clone(), "Not yet".into())],
        reply_files: vec![(chat.clone(), KeptFile::from(Attached::File(crate::filesend::GivenFile::new("a.mp4".into(), 5, "/films/a.mp4".into()))))],
        answers: vec![(AnswerKey::new(&chat, &field), FormValue::Text("Monday".into()))],
        filled_from: [("ask".to_owned(), "a model".to_owned())].into(),
        questions: vec![questions("r1"), questions("r2")],
        side_questions: vec![(chat.clone(), crate::side_panel::side_questions::KeptQuestions { draft: "And why".into(), ..Default::default() })],
    };
    let state = RestartState { windows: vec![WindowState::default(), WindowState { unfinished: unfinished.clone(), ..Default::default() }], ..Default::default() };
    let mut back: RestartState = serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
    assert_eq!(back.windows[0].unfinished, Unfinished::default());
    let back = &mut back.windows[1].unfinished;
    assert_eq!(*back, unfinished);
    let asked = |q: &[&str]| q.iter().map(|q| (*q).to_owned()).collect::<Vec<_>>();
    let other = HostItem { host: "h".into(), id: "d".into() };
    assert_eq!(back.take_answers(&other, "r1", &asked(&["Where?", "When?"])), None);
    assert_eq!(back.take_answers(&chat, "r1", &asked(&["Where?", "When?"])), Some(questions("r1").answers));
    assert_eq!(back.take_answers(&chat, "r1", &asked(&["Where?", "When?"])), None);
    assert_eq!(back.take_answers(&chat, "r2", &asked(&["Why?"])), None);
    assert!(back.questions.is_empty());
    // (kept by a version before this)
    let old: WindowState = serde_json::from_str(r#"{"cwd":"/a","session":null,"size":null,"panel":false}"#).unwrap();
    assert_eq!(old.unfinished, Unfinished::default());
    // (another version's, with something here this one can't read: only that's lost)
    let other: WindowState = serde_json::from_str(r#"{"cwd": "/a", "session": null, "size": null, "panel": false, "unfinished": {"meta": "x", "meta_shown": "corner"}}"#).unwrap();
    assert_eq!((other.cwd.as_str(), other.unfinished), ("/a", Unfinished::default()));
}

#[test]
fn every_window_after_the_first_is_opened_again() {
    let window = |cwd: &str| WindowState { cwd: cwd.into(), place: Place { size: Some((800, 600)), ..Default::default() }, ..Default::default() };
    let state = RestartState { windows: vec![window("/a"), window("/b"), window("/c")], ..Default::default() };
    let rest: Vec<_> = others(&state).iter().map(|w| w.cwd.as_str()).collect();
    assert_eq!(rest, ["/b", "/c"]);
    assert!(others(&RestartState::default()).is_empty());
    assert_eq!(window_args(&window("/a")), ["--cwd", "/a", "--size", "800x600"]);
}

#[test]
fn placed_on_a_display_only() {
    let at = |position: Option<(i32, i32)>| Place { size: Some((800, 600)), position, ..Default::default() };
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
    assert_eq!(placed(&Place { size: Some((0, 600)), position: Some((10, 10)), ..Default::default() }, &[main]), None);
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
    let sent = Unanswered { id: "m1".into(), to: SentTo::Chat(chat), text: "buy milk".into(), queued: true, chat: None, files: vec![file.clone().into()], named: "studio".into(), cancelled: false, after: None };
    let mut kept = RestartDrafts::default();
    kept.unanswered.push(sent.clone());
    let state = kept.finish(vec![]);
    assert!(state.drafts.is_empty());
    let back: RestartState = serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
    assert_eq!(back.unanswered, vec![sent]);
    assert_eq!(back.unanswered[0].files[0].clone().attached(), Some(Attached::Inline(file)));
    // (an older build's file has none)
    assert!(serde_json::from_str::<RestartState>(r#"{"windows":[],"drafts":[]}"#).unwrap().unanswered.is_empty());
}
