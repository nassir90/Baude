#[cfg(unix)]
use std::io::Read;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use baude_wire::{
    LineReader, NotARequest, Request, constants,
    types::{self as wire, ErrorCode},
};
use baude_wire::Outgoing;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::{
    io::{AsyncRead, AsyncWrite, BufReader},
    sync::{mpsc, oneshot},
    time::{interval, timeout},
};

use crate::{
    meshlink::SILENT,
    needs::Need,
    access::{self, Access, Level, Right},
    agent,
    mesh::Mesh,
    outbox::{Line, Shown, in_parts},
    sessions,
    state::*,
};

pub(crate) use crate::outbox::Sender;
pub(crate) type Host = Arc<crate::ownwatch::ServerLock>;

/// Cached commit timestamps (`git show -s --format=%ct`) so Server::heads() never spawns git under the host lock.
static HEAD_MADE: Mutex<Option<HashMap<(PathBuf, String), Option<i64>>>> = Mutex::new(None);

fn cached_head_made(checkout: &Path, commit: &str) -> Option<Option<i64>> {
    HEAD_MADE
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|m| m.get(&(checkout.to_path_buf(), commit.to_owned())).copied())
}

fn resolve_head_made(checkout: &Path, commits: Vec<String>) -> bool {
    let mut changed = false;
    for commit in commits {
        if cached_head_made(checkout, &commit).is_some() {
            continue;
        }
        let made = checkout.to_str().and_then(|c| {
            output("git", &["-C", c, "show", "-s", "--format=%ct", &commit])?.parse::<i64>().ok()
        });
        HEAD_MADE
            .lock()
            .unwrap()
            .get_or_insert_with(HashMap::new)
            .insert((checkout.to_path_buf(), commit), made);
        changed = true;
    }
    changed
}

/// The host's look each WATCH: Bots' docs, records.json, paused queues' subscriptions, transcripts,
/// head git timestamps, and per-session listings are all computed off the host lock, so the lock is only held briefly
/// to apply state updates and broadcast changes.
fn look(host: &Host) {
    static LOOKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let (notes, ready, to_scan, checkout, uncached_heads, taken) = {
        let server = host.lock().unwrap();
        // (the chats the host has, by their ids and their agents' own: Claude Code's chats here that aren't these are
        // listed only, plain_chats)
        let taken: Option<std::collections::HashSet<String>> =
            Some(server.sessions.iter().flat_map(|(sid, s)| [Some(sid.clone()), s.meta.cli_id.clone()]).flatten().collect());
        // (each chat's transcript found and read off the lock: finding one an agent's moved, or reading one that's
        // long, took the lock for seconds at a time)
        let to_scan: Vec<(String, crate::state::ToScan)> = if server.connections.is_empty() {
            Vec::new()
        } else {
            server.sessions.iter().map(|(sid, s)| (sid.clone(), s.to_scan(&server.dir))).collect()
        };
        let uncached_heads: Vec<String> = server
            .connections
            .values()
            .filter(|conn| conn.subscribed && conn.origin.is_none())
            .filter_map(|conn| conn.head.as_ref().and_then(|(_, commit)| commit.as_deref()))
            .filter(|commit| cached_head_made(&server.checkout, commit).is_none())
            .map(str::to_owned)
            .collect();
        (
            crate::notes::asked(&server),
            sessions::ready_asked(&server),
            to_scan,
            server.checkout.clone(),
            uncached_heads,
            taken,
        )
    };
    let host = host.clone();
    off_lock(&LOOKING, move || {
        let notes = crate::notes::looked(notes);
        let ready = sessions::ready_back(ready);
        let scanned: Vec<(String, crate::state::Scanned)> =
            to_scan.into_iter().map(|(sid, to)| (sid, to.scan())).collect();
        if let Some(taken) = &taken {
            crate::plain_chats::look(taken, &crate::wording::say("sidebar.desktop_group", &[]));
        }
        let heads_resolved = resolve_head_made(&checkout, uncached_heads);
        // (claude's flags known before a chat's started under the lock: read off it, once per claude)
        crate::agent::warm_flags();
        let (snap, last) = {
            let mut server = host.lock().unwrap();
            if heads_resolved {
                server.info_dirty.set();
                server.say_heads();
            }
            let snap = server.tick_prepare(notes, ready, scanned);
            (snap, server.last_sessions.clone())
        };
        if let Some((dir, entries, publish)) = snap {
            let mut listing: Vec<wire::Session> = entries
                .into_iter()
                .map(|e| e.into_session(&dir))
                .collect();
            // (the host's own chats only: the item's a count of what runs here)
            crate::menubar::sessions(&listing);
            if !publish {
                return;
            }
            // (and Claude Code's chats here the host hasn't taken up, listed only: not one it's taken up since)
            let have: std::collections::HashSet<String> = listing.iter().map(|s| s.id.clone()).collect();
            listing.extend(crate::plain_chats::listings().into_iter().filter(|l| !have.contains(&l.id)));
            let said = |s: &wire::Session| s.said.clone().flatten().and_then(|n| n.as_f64()).unwrap_or(0.0);
            listing.sort_by(|a, b| said(b).total_cmp(&said(a)));
            // (compared with the last off the lock; what's sent to whom decided under it, made and sent off it)
            let changed = listing != *last;
            let listing = Arc::new(listing);
            let publish = host.lock().unwrap().tick_publish(listing, &last, changed);
            if let Some(publish) = publish {
                publish.send();
            }
        }
    });
}

/// What the look sends, decided under the host's lock (tick_publish): each head subscribed that's to be told, and what
/// it's shown.
struct Publish {
    to: Vec<PublishTo>,
}

struct PublishTo {
    tx: Sender,
    how: How,
    shown: Shown,
}

#[derive(Clone, Copy, PartialEq)]
enum How {
    /// The host's Info alone: that's all that changed.
    Info,
    /// Every chat it may see.
    Whole,
    /// What it hasn't been told (it subscribed with changes).
    Changes,
}

impl Publish {
    /// Each head sent its message, made off the lock: those that see the same, one line written out once.
    fn send(self) {
        let mut made: Vec<(bool, Arc<[u8]>)> = Vec::new();
        for PublishTo { tx, how, shown } in self.to {
            let _ = match how {
                How::Info => {
                    let server = Some(wire::Info::clone(&shown.info));
                    tx.send(Outgoing::from(wire::Sessions { server, ..Default::default() }).to_json())
                }
                How::Changes => tx.send_changes(shown),
                How::Whole => {
                    let same = made.iter().find(|(archived, _)| shown.visible.is_none() && *archived == shown.archived);
                    let line = same.map(|(_, line)| line.clone()).unwrap_or_else(|| line_of(Outgoing::from(shown.whole()).to_json()));
                    if shown.visible.is_none() && same.is_none() {
                        made.push((shown.archived, line.clone()));
                    }
                    tx.send_listing(line)
                }
            };
        }
    }
}

