//! Every host Baude knows, kept connected: one desktop subscription per host, the list saved to servers.json,
//! and this machine's host process told of what is linked, deactivated and removed.
//! In the browser there is no servers.json or host process here: the hosts are the ones the
//! Baude server lists (`Network::listed`).

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, Weak},
    time::Duration,
};

use baude_wire::{
    Message,
    types::{
        AccessReply, Activate, ActivateOp, Deactivate, DeactivateOp, Link, LinkOp, Member, OutLink, SendersOp, SendersReply, ServerHost,
        Unlink as UnlinkRequest, UnlinkOp, Where, WhereVia,
    },
};
use tokio::sync::{Notify, watch};

use crate::{
    connection::{Client, DesktopEvent, DesktopSubscription, Endpoint, Identity},
    hosts::{File, FoundBy, HostBook, Unlink, valid_where},
    rt::{self, Instant, Interval, Task, now},
    state::{AppState, DesktopUpdate},
};

const TICK: Duration = Duration::from_secs(5);
/// How long a session's start waits for its host to be reached, someone watching.
const START_PATIENCE: Duration = Duration::from_secs(10);
/// How often a start that waits looks whether its host is back.
const LOOK_AGAIN: Duration = Duration::from_millis(200);
/// A burst of changes is saved at most this often, unless the user made the change.
const SAVE_EVERY: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct NetworkOptions {
    /// Where servers.json is (None: default_home).
    pub home: Option<PathBuf>,
    /// ssh destinations to know too.
    pub destinations: Vec<String>,
    /// Never write the whole list, only the change the user made to one host (Record's way: Baude keeps it).
    pub readonly: bool,
    pub identity: Identity,
}

/// Where the desktop keeps servers.json.
#[cfg(not(target_arch = "wasm32"))]
pub fn default_home() -> std::io::Result<PathBuf> {
    use etcetera::BaseStrategy;
    // (a test's own: not this user's hosts, reached for as the test runs)
    if cfg!(test) {
        return Ok(std::env::temp_dir().join(format!("baude-test-{}/network", std::process::id())));
    }
    let strategy = etcetera::choose_base_strategy().map_err(std::io::Error::other)?;
    Ok(strategy.data_dir().join("baude/network"))
}

/// A host something waits on is tried again this often.
const WANTED_AGAIN: Duration = Duration::from_secs(1);

/// A host's subscription, and what has it tried again at once.
struct Running {
    news: Arc<Notify>,
    by_mesh: tokio::sync::watch::Sender<Option<Endpoint>>,
    _task: Task,
}

struct Inner {
    state: AppState,
    /// One running subscription for each host, by slot.
    running: HashMap<u64, Running>,
    saved_at: Option<Instant>,
    /// The chats no window shows any more, their transcripts still held (chat_left).
    left: crate::left::Left,
}

struct Shared {
    inner: Mutex<Inner>,
    revision: watch::Sender<u64>,
    /// servers.json; none in the browser.
    file: Option<PathBuf>,
    readonly: bool,
    identity: Identity,
    /// Where its connections run: hosts are added, removed and turned off from a window's own thread.
    home: rt::Home,
    /// What hosts relay of the app's own tools (app_tools: Meta's), with the host's key: the app's to answer.
    app_tools: tokio::sync::broadcast::Sender<(String, crate::state::AppToolEvent)>,
    /// The chats picked in this machine's host's menu bar item: a window's to show.
    shown_chats: tokio::sync::broadcast::Sender<crate::state::HostItem>,
    /// Itself, for the saves its own thread makes.
    me: Weak<Shared>,
    /// servers.json's saves: at most one in flight, those asked for meanwhile made after it, as one.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    saving: Mutex<Saving>,
    /// servers.json as last read, by its stamp: parsed again only once it's changed.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    disk: Mutex<Option<(Stamp, File)>>,
}

/// The saves of servers.json asked for: whether one's being made, and what's to be saved after it (a host's key:
/// only its entry, the read-only way; None: the whole list).
/// A file as it stands: its size, modified time and (on Unix) inode, so one written over by another process at the
/// same size within the same tick of its clock still reads as changed.
type Stamp = (u64, std::time::SystemTime, u64);

#[derive(Default)]
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
struct Saving {
    running: bool,
    wanted: Vec<Option<String>>,
}

/// A handle to the network. Dropping the last one stops every connection.
#[derive(Clone)]
pub struct Network {
    shared: Arc<Shared>,
    _tick: Arc<Task>,
}