/// work run on a blocking thread, off the host's lock, unless the last one asked for with the same flag is still
/// going (then nothing: the next look asks again). The flag's let go even if the work panics.
pub(crate) fn off_lock(
    going: &'static std::sync::atomic::AtomicBool,
    work: impl FnOnce() + Send + 'static,
) {
    struct Done(&'static std::sync::atomic::AtomicBool);
    impl Drop for Done {
        fn drop(&mut self) {
            self.0.store(false, std::sync::atomic::Ordering::Release);
        }
    }
    if going.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    let done = Done(going);
    tokio::task::spawn_blocking(move || {
        let _done = done;
        work();
    });
}

/// How often the menu bar's item is looked at with no app connected.
const MENU_LOOK: Duration = Duration::from_secs(2);
pub(crate) const PING: Duration = Duration::from_secs(constants::PING_S as u64);

pub struct Options {
    pub state: PathBuf,
    pub socket: PathBuf,
    pub name: Option<String>,
    pub group: Option<String>,
    pub idle: Duration,
    pub exit: Duration,
    /// --auto-update: kept up to date from git (selfupdate.rs), as Baude's setting also asks.
    pub auto_update: bool,
    /// --follow-checkout: only the checkout's HEAD followed, as something else moves it (no fetch).
    pub follow_checkout: bool,
    /// --mesh: in the mesh though its --state isn't this user's own (Options.isolated).
    pub mesh: bool,
}

impl Options {
    /// A host on a state folder other than this user's own (a sandbox's or a test's `--state`) is in no mesh unless
    /// started with --mesh: it would otherwise join the real one as a new member (the app links every host it was
    /// given by hand to the host it's on), and stay pinned on every member once it's gone.
    pub fn isolated(&self) -> bool {
        !self.mesh && !crate::state::same_dir(&self.state, &state_home())
    }
}

impl Default for Options {
    fn default() -> Self {
        Self {
            state: state_home(),
            socket: crate::platform::default_socket(),
            name: None,
            group: None,
            idle: Duration::from_secs(30 * 60),
            exit: Duration::from_secs(4 * 3600),
            auto_update: false,
            follow_checkout: false,
            mesh: false,
        }
    }
}

/// Who a connection is from, where it isn't this machine's own user: a member's tunnel, or the tools of a chat here
/// that acts for somebody else, or for less.
#[derive(Clone, Debug, Default)]
pub(crate) struct Origin {
    pub member: String,
    pub verified: bool,
    /// The operator the member acts for.
    pub operator: Option<String>,
    /// The operator a chat there acts for, whose tools these are, as that machine says (Access::who: whether it's
    /// believed).
    pub acting: Option<String>,
    /// The most that chat's tools may do.
    pub most: Option<Level>,
    /// It's a chat's here, on this host's own socket: not through the mesh.
    pub chat: bool,
    /// That chat is this machine's own user's: only `most` limits it.
    pub ours: bool,
    /// That chat.
    pub session: Option<String>,
    /// Who it says its messages are from (a mesh member's tunnel's), as the wire has a sender.
    pub sender: Option<wire::Sender>,
}

pub(crate) struct Connection {
    pub tx: Sender,
    pub subscribed: bool,
    pub archived: bool,
    /// It's told what's changed, not every chat again (its subscribe's changes).
    pub changes: bool,
    /// It opens a chat it's asked to (Subscribe.shows_chats).
    pub shows_chats: bool,
    pub origin: Option<Origin>,
    /// The app, as its hello said.
    pub client: Option<String>,
    pub head: Option<(String, Option<String>)>,
    /// The chat (or a task's Bot) this connection's tools act for: its hello's `as`.
    pub acting: Option<String>,
    /// A task's script's connection: its run, and the Bot it acts as.
    pub task: Option<crate::tasks::ScriptConn>,
}

/// The chats being deleted, by id, from before their files go (a deleted one's stays: no other has it).
#[derive(Default)]
pub(crate) struct Deleting(std::sync::Mutex<BTreeSet<String>>);

impl Deleting {
    pub(crate) fn begin(&self, sid: &str) {
        self.0.lock().unwrap().insert(sid.to_owned());
    }

    /// It couldn't be: it stays.
    pub(crate) fn failed(&self, sid: &str) {
        self.0.lock().unwrap().remove(sid);
    }

    pub(crate) fn has(&self, sid: &str) -> bool {
        self.0.lock().unwrap().contains(sid)
    }
}

/// What's got ready for a connection's request off the host's lock, before it's taken for it: with a lock of its own,
/// held only to put it there and take it.
#[derive(Default)]
pub(crate) struct Ahead {
    /// A remote Bot's memory, for the chat the connection's start makes (bot::prefetch).
    memory: std::sync::Mutex<BTreeMap<u64, String>>,
    /// The files its request gives its pictures as (pictures::copied).
    copied: std::sync::Mutex<BTreeMap<u64, Arc<crate::pictures::Copied>>>,
}

impl Ahead {
    pub(crate) fn remember(&self, conn: u64, text: String) {
        self.memory.lock().unwrap().insert(conn, text);
    }

    pub(crate) fn memory(&self, conn: u64) -> Option<String> {
        self.memory.lock().unwrap().remove(&conn)
    }

    pub(crate) fn copy(&self, conn: u64, copies: crate::pictures::Copied) {
        self.copied.lock().unwrap().insert(conn, Arc::new(copies));
    }

    pub(crate) fn copied(&self, conn: u64) -> Option<Arc<crate::pictures::Copied>> {
        self.copied.lock().unwrap().get(&conn).cloned()
    }

    /// The request's done: what it didn't take let go of (the files removed here, with no lock held).
    fn done(&self, conn: u64) {
        self.memory(conn);
        let files = self.copied.lock().unwrap().remove(&conn);
        drop(files);
    }
}

pub(crate) struct Server {
    pub dir: PathBuf,
    pub identity: Identity,
    pub host: String,
    pub commit: Option<String>,
    pub made: Option<i64>,
    pub sessions: BTreeMap<String, Session>,
    pub connections: BTreeMap<u64, Connection>,
    pub mesh: Arc<crate::mesh::Meshed>,
    pub access: Access,
    pub operators: Arc<crate::operators::Operators>,
    pub profiles: crate::policy::Profiles,
    pub presences: crate::presence::Presences,
    pub health: crate::health::Health,
    /// BaudeInternal#603's modules' own state (sign-ins, catalogues, telemetry): hostsetup.rs.
    pub setup: crate::hostsetup::Setup,
    pub agents: mpsc::UnboundedSender<agent::Event>,
    pub dirty: bool,
    /// Info to be made again and said at the next look: set without the lock too.
    pub info_dirty: Arc<crate::flag::Flag>,
    /// The host's going: set once, read without the lock too.
    pub stopped: Arc<crate::flag::Flag>,
    pub restart: bool,
    restart_requested: bool,
    restart_holds: BTreeSet<u64>,
    pub next: u64,
    pub checkout: PathBuf,
    pub inbox: crate::inbox::Inbox,
    pub shared: Arc<crate::shared::Shared>,
    pub notes: crate::notes::Notes,
    /// The chats being deleted, or deleted: what reads them without the lock leaves them alone.
    pub deleting: Arc<Deleting>,
    /// What's been got ready for a connection's request before the lock's taken for it.
    pub ahead: Arc<Ahead>,
    pub usage_alerts: crate::usagealerts::UsageAlerts,
    pub deciders: std::sync::Arc<crate::deciders::Deciders>,
    pub updated: BTreeMap<String, Instant>,
    /// A Bot's tasks, the terminals here, Bots' browsers on phones and Emission panes watching (BaudeInternal#602).
    pub tasks: crate::tasks::Tasks,
    pub terminals: Arc<crate::terminal::Terminals>,
    pub phones: Arc<crate::phones::Phones>,
    pub panes: Arc<crate::emission::Watches>,
    shutdown: Option<oneshot::Sender<()>>,
    idle: Duration,
    exit: Duration,
    last_connection: Instant,
    last_ping: Instant,
    /// When the menu bar's item last had its sessions looked at.
    menu_looked: Instant,
    /// The listing last published (shared: the look compares the next with it off the lock).
    last_sessions: Arc<Vec<wire::Session>>,
    last_info: Option<Arc<wire::Info>>,
}

/// server.json: this host's id, name and group, and what its claude last said of itself (its init's commands and
/// models, its MCP servers' names).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Identity {
    #[serde(default, deserialize_with = "crate::given::string")]
    pub id: Option<String>,
    #[serde(default, deserialize_with = "crate::given::string")]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "crate::given::string")]
    pub group: Option<String>,
    /// claude's init (its commands, models, output styles): claude's own, passed on to heads (Info.init) unread.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::given::lenient")]
    pub init: Option<BTreeMap<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::given::lenient")]
    pub claude_models: Option<Vec<ClaudeModel>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::given::string")]
    pub claude_profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::given::lenient")]
    pub mcp_servers: Option<Vec<String>>,
    /// What another version wrote here that this one doesn't read, passed through unread.
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// One of Claude's models, as claude says it: its value and name, and the rest of what it says of it (claude's own,
/// passed on to heads unread).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct ClaudeModel {
    pub value: String,
    #[serde(rename = "displayName", default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    /// (claude's own, passed through unread)
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// A model a chat can run, as its initialize lists it: Claude's, Codex's and Antigravity's catalogs', or one of this
/// machine's providers'.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum ModelOffer {
    Claude(ClaudeModel),
    Codex(crate::codex::Choice),
    Antigravity(crate::antigravity::Choice),
    Local(crate::models::ModelEntry),
}

impl Server {
    pub fn id(&self) -> &str {
        self.identity.id.as_deref().expect("host ID")
    }

    pub fn name(&self) -> &str {
        self.identity.name.as_deref().expect("host name")
    }

    /// One of the wire's replies or events sent to the connection conn.
    pub fn send(&self, conn: u64, message: impl Into<baude_wire::Outgoing>) {
        self.send_raw(conn, message.into().to_json());
    }

    /// A line sent to conn as it is: another host's, relayed (passed through unread).
    pub fn send_raw(&self, conn: u64, line: Value) {
        if let Some(conn) = self.connections.get(&conn) {
            let _ = conn.tx.send(line);
        }
    }

    /// An event of session's sent to those attached to it (live: those watching it live; but except).
    pub fn session_event(&self, session: &Session, message: impl Into<baude_wire::Outgoing>, live: bool, except: Option<u64>) {
        let line = message.into().to_json();
        for (&viewer, &is_live) in &session.viewers {
            if Some(viewer) != except && (!live || is_live) {
                self.send_raw(viewer, line.clone());
            }
        }
    }

    pub fn token(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    /// A chat as it is for whoever's at a connection (None: they may not read it). One of the host's machine it only
    /// lists (Claude Code's own) is read by whoever reads its files.
    fn view_of(&self, conn: u64, id: &str) -> Option<crate::outbox::View> {
        let origin = self.connections.get(&conn)?.origin.as_ref();
        match self.sessions.get(id) {
            Some(session) => self.view(conn, session),
            None => (self.access.level(origin) >= Level::HostRead).then_some(crate::outbox::View { can: wire::SessionCan::Read, seen: None }),
        }
    }

    pub fn view(&self, conn: u64, session: &Session) -> Option<crate::outbox::View> {
        let origin = self.connections.get(&conn)?.origin.as_ref();
        let can = match self.access.right(origin, session) {
            Right::None => return None,
            Right::Read => wire::SessionCan::Read,
            Right::Ask => wire::SessionCan::Ask,
            Right::Write => wire::SessionCan::Write,
        };
        let reader = access::reader(self, conn);
        let seen = session.meta.seen_of(reader.as_deref());
        // (somebody else's chat that they've never opened isn't unread to them)
        let theirs = reader.is_some() && reader != session.meta.operator;
        Some(crate::outbox::View { can, seen: seen.or_else(|| session.meta.ended.clone().filter(|_| theirs)) })
    }

    /// The chats a connection may see, each as it is for them (None: this machine's own user, who sees them all).
    fn views(&self, conn: u64, listed: &[wire::Session]) -> Option<HashMap<String, crate::outbox::View>> {
        self.connections.get(&conn)?.origin.as_ref()?;
        Some(listed.iter().filter_map(|s| Some((s.id.clone(), self.view_of(conn, &s.id)?))).collect())
    }

    /// This host as a message's sender: kind, by name, of this host.
    pub fn sender(&self, kind: wire::SenderKind, name: impl Into<String>) -> wire::Sender {
        wire::Sender {
            kind,
            name: Some(name.into()),
            host: Some(self.id().to_owned()),
            host_name: Some(self.name().to_owned()),
            ..Default::default()
        }
    }

    /// The apps subscribed here (heads on this machine, not through the mesh): each client and commit once, with
    /// when its commit was made (git here, if it has it).
    pub fn heads(&self) -> Vec<wire::Head> {
        let seen: BTreeSet<(&str, Option<&str>)> = self
            .connections
            .values()
            .filter(|conn| conn.subscribed && conn.origin.is_none())
            .filter_map(|conn| conn.head.as_ref())
            .map(|(client, commit)| (client.as_str(), commit.as_deref()))
            .collect();
        seen.into_iter()
            .map(|(client, commit)| {
                let made = commit.and_then(|c| cached_head_made(&self.checkout, c).flatten());
                wire::Head {
                    client: client.to_owned(),
                    commit: Some(commit.map(str::to_owned)),
                    made: Some(made.map(Into::into)),
                    behind: None,
                }
            })
            .collect()
    }

    /// The mesh told of the apps subscribed here, as they are now.
    fn say_heads(&self) {
        let heads = self.heads();
        self.mesh.state().say(|own| own.heads = heads);
    }

    /// What every head's told of this host (the wire's Info).
    pub fn info(&self) -> wire::Info {
        let groups: BTreeSet<&str> = self
            .identity
            .group
            .as_deref()
            .into_iter()
            .chain(self.sessions.values().filter_map(|s| s.meta.group.as_deref()))
            .filter(|g| !g.is_empty())
            .collect();
        let mesh = self.mesh.state().view();
        let newest = mesh.newest.clone().flatten();
        let behind_by = |commit: Option<&str>| {
            Some(behind(&self.checkout, commit, newest.as_deref()).map(|n| (n as i64).into()))
        };
        let heads = self
            .heads()
            .into_iter()
            .map(|h| {
                let commit = h.commit.clone().flatten();
                wire::Head { behind: behind_by(commit.as_deref()), ..h }
            })
            .collect();
        let (telemetry, front) = crate::hostsetup::info(self);
        let init = self.identity.init.clone();
        wire::Info {
            id: self.id().to_owned(),
            operator: Some(self.operators.own()),
            name: Some(self.name().to_owned()),
            group: self.identity.group.clone(),
            groups: Some(groups.into_iter().map(str::to_owned).collect()),
            version: Some(i64::from(constants::VERSION).into()),
            traces: Some(true),
            lists_changes: Some(true),
            takes_once: Some(true),
            takes_files: Some(true),
            agent_pages: Some(true),
            // (each model as its program lists it: any JSON it says of the model)
            models: Some(self.listed_models()),
            host: Some(self.host.clone()),
            home: Some(home().to_string_lossy().into_owned()),
            pid: Some(i64::from(std::process::id()).into()),
            checkout: Some(Some(self.checkout.to_string_lossy().into_owned())),
            init: Some(init),
            commit: Some(self.commit.clone()),
            made: Some(self.made.map(Into::into)),
            behind: behind_by(self.commit.as_deref()),
            heads: Some(heads),
            update: Some(crate::selfupdate::update_state(self)),
            restart: Some(self.restart_state()),
            providers: Some(crate::hostsetup::providers_here(self)),
            mesh: Some(mesh),
            notes: Some(self.notes.seen.clone()),
            edits: Some(self.notes.edits_seen.clone()),
            phone: None,
            ops: None,
            telemetry: Some(telemetry),
            front: Some(front),
            health: Some(self.health.state()),
            usage_alerts: Some(self.usage_alerts.items.clone()),
            tool_names: Some(crate::toolnames::table(
                self.identity.mcp_servers.iter().flatten().map(String::as_str),
            )),
        }
    }

    /// The one list shared by the picker, inbox and task variables.
    pub fn claude_models(&self) -> &[ClaudeModel] {
        self.identity.claude_models.as_deref().unwrap_or_default()
    }

    /// Every model it can run, as a chat's initialize lists them: Claude's, as claude last said
    /// them; Codex's catalog (codex.rs); this machine's providers' (providers.rs).
    pub fn all_models(&self) -> Vec<ModelOffer> {
        self.claude_models()
            .iter()
            .filter(|m| !matches!(sessions::program(Some(&m.value)), "codex" | "antigravity"))
            .cloned()
            .map(ModelOffer::Claude)
            .chain(crate::codex::catalog(None).into_iter().map(ModelOffer::Codex))
            .chain(crate::antigravity::catalog(None).into_iter().map(ModelOffer::Antigravity))
            .chain(crate::providers::runnable().into_iter().map(ModelOffer::Local))
            .collect()
    }

    /// Models as Info lists them: Codex's and Antigravity's as their catalogues have them, the rest by value and name.
    fn listed_models(&self) -> Vec<wire::ListedModel> {
        let pair = |m: &ClaudeModel| {
            let display = m.display_name.clone().filter(|d| !d.is_empty()).unwrap_or_else(|| m.value.clone());
            wire::ListedModel { value: m.value.clone(), display_name: Some(display), ..Default::default() }
        };
        self.claude_models()
            .iter()
            .filter(|m| !matches!(sessions::program(Some(&m.value)), "codex" | "antigravity"))
            .map(pair)
            // (Codex's and Antigravity's catalogs whole, as their agents list them: codex.rs, antigravity.rs)
            .chain(crate::codex::catalog(None).iter().map(crate::codex::Choice::listed))
            .chain(crate::antigravity::catalog(None).iter().map(crate::antigravity::Choice::listed))
            // (then this machine's providers' models: Apple's, MLX's, Ollama's, an endpoint's; providers.rs)
            .chain(
                crate::providers::runnable()
                    .into_iter()
                    .map(|m| m.listed_pair()),
            )
            .collect()
    }

    pub fn allowed(&self, conn: u64, needs: Level, session: Option<&Session>) -> bool {
        let origin = self.connections.get(&conn).and_then(|c| c.origin.as_ref());
        self.access.allows(origin, needs, session)
    }

    /// The level a connection refused with a chat would need.
    pub fn lacking(&self, conn: u64, needs: Level, session: &Session) -> Level {
        self.access.lacking(self.connections.get(&conn).and_then(|c| c.origin.as_ref()), needs, Some(session))
    }

    /// What a connection may do with a chat.
    pub fn right(&self, conn: u64, session: &Session) -> Right {
        self.access.right(self.connections.get(&conn).and_then(|c| c.origin.as_ref()), session)
    }

    /// What a connection may do on this host.
    pub fn level(&self, conn: u64) -> Level {
        self.access.level(self.connections.get(&conn).and_then(|c| c.origin.as_ref()))
    }

    /// Has a member Host Write here? What it keeps for every agent (Shared docs) is taken as this host's own, then: it
    /// could write that here itself. Nobody else writes what agents here are told.
    pub fn trusts(&self, member: &str) -> bool {
        let origin = Origin {
            member: member.to_owned(),
            verified: self.mesh.state().pinned(member).is_some(),
            operator: self.operators.of_member(member),
            ..Default::default()
        };
        member == self.id() || self.access.level(Some(&origin)) == Level::HostWrite
    }

    /// May a connection be told who's about: anybody with something here, by the host's level or a share?
    pub fn sees_people(&self, conn: u64) -> bool {
        self.level(conn) >= Level::BaudeRead || self.sessions.values().any(|s| self.allowed(conn, Level::BaudeRead, Some(s)))
    }

    fn remove_connection(&mut self, conn: u64, detach: bool) {
        crate::hostsetup::connection_gone(self, conn);
        if self
            .connections
            .remove(&conn)
            .is_some_and(|c| c.head.is_some() && c.subscribed)
        {
            self.info_dirty.set();
            self.say_heads();
            self.mesh.state().changed();
        }
        if self.restart_holds.remove(&conn) {
            self.info_dirty.set();
        }
        for (sid, session) in &mut self.sessions {
            if session.answerers.remove(&conn) {
                session.answerer_left = Some(Instant::now());
            }
            if session.viewers.remove(&conn).is_some() && session.viewers.is_empty() {
                self.updated.insert(sid.clone(), Instant::now());
            }
            session.routes.retain(|_, (c, _)| *c != conn);
            session.init.retain(|(c, _)| *c != conn);
        }
        crate::terminal::gone(&self.terminals, conn);
        crate::phones::gone(self, conn);
        self.panes.gone(conn);
        crate::presence::gone(self, conn);
        if detach {
            self.expire_drafts();
        }
    }

    fn expire_drafts(&mut self) {
        let count = self.sessions.len();
        self.sessions.retain(|sid, s| {
            let idle = self.updated.get(sid).map(|at| at.elapsed().as_secs_f64());
            let keep = draft_kept(&s.meta, s.attached, !s.viewers.is_empty(), idle);
            if !keep && let Some(proc) = &mut s.process {
                proc.stop(false, false);
            }
            keep
        });
        self.updated
            .retain(|sid, _| self.sessions.contains_key(sid));
        self.dirty |= count != self.sessions.len();
    }

    /// Phase 1 of one look (under a brief lock): apply off-lock scan results, run housekeeping, and snapshot
    /// lightweight per-session listing inputs so full wire::Session building runs off the lock.
    fn tick_prepare(
        &mut self,
        notes: Option<((String, String), String)>,
        ready: Vec<String>,
        scanned: Vec<(String, crate::state::Scanned)>,
    ) -> Option<(PathBuf, Vec<crate::state::ListingSnapshot>, bool)> {
        if self.stopped.is_set() {
            return None;
        }
        crate::notes::seen(self, notes);
        self.expire_drafts();
        sessions::forget_linked(&self.sessions);
        if counted_since() {
            self.info_dirty.set();
        }
        let mut closed = Vec::new();
        self.dirty |= self.operators.moved();
        self.dirty |= sessions::resolve_asks(&mut self.sessions, &mut closed);
        for (sid, rid) in closed {
            crate::inbox::question_closed(self, &sid, &rid, false);
        }
        sessions::rename_overdue(self);
        sessions::interrupts_overdue(self);
        crate::bot::archive_children(self);
        crate::presence::tick(self);
        sessions::send_ready(self, ready);
        if self.inbox.woken || crate::inbox::due(self) {
            crate::inbox::deliver(self);
        }
        if self.restart_requested
            && self.restart_holds.is_empty()
            && !crate::release::replacing()
            && (self.blockers().is_empty() || crate::selfupdate::overdue(self))
        {
            self.halt(true);
            return None;
        }
        let mut snap = None;
        if !self.connections.is_empty() {
            self.last_connection = Instant::now();
            for (sid, scanned) in scanned {
                if let Some(session) = self.sessions.get_mut(&sid) {
                    let _ = session.scanned(&self.dir, scanned);
                }
            }
        }
        // (with no app to tell, what runs here is still looked at for the menu bar's item, less often)
        let told = self.connections.values().any(|c| c.subscribed);
        if told || crate::menubar::shown() && self.menu_looked.elapsed() >= MENU_LOOK {
            self.menu_looked = Instant::now();
            let entries: Vec<crate::state::ListingSnapshot> = self
                .sessions
                .values()
                .filter(|s| !s.meta.ephemeral)
                .map(|s| crate::bot::listing_snapshot(self, s))
                .collect();
            snap = Some((self.dir.clone(), entries, told));
        }
        // (a chat idle this long, no one watching, its claude stopped: not one at work, its background shells,
        // monitors and subagents too, which would die with it, the notice it waits for never coming: BaudeInternal#607)
        let idle: Vec<String> = self
            .sessions
            .iter()
            .filter(|(sid, session)| {
                session.viewers.is_empty()
                    && session.process.as_ref().is_some_and(|p| !p.stopping)
                    && self.updated.get(*sid).is_some_and(|t| t.elapsed() >= self.idle)
                    && !crate::bot::at_work(self, session, 0)
            })
            .map(|(sid, _)| sid.clone())
            .collect();
        for sid in idle {
            if let Some(proc) = self.sessions.get_mut(&sid).and_then(|s| s.process.as_mut()) {
                proc.stop(true, true);
            }
        }
        if self.last_ping.elapsed() >= PING {
            self.last_ping = Instant::now();
            for conn in self.connections.values() {
                let _ = conn.tx.send(encode(wire::Ping::default()));
            }
        }
        let running = self.sessions.values().any(|s| s.process.is_some());
        if running {
            self.last_connection = Instant::now();
        }
        if !self.exit.is_zero()
            && self.last_connection.elapsed() >= self.exit
            && self.connections.is_empty()
            && !running
            && self.mesh.state().is_empty()
            && !crate::tasks::keeps_host(self)
            && !crate::terminal::running(self)
        {
            self.halt(false);
            return None;
        }
        if snap.is_none() {
            self.dirty = false;
            self.info_dirty.take();
        }
        snap
    }

    /// Phase 2 of one look (under a brief lock): diff the listing built off-lock and broadcast updates.
    /// The look's listing taken as the last published, and what's to be sent of it decided (to whom, which of its
    /// chats each may see), under the lock; made and sent off it (Publish::send). changed: it isn't the last.
    fn tick_publish(&mut self, listing: Arc<Vec<wire::Session>>, last: &Arc<Vec<wire::Session>>, changed: bool) -> Option<Publish> {
        if self.stopped.is_set() {
            return None;
        }
        // (compared with the last as the look took it; a head subscribing since made a newer last: compared with that)
        let changed = if Arc::ptr_eq(last, &self.last_sessions) { changed } else { *listing != *self.last_sessions };
        if changed {
            self.dirty = true;
            // (one the same isn't kept: what heads were last told is the last still, not a copy of it each)
            self.last_sessions = listing;
        }
        let mut publish = None;
        // (taken before Info's made: what's said without the lock while it is, is the next look's)
        let info_dirty = self.info_dirty.take();
        if self.dirty || info_dirty {
            let info = Arc::new(self.info());
            let info_changed = self.last_info.as_ref() != Some(&info);
            let mut to = Vec::new();
            for (&id, conn) in &self.connections {
                if !conn.subscribed || !(self.dirty || info_changed) {
                    continue;
                }
                let how = match (conn.changes, self.dirty) {
                    (true, _) => How::Changes,
                    (false, true) => How::Whole,
                    (false, false) => How::Info,
                };
                // (a member's head sees the chats its rules let it read; this machine's, every one)
                let visible = (how != How::Info).then(|| self.views(id, &self.last_sessions)).flatten();
                let shown = Shown { info: crate::selfupdate::info_shown(self, id, &info), chats: self.last_sessions.clone(), archived: conn.archived, visible };
                to.push(PublishTo { tx: conn.tx.clone(), how, shown });
            }
            self.last_info = Some(info);
            publish = Some(Publish { to });
        }
        self.dirty = false;
        publish
    }

    fn restart_state(&self) -> Option<wire::RestartState> {
        // (its owners and the commit an update's onto: selfupdate.rs)
        crate::selfupdate::restart_state(self)
    }

    pub(crate) fn restart_requested(&self) -> bool {
        self.restart_requested
    }

    pub(crate) fn request_restart(&mut self) {
        self.restart_requested = true;
    }

    /// The restart let go of, the heads' pauses with it.
    pub(crate) fn cancel_restart(&mut self) {
        self.restart_requested = false;
        self.restart_holds.clear();
    }

    pub(crate) fn restart_paused(&self) -> bool {
        !self.restart_holds.is_empty()
    }

    pub(crate) fn restart_blockers(&self) -> Vec<wire::RestartBlocker> {
        self.blockers()
    }

    fn blockers(&self) -> Vec<wire::RestartBlocker> {
        let mut out: Vec<wire::RestartBlocker> = self
            .sessions
            .values()
            .filter_map(|session| {
                let command = session.running_commands().into_iter().next()?;
                let name = session
                    .meta
                    .bot_name()
                    .filter(|n| !n.is_empty())
                    .or_else(|| session.meta.title.as_deref().filter(|s| !s.is_empty()))
                    .unwrap_or_default()
                    .to_owned();
                Some(wire::RestartBlocker {
                    kind: wire::RestartBlockerKind::Chat,
                    session: Some(session.session_id().to_owned()),
                    name,
                    what: command.what,
                    ..Default::default()
                })
            })
            .collect();
        out.extend(crate::tasks::blocking(self));
        // (each agent run here for a chat on another host: agentproxy.rs)
        out.extend(crate::agentproxy::blockers(self));
        out.extend(crate::terminal::blocking(self));
        out
    }

    pub fn halt(&mut self, restart: bool) {
        self.stopped.set();
        self.restart = restart;
        crate::tasks::stop_all(self);
        let _ = write_atomic(&self.dir.join(".stopping"), b"");
        let dir = self.dir.clone();
        let mut total = 0;
        for session in self.sessions.values_mut() {
            if let Some(proc) = session.process.as_mut() {
                if session.busy || !session.asks.is_empty() {
                    session.meta.cut = Some(now());
                }
                proc.stop(true, false);
                total += 1;
                let _ = session.save(&dir);
            }
        }
        self.quitting(total, total);
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
    }

    pub fn quitting(&self, left: usize, total: usize) {
        crate::menubar::stopping(crate::menubar::Stopping { restart: self.restart, left: Some((left, total)) });
        let msg = wire::Stopping {
            left: Some((left as i64).into()),
            procs: Some((total as i64).into()),
            restart: Some(self.restart),
            ..Default::default()
        };
        for conn in self.connections.values() {
            send_on(&conn.tx, msg.clone());
        }
    }
}

/// What a host answers a line that isn't a request it knows.
/// (a line as a client sent it, any JSON: decoded here / the wire's line, as it's written)
fn not_a_request(message: &Value, not: &NotARequest) -> wire::Error {
    let (error, code) = match not {
        NotARequest::UnknownOp(_) => ("unsupported operation", ErrorCode::UnsupportedOperation),
        NotARequest::Invalid { .. } => ("invalid data type", ErrorCode::InvalidDataType),
    };
    wire::Error { req: req_of(message), error: error.into(), code: Some(code), detail: Some(not.to_string()), ..Default::default() }
}

/// (a line as a client sent it, any JSON: decoded here / the wire's line, as it's written)
pub(crate) fn req_of(message: &Value) -> Option<Option<baude_wire::Integer>> {
    serde_json::from_value(message["req"].clone()).ok()
}

/// A request's number, as its answers carry it back.
pub(crate) type Req = Option<Option<baude_wire::Integer>>;

/// m sent on a connection's channel: whether it's still open.
pub(crate) fn send_on(tx: &Sender, m: impl Into<baude_wire::Outgoing>) -> bool {
    tx.send(m.into().to_json()).is_ok()
}

/// The error reply to the request numbered req.
pub(crate) fn failed(req: Req, detail: impl Into<String>) -> wire::Error {
    wire::Error { req, error: detail.into(), ..Default::default() }
}

/// The refusal of the request numbered req: code, what it is, and why.
pub(crate) fn refusal(req: Req, code: ErrorCode, description: &str, detail: impl Into<String>) -> wire::Error {
    wire::Error { req, error: description.into(), code: Some(code), detail: Some(detail.into()), ..Default::default() }
}

pub(crate) use crate::access::denied;

/// A chat's agent's message, as its watchers are sent it (the agent's own: passed on unread).
pub(crate) fn claude(session: &str, msg: &Value) -> wire::Claude {
    wire::Claude {
        session: session.to_owned(),
        msg: msg.as_object().map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect()),
        ..Default::default()
    }
}