impl Network {
    /// Starts reaching every host known. Natively it needs a Tokio runtime.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn start(options: NetworkOptions) -> std::io::Result<Self> {
        let home = match options.home.clone() {
            Some(home) => home,
            None => default_home()?,
        };
        Ok(Self::with_file(Some(home.join("servers.json")), options))
    }

    /// Starts with no host but those a Baude server lists, and no file: the browser's.
    pub fn in_browser(identity: Identity) -> Self {
        Self::with_file(
            None,
            NetworkOptions {
                identity,
                ..NetworkOptions::default()
            },
        )
    }

    fn with_file(file: Option<PathBuf>, options: NetworkOptions) -> Self {
        let book = HostBook::load(&read_file(file.as_ref()), &options.destinations, now());
        let (revision, _) = watch::channel(0);
        let shared = Arc::new_cyclic(|me| Shared {
            inner: Mutex::new(Inner {
                state: AppState {
                    hosts: book,
                    ..AppState::default()
                },
                running: HashMap::new(),
                saved_at: None,
                left: Default::default(),
            }),
            revision,
            file,
            readonly: options.readonly,
            identity: options.identity,
            home: rt::Home::here(),
            app_tools: tokio::sync::broadcast::channel(256).0,
            shown_chats: tokio::sync::broadcast::channel(16).0,
            me: me.clone(),
            saving: Mutex::default(),
            disk: Mutex::default(),
        });
        {
            let mut inner = shared.lock();
            inner.state.hosts.here_if_socket();
            shared.reconcile(&mut inner);
        }
        let tick = rt::spawn(tick(Arc::downgrade(&shared)));
        Self {
            shared,
            _tick: Arc::new(tick),
        }
    }

    /// Reads the state. Keep this short: connections wait on it.
    pub fn read<R>(&self, read: impl FnOnce(&AppState) -> R) -> R {
        read(&self.shared.lock().state)
    }

    /// Changes whenever anything listed does. Coalesces a burst into one.
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.shared.revision.subscribe()
    }

    /// A host given by where it is, known by its id once it has said who it is. By hand: kept from now on,
    /// reached or not, and linked to from this machine's host process. Returns its key, or None if it can't be
    /// reached.
    pub fn add(&self, address: Where, by_hand: bool) -> Option<String> {
        if !valid_where(&address) {
            return None;
        }
        let _inside = self.shared.home.enter();
        let mut inner = self.shared.lock();
        let key = inner.state.hosts.add(address, by_hand);
        self.shared.reconcile(&mut inner);
        if by_hand {
            self.shared.link(&inner, &key);
            self.shared.save(&mut inner, true, None);
        }
        self.shared.changed(&mut inner);
        Some(key)
    }

    /// A host's name here. Only here: the host keeps its own.
    pub fn rename(&self, key: &str, alias: &str) {
        let mut inner = self.shared.lock();
        inner.state.hosts.rename(key, alias);
        self.shared.save(&mut inner, true, Some(key));
        self.shared.changed(&mut inner);
    }

    /// A host removed here: not reached, listed or kept from now on, until it is added again by hand.
    pub fn remove(&self, key: &str) {
        let _inside = self.shared.home.enter();
        let mut inner = self.shared.lock();
        let unlink = inner.state.hosts.remove(key);
        if let Some(unlink) = unlink {
            self.shared.unlink(&inner, unlink);
        }
        self.shared.reconcile(&mut inner);
        self.shared.save(&mut inner, true, None);
        self.shared.changed(&mut inner);
    }

    /// Whether a host was removed here (by remove, or in the other app): what was meant for it is dropped, not kept.
    pub fn removed(&self, host: &str) -> bool {
        self.read(|app| !app.hosts.remotes.contains_key(host) && app.hosts.is_removed(host, None))
    }

    /// A host deactivated (off) or activated again. Deactivated, it isn't reached by this window or this
    /// machine's host process, which lets go of its links; its chats stay listed as they were last seen.
    pub fn deactivate(&self, key: &str, off: bool) {
        let _inside = self.shared.home.enter();
        let mut inner = self.shared.lock();
        inner.state.hosts.deactivate(key, off);
        self.shared.reconcile(&mut inner);
        self.shared.tell(&mut inner, key);
        self.shared.save(&mut inner, true, Some(key));
        self.shared.changed(&mut inner);
    }

    /// The hosts a Baude server at `url` lists now, its own and the account's: each reached through it, and
    /// any it listed before and no longer does let go of.
    pub fn listed(&self, url: &str, hosts: &[ServerHost]) {
        let mut inner = self.shared.lock();
        if inner.state.hosts.listed(url, hosts) {
            self.shared.reconcile(&mut inner);
            self.shared.changed(&mut inner);
        }
    }

    /// The chats picked in this machine's host's menu bar item, from now.
    pub fn shown_chats(&self) -> tokio::sync::broadcast::Receiver<crate::state::HostItem> {
        self.shared.shown_chats.subscribe()
    }

    /// What hosts relay of this app's own tools (app_tools: Meta's), each with its host's key, from now.
    pub fn app_tools(&self) -> tokio::sync::broadcast::Receiver<(String, crate::state::AppToolEvent)> {
        self.shared.app_tools.subscribe()
    }

    /// The connection to a host, for requests.
    pub fn client(&self, key: &str) -> Option<Client> {
        self.read(|state| state.hosts.known(key)?.client.clone())
    }

    /// The connection to a host for what waits on it: one that's out of reach is tried now, not at its next retry (nor
    /// again for WANTED_AGAIN), and this machine's host process hurries its links to it as it's asked.
    pub fn wanted(&self, key: &str) -> Option<Client> {
        let mut inner = self.shared.lock();
        let Inner { state, running, .. } = &mut *inner;
        let remote = state.hosts.remotes.get_mut(key)?;
        if remote.client.is_none() && !remote.deactivated && remote.tried.is_none_or(|at| at.elapsed() >= WANTED_AGAIN) {
            remote.tried = Some(Instant::now());
            if let Some(running) = running.get(&remote.slot) {
                running.news.notify_one();
            }
        }
        remote.client.clone()
    }

    /// A host's client, and which connection it's of (Remote's connection).
    pub fn connected(&self, key: &str) -> Option<(u64, Client)> {
        self.read(|state| {
            let remote = state.hosts.known(key)?;
            Some((remote.connection, remote.client.clone()?))
        })
    }

    /// The host at key about to be asked where its restart stands (restart_status.rs): its slot, connection and
    /// client, or None if it's being asked already, or isn't reached.
    pub(crate) fn restart_asking(&self, key: &str) -> Option<(u64, u64, Client)> {
        let mut inner = self.shared.lock();
        let remote = inner.state.hosts.remotes.get_mut(key)?;
        let client = remote.client.clone().filter(|_| !remote.restart.asking)?;
        remote.restart.asking = true;
        Some((remote.slot, remote.connection, client))
    }

    /// What the host in slot (its key may have changed since it was asked) answered, kept.
    pub(crate) fn restart_known(&self, slot: u64, connection: u64, known: crate::restart_status::Known) {
        let mut inner = self.shared.lock();
        let Some(remote) = inner.state.hosts.remotes.values_mut().find(|r| r.slot == slot) else { return };
        remote.restart.asking = false;
        let known = Some((connection, known));
        if remote.restart.known != known {
            remote.restart.known = known;
            self.shared.changed(&mut inner);
        }
    }

    /// What the restart of the host in slot waits for shown by one more of this app's views, or one fewer
    /// (restart_status::Shown): the last gone, its pause is let go of.
    pub(crate) fn restart_shown(&self, slot: u64, shown: bool) {
        let mut inner = self.shared.lock();
        let Some(key) = inner.state.hosts.remotes.values().find(|r| r.slot == slot).map(|r| r.key.clone()) else { return };
        let older = crate::restart_status::pending(&inner.state, &key);
        let Some(remote) = inner.state.hosts.remotes.get_mut(&key) else { return };
        if shown {
            remote.restart.shown += 1;
            return;
        }
        remote.restart.shown = remote.restart.shown.saturating_sub(1);
        if remote.restart.shown > 0 {
            return;
        }
        // (a pause goes with the connection it was asked on)
        let client = remote.restart.paused_on.take().filter(|on| *on == remote.connection).and(remote.client.clone());
        drop(inner);
        if let Some(client) = client {
            let _home = self.shared.home.enter();
            rt::detach(async move { crate::restart_status::let_go(client, older).await });
        }
    }

    /// Whether the restart of the host in slot is to be paused on this connection now: taken as being so, till
    /// restart_paused says how it went.
    pub(crate) fn restart_pausing(&self, slot: u64, connection: u64) -> bool {
        let mut inner = self.shared.lock();
        let Some(key) = inner.state.hosts.remotes.values().find(|r| r.slot == slot).map(|r| r.key.clone()) else { return false };
        let to = crate::restart_status::to_pause(&inner.state, &key);
        let Some(remote) = inner.state.hosts.remotes.get_mut(&key).filter(|r| to && r.connection == connection) else { return false };
        remote.restart.paused_on = Some(connection);
        true
    }

    /// The pause asked on this connection answered: taken or not. Whether it's to be let go of: nothing shows it now.
    pub(crate) fn restart_paused(&self, slot: u64, connection: u64, taken: bool) -> bool {
        let mut inner = self.shared.lock();
        let Some(remote) = inner.state.hosts.remotes.values_mut().find(|r| r.slot == slot) else { return false };
        let gone = remote.restart.shown == 0;
        if (gone || !taken) && remote.restart.paused_on == Some(connection) {
            remote.restart.paused_on = None;
        }
        taken && gone
    }

    /// What's typed in a box saved to its host (None: it couldn't be given to it), and known here as it kept it: a host
    /// tells the other apps of it, not the one that wrote it, whose lists say something of it too (a new chat's listed
    /// once it's typed in).
    pub async fn save_draft(&self, key: &str, message: &crate::wire::types::DraftSave) -> Option<crate::boxdraft::SaveReply> {
        let reply = self.client(key)?.call_or_error::<_, crate::wire::types::DraftSaved>(message).await.ok()?;
        if let Ok(saved) = &reply {
            self.draft_saved(key, saved);
        }
        Some(reply)
    }

    fn draft_saved(&self, key: &str, saved: &crate::wire::types::DraftSaved) {
        let mut inner = self.shared.lock();
        let (Some(chat), Some(remote)) = (saved.session.clone(), inner.state.hosts.remotes.get_mut(key)) else { return };
        let at = |draft| { let d = crate::boxdraft::Draft::from_wire(draft); (d.epoch, d.rev) };
        let kept = remote.state.chat_drafts.get(&chat).and_then(Option::as_ref);
        // (another app's write that came meanwhile is the later one)
        if kept.is_some_and(|kept| at(kept) >= at(&saved.draft)) {
            return;
        }
        // (a list says only whether there are words in it: not made again for each save of more)
        let begun = |draft: &crate::wire::types::ChatDraft| !draft.text.trim().is_empty();
        let listed_so = kept.is_some_and(begun) == begun(&saved.draft);
        remote.state.chat_drafts.insert(chat, Some(saved.draft.clone()));
        if listed_so {
            self.shared.changed_in_a_chat(&mut inner);
        } else {
            self.shared.changed(&mut inner);
        }
    }

    /// A session started on the host at key (named: its name, for one not known now), as the mesh's start_session
    /// starts one (baude_wire::starting): a host away or restarting is waited for a while, and one whose answer was
    /// lost is found, not started twice. Failed, why in words.
    pub async fn start_session(&self, key: &str, named: &str, request: crate::wire::types::Start) -> Result<crate::wire::types::Session, crate::connection::Error> {
        use crate::{connection::Error, rt, wire::{starting::{AGAIN, Came, Next, Starting}, types::Started}};
        enum At {
            Started(Box<crate::wire::types::Session>),
            Ask(Client),
            Away { why: String, off: bool },
        }
        let mut request = request;
        if self.read(|state| crate::access::held(state, key)) {
            crate::access::hold(&mut request);
        }
        let mut starting = Starting::new(request, uuid::Uuid::new_v4().to_string(), START_PATIENCE).any_account();
        let began = rt::Instant::now();
        // (asked again only on another connection than the one that lost its answer, its sessions listed there)
        let mut asked = None;
        loop {
            let at = self.read(|state| {
                let remote = state.hosts.known(key);
                if let Some(remote) = remote && let Some(client) = remote.client.clone() {
                    if let Some(session) = starting.started(&remote.chats).filter(|_| remote.chats_listed) {
                        return At::Started(Box::new(session.clone()));
                    }
                    if !starting.lost() || (asked != Some(remote.connection) && remote.chats_listed) {
                        asked = Some(remote.connection);
                        return At::Ask(client);
                    }
                }
                let why = crate::desktop::host_state(state, key, named)
                    .unwrap_or_else(|| crate::copy::say("hosts.down", &[("host", remote.and_then(|r| r.label()).unwrap_or(named).into())]));
                At::Away { why, off: remote.is_some_and(|r| r.deactivated) }
            });
            let (came, error) = match at {
                At::Started(session) => return Ok(*session),
                At::Away { why, off: true } => return Err(Error::Protocol(why)),
                At::Away { why, .. } => (Came::Unreached(why.clone()), Error::Protocol(why)),
                At::Ask(client) => match client.call::<_, Started>(starting.request()).await {
                    Ok(reply) => return reply.session.ok_or_else(|| Error::Protocol("host started no session".into())),
                    Err(error) => match &error {
                        Error::Refused { error: said, code, .. } => (Came::Refused { error: said.clone(), code: *code }, error),
                        Error::Io(_) | Error::Closed | Error::Timeout => (Came::Lost(error.to_string()), error),
                        _ => return Err(error),
                    },
                },
            };
            let stopping = matches!(came, Came::Refused { .. });
            match starting.after(came, began.elapsed()) {
                Next::Now => {}
                // (the network's list says when it's back; one that says it's stopping isn't asked again at once)
                Next::Again => rt::sleep(if stopping { AGAIN } else { LOOK_AGAIN }).await,
                Next::Failed(_) => return Err(error),
            }
        }
    }

    /// A command or subagent the chat's agent runs moved to the background, where it goes on: asked of the agent, its
    /// answer read off the chat as it comes, for up to 15 s. what: the call, as it's shown.
    pub async fn to_background(&self, chat: &crate::state::HostItem, tool_use_id: &str, what: &str) -> crate::chat::ToBackground {
        use crate::{chat::{ControlRequest, ToBackground}, copy::say};
        let not = |why: Option<String>| ToBackground::Not(match why {
            Some(why) => say("tool_calls.not_moved_why", &[("why", why.as_str().into())]),
            None => say("tool_calls.not_moved", &[("what", what.into())]),
        });
        let Some(client) = self.client(&chat.host) else { return not(Some(crate::connection::Error::Closed.to_string())) };
        let request = ControlRequest::BackgroundTasks { tool_use_id: tool_use_id.to_owned() };
        let request_id = match client.control(&chat.id, &request).await {
            Ok(id) => id,
            Err(why) => return not(Some(why.to_string())),
        };
        for _ in 0..60 {
            rt::sleep(Duration::from_millis(250)).await;
            match self.read(|app| crate::chat::background_outcome(app, chat, &request_id)) {
                Some(Ok(())) => return ToBackground::Moved,
                Some(Err(why)) => return not(why),
                None => {}
            }
        }
        ToBackground::Unanswered
    }

    /// Follow the agent's answer even when its chat is no longer visible.
    pub async fn change_mode(&self, chat: &crate::state::HostItem, mode: String) -> Result<crate::chat::ModeReply, crate::connection::Error> {
        use crate::{chat::ControlRequest, connection::Error};
        let id = uuid::Uuid::new_v4().to_string();
        let (client, answer) = {
            let mut inner = self.shared.lock();
            let remote = inner.state.hosts.remotes.get_mut(&chat.host).ok_or(Error::Closed)?;
            let client = remote.client.clone().ok_or(Error::Closed)?;
            (client, remote.mode_requests.watch(&chat.id, &id))
        };
        // A delivery timeout leaves the mode undecided. The agent may
        // still answer, including before the delivery acknowledgement.
        let request = ControlRequest::SetPermissionMode { mode, save_for_next_launch: Some(true) };
        match client.send_control(&chat.id, &id, &request).await {
            Ok(()) | Err(Error::Timeout) => answer.await.map_err(|_| Error::Closed),
            Err(error) => Err(error),
        }
    }

    /// Snapshot fixture only. Change the displayed provider without launching a real agent.
    #[cfg(feature = "meta-scenes")]
    pub fn scene_neon(&self, item: &crate::state::HostItem) {
        let mut inner = self.shared.lock();
        if let Some(remote) = inner.state.hosts.remotes.get_mut(&item.host)
            && let Some(chat) = remote.chats.iter_mut().find(|c| c.id == item.id)
            && chat.model.as_ref().and_then(Option::as_deref) != Some("antigravity/gemini")
        {
            chat.model = Some(Some("antigravity/gemini".into()));
            self.shared.changed(&mut inner);
        }
    }

    /// A scene's only: what a chat's agent says (its stream-json), as if its host had just relayed it.
    #[cfg(feature = "meta-scenes")]
    pub fn scene_frames(&self, item: &crate::state::HostItem, frames: Vec<serde_json::Value>) {
        let mut inner = self.shared.lock();
        if let Some(remote) = inner.state.hosts.remotes.get_mut(&item.host) {
            let transcript = remote.transcripts.entry(item.id.clone()).or_default();
            frames.into_iter().for_each(|frame| transcript.push_live(frame));
            self.shared.changed(&mut inner);
        }
    }

    /// Revalidate and install under one lock so incoming host bytes win.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn seed_transcript(
        &self,
        item: &crate::state::HostItem,
        wanted: &crate::mirror::Source,
        lifetime: &std::sync::Weak<()>,
        offset: u64,
        bytes: Vec<u8>,
    ) -> bool {
        let mut inner = self.shared.lock();
        if lifetime.upgrade().is_none() || crate::mirror::source(&inner.state, item).as_ref() != Some(wanted) {
            return false;
        }
        let Some(remote) = inner.state.hosts.remotes.get_mut(&item.host) else { return false };
        remote.transcripts.entry(item.id.clone()).or_default().seed_bytes(offset, wanted.size, bytes);
        self.shared.changed(&mut inner);
        true
    }

    /// A host of that id there.
    #[cfg(test)]
    pub(crate) fn with_host(&self, id: &str) {
        let remote = crate::hosts::Remote::new(1, id.into(), Default::default(), crate::hosts::FoundBy::Local);
        self.shared.lock().state.hosts.remotes.insert(id.into(), remote);
    }

    #[cfg(test)]
    pub(crate) fn gone(&self, host: &str, id: &str) {
        self.shared.lock().state.hosts.remotes.get_mut(host).unwrap().transcripts.remove(id);
    }

    /// A page of a transcript that came otherwise than as one (a subagent's, of a host that only sends its files).
    pub(crate) fn page_came(&self, item: &crate::state::HostItem, page: crate::state::TranscriptChunk) {
        let mut inner = self.shared.lock();
        if let Some(remote) = inner.state.hosts.remotes.get_mut(&item.host) {
            remote.transcripts.entry(item.id.clone()).or_default().insert(page);
            self.shared.changed_in_a_chat(&mut inner);
        }
    }

    /// The chat at item is being read at its newest page (Transcript::at_newest).
    pub(crate) fn at_newest(&self, item: &crate::state::HostItem, passed: u64) {
        if let Some(remote) = self.shared.lock().state.hosts.remotes.get_mut(&item.host) {
            remote.transcripts.entry(item.id.clone()).or_default().at_newest = Some(passed);
        }
    }

    /// The chat at item left, no window showing it any more: its end kept for its next opening (mirror), and its
    /// transcript held on to only while the chats left most lately hold little enough between them (left::MOST).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn chat_left(&self, item: &crate::state::HostItem) {
        crate::mirror::keep(self, item);
        let mut inner = self.shared.lock();
        let Inner { state, left, .. } = &mut *inner;
        left.leave(item, &mut state.hosts);
    }

    /// The chat at item opened in a window: held on to again. One let go of since it was left is read as one never
    /// opened (a page of it that came after put aside: from it on would be read as what's new).
    pub fn chat_opened(&self, item: &crate::state::HostItem) {
        let mut inner = self.shared.lock();
        let Inner { state, left, .. } = &mut *inner;
        left.open(item, &mut state.hosts);
    }

    /// What I may do on every host reached, asked again: somebody may have changed it since.
    pub fn read_levels(&self) {
        let reached: Vec<_> = self.read(|app| app.hosts.remotes.values().filter_map(|r| Some((r.key.clone(), r.client.clone()?))).collect());
        for (key, client) in reached {
            self.shared.read_level(&key, client);
        }
    }

    /// Something a host doesn't answer (presence_set), sent if it's there.
    pub fn tell<Q: Message + Send + Sync + 'static>(&self, key: &str, request: Q) {
        if let Some(client) = self.client(key) {
            // (told from a window's own thread, as it's looked at and typed in)
            let _inside = self.shared.home.enter();
            send(client, request);
        }
    }

    /// A message this window sent a chat, shown at once (as the host tells its other windows, `_said`) till the
    /// chat's transcript has it; with the pictures (and documents) that went with it, as its transcript's copy (left
    /// out as it comes, being the same message) would show them. after: how long the transcript was as it was first
    /// given to its host (length), which may be long before its host says so.
    pub fn said_with(&self, host: &str, session: &str, uuid: &str, text: &str, attachments: &[crate::inboxask::Attachment], after: u64) {
        let mut inner = self.shared.lock();
        if let Some(remote) = inner.state.hosts.remotes.get_mut(host) {
            remote.senders.entry(session.to_owned()).or_default().sent.insert(uuid.to_owned());
            remote.transcripts.entry(session.to_owned()).or_default().push_sent(said_frame(uuid, text, attachments), after);
            self.shared.changed(&mut inner);
        }
    }

    /// How long a chat's transcript is, as far as is known here: a message sent now comes after that.
    pub fn length(&self, host: &str, session: &str) -> u64 {
        self.read(|app| {
            let remote = app.hosts.remotes.get(host)?;
            Some(remote.listed_size(session).max(remote.transcripts.get(session).map_or(0, |t| t.size)))
        })
        .unwrap_or_default()
    }

    /// A quiet line in a chat, at its end (state::note_frame).
    pub fn noted(&self, chat: &crate::state::HostItem, text: &str, of: Option<&str>, new: bool) {
        let mut inner = self.shared.lock();
        if let Some(remote) = inner.state.hosts.remotes.get_mut(&chat.host) {
            if of.is_some() {
                remote.gone.remove(&chat.id);
            }
            remote.transcripts.entry(chat.id.clone()).or_default().push_live(crate::state::note_frame(text, of, new));
            self.shared.changed(&mut inner);
        }
    }

    /// Whether a message sent is one its host hasn't answered for (crate::resend).
    pub(crate) fn set_unanswered(&self, id: &str, is: bool) {
        let mut inner = self.shared.lock();
        let unanswered = &mut inner.state.unanswered;
        if if is { unanswered.insert(id.to_owned()) } else { unanswered.remove(id) } {
            self.shared.changed(&mut inner);
        }
    }

    /// A message this window's queueing in a chat, shown queued till its host answers (queue_added).
    pub fn queue_adding(&self, host: &str, session: &str, queued: &baude_wire::types::QueuedMessage) {
        let mut inner = self.shared.lock();
        if let Some(remote) = inner.state.hosts.remotes.get_mut(host) {
            remote.queue_adding.entry(session.to_owned()).or_default().push(queued.clone());
            self.shared.changed(&mut inner);
        }
    }

    /// Its host has answered for a message queued here (queue_adding): its queue (queue_now) shows it from now, or it
    /// was sent at once (and told as said), or it was refused.
    pub fn queue_added(&self, host: &str, session: &str, id: &str) {
        let mut inner = self.shared.lock();
        if let Some(remote) = inner.state.hosts.remotes.get_mut(host)
            && let Some(adding) = remote.queue_adding.get_mut(session)
        {
            adding.retain(|t| t.id != id);
            if adding.is_empty() {
                remote.queue_adding.remove(session);
            }
            self.shared.changed(&mut inner);
        }
    }

    /// Queue runs whose host UUID is known. Never synthesize a second ID
    /// for a joined message: the host supplies its actual ID and content.
    pub fn said_now(&self, host: &str, session: &str, runs: &[(String, String)]) {
        if runs.is_empty() {
            return;
        }
        let mut inner = self.shared.lock();
        if let Some(remote) = inner.state.hosts.remotes.get_mut(host) {
            let listed = remote.listed_size(session);
            let entry = remote.transcripts.entry(session.to_owned()).or_default();
            for (uuid, text) in runs {
                let frame = serde_json::json!({"type": "_said", "uuid": uuid, "message": {"role": "user", "content": text}});
                entry.push_said(frame, listed);
            }
            self.shared.changed(&mut inner);
        }
    }

    /// A chat's queue as its host answered this window's change to it (its other windows are told by the host): kept
    /// unless a later one's been heard already.
    pub fn queue_now(&self, host: &str, session: &str, queue: baude_wire::types::ChatQueue) {
        let mut inner = self.shared.lock();
        if let Some(remote) = inner.state.hosts.remotes.get_mut(host)
            && remote.accept_queue(session, queue)
        {
            self.shared.changed(&mut inner);
        }
    }

    /// Restart It: this machine's host process that's there but not answering (pid) ended, and another started. Said
    /// meanwhile, and why if none could be; one that's started connects by itself.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn restart_wedged(&self, pid: u32) {
        let mark = move |shared: &Shared, restarting: bool, failed: Option<String>| {
            let mut inner = shared.lock();
            if let Some(remote) = inner.state.hosts.remotes.values_mut().find(|r| r.mine() && !r.alive()) {
                remote.wedged = (restarting || failed.is_some()).then_some(crate::hosts::Wedged { pid, restarting, failed });
                shared.changed(&mut inner);
            }
        };
        mark(&self.shared, true, None);
        let (weak, identity) = (Arc::downgrade(&self.shared), self.shared.identity.clone());
        rt::detach(async move {
            let ended = crate::wedged::restart(pid, &identity).await;
            if let Some(shared) = weak.upgrade() {
                mark(&shared, false, ended.err());
            }
        });
    }

    /// The mesh's members, as this machine's host process has them. Empty with none, or no host process here.
    pub fn members(&self) -> Vec<Member> {
        self.read(|state| {
            state
                .hosts
                .here_alive()
                .and_then(|here| here.info.as_ref()?.mesh.as_ref()?.members.clone())
                .unwrap_or_default()
        })
    }

    /// The links this machine's host process makes.
    pub fn links(&self) -> Vec<OutLink> {
        self.read(|state| {
            state
                .hosts
                .here_alive()
                .and_then(|here| here.info.as_ref()?.mesh.as_ref()?.links.clone())
                .unwrap_or_default()
        })
    }

    /// Saves now, whole, and waits (2 s at most) for it to be written: for an app about to quit.
    pub fn save(&self) {
        {
            let mut inner = self.shared.lock();
            self.shared.save(&mut inner, true, None);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let until = std::time::Instant::now() + Duration::from_secs(2);
            while self.shared.saving.lock().unwrap().running && std::time::Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

/// The frame a message sent is shown by till its chat's transcript has it.
pub fn said_frame(uuid: &str, text: &str, attachments: &[crate::inboxask::Attachment]) -> serde_json::Value {
    let content = if attachments.is_empty() {
        serde_json::Value::from(text)
    } else {
        let mut blocks = Vec::new();
        if !text.trim().is_empty() {
            blocks.push(serde_json::json!({"type": "text", "text": text}));
        }
        blocks.extend(attachments.iter().filter_map(|a| serde_json::to_value(a.typed_block()).ok()));
        serde_json::Value::Array(blocks)
    };
    serde_json::json!({"type": "_said", "uuid": uuid, "message": {"role": "user", "content": content}})
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap()
    }

    /// Listeners hear soon, and what is known is saved if it hasn't been lately.
    fn changed(&self, inner: &mut Inner) {
        inner.state.listings += 1;
        self.changed_in_a_chat(inner);
    }

    /// changed, by nothing but what's in a chat: the lists of chats are as they were.
    fn changed_in_a_chat(&self, inner: &mut Inner) {
        self.revision.send_modify(|revision| *revision += 1);
        if inner.saved_at.is_none_or(|at| at.elapsed() > SAVE_EVERY) {
            self.save(inner, false, None);
        }
    }

    /// Runs one subscription for every host that should be reached, and none for any other.
    fn reconcile(self: &Arc<Self>, inner: &mut Inner) {
        let wanted: HashMap<u64, (Where, FoundBy)> = inner
            .state
            .hosts
            .remotes
            .values()
            .filter(|remote| !remote.deactivated)
            .map(|remote| (remote.slot, (remote.address.clone(), remote.found_by)))
            .collect();
        inner.running.retain(|slot, _| wanted.contains_key(slot));
        for (slot, (address, _)) in wanted {
            if inner.running.contains_key(&slot) {
                continue;
            }
            let Ok(endpoint) = Endpoint::try_from(address) else {
                continue;
            };
            if let Some(remote) = inner.state.hosts.get_slot(slot) {
                remote.tried = Some(Instant::now());
            }
            let subscription = DesktopSubscription::spawn(endpoint, self.identity.clone());
            let (news, by_mesh) = (subscription.news.clone(), subscription.by_mesh.clone());
            let task = rt::spawn(pump(Arc::downgrade(self), slot, subscription));
            inner.running.insert(slot, Running { news, by_mesh, _task: task });
        }
    }

    fn apply(self: &Arc<Self>, slot: u64, event: DesktopEvent) {
        let in_a_chat = matches!(&event, DesktopEvent::Update(update) if update.in_a_chat());
        let mut inner = self.lock();
        let Some(remote) = inner.state.hosts.get_slot(slot) else {
            return;
        };
        match event {
            DesktopEvent::Connected { server, client, by_mesh } => {
                let id = server.id.clone();
                inner.state.hosts.connections += 1;
                let connection = inner.state.hosts.connections;
                if !inner.state.hosts.rekey(slot, &id) {
                    self.reconcile(&mut inner);
                    return self.changed(&mut inner);
                }
                let remote = inner.state.hosts.get_slot(slot).unwrap();
                if remote.alive() {
                    // (moved from one way to another: what was attached was the old connection's)
                    // (but the agent's answer to a mode asked for: it's heard by any)
                    let modes = std::mem::take(&mut remote.state.mode_requests);
                    remote.lost(String::new());
                    remote.state.mode_requests = modes;
                }
                remote.info = Some(*server);
                remote.seen = now();
                remote.stopping = None;
                remote.state.link = crate::state::LinkState::Connected;
                remote.state.level = None;
                self.read_level(&remote.key, client.clone());
                remote.client = Some(client);
                remote.by_mesh = by_mesh;
                remote.dropped = false;
                remote.wedged = None;
                remote.connection = connection;
                // (reached from here, and its link from this machine's host process is down: it tries now. Only one it
                // still has: a host unlinked there isn't linked again by this)
                let (key, address) = (remote.key.clone(), remote.address.clone());
                let down = inner.state.hosts.here_alive().is_some_and(|here| here.link_down(&address));
                if down && !by_mesh {
                    self.link(&inner, &key);
                }
            }
            DesktopEvent::Update(crate::state::DesktopUpdate::AppTool(event)) => {
                remote.seen = now();
                let _ = self.app_tools.send((remote.key.clone(), event));
                return;
            }
            DesktopEvent::Update(crate::state::DesktopUpdate::ShowChat(shown)) => {
                remote.seen = now();
                let _ = self.shown_chats.send(crate::state::HostItem { host: remote.key.clone(), id: shown.session });
                return;
            }
            DesktopEvent::Update(update) => {
                remote.seen = now();
                let sessions = matches!(update, DesktopUpdate::Sessions(_));
                let mine = remote.mine();
                let _ = remote.state.apply(update, mine);
                self.follow_senders(remote);
                if sessions && mine {
                    let key = remote.key.clone();
                    self.meshed(&mut inner, &key);
                }
            }
            DesktopEvent::Disconnected { reason, .. } => remote.lost(reason),
        }
        self.offer(&inner);
        if in_a_chat {
            self.changed_in_a_chat(&mut inner);
        } else {
            self.changed(&mut inner);
        }
    }

    /// The records of whose each message is, of the chats open here that have changed since they were read: asked for.
    fn follow_senders(&self, remote: &mut crate::hosts::Remote) {
        let Some(client) = remote.client.clone() else { return };
        let state = &mut remote.state;
        for chat in state.chats.iter().filter(|c| state.attached.contains_key(&c.id)) {
            let rev = chat.senders.as_ref().and_then(baude_wire::Integer::as_i64).unwrap_or(0);
            let book = state.senders.entry(chat.id.clone()).or_default();
            if rev == 0 || rev == book.asked {
                continue;
            }
            book.asked = rev;
            let (weak, client, key, session) = (self.me.clone(), client.clone(), remote.key.clone(), chat.id.clone());
            rt::detach(async move {
                let ask = SendersOp { op: Default::default(), req: None, trace: None, session: session.clone() };
                let reply = client.call::<_, SendersReply>(&ask).await;
                let Some(shared) = weak.upgrade() else { return };
                let mut inner = shared.lock();
                let Some(book) = inner.state.hosts.remotes.get_mut(&key).and_then(|r| r.state.senders.get_mut(&session)) else { return };
                let Ok(reply) = reply else {
                    // (asked again as its host next lists it)
                    book.asked = book.rev;
                    return;
                };
                book.rev = reply.rev.as_ref().and_then(baude_wire::Integer::as_i64).unwrap_or(rev);
                book.by = reply.senders.iter().flatten().map(|(uuid, s)| (uuid.clone(), s.into())).collect();
                shared.changed(&mut inner);
            });
        }
    }

    /// What I may do on a host, asked of it: what the pages and menus offer there follows it.
    fn read_level(&self, key: &str, client: Client) {
        let (weak, key) = (self.me.clone(), key.to_owned());
        rt::detach(async move {
            let Ok(reply) = client.call::<_, AccessReply>(&crate::access::read_msg(None, false)).await else { return };
            let Some(shared) = weak.upgrade() else { return };
            let mut inner = shared.lock();
            let level = Some(reply.state.level.into());
            if let Some(remote) = inner.state.hosts.remotes.get_mut(&key).filter(|r| r.level != level) {
                remote.level = level;
                shared.changed(&mut inner);
            }
        });
    }

    /// Each host's way through the mesh said to what keeps it connected, as it is now.
    fn offer(&self, inner: &Inner) {
        for remote in inner.state.hosts.remotes.values() {
            if let Some(running) = inner.running.get(&remote.slot) {
                let way = inner.state.hosts.by_mesh(remote).map(|member| Endpoint::Mesh { member, socket: None });
                running.by_mesh.send_if_modified(|now| std::mem::replace(now, way.clone()) != way);
            }
        }
    }

    /// This machine's host process said what its info is: its mesh taken up, and what it needs told.
    fn meshed(self: &Arc<Self>, inner: &mut Inner, here: &str) {
        let meshed = inner.state.hosts.meshed(here);
        for key in &meshed.link {
            self.link(inner, key);
        }
        for key in &meshed.tell {
            self.tell(inner, key);
        }
        for key in &meshed.wake {
            if let Some(remote) = inner.state.hosts.remotes.get_mut(key) {
                remote.tried = Some(Instant::now());
                if let Some(running) = inner.running.get(&remote.slot) {
                    running.news.notify_one();
                }
            }
        }
        self.reconcile(inner);
        if meshed.changed {
            self.save(inner, false, None);
        }
    }

    fn here_client(inner: &Inner) -> Option<Client> {
        inner.state.hosts.here_alive()?.client.clone()
    }

    /// A host given by hand, linked to from this machine's host process: it, and every member it reaches, can
    /// reach here too. Kept there; asked again each time it starts.
    fn link(&self, inner: &Inner, key: &str) {
        let Some(remote) = inner.state.hosts.remotes.get(key) else {
            return;
        };
        if remote.by_hand
            && matches!(remote.address.via, WhereVia::Ssh | WhereVia::Unix)
            && let Some(here) = Self::here_client(inner)
        {
            send(
                here,
                Link {
                    op: LinkOp::Value,
                    req: None,
                    trace: None,
                    r#where: Some(remote.address.clone()),
                },
            );
        }
    }

    fn unlink(&self, inner: &Inner, unlink: Unlink) {
        if let Some(here) = Self::here_client(inner) {
            send(
                here,
                UnlinkRequest {
                    op: UnlinkOp::Value,
                    req: None,
                    trace: None,
                    r#where: unlink.address,
                    id: unlink.id,
                },
            );
        }
    }

    /// This machine's host process told whether a host is deactivated here. Until it is, the change is kept as
    /// untold and told again when the host process is back.
    fn tell(&self, inner: &mut Inner, key: &str) {
        let Some(here) = Self::here_client(inner) else {
            return;
        };
        let Some(remote) = inner.state.hosts.remotes.get_mut(key).filter(|r| !r.mine()) else {
            return;
        };
        remote.untold = false;
        remote.toggled = Some(Instant::now());
        let id = remote
            .id()
            .filter(|id| baude_wire::text::is_id(id))
            .map(str::to_owned);
        let r#where = matches!(remote.address.via, WhereVia::Ssh | WhereVia::Unix)
            .then(|| remote.address.clone());
        if remote.deactivated {
            send(
                here,
                Deactivate {
                    op: DeactivateOp::Value,
                    req: None,
                    trace: None,
                    id,
                    r#where,
                },
            );
        } else {
            send(
                here,
                Activate {
                    op: ActivateOp::Value,
                    req: None,
                    trace: None,
                    id,
                    r#where,
                },
            );
        }
    }

    /// servers.json written. A save the user asked for (force) is written at once; the rest wait for the next
    /// change. Only one host's entry when the list is read-only here (only: its key). Written on a thread of its
    /// own, never the caller's (the app's main thread, for a host added or renamed): at most one at a time, those
    /// asked for meanwhile made once it's done, as one.
    fn save(&self, inner: &mut Inner, force: bool, only: Option<&str>) {
        inner.saved_at = Some(Instant::now());
        if self.file.is_none() || self.readonly && !force {
            return;
        }
        let mut saving = self.saving.lock().unwrap();
        let wanted = if self.readonly { only.map(str::to_owned) } else { None };
        if !saving.wanted.contains(&wanted) {
            saving.wanted.push(wanted);
        }
        if saving.running {
            return;
        }
        saving.running = true;
        drop(saving);
        let me = self.me.clone();
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(move || {
            if let Some(shared) = me.upgrade() {
                shared.saves();
            }
        });
        #[cfg(target_arch = "wasm32")]
        let _ = me;
    }

    /// (save's thread) Each save asked for made, till none's left: the file read off the lock (as cached), merged
    /// with what's known under it, written off it.
    #[cfg(not(target_arch = "wasm32"))]
    fn saves(&self) {
        /// (running let go of however the thread ends, a panic too: else no save would ever be made again)
        struct Done<'a>(&'a Mutex<Saving>);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                let mut saving = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                saving.running = false;
            }
        }
        let _done = Done(&self.saving);
        #[cfg(test)]
        save_tests::began();
        let Some(file) = &self.file else { return };
        loop {
            let wanted = {
                let mut saving = self.saving.lock().unwrap();
                if saving.wanted.is_empty() {
                    saving.running = false;
                    #[cfg(test)]
                    save_tests::ended();
                    return;
                }
                std::mem::take(&mut saving.wanted)
            };
            for only in wanted {
                let on_disk = self.on_disk();
                let data = {
                    let mut inner = self.lock();
                    if self.readonly {
                        inner.state.hosts.to_file_one(only.as_deref(), &on_disk)
                    } else {
                        Some(inner.state.hosts.to_file(&on_disk))
                    }
                };
                if let Some(data) = data
                    && let Ok(mut bytes) = serde_json::to_vec_pretty(&data)
                {
                    bytes.push(b'\n');
                    let _ = crate::files::write_atomic(file, &bytes);
                }
            }
        }
    }

    /// servers.json as it is on disk: parsed again only when its stamp has changed since it was last read here. One
    /// changed in the last 2 s isn't kept (a clock's tick may hide another write at the same size).
    fn on_disk(&self) -> File {
        let Some(path) = &self.file else { return File::default() };
        #[cfg(not(target_arch = "wasm32"))]
        {
            let Ok(meta) = std::fs::metadata(path) else { return File::default() };
            let at = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
            #[cfg(unix)]
            let inode = std::os::unix::fs::MetadataExt::ino(&meta);
            #[cfg(not(unix))]
            let inode = 0;
            let stamp: Stamp = (meta.len(), at, inode);
            if let Some((kept, file)) = &*self.disk.lock().unwrap()
                && *kept == stamp
            {
                return file.clone();
            }
            let file = read_file(Some(path));
            let settled = at.elapsed().is_ok_and(|age| age > Duration::from_secs(2));
            *self.disk.lock().unwrap() = settled.then(|| (stamp, file.clone()));
            file
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = path;
            File::default()
        }
    }
}