/// A message of the host's own in a chat, as its watchers are sent it.
pub(crate) fn own(session: &str, said: &crate::agentmsg::out::Out) -> wire::Claude {
    claude(session, &said.line())
}

enum Dispatch {
    Continue,
    Join(wire::Join),
    /// A tunnel to a member, for a chat's tools (who they act for) or an app here.
    Relay(wire::Relay, Option<Origin>),
    Stop,
    /// A chat's removed worktree to make again (cwd, its transcript) before msg is taken: git runs off the lock.
    Restore(Value, Restoring),
    /// A piece of a file for a chat, written off the lock and then answered: the connection's next waits, so they're in order (not one that only asks).
    Attach(Box<crate::attached::Piece>, Req),
}

/// The removed worktree a message to a chat makes again first: one that runs its
/// claude (a message, a revert, a held message sent), to a chat conn may write to, whose folder isn't there.
/// A chat's folder to make again before its message is taken: the chat, the folder, its transcript.
pub(crate) struct Restoring {
    sid: String,
    cwd: String,
    transcript: Option<PathBuf>,
}

fn restore_wanted(server: &Server, conn: u64, request: &Request) -> Option<Restoring> {
    let (sid, runs) = match request {
        Request::Input(input) => {
            // (the agent's message, Claude Code's stream-json: any JSON, passed on as it is)
            let sent = input.msg.as_ref();
            let said = |key: &str| sent.and_then(|m| m.get(key));
            let kind = said("type").and_then(Value::as_str);
            let rewind = said("request").and_then(|r| r.get("subtype")).and_then(Value::as_str);
            (&input.session, kind == Some("user") || kind == Some("control_request") && rewind == Some("rewind_conversation"))
        }
        Request::HeldOp(held) => (&held.session, held.send == Some(true)),
        _ => return None,
    };
    let session = server
        .sessions
        .get(sid)
        .filter(|s| runs && crate::state::is_id(sid) && s.deleting.is_none())?;
    let cwd = Some(session.meta.cwd.as_str()).filter(|c| !c.is_empty()).filter(|c| !Path::new(c).is_dir())?;
    // (a contained agent's: git making it again runs the repository's own programs, with nothing round them)
    let runs = server.allowed(conn, Level::BaudeWrite, Some(session)) && !crate::policy::contained(server, session);
    runs.then(|| Restoring {
        sid: sid.clone(),
        cwd: cwd.to_owned(),
        transcript: session.transcript(&server.dir),
    })
}

/// What a restore made of a chat's folder, said: its watchers told it's back, or msg's error if it can't be.
/// False if msg's not to be taken now.
fn restored(
    host: &Host,
    conn: u64,
    msg: &Value,
    sid: &str,
    cwd: &str,
    got: Result<Option<String>, crate::worktree::Gone>,
) -> bool {
    let server = host.lock().unwrap();
    match got {
        Ok(None) => true,
        Ok(Some(branch)) => {
            eprintln!("baude-server: made {cwd} again, on {branch}, for {sid}");
            let note = own(sid, &crate::worktree::note(cwd, &branch));
            let mut told: Vec<u64> = server.sessions.get(sid).map_or_else(Vec::new, |s| {
                s.viewers
                    .iter()
                    .filter(|(_, live)| **live)
                    .map(|(c, _)| *c)
                    .collect()
            });
            if !told.contains(&conn) {
                told.push(conn);
            }
            for c in told {
                server.send(c, note.clone());
            }
            true
        }
        Err(gone) => {
            server.send(conn, crate::worktree::refused(req_of(msg), &gone));
            false
        }
    }
}

/// (a line as a client sent it, any JSON: decoded here / the wire's line, as it's written)
fn dispatch(host: &Host, conn: u64, msg: Value, decoded: Decoded) -> Dispatch {
    dispatch_as(host, conn, msg, decoded, false)
}

/// A line as the request it is, or why it isn't one.
type Decoded = Result<Request, NotARequest>;

/// (a line as a client sent it, any JSON: decoded here / the wire's line, as it's written)
fn dispatch_as(host: &Host, conn: u64, msg: Value, decoded: Decoded, restored: bool) -> Dispatch {
    if msg["op"] == "ping" {
        return Dispatch::Continue;
    }
    let mut server = host.lock().unwrap();
    let mut request = match decoded {
        Ok(request) => request,
        Err(not) => {
            server.send(conn, not_a_request(&msg, &not));
            return Dispatch::Continue;
        }
    };
    if server.stopped.is_set() {
        return Dispatch::Continue;
    }
    if !restored && let Some(restoring) = restore_wanted(&server, conn, &request) {
        return Dispatch::Restore(msg, restoring);
    }
    let op = request.op();
    // (a hello's as: the chat it acts for, the chat's own tools' connection)
    let hello_as = match &request {
        Request::Hello(hello) => hello.r#as.clone().filter(|sid| crate::state::is_id(sid)),
        _ => None,
    };
    if op == "hello" && server.connections[&conn].origin.is_none() {
        if let Request::Hello(wire::Hello { task: Some(task), req, .. }) = &request
            && server.connections[&conn].task.is_none()
        {
            // A task's script: its run's Bot's from now on, judged as the Bot's own tools are.
            if let Err(refusal) = crate::tasks::hello(&mut server, conn, task, req.clone()) {
                server.send(conn, refusal);
                return Dispatch::Continue;
            }
            let bot = server.connections[&conn].task.as_ref().map(|t| t.bot.id.clone());
            let origin = bot.and_then(|bot| crate::policy::acting(&server, &bot));
            server.connections.get_mut(&conn).unwrap().origin = origin;
        } else if server.connections[&conn].task.is_none()
            && let Some(sid) = &hello_as
        {
            // A chat's own tools: they do what whoever started it may, and no more than its policy says.
            let origin = crate::policy::acting(&server, sid);
            let connection = server.connections.get_mut(&conn).unwrap();
            connection.acting = Some(sid.clone());
            connection.origin = origin;
        }
    }
    // A task's: its Bot's own browser and terminals, never another's.
    if let Some(task) = server.connections[&conn].task.as_ref() {
        let own = wire::BotRef { id: task.bot.id.clone(), name: Some(Some(task.bot.name.clone())) };
        let default = match &mut request {
            Request::Emission(e) => {
                e.bot = Some(own);
                e.default == Some(true)
            }
            Request::EmissionWatch(w) => {
                w.bot = Some(own);
                w.default == Some(true)
            }
            Request::Multiplex(m) => {
                m.bot = Some(own);
                false
            }
            _ => false,
        };
        if default {
            server.send(conn, crate::emission::task_default(req_of(&msg)));
            return Dispatch::Continue;
        }
    }
    // (a chat's is judged with the chat, where its request is taken: sessions::session_request)
    let refused = match crate::needs::needs(&request) {
        Need::Host(level) => (!server.allowed(conn, level, None)).then_some(level),
        Need::Here => server.connections[&conn].origin.is_some().then_some(Level::HostWrite),
        Need::Nothing | Need::Itself | Need::Chat(_) | Need::Owner => None,
    };
    if let Some(level) = refused {
        let refusal = denied(&server, req_of(&msg), level);
        server.send(conn, refusal);
        return Dispatch::Continue;
    }
    if let Some(answer) = crate::operators::handle(&mut server, conn, &request) {
        server.send(conn, answer);
        return Dispatch::Continue;
    }
    // BaudeInternal#603's modules: accounts, providers, models, telemetry, themes, deps, updates (hostsetup.rs).
    if let Some(result) = crate::hostsetup::handle(host, &mut server, conn, &request, &msg) {
        if let Some(result) = result {
            server.send(conn, result);
        }
        return Dispatch::Continue;
    }
    let req = Some(request.req().cloned());
    if let Request::AttachFile(file) = &request {
        let refused = crate::sessions::taken_up(&mut server, conn, &file.session, &msg);
        match refused.map_or_else(|| crate::attached::asked(&server, conn, file), Err) {
            Ok(piece) => return Dispatch::Attach(Box::new(piece), req),
            Err(refused) => server.send(conn, refused),
        }
        return Dispatch::Continue;
    }
    let result = match &request {
        Request::Join(j) if server.connections[&conn].origin.is_some() => {
            let _ = j;
            Some(failed(req.clone(), "no host given").into())
        }
        Request::Join(j) => {
            server.remove_connection(conn, false);
            return Dispatch::Join(j.clone());
        }
        // (one that came through the mesh would arrive there as this machine: a member goes on by itself)
        Request::Relay(_) if server.connections[&conn].origin.as_ref().is_some_and(|o| !o.chat) => {
            Some(denied(&server, req_of(&msg), Level::HostWrite).into())
        }
        Request::Relay(r) => {
            let acts = server.connections[&conn].origin.clone();
            server.remove_connection(conn, false);
            return Dispatch::Relay(r.clone(), acts);
        }
        Request::Hello(hello) => {
            server.connections.get_mut(&conn).unwrap().client = hello.client.as_deref().map(|c| shorten(c, 40));
            let head = hello.client.as_deref().filter(|c| matches!(*c, "baude" | "record" | "baude-android"));
            if let Some(client) = head.filter(|_| hello.here == Some(true)) {
                let commit = hello.commit.as_deref().filter(|c| is_commit(c));
                server.connections.get_mut(&conn).unwrap().head = Some((client.to_owned(), commit.map(str::to_owned)));
                // (said again with another commit, once it's subscribed)
                if server.connections[&conn].subscribed {
                    server.say_heads();
                }
            }
            let shown = {
                let info = Arc::new(server.info());
                crate::selfupdate::info_shown(&server, conn, &info)
            };
            Some(Outgoing::from(wire::HelloReply {
                req,
                server: Some(Arc::unwrap_or_clone(shown)),
                ..Default::default()
            }))
        }
        Request::Subscribe(subscribe) => {
            let archived = subscribe.archived == Some(true);
            let changes = subscribe.changes == Some(true);
            let parts = changes && subscribe.parts == Some(true);
            let connection = server.connections.get_mut(&conn).unwrap();
            let first = !connection.subscribed;
            let head_changed = first && connection.head.is_some();
            connection.subscribed = true;
            connection.archived = archived;
            connection.changes = changes;
            connection.shows_chats = subscribe.shows_chats == Some(true);
            if head_changed {
                server.say_heads();
            }
            if first {
                // (with nobody subscribed the look publishes nothing, so the last Info may be an old one)
                server.info_dirty.set();
                server.setup.claude_lookup.notify_one();
                // (this machine's providers looked at again for a head that's come, and the mesh told)
                server.mesh.state().changed();
            }
            // (the chats as last scanned: the look, every second, scans their transcripts off the lock. Their snapshots
            // taken here (pointers: #1683), the listing made from them, filtered and sent off the lock: it was the
            // heaviest op held under it, made twice over every chat: BaudeInternal#618)
            let entries: Vec<crate::state::ListingSnapshot> = server
                .sessions
                .values()
                .filter(|s| !s.meta.ephemeral)
                .map(|s| crate::bot::listing_snapshot(&server, s))
                .collect();
            // (a member's head: the chats it may read, each as it is for whoever's at it. Judged under the lock, by the
            // rules as they are as it's sent)
            let may_see = move |server: &Server, chats: &[wire::Session]| server.views(conn, chats);
            // (its Info as the look last made it: one newer goes to every app subscribed at the next look anyway. Made
            // again for each subscribe (the mesh, the heads, every model), it was most of subscribe's time under the
            // lock: BaudeInternal#618)
            let info = server.last_info.clone().unwrap_or_else(|| Arc::new(server.info()));
            let shown_info = crate::selfupdate::info_shown(&server, conn, &info);
            let (dir, tx) = (server.dir.clone(), server.connections[&conn].tx.clone());
            let seen = server.last_sessions.clone();
            let made = {
                let host = host.clone();
                move || {
                    let mut listing: Vec<wire::Session> = entries.into_iter().map(|e| e.into_session(&dir)).collect();
                    let have: std::collections::HashSet<String> = listing.iter().map(|s| s.id.clone()).collect();
                    listing.extend(crate::plain_chats::listings().into_iter().filter(|l| !have.contains(&l.id)));
                    let said = |s: &wire::Session| s.said.clone().flatten().and_then(|n| n.as_f64()).unwrap_or(0.0);
                    listing.sort_by(|a, b| said(b).total_cmp(&said(a)));
                    type Visible = Option<HashMap<String, crate::outbox::View>>;
                    let answer = |(info, visible): &(Arc<wire::Info>, Visible), chats: &Arc<Vec<wire::Session>>| {
                        let visible = visible.clone();
                        let shown = Shown { info: info.clone(), chats: chats.clone(), archived, visible };
                        let whole = wire::Sessions { req: req.clone(), ..shown.whole() };
                        let lines = if parts { in_parts(whole) } else { vec![whole] };
                        (lines.into_iter().map(|part| line_of(Outgoing::from(part).to_json())).collect::<Vec<_>>(), shown)
                    };
                    // (the same as the last published: that one, shared with every head that's been told it, not a copy
                    // for each to keep)
                    let listing = if listing == *seen { seen.clone() } else { Arc::new(listing) };
                    let visible = may_see(&host.lock().unwrap(), &listing);
                    let view = |server: &Server, listing: &Arc<Vec<wire::Session>>| {
                        let info = server.last_info.as_ref().unwrap_or(&info);
                        (crate::selfupdate::info_shown(server, conn, info), may_see(server, listing))
                    };
                    let ((lines, shown), mut server, unpublished) = crate::subscribed::settled(
                        || host.lock().unwrap(),
                        (|server: &Server| server.last_sessions.clone(), view),
                        (listing, seen, (shown_info, visible)),
                        answer,
                    );
                    // (not kept as the last published: every other subscribe going on took it for a newer one, and made
                    // its whole answer again under the lock. The next look tells every app instead, this one too should
                    // the chats be back as they were by then)
                    server.dirty |= unpublished;
                    let mut lines = lines.into_iter();
                    if let Some(first) = lines.next() {
                        let _ = tx.send_whole(first, changes.then_some(shown));
                    }
                    for part in lines {
                        let _ = tx.send_whole(part, None);
                    }
                }
            };
            match tokio::runtime::Handle::try_current() {
                Ok(rt) => drop(rt.spawn_blocking(made)),
                Err(_) => {
                    drop(server);
                    made();
                    return Dispatch::Continue;
                }
            }
            None
        }
        Request::Access(_) | Request::AccessSet(_) | Request::AccessExplain(_) => Some(access::handle(&mut server, conn, &request)),
        Request::PresenceSet(asked) => {
            crate::presence::set(&mut server, conn, asked);
            None
        }
        Request::AgentProfiles(asked) => Some(crate::policy::profiles(&mut server, req, asked)),
        Request::OperatorJoin(asked) => {
            crate::tailnet::use_invitation(host, conn, asked);
            None
        }
        Request::HealthSeen(seen) => {
            // A head's shown an OOM kill's report: it goes, and every head's light with it.
            if server.health.seen(seen.kind) {
                server.info_dirty.set();
            }
            Some(Outgoing::from(wire::Accepted {
                req,
                ..Default::default()
            }))
        }
        Request::RestartStatus(_) => Some(Outgoing::from(crate::selfupdate::restart_status(&server, conn, req))),
        Request::Restart(restart) if restart.r#do != wire::RestartDo::Now => {
            if restart.r#do == wire::RestartDo::Free {
                server.restart_holds.remove(&conn);
                server.restart_requested = true;
            } else if server.restart_requested {
                server.restart_holds.insert(conn);
            }
            server.info_dirty.set();
            Some(Outgoing::from(wire::RestartPending {
                req,
                restart: Some(server.restart_state().map(|s| crate::selfupdate::restart_shown(&server, conn, s))),
                ..Default::default()
            }))
        }
        Request::Quit(_) | Request::Restart(_) => {
            let (if_idle, restart) = match &request {
                Request::Quit(q) => (q.if_idle == Some(true), q.restart == Some(true)),
                _ => (false, true),
            };
            let blockers = crate::selfupdate::shown(&server, conn, server.blockers());
            if if_idle && !blockers.is_empty() {
                let sessions: Vec<String> = blockers
                    .iter()
                    .filter_map(|b| b.session.clone())
                    .filter(|s| crate::state::is_id(s))
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
                let commands: Vec<wire::Running> = blockers
                    .into_iter()
                    .map(|b| wire::Running {
                        session: b.session.unwrap_or_default(),
                        what: b.what,
                    })
                    .collect();
                server.send(
                    conn,
                    Outgoing::from(wire::Busy {
                        req,
                        sessions: Some(sessions),
                        commands: Some(commands),
                        ..Default::default()
                    }),
                );
                return Dispatch::Continue;
            }
            server.send(conn, Outgoing::from(wire::Quitting { req, ..Default::default() }));
            server.halt(restart);
            return Dispatch::Stop;
        }
        Request::Link(_) | Request::Unlink(_) | Request::Activate(_) | Request::Deactivate(_) => {
            let answerer = server.connections[&conn].tx.answerer();
            drop(server);
            let _ = answerer.send(Mesh::change(host, conn, &request));
            return Dispatch::Continue;
        }
        Request::UsageAlertDismiss(d) => Some(Outgoing::from(crate::usagealerts::dismiss(&mut server, d, req.clone()))),
        Request::SearchChats(asked) => crate::search::op(&server, conn, asked),
        Request::Autofix(autofix) => {
            let session = server.sessions.get(&autofix.session);
            let level = if autofix.on.is_none() { Level::BaudeRead } else { Level::BaudeWrite };
            if let Some(s) = session.filter(|s| !server.allowed(conn, level, Some(s))) {
                Some(access::denied_chat(&server, conn, req_of(&msg), level, s).into())
            } else {
                crate::autofix::op(host, &server, conn, autofix)
            }
        }
        Request::Deciders(asked) => {
            crate::deciders::op(host, server.connections[&conn].tx.answerer(), asked);
            None
        }
        Request::Decide(asked) => {
            crate::deciders::decide(host, server.connections[&conn].tx.answerer(), asked);
            None
        }
        Request::Fixes(f) => {
            crate::fixes::fixes(server.connections[&conn].tx.answerer(), f, &server.checkout);
            None
        }
        Request::Feedback(f) => {
            let name = server.name().to_owned();
            crate::fixes::feedback(server.connections[&conn].tx.answerer(), f, &server.checkout, &server.dir, &name);
            None
        }
        _ if crate::notes::takes(&request) => {
            crate::notes::op(host, &mut server, conn, &request, req_of(&msg));
            None
        }
        Request::BotDocs(_) | Request::Memory(_) if request.session() == Some(crate::shared::SESSION) => {
            crate::shared::op(&mut server, conn, &request)
        }
        _ if crate::inbox::takes(&request) => {
            crate::inbox::op(host, &mut server, conn, &request, req_of(&msg))
        }
        _ if crate::terminal::takes(&request) => {
            let to = server.connections[&conn].tx.answerer();
            crate::terminal::take(&server.terminals, &server.stopped, &to, conn, &request).map(|bad| failed(req_of(&msg), bad).into())
        }
        Request::Emission(_) | Request::BrowserOpen(_) | Request::EmissionWatch(_) | Request::EmissionWatchSay(_) => {
            let (to, shell) = (server.connections[&conn].tx.answerer(), server.allowed(conn, Level::HostWrite, None));
            crate::emission::take(host, &to, conn, &request, shell)
        }
        Request::EmissionServe(s) => {
            crate::phones::serve(&mut server, conn, s);
            None
        }
        Request::EmissionAnswer(a) => {
            server.phones.answer(conn, a);
            None
        }
        Request::Multiplex(m) => multiplex(server.connections[&conn].tx.answerer(), &server.checkout, m),
        Request::TaskReport(_) | Request::TaskAsk(_) => {
            crate::tasks::script_op(&mut server, conn, &request)
        }
        Request::TaskOutput(o) => crate::tasks::task_output(&server, conn, o),
        _ if crate::hostops::handles(&request) => {
            crate::hostops::handle(host, &mut server, conn, &request, req_of(&msg))
        }
        _ => sessions::handle(&mut server, conn, &request, &msg),
    };
    if let Some(result) = result {
        server.send(conn, result);
    }
    if server.inbox.woken {
        // (an Inbox answer to tell its chat: at once)
        crate::inbox::deliver(&mut server);
    }
    Dispatch::Continue
}