fn send<Q: Message + Send + Sync + 'static>(client: Client, request: Q) {
    rt::detach(async move {
        let _ = client.stream(&request).await;
    });
}

fn read_file(path: Option<&PathBuf>) -> File {
    #[cfg(not(target_arch = "wasm32"))]
    return path
        .and_then(|path| std::fs::read(path).ok())
        .map(|bytes| File::parse_bytes(&bytes))
        .unwrap_or_default();
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        File::default()
    }
}

/// One host's events into the state, until its subscription is let go of.
async fn pump(shared: Weak<Shared>, slot: u64, mut subscription: DesktopSubscription) {
    while let Some(event) = subscription.events.recv().await {
        let Some(shared) = shared.upgrade() else {
            return;
        };
        shared.apply(slot, event);
    }
}

/// This machine's host process gone silent, and nothing's being done about it.
#[cfg(not(target_arch = "wasm32"))]
fn silent(remote: &crate::hosts::Remote) -> bool {
    remote.mine()
        && !remote.deactivated
        && matches!(remote.link, crate::state::LinkState::Disconnected(_))
        && remote.wedged.as_ref().is_none_or(|w| !w.restarting && w.failed.is_none())
}

impl Shared {
    /// servers.json taken up as it's edited, and this machine's host process, if its socket's there now.
    fn look(self: &Arc<Self>) {
        if self.file.is_none() {
            return;
        }
        let on_disk = self.on_disk();
        let mut inner = self.lock();
        let hosts = &mut inner.state.hosts;
        let changed = [
            hosts.here_if_socket(),
            hosts.take_removed(&on_disk.removed),
            hosts.take_saved(&on_disk),
        ];
        if changed.contains(&true) {
            self.reconcile(&mut inner);
            self.changed(&mut inner);
        }
    }