/// A Bot's terminal tools' request: Multiplex's terminals here, on a thread of its own.
pub(crate) fn multiplex(answerer: crate::outbox::Answerer, checkout: &Path, asked: &wire::Multiplex) -> Option<baude_wire::Outgoing> {
    let req = asked.req.clone();
    let (Some(bot), Some(call)) = (asked.bot.clone().filter(|b| !b.id.is_empty()), asked.call.clone()) else {
        return Some(failed(req, "multiplex needs a Bot (its id) and a call").into());
    };
    let checkout = checkout.to_path_buf();
    tokio::spawn(async move {
        let got =
            tokio::task::spawn_blocking(move || crate::multiplex::call(&call, Some(&bot), &checkout))
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
        let answer: baude_wire::Outgoing = match got {
            Ok(result) => wire::MultiplexReply { req, result: Some(result), ..Default::default() }.into(),
            Err(e) => failed(req, e).into(),
        };
        let _ = answerer.send(answer);
    });
    None
}

/// A commit git here hasn't, to count how far behind something is: origin fetched at most this often (FETCH_S).
const FETCH_S: Duration = Duration::from_secs(300);

/// What behind has counted ((commit, newest) → its count, None till it's counted), when one git couldn't count is
/// asked for again, the counter's queue, and whether a count's come in since the heads were last
/// told.
#[derive(Default)]
struct Counts {
    counted: HashMap<(String, String), Option<u64>>,
    retry: HashMap<(String, String), Instant>,
    queue: Option<mpsc::UnboundedSender<(PathBuf, String, String)>>,
}

static COUNTS: std::sync::LazyLock<Mutex<Counts>> = std::sync::LazyLock::new(Default::default);
static COUNTED_NEW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// How many commits commit lacks of newest, if git here has counted them; None if it can't (or hasn't yet: asked for,
/// counted off the lock by count_behind, and heads told once it has: counted_since).
pub(crate) fn behind(checkout: &Path, commit: Option<&str>, newest: Option<&str>) -> Option<u64> {
    let (commit, newest) = commit.zip(newest)?;
    if commit == newest {
        return Some(0);
    }
    let key = (commit.to_owned(), newest.to_owned());
    let mut counts = COUNTS.lock().unwrap();
    let due = counts
        .retry
        .get(&key)
        .is_some_and(|at| Instant::now() >= *at);
    if !counts.counted.contains_key(&key) || due {
        if counts.queue.is_none()
            && let Ok(rt) = tokio::runtime::Handle::try_current()
        {
            let (tx, rx) = mpsc::unbounded_channel();
            rt.spawn(count_behind(rx));
            counts.queue = Some(tx);
        }
        // (asked from a thread with no runtime before the counter's started: not counted yet, asked again next time)
        let Some(queue) = &counts.queue else {
            return None;
        };
        let _ = queue.send((checkout.to_owned(), key.0.clone(), key.1.clone()));
        counts.retry.remove(&key);
        counts.counted.insert(key.clone(), None);
    }
    counts.counted[&key]
}