    /// Whether this machine's host process, silent, is there all the same (wedged.rs), as it was found.
    #[cfg(not(target_arch = "wasm32"))]
    fn found_wedged(&self, pid: Option<u32>) {
        let now = pid.map(|pid| crate::hosts::Wedged { pid, restarting: false, failed: None });
        let mut inner = self.lock();
        if let Some(remote) = inner.state.hosts.remotes.values_mut().find(|r| silent(r)).filter(|r| r.wedged != now) {
            remote.wedged = now;
            self.changed(&mut inner);
        }
    }
}

/// Every few seconds: a look at what's saved, and at this machine's host process.
async fn tick(weak: Weak<Shared>) {
    let mut interval = Interval::new(TICK);
    loop {
        interval.tick().await;
        let Some(shared) = weak.upgrade() else {
            return;
        };
        shared.look();
        #[cfg(not(target_arch = "wasm32"))]
        {
            if !shared.lock().state.hosts.remotes.values().any(silent) {
                continue;
            }
            let identity = shared.identity.clone();
            // (nothing held while it's asked: the last window may close meanwhile)
            drop(shared);
            let pid = crate::wedged::pid(&identity).await;
            let Some(shared) = weak.upgrade() else { return };
            shared.found_wedged(pid);
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod save_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static AT_ONCE: AtomicUsize = AtomicUsize::new(0);
    static MOST: AtomicUsize = AtomicUsize::new(0);
    static THREADS: Mutex<Vec<std::thread::ThreadId>> = Mutex::new(Vec::new());
    /// (what's counted is every network's: one test at a time)
    static SAVES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    /// (a save's thread begun: how many at once, and on which thread)
    pub(super) fn began() {
        let now = AT_ONCE.fetch_add(1, Ordering::SeqCst) + 1;
        MOST.fetch_max(now, Ordering::SeqCst);
        THREADS.lock().unwrap().push(std::thread::current().id());
    }

    pub(super) fn ended() {
        AT_ONCE.fetch_sub(1, Ordering::SeqCst);
    }

    /// A window's thread isn't in the runtime: Baude and Record both went down as a host was removed (BaudeInternal#762).
    #[test]
    fn a_host_is_added_turned_off_and_removed_from_a_windows_own_thread_and_nothing_waits_for_it() {
        let _alone = SAVES.blocking_lock();
        let home = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let network = {
            let _inside = runtime.enter();
            Network::start(NetworkOptions { home: Some(home.path().to_owned()), ..NetworkOptions::default() }).unwrap()
        };
        let path = Some(home.path().join("gone.sock").to_string_lossy().into_owned());
        let host = network.add(Where { via: WhereVia::Unix, path, ..Where::default() }, true).expect("added");
        network.deactivate(&host, true);
        network.deactivate(&host, false);
        let (net, to) = (network.clone(), host.clone());
        let waiting = runtime.spawn(async move {
            let sent = crate::resend::Sent { host: &to, id: "m1", again: true, needs_once: false };
            net.answered(sent, |_, _| async { Ok(()) }).await
        });
        let unanswered = || network.read(|app| app.unanswered.contains("m1"));
        for _ in 0..200 { if unanswered() { break; } std::thread::sleep(Duration::from_millis(10)); }
        assert!(unanswered() && !network.removed(&host), "it waits for its host while that's only away");
        network.remove(&host);
        let ended = runtime.block_on(async { tokio::time::timeout(Duration::from_secs(5), waiting).await.expect("still waiting") }).unwrap();
        assert!(ended.is_err() && network.removed(&host) && !unanswered());
        while network.shared.saving.lock().unwrap().running { std::thread::sleep(Duration::from_millis(10)); }
    }

    /// What's in front of a window is told its host from the window's own thread.
    // (the host is a stand-in on a Unix socket)
    #[cfg(unix)]
    #[test]
    fn given_a_window_when_a_chat_comes_to_its_front_then_the_host_hears_so() {
        use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _};
        let _alone = SAVES.blocking_lock();
        let home = tempfile::tempdir_in("/tmp").unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let socket = home.path().join("host.sock");
        let (heard, hears) = std::sync::mpsc::channel();
        let _inside = runtime.enter();
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        runtime.spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let heard = heard.clone();
                tokio::spawn(async move {
                    let (read, mut write) = stream.into_split();
                    let mut lines = tokio::io::BufReader::new(read).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        if line.contains(r#""op":"hello""#) {
                            let _ = write.write_all(b"{\"op\":\"hello\",\"server\":{\"id\":\"studio\"}}\n").await;
                        } else if line.contains("presence_set") {
                            let _ = heard.send(line);
                        }
                    }
                });
            }
        });
        let network = Network::start(NetworkOptions { home: Some(home.path().to_owned()), ..NetworkOptions::default() }).unwrap();
        drop(_inside);
        network.add(Where { via: WhereVia::Unix, path: Some(socket.to_string_lossy().into_owned()), ..Where::default() }, true).expect("added");
        let there = || network.read(|app| app.hosts.remotes.values().find(|r| r.client.is_some()).map(|r| r.key.clone()));
        let mut waited = 0;
        while there().is_none() {
            assert!(waited < 500, "never connected");
            std::thread::sleep(Duration::from_millis(10));
            waited += 1;
        }
        let msg = baude_wire::types::PresenceSet { op: Default::default(), req: None, session: Some(Some("plan".into())), typing: Some(true) };
        network.tell(&there().unwrap(), msg);
        assert!(hears.recv_timeout(Duration::from_secs(5)).expect("not told").contains("plan"));
        while network.shared.saving.lock().unwrap().running { std::thread::sleep(Duration::from_millis(10)); }
    }

    /// (what the left bar shows needn't be worked out again while an agent writes: BaudeInternal#582)
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_left_bars_lists_are_made_of_the_same_while_only_whats_in_a_chat_changes() {
        use crate::{desktop::{ListedBy, row_tips, sidebar_groups}, state::ViewState};
        use serde_json::{Value, from_value, json};
        let _alone = SAVES.lock().await;
        let home = tempfile::tempdir().unwrap();
        let network = Network::start(NetworkOptions { home: Some(home.path().to_owned()), ..NetworkOptions::default() }).unwrap();
        let path = Some(home.path().join("gone.sock").to_string_lossy().into_owned());
        let host = network.add(Where { via: WhereVia::Unix, path, ..Where::default() }, true).expect("added");
        // (nothing of its own comes from it meanwhile)
        network.deactivate(&host, true);
        let slot = network.read(|app| app.hosts.remotes[&host].slot);
        let view = ViewState::default();
        let shown = || network.read(|app| {
            let groups = sidebar_groups(app, &view, None, &[]);
            let rows: Vec<_> = groups.iter().flat_map(|g| &g.rows).map(|r| (r.item(), r.chat.title.clone())).collect();
            let mut by = ListedBy::of(app, &view, None, None, &[]);
            by.minute = 0;
            (by, rows, row_tips(app, &view, &groups))
        });
        let tell = |update: DesktopUpdate| {
            let heard = *network.shared.revision.borrow();
            network.shared.apply(slot, DesktopEvent::Update(update));
            assert!(*network.shared.revision.borrow() > heard, "windows hear of every change");
        };
        let listed = |title: &str| {
            let chat = json!({"id": "c1", "title": title, "cwd": "/p", "state": "working"});
            DesktopUpdate::Sessions(Box::new(from_value(json!({"op": "sessions", "sessions": [chat]})).unwrap()))
        };
        tell(listed("One"));
        let was = shown();
        assert_eq!(was.1.len(), 1);
        fn read<T: serde::de::DeserializeOwned>(frame: Value) -> Box<T> { Box::new(from_value(frame).unwrap()) }
        let run = json!({"id": "r1", "task": "t1", "kind": "manual", "status": "running", "started": 1.0});
        for update in [
            DesktopUpdate::Claude(read(json!({"op": "claude", "session": "c1", "msg": {"type": "assistant", "message": {"content": "words"}}}))),
            DesktopUpdate::Transcript(read(json!({"op": "transcript", "session": "c1", "offset": 0, "next": 3, "size": 3, "data": "e30K"}))),
            DesktopUpdate::QueueChanged(read(json!({"op": "queue_changed", "session": "c1", "queue": {"turns": [], "rev": 1}}))),
            DesktopUpdate::Tasks(read(json!({"op": "tasks", "session": "c1", "tasks": []}))),
            DesktopUpdate::TaskRun(read(json!({"op": "task_run", "session": "c1", "run": run}))),
        ] {
            let what = format!("{update:?}");
            tell(update);
            assert!(shown() == was, "{what}");
        }
        network.read(|app| assert!(app.hosts.remotes[&host].transcripts["c1"].size == 3, "what came is kept"));
        // (what the lists do say something of)
        tell(listed("Two"));
        let now = shown();
        assert!(now.0 != was.0 && now.1 != was.1 && now.2 != was.2);
        tell(DesktopUpdate::DraftChanged(read(json!({"op": "draft_changed", "session": "c1", "draft": {"text": "typed", "rev": 1}}))));
        assert!(shown().0 != now.0, "a new chat typed in is listed");
        // (typed in here: its host tells the others, not this app)
        let (typed, drafted) = (shown(), |text: &str, rev: i64| *read::<crate::wire::types::DraftSaved>(json!({"op": "draft_saved", "session": "c1", "draft": {"text": text, "rev": rev}})));
        let draft = || network.read(|app| app.hosts.remotes[&host].chat_drafts["c1"].as_ref().map(|d| d.text.clone()));
        network.draft_saved(&host, &drafted("typed here", 2));
        assert!(shown().0 == typed.0 && draft().as_deref() == Some("typed here"), "more words: the lists as they were");
        network.draft_saved(&host, &drafted("an older one", 1));
        assert_eq!(draft().as_deref(), Some("typed here"));
        network.draft_saved(&host, &drafted("", 3));
        let emptied = shown();
        assert!(emptied.0 != typed.0, "emptied: not listed");
        network.draft_saved(&host, &drafted("again", 4));
        assert!(shown().0 != emptied.0, "typed in: listed");
        // (and each thing picked in the window)
        let item = crate::state::HostItem { host: host.clone(), id: "c1".into() };
        let of = |view: &ViewState, meta: Option<&crate::state::HostItem>, metas: &[String]| network.read(|app| {
            let mut by = ListedBy::of(app, view, None, meta, metas);
            by.minute = 0;
            by
        });
        let plain = of(&view, None, &[]);
        assert!(plain == of(&view, None, &[]));
        let picks: [fn(&mut ViewState); 7] = [
            |v| v.selected_chat = Some(crate::state::HostItem { host: "h".into(), id: "c1".into() }),
            |v| { v.sidebar_groups.insert("Work".into()); },
            |v| { v.chat_groups.insert("c1".into(), "Work".into()); },
            |v| { v.hidden_remote.insert("c1".into(), crate::state::HiddenChat { updated: None, dead: Some(true), at: None }); },
            |v| { v.sidebar_hosts.insert("h".into()); },
            |v| v.sidebar_grouping = crate::state::SidebarGrouping::Created,
            |v| v.sidebar_query = "one".into(),
        ];
        for (n, pick) in picks.into_iter().enumerate() {
            let mut view = ViewState::default();
            pick(&mut view);
            assert!(of(&view, None, &[]) != plain, "pick {n}");
        }
        assert!(of(&view, Some(&item), &[]) != plain && of(&view, None, &["c1".into()]) != plain, "Meta's chats are left out");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn servers_json_is_saved_off_the_callers_thread_one_save_at_a_time() {
        let _alone = SAVES.lock().await;
        let home = tempfile::tempdir().unwrap();
        let network = Network::start(NetworkOptions { home: Some(home.path().to_owned()), ..NetworkOptions::default() }).unwrap();
        let caller = std::thread::current().id();
        let added: Vec<String> = (0..20)
            .map(|i| {
                let place = Where {
                    via: WhereVia::Unix,
                    path: Some(home.path().join(format!("gone-{i}.sock")).to_string_lossy().into_owned()),
                    ..Where::default()
                };
                network.add(place, true).expect("added")
            })
            .collect();
        assert!(!network.read(|state| state.hosts.remotes.values().any(|r| r.mine())), "this user's own host, found by a test");
        // (each add asked for a save: made after, on a thread of its own, the last with every host)
        let file = home.path().join("servers.json");
        let done = || {
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            added.iter().all(|key| text.contains(key.as_str())) && !network.shared.saving.lock().unwrap().running
        };
        let mut waited = 0;
        while !done() {
            assert!(waited < 200, "servers.json never held every host added");
            tokio::time::sleep(Duration::from_millis(50)).await;
            waited += 1;
        }
        assert!(network.shared.saving.lock().unwrap().wanted.is_empty());
        let threads = THREADS.lock().unwrap().clone();
        assert!(!threads.is_empty() && !threads.contains(&caller), "saved on the caller's thread");
        assert_eq!(MOST.load(Ordering::SeqCst), 1, "two saves at once");
        // (the file as it's read: what was written; parsed again since it changed)
        let read = network.shared.on_disk();
        assert_eq!(read.servers.len(), File::parse_bytes(&std::fs::read(&file).unwrap()).servers.len());
    }
}