/// Whether a count's come in since this was last asked (the heads to be told: info again).
pub(crate) fn counted_since() -> bool {
    COUNTED_NEW.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// git's answer in a checkout, stripped, or None if it failed or took longer than limit.
async fn git_in(checkout: &Path, args: &[&str], limit: Duration) -> Option<String> {
    let out = tokio::process::Command::new("git")
        .arg("-C")
        .arg(checkout)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = timeout(limit, out).await.ok()?.ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// What behind asks for, counted by git here, one at a time. One git here can't count (it hasn't one of the
/// commits: this checkout's never fetched them) is counted again once origin's fetched, at most every FETCH_S; the
/// checkout itself isn't moved.
async fn count_behind(mut asked: mpsc::UnboundedReceiver<(PathBuf, String, String)>) {
    let mut fetched: Option<Instant> = None;
    while let Some((checkout, commit, newest)) = asked.recv().await {
        let range = format!("{commit}..{newest}");
        let count = ["rev-list", "--count", range.as_str()];
        let mut n = git_in(&checkout, &count, Duration::from_secs(10)).await;
        if n.is_none() && fetched.is_none_or(|at| at.elapsed() >= FETCH_S) {
            fetched = Some(Instant::now());
            git_in(
                &checkout,
                &["fetch", "-q", "origin"],
                Duration::from_secs(120),
            )
            .await;
            n = git_in(&checkout, &count, Duration::from_secs(10)).await;
        }
        let key = (commit, newest);
        let mut counts = COUNTS.lock().unwrap();
        match n.and_then(|n| n.parse::<u64>().ok()) {
            Some(n) => {
                counts.counted.insert(key, Some(n));
                COUNTED_NEW.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            None => {
                counts.retry.insert(key, Instant::now() + FETCH_S); // (asked for again once origin can be fetched again)
            }
        }
    }
}

/// Whether s is a git commit's hash (7 to 64 lowercase hex digits).
pub(crate) fn is_commit(s: &str) -> bool {
    (7..=64).contains(&s.len()) && s.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

pub(crate) async fn serve_channel<R, W>(host: Host, input: R, mut output: W, origin: Option<Origin>)
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let mut input = LineReader::new(BufReader::new(input));
    let (tx, mut outgoing) = crate::outbox::channel();
    let answerer = tx.answerer();
    // (one of this machine's own apps', acting for no chat and no task: no access rule is asked of it)
    let mut own = origin.is_none();
    let conn = {
        let mut server = host.lock().unwrap();
        let id = server.token();
        server.last_connection = Instant::now();
        server.connections.insert(
            id,
            Connection {
                tx,
                subscribed: false,
                archived: false,
                changes: false,
                shows_chats: false,
                origin,
                client: None,
                head: None,
                acting: None,
                task: None,
            },
        );
        id
    };
    let silent = tokio::time::sleep(SILENT);
    tokio::pin!(silent);
    let mut heard = input.progress();
    let mut handoff = None;
    let mut asked = crate::hostsetup::Asked::default();
    loop {
        tokio::select! {
            biased;
            message = outgoing.recv() => {
                let Some(message) = message else { break };
                if let Line::Message(message) = &message {
                    crate::hostsetup::errored(&host, conn, &asked, message);
                }
                if !send_queued(&mut output, message).await { break; }
                // (it took that: it's there, however long a slow way made it take)
                silent.as_mut().reset(tokio::time::Instant::now() + SILENT);
            }
            // (a long line still coming isn't silence)
            _ = &mut silent => {
                if input.progress() == heard { break; }
                heard = input.progress();
                silent.as_mut().reset(tokio::time::Instant::now() + SILENT);
            }
            message = input.read(), if handoff.is_none() => {
                let Ok(Some(message)) = message else { break };
                silent.as_mut().reset(tokio::time::Instant::now() + SILENT);
                heard = input.progress();
                asked.asking(&message);
                // (a remote Bot's memory, for its child: not under the lock)
                if matches!(message["op"].as_str(), Some("start" | "input" | "held"))
                    && let Ok(request) = Request::decode(&message)
                {
                    crate::bot::prefetch(&host, conn, &request).await;
                }
                if matches!(message["op"].as_str(), Some("inbox_raise" | "inbox_revise" | "task_report"))
                    && let Ok(request) = Request::decode(&message)
                {
                    crate::pictures::copied(&host, conn, &request).await;
                }
                let (op, began) = (message["op"].as_str().unwrap_or_default().to_owned(), std::time::Instant::now());
                // (decoded before the host's lock is taken: a request's typing needs none of its state)
                let decoded = Request::decode(&message);
                if own && decoded.as_ref().is_ok_and(|request| crate::reads::answered(&host, &answerer, conn, request)) {
                    crate::ownwatch::op(&op, began.elapsed().as_secs_f64());
                    continue;
                }
                own &= op != "hello" || message["as"].is_null() && message["task"].is_null();
                let mut next = dispatch(&host, conn, message, decoded);
                // (what was fetched or copied for it above let go of: only these requests have any)
                if matches!(op.as_str(), "start" | "inbox_raise" | "inbox_revise" | "task_report") {
                    host.fixed.ahead.done(conn);
                }
                while let Dispatch::Restore(msg, Restoring { sid, cwd, transcript }) = next {
                    // (this connection waits; the others and the lock don't)
                    let at = cwd.clone();
                    let got = tokio::task::spawn_blocking(move || crate::worktree::restore(&at, transcript.as_deref()))
                        .await
                        .unwrap_or(Ok(None));
                    next = if restored(&host, conn, &msg, &sid, &cwd, got) {
                        let decoded = Request::decode(&msg);
                        dispatch_as(&host, conn, msg, decoded, true)
                    } else {
                        Dispatch::Continue
                    };
                }
                if let Dispatch::Attach(piece, req) = next {
                    let asks = piece.asks();
                    let (answerer, answered) = (answerer.clone(), tokio::task::spawn_blocking(move || piece.answer(req)));
                    let answered = async move {
                        if let Ok(answer) = answered.await { let _ = answerer.send(answer); }
                    };
                    if asks { tokio::spawn(answered); } else { answered.await; }
                    next = Dispatch::Continue;
                }
                // (counted with how long its handling took here)
                crate::ownwatch::op(&op, began.elapsed().as_secs_f64());
                match next {
                    Dispatch::Continue => {}
                    // Kept open as the host stops, so it hears each agent go; let go of once the last has.
                    Dispatch::Stop => {}
                    mode => {
                        handoff = Some(mode);
                        while let Some(message) = outgoing.try_recv() {
                            if !send_queued(&mut output, message).await { break; }
                        }
                        break;
                    }
                }
            }
        }
    }
    host.lock().unwrap().remove_connection(conn, true);
    match handoff {
        Some(Dispatch::Join(msg)) => Mesh::join(host, input, output, msg, true).await,
        Some(Dispatch::Relay(msg, acts)) => Mesh::relay(host, input, output, msg, acts).await,
        _ => {}
    }
}

/// (a line as a client sent it, any JSON: decoded here / the wire's line, as it's written)
pub(crate) async fn send(output: &mut (impl AsyncWrite + Unpin), message: &Value) -> bool {
    // (fields given as null that the schema doesn't let be null left out)
    let mut line = baude_wire::unnull::unnulled(message.clone()).to_string().into_bytes();
    line.push(b'\n');
    crate::meshlink::write_moving(output, &line).await
}

/// A message's line as it's written: its bytes, the line's end with them (nulls left out as send leaves them).
fn line_of(message: Value) -> Arc<[u8]> {
    let mut line = baude_wire::unnull::unnulled(message).to_string().into_bytes();
    line.push(b'\n');
    line.into()
}

/// What a connection's outbox gave, written to it.
async fn send_queued(output: &mut (impl AsyncWrite + Unpin), line: Line) -> bool {
    match line {
        Line::Message(message) => send(output, &message).await,
        Line::Listing(line) => crate::meshlink::write_moving(output, &line).await,
    }
}

enum SignalEvent {
    Shutdown,
    #[cfg(unix)]
    Rebind,
}

#[cfg(unix)]
struct Signals {
    term: tokio::signal::unix::Signal,
    int: tokio::signal::unix::Signal,
    usr1: tokio::signal::unix::Signal,
}

#[cfg(unix)]
impl Signals {
    fn new() -> io::Result<Self> {
        use tokio::signal::unix::{SignalKind, signal};
        Ok(Self {
            term: signal(SignalKind::terminate())?,
            int: signal(SignalKind::interrupt())?,
            usr1: signal(SignalKind::user_defined1())?,
        })
    }

    async fn next(&mut self) -> SignalEvent {
        tokio::select! {
            _ = self.term.recv() => SignalEvent::Shutdown,
            _ = self.int.recv() => SignalEvent::Shutdown,
            _ = self.usr1.recv() => SignalEvent::Rebind,
        }
    }
}

#[cfg(windows)]
struct Signals {
    ctrl_c: tokio::signal::windows::CtrlC,
    ctrl_break: tokio::signal::windows::CtrlBreak,
    ctrl_close: tokio::signal::windows::CtrlClose,
    ctrl_shutdown: tokio::signal::windows::CtrlShutdown,
}

#[cfg(windows)]
impl Signals {
    fn new() -> io::Result<Self> {
        Ok(Self {
            ctrl_c: tokio::signal::windows::ctrl_c()?,
            ctrl_break: tokio::signal::windows::ctrl_break()?,
            ctrl_close: tokio::signal::windows::ctrl_close()?,
            ctrl_shutdown: tokio::signal::windows::ctrl_shutdown()?,
        })
    }

    async fn next(&mut self) -> SignalEvent {
        tokio::select! {
            _ = self.ctrl_c.recv() => SignalEvent::Shutdown,
            _ = self.ctrl_break.recv() => SignalEvent::Shutdown,
            _ = self.ctrl_close.recv() => SignalEvent::Shutdown,
            _ = self.ctrl_shutdown.recv() => SignalEvent::Shutdown,
        }
    }
}

pub async fn serve(options: Options) -> io::Result<bool> {
    let mut signals = Signals::new()?;
    let host = crate::state::hostname();
    let _lock = lock(&options.state, &host)?;
    // (an update judged only by the host that holds the lock: a serve a head's connect starts while this one is still
    // loading fails the lock above first, and never rolls this one's update back)
    if let Some(back) = crate::release::at_start(&options.state) {
        drop(_lock);
        return Err(crate::platform::exec_replace(&back, std::env::args_os().skip(1)));
    }
    // (what a chat's start and can_run read under the server's lock, first looked for off it: deps.rs, providers.rs)
    let _ = tokio::task::spawn_blocking(crate::providers::first_look).await;
    tokio::task::spawn_blocking(crate::deps::look_for_programs);
    // (claude's flags read off the lock before a chat's resumed or started: agent.rs)
    tokio::task::spawn_blocking(crate::agent::warm_flags);
    let me = options.state.join("server.json");
    let mut identity: Identity =
        std::fs::read(&me).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    if !identity.id.as_deref().is_some_and(crate::state::is_id) {
        identity.id = Some(new_id());
    }
    let given = |s: &Option<String>| s.clone().filter(|x| !x.is_empty());
    let name = given(&options.name)
        .or_else(|| given(&identity.name))
        .unwrap_or_else(|| host.split('.').next().unwrap_or(&host).to_owned());
    let group = given(&options.group).or_else(|| given(&identity.group)).unwrap_or_else(|| name.clone());
    identity.name = Some(name);
    identity.group = Some(group);
    identity.rest.shift_remove("advertise");
    write_json_indented(&me, &identity)?;
    // (the checkout it's from: BAUDE_CHECKOUT, install.json's, else the one it was built in; a release built
    // elsewhere has none, and says the commit it was built from)
    let checkout = crate::install::checkout().unwrap_or_else(|| {
        let built = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        built.canonicalize().unwrap_or(built)
    });
    let git = |args: &[&str]| {
        let mut full = vec!["-C", checkout.to_str()?];
        full.extend_from_slice(args);
        output("git", &full)
    };
    // (a release following the site says the commit it was built from: install.json's checkout only gives it Bot
    // tasks' SDK, and its HEAD is whatever was last pulled there, never what this binary is)
    let released = crate::install::COMMIT
        .filter(|_| crate::install::follows_site() && std::env::var_os("BAUDE_CHECKOUT").is_none_or(|c| c.is_empty()))
        .map(str::to_owned);
    let commit = released
        .clone()
        .or_else(|| git(&["rev-parse", "HEAD"]))
        .or_else(|| crate::install::COMMIT.map(str::to_owned));
    let at = released.as_deref().unwrap_or("HEAD");
    // (the checkout may not hold a release's commit: then when it was made is what its build said)
    let made = git(&["show", "-s", "--format=%ct", at])
        .and_then(|s| s.parse().ok())
        .or_else(|| released.as_ref().and(crate::install::COMMIT_MADE).and_then(|s| s.parse().ok()));
    crate::claude_models::select(&mut identity, &baude_accounts::selected("claude"));
    let (agents, mut agent_events) = mpsc::unbounded_channel();
    let (shutdown, mut stopped) = oneshot::channel();
    let endpoints = crate::platform::endpoints_path(&options.socket);
    let mut sessions = load_sessions(&options.state);
    crate::rotate::settle(&options.state, &mut sessions);
    let inbox = crate::inbox::Inbox::load(&options.state, &sessions);
    let mesh = Mesh::load(&options.state, options.isolated())?;
    let operators = Arc::new(crate::operators::Operators::load(&options.state));
    let known = mesh.known();
    operators.keep(|member| Some(member) == identity.id.as_deref() || known.iter().any(|k| k == member));
    operators.begin(identity.id.as_deref().unwrap_or_default());
    let (mut access, old_rules) = Access::load(&options.state, &known);
    access.owner = operators.own();
    if let Some(old) = old_rules {
        crate::access::shares_of_old_rules(&options.state, &mut sessions, &old, &known);
    }
    let (info_dirty, halted): (Arc<crate::flag::Flag>, Arc<crate::flag::Flag>) = Default::default();
    let me = crate::mesh::Me {
        id: identity.id.clone().unwrap_or_default(),
        name: identity.name.clone().unwrap_or_default(),
        group: identity.group.clone(),
        host: host.clone(),
        commit: commit.clone(),
        made,
        dir: options.state.clone(),
        checkout: checkout.clone(),
        socket: options.socket.clone(),
        endpoints: endpoints.clone(),
        info_dirty: info_dirty.clone(),
        stopped: halted.clone(),
        operators: operators.clone(),
    };
    let local = Arc::new(crate::ownwatch::ServerLock::new(Server {
        health: crate::health::Health::start(&options.state, &[]),
        setup: crate::hostsetup::Setup::default(),
        mesh: Arc::new(crate::mesh::Meshed::new(mesh, me)),
        access,
        operators,
        profiles: crate::policy::Profiles::load(&options.state),
        presences: Default::default(),
        sessions,
        inbox,
        shared: Arc::new(crate::shared::Shared::load(&options.state)),
        notes: crate::notes::Notes::new(),
        deleting: Arc::default(),
        ahead: Arc::default(),
        usage_alerts: crate::usagealerts::UsageAlerts::load(&options.state),
        deciders: crate::deciders::Deciders::load(&options.state),
        checkout,
        dir: options.state.clone(),
        identity,
        host,
        commit,
        made,
        connections: BTreeMap::new(),
        agents,
        next: 0,
        dirty: false,
        info_dirty,
        stopped: halted,
        restart: false,
        restart_requested: false,
        restart_holds: BTreeSet::new(),
        updated: BTreeMap::new(),
        tasks: Default::default(),
        terminals: Default::default(),
        phones: Default::default(),
        panes: Default::default(),
        shutdown: Some(shutdown),
        idle: options.idle,
        exit: options.exit,
        last_connection: Instant::now(),
        last_ping: Instant::now(),
        menu_looked: Instant::now(),
        last_sessions: Arc::default(),
        last_info: None,
    }));
    let mut listener = crate::platform::LocalListener::bind(&options.socket)?;
    crate::agenttools::set_socket(&options.socket);
    {
        // (each Bot's folder by its name, its memory its docs' Home: before anyone's told the host's up)
        let mut server = local.lock().unwrap();
        crate::bot::settle(&mut server);
        println!(
            "{}",
            json!({"socket":options.socket,"id":server.id(),"group":server.identity.group})
        );
        io::stdout().flush()?;
    }
    crate::menubar::start(&local);
    Mesh::start(&local);
    crate::hostsetup::start(&local, &options.socket);
    crate::selfupdate::updater(&local, options.auto_update, options.follow_checkout);
    crate::shared::start(&local);
    crate::autofix::start(&local);
    // (queues a restart cut short: sent as at a turn's end)
    sessions::send_left(&mut local.lock().unwrap());
    crate::tasks::start(&local, &options.socket);
    crate::pictures::clear(&options.state);
    let files = options.state.clone();
    tokio::task::spawn_blocking(move || {
        for place in crate::attached::places(&files) {
            crate::attached::sweep(&place, std::time::SystemTime::now());
        }
    });
    tokio::spawn(watch_health(local.clone()));
    // (an update's binary kept once it's served a while: release.rs)
    tokio::spawn(async {
        tokio::time::sleep(Duration::from_secs(crate::release::CONFIRM_S)).await;
        let _ = tokio::task::spawn_blocking(crate::release::confirm).await;
    });
    let mut connections = tokio::task::JoinSet::new();
    let mut watch = interval(Duration::from_millis(500));
    loop {
        tokio::select! {
            result = listener.accept() => match result {
                Ok(stream) => {
                    let (input, output) = tokio::io::split(stream);
                    while connections.try_join_next().is_some() {}
                    connections.spawn(serve_channel(local.clone(), input, output, None));
                }
                Err(error) => {
                    eprintln!("baude-server: {error}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            },
            Some(event) = agent_events.recv() => sessions::agent_event(&mut local.lock().unwrap(), event),
            _ = &mut stopped => break,
            sig = signals.next() => match sig {
                SignalEvent::Shutdown => local.lock().unwrap().halt(false),
                #[cfg(unix)]
                SignalEvent::Rebind => listener.rebind_if_replaced(&options.socket),
            },
            _ = watch.tick() => {
                listener.rebind_if_replaced(&options.socket);
                look(&local);
                Mesh::discover(&local);
            }
        }
    }
    // (asked to stop, so not an update failing: noted before the agents are waited for, in case it's killed meanwhile)
    crate::release::stopping(&options.state);
    let count = || {
        local
            .lock()
            .unwrap()
            .sessions
            .values()
            .filter(|s| s.process.is_some())
            .count()
    };
    let total = count();
    let _ = timeout(Duration::from_secs(GRACE_S + 2), async {
        let mut left = total;
        while left > 0 {
            let Some(event) = agent_events.recv().await else {
                break;
            };
            sessions::agent_event(&mut local.lock().unwrap(), event);
            let now = count();
            if now != left {
                left = now;
                local.lock().unwrap().quitting(left, total);
            }
        }
    })
    .await;
    // Its connections let go of, what each was told written first.
    local.lock().unwrap().connections.clear();
    let _ = timeout(Duration::from_secs(1), async {
        while connections.join_next().await.is_some() {}
    })
    .await;
    listener.cleanup(&options.socket);
    crate::health::stop(&options.state);
    crate::hostsetup::stop(&local);
    // (.stopping stays: the next host to start takes it away as it takes the lock.)
    if read_json(&endpoints).is_some_and(|info| info["pid"] == std::process::id()) {
        let _ = fs::remove_file(endpoints);
    }
    Ok(local.lock().unwrap().restart)
}

/// The machine looked at every LOOK, the work off the runtime's threads; heads told when what's wrong changes.
async fn watch_health(host: Host) {
    let mut every = interval(crate::health::LOOK);
    every.tick().await;
    loop {
        every.tick().await;
        let (dir, agents, oom) = {
            let server = host.lock().unwrap();
            if server.stopped.is_set() {
                return;
            }
            let agents: Vec<u32> = server
                .sessions
                .values()
                .filter_map(|s| s.process.as_ref())
                .filter_map(|p| p.os_pid())
                .collect();
            (server.dir.clone(), agents, server.health.oom())
        };
        let Ok(look) = tokio::task::spawn_blocking(move || {
            crate::health::beat(&dir);
            crate::health::look(&dir, &agents, oom)
        })
        .await
        else {
            continue;
        };
        let mut server = host.lock().unwrap();
        if server.health.apply(look) {
            server.info_dirty.set();
        }
        crate::hostsetup::health_looked(&mut server);
    }
}

pub async fn connect(path: &Path, auto_update: bool) -> io::Result<()> {
    let stream = match crate::platform::connect_local(path).await {
        Ok(stream) => stream,
        Err(_) => {
            let dir = state_home();
            mkdir(&dir)?;
            let log = fs::OpenOptions::new()
                .append(true)
                .create(true)
                .open(dir.join("host.log"))?;
            let mut command = std::process::Command::new(env::current_exe()?);
            command
                .arg("serve")
                .args(auto_update.then_some("--auto-update"))
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(log);
            crate::platform::detach_std(&mut command);
            baude_children::leave(command.spawn()?);
            timeout(Duration::from_secs(20), async {
                loop {
                    if let Ok(stream) = crate::platform::connect_local(path).await {
                        break stream;
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            })
            .await?
        }
    };
    own_socket(path)?;
    #[cfg(unix)]
    {
        let mut stream = stream.into_std()?;
        stream.set_nonblocking(false)?;
        let mut writer = stream.try_clone()?;
        // The stdin copy can be blocked if SSH still has its sending end open.
        // The process may exit as soon as the host's reading end closes.
        std::thread::spawn(move || {
            let _ = pass(&mut io::stdin().lock(), &mut writer);
            let _ = writer.shutdown(std::net::Shutdown::Write);
        });
        pass(&mut stream, &mut io::stdout().lock())
    }
    #[cfg(not(unix))]
    {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (mut reader, mut writer) = tokio::io::split(stream);
        tokio::spawn(async move {
            let mut stdin = tokio::io::stdin();
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                let n = match stdin.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                if writer.write_all(&buf[..n]).await.is_err() || writer.flush().await.is_err() {
                    break;
                }
            }
            let _ = writer.shutdown().await;
        });
        let mut stdout = tokio::io::stdout();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = match reader.read(&mut buf).await {
                Ok(0) => return stdout.flush().await,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            stdout.write_all(&buf[..n]).await?;
            stdout.flush().await?;
        }
    }
}

/// What a host asked to stop answers, as far as it's read here.
#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct StopAnswer {
    #[serde(deserialize_with = "crate::given::string")]
    op: Option<String>,
    #[serde(deserialize_with = "crate::given::whole")]
    req: Option<i64>,
    #[serde(deserialize_with = "crate::given::string")]
    error: Option<String>,
}

/// `quit`: this machine's host process stopped (its sessions kept).
pub async fn quit_local(socket: &Path) -> io::Result<()> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
    let Ok(stream) = crate::platform::connect_local(socket).await else {
        println!("no host process is running here");
        return Ok(());
    };
    let (reader, mut writer) = tokio::io::split(stream);
    writer
        .write_all(b"{\"op\": \"quit\", \"req\": 1}\n")
        .await?;
    writer.flush().await?;
    let mut lines = BufReader::new(reader).lines();
    let answer = timeout(Duration::from_secs(10), async {
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(answer) = crate::given::parse::<StopAnswer>(line.as_bytes()).filter(|a| a.req == Some(1)) {
                return Some(answer);
            }
        }
        None
    })
    .await;
    match answer {
        Ok(Some(answer)) if answer.op.as_deref() == Some("error") || answer.error.is_some() => {
            let said = answer.error.as_deref().unwrap_or("it refused");
            eprintln!("the host process here didn't stop: {said}");
            std::process::exit(1);
        }
        Ok(_) => println!("the host process here is stopping (its chats are kept)"),
        Err(_) => {
            eprintln!("asked the host process here to stop: it didn't answer in 10 s");
            std::process::exit(1);
        }
    }
    Ok(())
}

/// What's read passed on as it comes. Not io::copy: on Linux, between a pipe and a socket, that's a splice, which
/// holds what it has read until more comes (a request, or its answer, waited for the phone's next ping: BaudeInternal#612).
#[cfg(unix)]
fn pass(from: &mut impl Read, to: &mut impl Write) -> io::Result<()> {
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = match from.read(&mut buf) {
            Ok(0) => return to.flush(),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        to.write_all(&buf[..n])?;
        to.flush()?;
    }
}

/// How long a new chat never written in is kept with no one watching it (P124: a host draft).
const DRAFT_KEPT_S: f64 = 30.0;

/// Whether a chat is kept: one that's for good (written in, a Bot's), or watched, or not idle long enough to go (a
/// draft DRAFT_KEPT_S; an ephemeral one its grace, or EPHEMERAL_S). idle: how long since it last changed, if known.
fn draft_kept(meta: &crate::meta::SessionMeta, attached: bool, watched: bool, idle: Option<f64>) -> bool {
    let temporary = meta.draft && meta.bot.is_none() || meta.ephemeral;
    let wait = if attached && meta.ephemeral { meta.grace.unwrap_or(constants::EPHEMERAL_S as f64) } else { DRAFT_KEPT_S };
    !temporary || watched || idle.is_none_or(|idle| idle < wait)
}

#[cfg(test)]
mod drafts {
    use super::*;

    #[test]
    fn a_draft_never_written_in_goes_30s_after_its_last_viewer() {
        let draft = crate::meta::SessionMeta { draft: true, ..Default::default() };
        assert!(draft_kept(&draft, false, true, Some(600.0)), "watched");
        assert!(draft_kept(&draft, false, false, Some(29.0)), "not 30s yet");
        assert!(!draft_kept(&draft, false, false, Some(30.0)), "30s unwatched: gone");
        let written = crate::meta::SessionMeta::default();
        assert!(draft_kept(&written, false, false, Some(1e6)), "written in: kept for good");
        let bots = crate::meta::SessionMeta { draft: true, bot: Some(Default::default()), ..Default::default() };
        assert!(draft_kept(&bots, false, false, Some(1e6)), "a Bot's");
    }
}

