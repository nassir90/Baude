//! The hosts Baude knows: saved, found on this machine or through the mesh, renamed, deactivated or removed.
//! Kept in servers.json.

use baude_wire::text::{is_id, is_ssh_dest};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::{Deref, DerefMut},
    time::Duration,
};

use baude_wire::types::{Info, Member, OutLink, OutLinkState, ServerHost, Session, Where, WhereVia};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::IgnoredAny, ser::SerializeMap};

use crate::{
    connection::Client,
    state::{HostState, LinkState},
};

/// A host not heard from for this long, and not given by hand or deactivated, is dropped from servers.json.
pub const FORGET: Duration = Duration::from_secs(7 * 86400);
/// How long a host's own say about its deactivation waits after a change made here.
const TOGGLE_SETTLE: Duration = Duration::from_secs(5);
/// A mesh member that is back is tried at once; one that stays away is tried again after this.
const MESH_RETRY: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FoundBy {
    /// This machine's socket.
    Local,
    /// Given by hand, or kept from before hosts were told apart.
    #[default]
    #[serde(alias = "network", alias = "tailscale")]
    Hand,
    /// A member of the mesh this machine's host process is in, reached through it.
    Mesh,
    /// Listed by a Baude server the host dials out to, reached through it.
    Server,
}

/// One host, its connection and what it last said.
pub struct Remote {
    pub key: String,
    /// Names this entry for as long as the process lives, whatever its key becomes.
    pub slot: u64,
    pub address: Where,
    pub found_by: FoundBy,
    pub by_hand: bool,
    /// The name given here, if one was. The host keeps its own.
    pub alias: Option<String>,
    /// Not reached until activated again; listed as it was last seen.
    pub deactivated: bool,
    /// This machine's host process has not been told of its deactivation yet.
    pub untold: bool,
    /// When it last said anything, in seconds since the epoch.
    pub seen: f64,
    /// What this machine's host process says of it, when it is a member of the mesh.
    pub mesh: Option<Member>,
    pub client: Option<Client>,
    /// Connected through the mesh, its own way being down.
    pub by_mesh: bool,
    /// Which connection this is, of all this app's made: what's attached is attached to one, gone with it.
    pub connection: u64,
    /// Its connection was lost and hasn't been tried again to an end yet: said as lost, not as out of reach.
    pub dropped: bool,
    /// This machine's host process, running but not answering (wedged.rs).
    pub wedged: Option<Wedged>,
    pub tried: Option<crate::rt::Instant>,
    pub toggled: Option<crate::rt::Instant>,
    /// Other keys it was known by.
    pub was: BTreeSet<String>,
    pub state: HostState,
}

impl Deref for Remote {
    type Target = HostState;
    fn deref(&self) -> &HostState {
        &self.state
    }
}

impl DerefMut for Remote {
    fn deref_mut(&mut self) -> &mut HostState {
        &mut self.state
    }
}

/// This machine's host process holding its lock but not answering, and what's being done about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wedged {
    pub pid: u32,
    /// Restart It pressed: it's being ended, and another started.
    pub restarting: bool,
    /// Why another couldn't be started.
    pub failed: Option<String>,
}

/// How long a host's last word as it stopped is said, while it isn't back.
pub const STOPPING_SAID_S: f64 = 60.;

/// A host stopping (or restarting), how far along, as the menu bar and the heads say it
/// (P253-1): left of total processes still to stop, every one stopped, or just that it's stopping.
pub fn stopping_line(name: &str, restart: bool, left: Option<i64>, total: Option<i64>) -> String {
    use crate::copy::say;
    let (verb, total) = (if restart { "restarting" } else { "stopping" }, total.unwrap_or(0));
    match left {
        Some(left) if left > 0 => say(
            &format!("host_status.{verb}_left"),
            &[("host", name.into()), ("left", left.into()), ("total", total.into())],
        ),
        Some(_) if total > 0 => say(&format!("host_status.{verb}_all_stopped"), &[("host", name.into())]),
        _ => say(&format!("host_status.{verb}"), &[("host", name.into())]),
    }
}

impl Remote {
    /// What it said as it stopped (its stopping: how many processes it had still to stop), as a head says it under
    /// name (Remote.said_stopping); None if it said nothing, or long enough ago (STOPPING_SAID_S) it isn't coming back
    /// of itself. A host back has none (its connection's).
    pub fn said_stopping(&self, name: &str) -> Option<String> {
        let q = self.stopping.as_ref()?;
        if crate::rt::now() - self.seen > STOPPING_SAID_S {
            return None;
        }
        let n = |v: &Option<baude_wire::Integer>| v.as_ref().and_then(|v| v.as_number().as_i64());
        Some(stopping_line(name, q.restart.unwrap_or(false), n(&q.left), n(&q.procs)))
    }

    pub fn new(slot: u64, key: String, address: Where, found_by: FoundBy) -> Self {
        Self {
            key,
            slot,
            address,
            found_by,
            by_hand: false,
            alias: None,
            deactivated: false,
            untold: false,
            seen: 0.0,
            mesh: None,
            client: None,
            by_mesh: false,
            connection: 0,
            dropped: false,
            wedged: None,
            tried: None,
            toggled: None,
            was: BTreeSet::new(),
            state: HostState::default(),
        }
    }

    /// Rebuild a host from what servers.json kept of it. Parts that no longer parse are left out.
    fn from_cached(slot: u64, key: String, cached: &CachedHost) -> Self {
        let mut remote = Self::new(slot, key, cached.address.clone(), cached.found_by);
        remote.state.info = cached.info.clone();
        remote.state.chats = cached
            .sessions
            .iter()
            .filter(|session| is_id(&session.id))
            .cloned()
            .collect();
        remote.seen = cached.seen;
        remote.by_hand = cached.by_hand;
        remote.alias = cached
            .alias
            .as_deref()
            .filter(|alias| !alias.trim().is_empty())
            .map(str::to_owned);
        remote.deactivated = cached.deactivated;
        remote.untold = cached.untold;
        if remote.deactivated {
            remote.state.link = LinkState::Deactivated;
        }
        remote
    }

    /// What servers.json keeps of it.
    pub fn cached(&self) -> CachedHost {
        CachedHost {
            address: self.address.clone(),
            info: self.info.clone(),
            seen: self.seen,
            by_hand: self.by_hand,
            found_by: self.found_by,
            sessions: self.chats.clone(),
            alias: self.alias.clone(),
            deactivated: self.deactivated,
            untold: self.untold,
        }
    }

    /// Its id, once it has said one.
    pub fn id(&self) -> Option<&str> {
        self.info.as_ref().map(|info| info.id.as_str())
    }

    /// On this machine, reached by its socket: its transcripts are read where they are.
    pub fn is_local(&self) -> bool {
        matches!(self.address.via, WhereVia::Local | WhereVia::Unix)
    }

    /// This machine's own host process, started when it is wanted: one that isn't running is asleep, not gone.
    pub fn mine(&self) -> bool {
        self.address.via == WhereVia::Local
    }

    /// A member that links out only: it has no host process, its app is its host.
    pub fn phone(&self) -> bool {
        self.mesh.as_ref().and_then(|member| member.dial) == Some(false)
    }

    /// The name it has here: the alias, else its own. None leaves the frontend to say where it is.
    pub fn label(&self) -> Option<&str> {
        self.alias
            .as_deref()
            .or_else(|| self.info.as_ref().and_then(|info| info.name.as_deref()))
            .or(self.address.dest.as_deref())
    }

    /// The member of the mesh it is reached through, if it is reached through the mesh and not linked to
    /// this machine's host process itself.
    pub fn through(&self) -> Option<&str> {
        match self.address.via {
            WhereVia::Mesh => self
                .mesh
                .as_ref()
                .and_then(|member| member.through.as_ref())
                .and_then(Option::as_deref),
            _ => None,
        }
    }

    /// Of this machine's host process: has it a link to address, wanted and not made now?
    pub fn link_down(&self, address: &Where) -> bool {
        let links = self.info.as_ref().and_then(|info| info.mesh.as_ref()?.links.as_ref());
        links.into_iter().flatten().any(|link| {
            link.r#where.as_ref() == Some(address)
                && link.active != Some(false)
                && link.state != Some(OutLinkState::Linked)
        })
    }

    /// Where to go to it now, for what has a connection of its own (a terminal, a sign-in): the way it's reached.
    pub fn way(&self) -> Where {
        match self.id().filter(|_| self.by_mesh) {
            Some(id) => Where { via: WhereVia::Mesh, host: Some(id.to_owned()), ..Where::default() },
            None => self.address.clone(),
        }
    }

    /// Of this machine's host process: is a member linked to it, with none between?
    fn straight(member: Option<&Member>) -> bool {
        member.and_then(|m| m.hops.as_ref()?.as_i64()) == Some(1)
    }

    pub fn alive(&self) -> bool {
        self.link == LinkState::Connected
    }

    /// What's in the way of it, as every page says it; None while it's there: deactivated, stopping or restarting,
    /// looked for, or out of reach and why. name: what it's called where it's said.
    pub fn in_the_way(&self, name: &str) -> Option<String> {
        use crate::copy::say;
        let host = [("host", name.into())];
        if self.deactivated || self.link == LinkState::Deactivated {
            return Some(say("hosts.deactivated", &host));
        }
        if let Some(said) = self.said_stopping(name) {
            return Some(said);
        }
        match &self.link {
            LinkState::Connected => None,
            LinkState::Connecting => Some(say("hosts.looking", &host)),
            LinkState::Disconnected(why) if !why.trim().is_empty() => {
                Some(say("hosts.down_because", &[("host", name.into()), ("why", why.trim().into())]))
            }
            _ => Some(say("hosts.down", &host)),
        }
    }

    /// Its connection ended: what was attached or streaming is gone, what was listed stays.
    pub fn lost(&mut self, reason: String) {
        self.dropped = self.client.take().is_some();
        self.by_mesh = false;
        self.state.link = LinkState::Disconnected(reason);
        self.state.chats_listed = false;
        self.state.listing = None;
        self.state.lose_running();
        self.state.people.clear();
        self.state.attached.clear();
        self.state.mode_requests = Default::default();
        for transcript in self.state.transcripts.values_mut() {
            transcript.clear_live();
        }
    }
}

/// Another machine's host by where ssh goes (an alias in ~/.ssh/config, a host, or user@host), as Add Host… takes
/// it; None for what ssh can't be given.
pub fn ssh_where(destination: &str) -> Option<Where> {
    let destination = destination.trim();
    let address = Where {
        url: None,
        via: WhereVia::Ssh,
        dest: Some(destination.to_owned()),
        host: None,
        path: None,
        strict: None,
    };
    valid_where(&address).then_some(address)
}

/// Does this say somewhere a connection can go?
pub fn valid_where(address: &Where) -> bool {
    match address.via {
        WhereVia::Local => true,
        WhereVia::Unix => address.path.is_some(),
        WhereVia::Ssh => address.dest.as_deref().is_some_and(is_ssh_dest),
        WhereVia::Mesh => address.host.as_deref().is_some_and(is_id),
        WhereVia::Server => address.host.as_deref().is_some_and(is_id) && address.url.is_some(),
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn serialize_cached_info<S: Serializer>(
    info: &Option<Info>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match info {
        Some(info) => info.serialize(serializer),
        None => serializer.serialize_map(Some(0))?.end(),
    }
}

fn deserialize_cached_info<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Info>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum MaybeInfo {
        Valid(Box<Info>),
        Invalid(IgnoredAny),
    }
    Ok(match MaybeInfo::deserialize(deserializer)? {
        MaybeInfo::Valid(info) => Some(*info),
        MaybeInfo::Invalid(_) => None,
    })
}

fn deserialize_cached_sessions<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<Session>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum MaybeSession {
        Valid(Box<Session>),
        Invalid(IgnoredAny),
    }
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum MaybeSessions {
        List(Vec<MaybeSession>),
        Invalid(IgnoredAny),
    }
    Ok(match MaybeSessions::deserialize(deserializer)? {
        MaybeSessions::List(items) => items
            .into_iter()
            .filter_map(|item| match item {
                MaybeSession::Valid(session) if is_id(&session.id) => Some(*session),
                _ => None,
            })
            .collect(),
        MaybeSessions::Invalid(_) => Vec::new(),
    })
}

fn deserialize_found_by<'de, D: Deserializer<'de>>(deserializer: D) -> Result<FoundBy, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Maybe {
        Valid(FoundBy),
        Invalid(IgnoredAny),
    }
    Ok(match Maybe::deserialize(deserializer)? {
        Maybe::Valid(v) => v,
        Maybe::Invalid(_) => FoundBy::default(),
    })
}

fn deserialize_or_default<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(
    deserializer: D,
) -> Result<T, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Maybe<T> {
        Valid(T),
        Invalid(IgnoredAny),
    }
    Ok(match Maybe::<T>::deserialize(deserializer)? {
        Maybe::Valid(v) => v,
        Maybe::Invalid(_) => T::default(),
    })
}

/// One host's persisted entry in servers.json.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CachedHost {
    #[serde(rename = "where")]
    pub address: Where,
    #[serde(
        default,
        serialize_with = "serialize_cached_info",
        deserialize_with = "deserialize_cached_info"
    )]
    pub info: Option<Info>,
    #[serde(default, deserialize_with = "deserialize_or_default")]
    pub seen: f64,
    #[serde(default, deserialize_with = "deserialize_or_default")]
    pub by_hand: bool,
    #[serde(default, deserialize_with = "deserialize_found_by")]
    pub found_by: FoundBy,
    #[serde(default, deserialize_with = "deserialize_cached_sessions")]
    pub sessions: Vec<Session>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_or_default"
    )]
    pub alias: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "is_false",
        deserialize_with = "deserialize_or_default"
    )]
    pub deactivated: bool,
    #[serde(
        default,
        skip_serializing_if = "is_false",
        deserialize_with = "deserialize_or_default"
    )]
    pub untold: bool,
}

impl CachedHost {
    pub fn id(&self) -> Option<&str> {
        self.info.as_ref().map(|info| info.id.as_str())
    }
}

fn deserialize_servers<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, CachedHost>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum MaybeHost {
        Valid(Box<CachedHost>),
        Invalid(IgnoredAny),
    }
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum MaybeMap {
        Map(BTreeMap<String, MaybeHost>),
        Invalid(IgnoredAny),
    }
    Ok(match MaybeMap::deserialize(deserializer)? {
        MaybeMap::Map(entries) => entries
            .into_iter()
            .filter_map(|(key, entry)| match entry {
                MaybeHost::Valid(host) if valid_where(&host.address) => Some((key, *host)),
                _ => None,
            })
            .collect(),
        MaybeMap::Invalid(_) => BTreeMap::new(),
    })
}

fn deserialize_removed<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeSet<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum MaybeStr {
        Valid(String),
        Invalid(IgnoredAny),
    }
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum MaybeList {
        List(Vec<MaybeStr>),
        Invalid(IgnoredAny),
    }
    Ok(match MaybeList::deserialize(deserializer)? {
        MaybeList::List(items) => items
            .into_iter()
            .filter_map(|item| match item {
                MaybeStr::Valid(s) => Some(s),
                MaybeStr::Invalid(_) => None,
            })
            .collect(),
        MaybeList::Invalid(_) => BTreeSet::new(),
    })
}

/// The hosts known, and the bookkeeping that servers.json is merged with.
#[derive(Default)]
pub struct HostBook {
    pub remotes: BTreeMap<String, Remote>,
    /// Hosts removed here, by id or key. Not known again until added by hand.
    pub removed: BTreeSet<String>,
    /// What servers.json listed as removed when last read.
    removed_known: BTreeSet<String>,
    /// Removed hosts added again by hand during this run.
    unremoved: BTreeSet<String>,
    /// Keys not kept in servers.json: expired, or known under another key.
    forgotten: BTreeSet<String>,
    /// The host process here that has been asked to link to the hosts given by hand.
    linked_pid: Option<i64>,
    next_slot: u64,
    /// How many connections have been made to hosts (Remote's connection).
    pub(crate) connections: u64,
}

/// What a change to the mesh asks the caller to do over the connections.
#[derive(Default)]
pub struct Meshed {
    /// Hosts given by hand that this machine's host process should link to.
    pub link: Vec<String>,
    /// Hosts whose deactivation this machine's host process has not been told.
    pub tell: Vec<String>,
    /// Hosts to try again at once.
    pub wake: Vec<String>,
    pub changed: bool,
}

/// What removing a host asks of this machine's host process.
pub struct Unlink {
    pub address: Option<Where>,
    pub id: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct File {
    #[serde(default, deserialize_with = "deserialize_servers")]
    pub servers: BTreeMap<String, CachedHost>,
    #[serde(
        default,
        skip_serializing_if = "BTreeSet::is_empty",
        deserialize_with = "deserialize_removed"
    )]
    pub removed: BTreeSet<String>,
}

impl File {
    pub fn parse_bytes(bytes: &[u8]) -> Self {
        serde_json::from_slice(bytes).unwrap_or_default()
    }
}

impl HostBook {
    /// The Bot a chat (item, its listing chat) is: itself, or the one whose chat it is (bot_of), on that Bot's host
    /// (another host of the network's, by its id; none named: the chat's own) (P687); None for a chat of no Bot's, or
    /// one whose Bot's host isn't known here.
    pub fn bot_behind(&self, item: &crate::state::HostItem, chat: &crate::wire::types::Session) -> Option<crate::state::HostItem> {
        if matches!(chat.bot, Some(Some(_))) {
            return Some(item.clone());
        }
        let of = chat.bot_of.as_ref()?.as_ref().filter(|of| !of.id.is_empty())?;
        let host = match of.host.as_ref().and_then(Option::as_deref) {
            None => item.host.clone(),
            Some(id) => {
                let is = |r: &&Remote| r.key == id || r.id() == Some(id);
                match self.remotes.get(&item.host).filter(is) {
                    Some(_) => item.host.clone(),
                    None => self.remotes.values().find(is)?.key.clone(),
                }
            }
        };
        Some(crate::state::HostItem { host, id: of.id.clone() })
    }

    /// The hosts servers.json kept, and those given as ssh destinations.
    pub fn load(file: &File, destinations: &[String], now: f64) -> Self {
        let mut book = Self {
            removed: file.removed.clone(),
            removed_known: file.removed.clone(),
            ..Self::default()
        };
        for (key, cached) in &file.servers {
            if book.is_removed(key, cached.id()) {
                continue;
            }
            let recent = now - cached.seen < FORGET.as_secs_f64();
            if recent || cached.by_hand || cached.deactivated {
                let slot = book.slot();
                book.remotes
                    .insert(key.clone(), Remote::from_cached(slot, key.clone(), cached));
            } else {
                book.forgotten.insert(key.clone());
            }
        }
        for destination in destinations.iter().map(|dest| dest.trim()) {
            let address = Where {
                url: None,
                via: WhereVia::Ssh,
                dest: Some(destination.to_owned()),
                host: None,
                path: None,
                strict: None,
            };
            if valid_where(&address)
                && !book
                    .remotes
                    .values()
                    .any(|r| r.address.dest.as_deref() == Some(destination))
            {
                let key = format!("ssh:{destination}");
                let slot = book.slot();
                book.remotes
                    .insert(key.clone(), Remote::new(slot, key, address, FoundBy::Hand));
            }
        }
        book
    }

    fn slot(&mut self) -> u64 {
        self.next_slot += 1;
        self.next_slot
    }

    pub fn is_removed(&self, key: &str, id: Option<&str>) -> bool {
        self.removed.contains(key) || id.is_some_and(|id| self.removed.contains(id))
    }

    pub fn get_slot(&mut self, slot: u64) -> Option<&mut Remote> {
        self.remotes.values_mut().find(|remote| remote.slot == slot)
    }

    /// This machine's host process, once its socket is there. True if it was just found.
    pub fn here_if_socket(&mut self) -> bool {
        if !crate::reach::here_socket_exists() || self.remotes.values().any(Remote::mine) {
            return false;
        }
        let address = Where {
            url: None,
            via: WhereVia::Local,
            dest: None,
            host: None,
            path: None,
            strict: None,
        };
        let slot = self.slot();
        self.remotes.insert(
            "local".into(),
            Remote::new(slot, "local".into(), address, FoundBy::Local),
        );
        true
    }

    /// This machine's host process, if it is connected.
    pub fn here_alive(&self) -> Option<&Remote> {
        self.remotes
            .values()
            .find(|remote| remote.mine() && remote.alive())
    }

    /// A host this app goes to by a way of its own (ssh, a socket), as a member this machine's host process has in its
    /// mesh now: what to go to it by while that way's down. None if it isn't one.
    pub fn by_mesh(&self, remote: &Remote) -> Option<String> {
        let id = remote.id().filter(|id| is_id(id))?;
        (matches!(remote.address.via, WhereVia::Ssh | WhereVia::Unix)
            && !remote.deactivated
            && remote.mesh.as_ref().is_some_and(|member| member.id == id)
            && self.here_alive().is_some())
        .then(|| id.to_owned())
    }

    /// A host given by where it is, known by its id once it has said who it is. By hand: kept from now on,
    /// reached or not. Returns its key.
    pub fn add(&mut self, address: Where, by_hand: bool) -> String {
        let existing = self
            .remotes
            .values()
            .find(|remote| remote.address == address)
            .map(|remote| remote.key.clone());
        let key = match existing {
            Some(key) => key,
            None => {
                let key = match address.via {
                    WhereVia::Ssh => format!("ssh:{}", address.dest.clone().unwrap_or_default()),
                    WhereVia::Unix => format!("unix:{}", address.path.clone().unwrap_or_default()),
                    WhereVia::Mesh => address.host.clone().unwrap_or_default(),
                    WhereVia::Local => "local".into(),
                    WhereVia::Server => address.host.clone().unwrap_or_default(),
                };
                if by_hand {
                    self.unremove(&key);
                }
                let slot = self.slot();
                self.remotes.insert(
                    key.clone(),
                    Remote::new(slot, key.clone(), address, FoundBy::Hand),
                );
                key
            }
        };
        if let Some(remote) = self.remotes.get_mut(&key) {
            remote.by_hand |= by_hand;
        }
        key
    }

    /// The hosts a Baude server at `url` lists: each not known yet is added, to be reached through the server,
    /// and each it listed before and no longer does is let go of. A host already reached another way keeps that
    /// way. True if anything changed.
    pub fn listed(&mut self, url: &str, hosts: &[ServerHost]) -> bool {
        let through = |remote: &Remote| {
            remote.found_by == FoundBy::Server && remote.address.url.as_deref() == Some(url)
        };
        let gone: Vec<_> = self
            .remotes
            .values()
            .filter(|remote| {
                through(remote)
                    && !hosts
                        .iter()
                        .any(|host| remote.address.host.as_deref() == Some(&host.id))
            })
            .map(|remote| remote.key.clone())
            .collect();
        let mut changed = !gone.is_empty();
        for key in gone {
            self.drop_remote(&key);
        }
        for host in hosts.iter().filter(|host| is_id(&host.id)) {
            let known = self
                .remotes
                .values_mut()
                .find(|remote| remote.key == host.id || remote.id() == Some(host.id.as_str()));
            if let Some(remote) = known {
                if through(remote) && remote.alias.as_deref() != Some(&host.name) {
                    remote.alias = Some(host.name.clone());
                    changed = true;
                }
                continue;
            }
            let address = Where {
                url: Some(url.to_owned()),
                via: WhereVia::Server,
                dest: None,
                host: Some(host.id.clone()),
                path: None,
                strict: None,
            };
            let slot = self.slot();
            let mut remote = Remote::new(slot, host.id.clone(), address, FoundBy::Server);
            remote.alias = Some(host.name.clone());
            remote.seen = host
                .seen
                .as_ref()
                .and_then(|seen| seen.as_f64())
                .unwrap_or(0.0);
            self.remotes.insert(host.id.clone(), remote);
            changed = true;
        }
        changed
    }

    pub fn rename(&mut self, key: &str, alias: &str) {
        if let Some(remote) = self.remotes.get_mut(key) {
            let alias: String = alias.trim().chars().take(120).collect();
            remote.alias = (!alias.is_empty()).then_some(alias);
        }
    }

    /// The host known by key, or that was: one whose data was made again comes back with another id, at the same place.
    pub fn known(&self, key: &str) -> Option<&Remote> {
        self.remotes.get(key).or_else(|| self.remotes.values().find(|remote| remote.was.contains(key)))
    }

    /// What the host at key is called, there now or not: its name, else where it is; None for one only its id's
    /// known of, which says nothing to anyone.
    pub fn name_of<'a>(&'a self, key: &'a str) -> Option<&'a str> {
        self.known(key).and_then(Remote::label).or_else(|| Some(key).filter(|key| !is_id(key)))
    }

    /// A host removed here: it is not reached, listed or kept from now on, even while the mesh reaches it through
    /// another member, until it is added again by hand. Nothing on the host changes. Returns what this machine's
    /// host process should let go of.
    pub fn remove(&mut self, key: &str) -> Option<Unlink> {
        let remote = self.remotes.get(key)?;
        if remote.mine() {
            return None;
        }
        let id = remote.id().filter(|id| is_id(id)).map(str::to_owned);
        let linked = remote.by_hand && matches!(remote.address.via, WhereVia::Ssh | WhereVia::Unix);
        let straight = id.clone().filter(|_| !remote.phone());
        let unlink = (linked || straight.is_some()).then(|| Unlink {
            address: linked.then(|| remote.address.clone()),
            id: straight,
        });
        let known = [Some(remote.key.clone()), id]
            .into_iter()
            .flatten()
            .chain(remote.was.iter().cloned());
        let known: Vec<_> = known.collect();
        self.removed.extend(known);
        self.drop_remote(key);
        unlink
    }

    /// A host let go of here and not kept in servers.json.
    pub fn drop_remote(&mut self, key: &str) {
        if self.remotes.remove(key).is_some() {
            self.forgotten.insert(key.to_owned());
        }
    }

    /// A host deactivated, or activated again. Deactivated, it is not reached by this window or this machine's host
    /// process, and its chats stay listed as they were last seen.
    pub fn deactivate(&mut self, key: &str, off: bool) {
        if let Some(remote) = self.remotes.get_mut(key) {
            remote.deactivated = off;
            remote.toggled = Some(crate::rt::Instant::now());
            remote.untold = true;
            remote.state.link = if off {
                remote.client = None;
                LinkState::Deactivated
            } else {
                LinkState::Connecting
            };
        }
    }

    fn unremove(&mut self, key: &str) {
        if self.removed.remove(key) {
            self.unremoved.insert(key.to_owned());
        }
    }

    /// A host that said who it is is known by its id from now on, and one remembered by it is folded in. This
    /// machine's, by its socket, stays so: the same one reached over ssh too is let go. False if this entry
    /// should not exist (removed here, or the same host reached better).
    pub fn rekey(&mut self, slot: u64, key: &str) -> bool {
        let Some(current) = self
            .remotes
            .iter()
            .find(|(_, remote)| remote.slot == slot)
            .map(|(current, _)| current.clone())
        else {
            return false;
        };
        let remote = &self.remotes[&current];
        if self.removed.contains(key) && !remote.by_hand {
            self.remotes.remove(&current);
            return false;
        }
        self.unremove(key);
        if let Some(old) = self.remotes.get(key)
            && old.slot != slot
            && old.is_local()
            && !self.remotes[&current].is_local()
            && old.alive()
        {
            self.remotes.remove(&current);
            self.forgotten.insert(current);
            return false;
        }
        let mut remote = self.remotes.remove(&current).unwrap();
        if let Some(old) = self.remotes.remove(key)
            && old.slot != slot
        {
            if remote.state.chats.is_empty() {
                remote.state.chats = old.state.chats;
            }
            remote.by_hand |= old.by_hand;
        }
        if current != key {
            self.forgotten.insert(current.clone());
            remote.was.insert(current);
        }
        remote.key = key.to_owned();
        self.remotes.insert(key.to_owned(), remote);
        true
    }

    /// This machine's host process said what its info is: each member of its mesh known here, reached through it,
    /// what it has deactivated taken up, and each host given by hand linked to from it once each time it starts.
    pub fn meshed(&mut self, here_key: &str) -> Meshed {
        let mut out = Meshed::default();
        let Some(here) = self.remotes.get(here_key) else {
            return out;
        };
        let Some(info) = &here.info else {
            return out;
        };
        let Some(mesh) = info.mesh.clone() else {
            return out;
        };
        let (here_id, pid) = (
            info.id.clone(),
            info.pid.as_ref().and_then(baude_wire::Integer::as_i64),
        );
        if pid != self.linked_pid {
            self.linked_pid = pid;
            out.link = self
                .remotes
                .values()
                .filter(|remote| remote.by_hand)
                .map(|remote| remote.key.clone())
                .collect();
        }
        let members: Vec<Member> = mesh
            .members
            .into_iter()
            .flatten()
            .filter(|member| is_id(&member.id))
            .collect();
        out.tell = self
            .remotes
            .values()
            .filter(|remote| !remote.mine() && remote.untold)
            .map(|remote| remote.key.clone())
            .collect();

        let off: BTreeSet<_> = mesh.inactive.into_iter().flatten().collect();
        let off_where: Vec<_> = mesh
            .links
            .into_iter()
            .flatten()
            .filter(|link: &OutLink| link.active == Some(false))
            .filter_map(|link| link.r#where)
            .collect();
        for remote in self.remotes.values_mut().filter(|remote| !remote.mine()) {
            let now = off.contains(remote.id().unwrap_or(&remote.key))
                || off_where.contains(&remote.address);
            let settled = remote.toggled.is_none_or(|at| at.elapsed() > TOGGLE_SETTLE);
            if now != remote.deactivated && settled {
                remote.deactivated = now;
                remote.state.link = if now {
                    remote.client = None;
                    LinkState::Deactivated
                } else {
                    LinkState::Connecting
                };
                out.changed = true;
            }
        }

        let listed: BTreeSet<_> = members.iter().map(|member| member.id.as_str()).collect();
        for remote in self.remotes.values_mut() {
            // (this machine's host process had a link to it and hasn't now: this app's own went the same way, maybe)
            let now = members.iter().find(|m| remote.id().unwrap_or(&remote.key) == m.id);
            if Remote::straight(remote.mesh.as_ref()) && !Remote::straight(now) && remote.alive() && !remote.by_mesh {
                out.wake.push(remote.key.clone());
            }
            if remote.mesh.is_some()
                && !listed.contains(remote.key.as_str())
                && !remote.id().is_some_and(|id| listed.contains(id))
            {
                remote.mesh = None;
            }
        }
        let known: BTreeSet<_> = self
            .remotes
            .values()
            .filter(|remote| remote.address.via != WhereVia::Mesh)
            .filter_map(|remote| remote.id().map(str::to_owned))
            .collect();
        for member in members {
            if member.id == here_id || self.removed.contains(&member.id) {
                continue;
            }
            if !self.remotes.contains_key(&member.id) && !known.contains(&member.id) {
                let address = Where {
                    url: None,
                    via: WhereVia::Mesh,
                    dest: None,
                    host: Some(member.id.clone()),
                    path: None,
                    strict: None,
                };
                let slot = self.slot();
                let mut remote = Remote::new(slot, member.id.clone(), address, FoundBy::Mesh);
                remote.state.info = Some(Info {
                    id: member.id.clone(),
                    name: member.name.clone(),
                    group: member.group.clone(),
                    version: None,
                    traces: None,
                    lists_changes: None,
                    takes_once: None,
                    takes_files: None,
                    agent_pages: None,
                    models: None,
                    host: member.host.clone(),
                    home: None,
                    pid: None,
                    checkout: None,
                    groups: None,
                    init: None,
                    commit: None,
                    made: None,
                    behind: None,
                    heads: None,
                    update: None,
                    restart: None,
                    providers: None,
                    mesh: None,
                    notes: None,
                    edits: None,
                    phone: None,
                    ops: None,
                    telemetry: None,
                    front: None,
                    health: None,
                    usage_alerts: None,
                    tool_names: None,
                    operator: member.operator.clone(),
                });
                self.remotes.insert(member.id.clone(), remote);
                out.changed = true;
            }
            let Some(remote) = self.remotes.get_mut(&member.id) else {
                continue;
            };
            let back = remote.mesh.is_none();
            // (linked to again: its own way from this app may be back too)
            let own = remote.by_mesh && !Remote::straight(remote.mesh.as_ref()) && Remote::straight(Some(&member));
            remote.mesh = Some(member);
            // (listed again: it's reached from this machine, however this app goes to it)
            let mesh = remote.address.via == WhereVia::Mesh;
            if own || !remote.alive()
                && !remote.deactivated
                && (back || mesh && remote.tried.is_none_or(|at| at.elapsed() > MESH_RETRY))
            {
                out.wake.push(remote.key.clone());
            }
        }
        out
    }

    /// What servers.json lists as removed is the truth: a host it no longer lists (added again by hand in the
    /// other app) is no longer removed here; one removed here and not written yet stays.
    fn sync_removed(&mut self, on_disk: &BTreeSet<String>) {
        for key in self.removed_known.difference(on_disk) {
            self.removed.remove(key);
        }
        self.removed_known = on_disk.clone();
    }

    /// Hosts removed as servers.json is edited (by Baude or Record) are let go of here too.
    pub fn take_removed(&mut self, on_disk: &BTreeSet<String>) -> bool {
        self.sync_removed(on_disk);
        self.removed
            .extend(on_disk.difference(&self.unremoved).cloned());
        let gone: Vec<_> = self
            .remotes
            .values()
            // (known as removed already, once a save here has read the file, and listed still)
            .filter(|remote| !remote.mine() && self.is_removed(&remote.key, remote.id()))
            .map(|remote| remote.key.clone())
            .collect();
        for key in &gone {
            self.drop_remote(key);
        }
        !gone.is_empty()
    }

    /// Hosts in servers.json that aren't known here (put in it while Baude runs) are known and tried.
    pub fn take_saved(&mut self, file: &File) -> bool {
        let mut changed = false;
        for (key, cached) in &file.servers {
            if self.remotes.contains_key(key)
                || self.forgotten.contains(key)
                || self.is_removed(key, cached.id())
                || self
                    .remotes
                    .values()
                    .any(|remote| remote.address == cached.address)
            {
                continue;
            }
            let slot = self.slot();
            self.remotes
                .insert(key.clone(), Remote::from_cached(slot, key.clone(), cached));
            changed = true;
        }
        changed
    }

    /// servers.json as this process keeps it: every host reached or given by hand, and what is in the file that
    /// isn't known here (put there meanwhile: take_saved takes it up) not written over; and those removed.
    pub fn to_file(&mut self, on_disk: &File) -> File {
        self.sync_removed(&on_disk.removed);
        let new: Vec<_> = on_disk
            .removed
            .difference(&self.unremoved)
            .cloned()
            .collect();
        self.removed.extend(new);
        let mut servers: BTreeMap<_, _> = self
            .remotes
            .iter()
            .filter(|(_, remote)| {
                remote.info.is_some() || !remote.chats.is_empty() || remote.by_hand
            })
            .map(|(key, remote)| (key.clone(), remote.cached()))
            .collect();
        for (key, cached) in &on_disk.servers {
            if !self.remotes.contains_key(key)
                && !self.forgotten.contains(key)
                && !self.is_removed(key, cached.id())
                && !self
                    .remotes
                    .values()
                    .any(|remote| remote.address == cached.address)
            {
                servers.insert(key.clone(), cached.clone());
            }
        }
        File {
            servers,
            removed: self.removed.clone(),
        }
    }

    /// servers.json with one host's entry as it is here, every other as it is there. The read-only way of
    /// writing, for a change made here to one host (key), or to what is removed (None).
    pub fn to_file_one(&mut self, key: Option<&str>, on_disk: &File) -> Option<File> {
        self.sync_removed(&on_disk.removed);
        let mine = match key {
            Some(key) => Some((key.to_owned(), self.remotes.get(key)?.cached())),
            None => None,
        };
        let removed: BTreeSet<_> = self
            .removed
            .union(
                &on_disk
                    .removed
                    .difference(&self.unremoved)
                    .cloned()
                    .collect(),
            )
            .cloned()
            .collect();
        let mut servers: BTreeMap<_, _> = on_disk
            .servers
            .iter()
            .filter(|(key, cached)| {
                !removed.contains(*key) && !cached.id().is_some_and(|id| removed.contains(id))
            })
            .map(|(key, cached)| (key.clone(), cached.clone()))
            .collect();
        servers.extend(mine);
        Some(File { servers, removed })
    }

    /// The groups the hosts have: those their sessions were started in, and each connected host's own.
    pub fn groups(&self) -> Vec<String> {
        let mut groups = BTreeSet::new();
        for remote in self.remotes.values() {
            if let Some(group) = remote
                .info
                .as_ref()
                .and_then(|info| info.group.clone())
                .filter(|_| remote.alive())
            {
                groups.insert(group);
            }
            groups.extend(
                remote
                    .chats
                    .iter()
                    .filter_map(|chat| chat.group.clone().flatten()),
            );
        }
        let mut groups: Vec<_> = groups.into_iter().collect();
        groups.sort_by_key(|group| group.to_lowercase());
        groups
    }
}

#[cfg(test)]
mod stopping_tests {
    use super::*;

    #[test]
    fn a_host_back_with_a_new_id_is_known_by_the_old_one_too() {
        let (old, new) = ("0d9a6f2e-1b7c-4d6e-9f10-2a3b4c5d6e7f", "7f6e5d4c-3b2a-4f10-8e6d-7c1b2e6f9a0d");
        let mut book = HostBook::default();
        book.add(ssh_where("den").unwrap(), true);
        let slot = book.remotes["ssh:den"].slot;
        assert!(book.rekey(slot, old));
        assert_eq!(book.name_of(old), Some("den"));
        assert!(book.rekey(slot, new));
        assert_eq!((book.known(old).unwrap().key.as_str(), book.name_of(old)), (new, Some("den")));
        // (another host there by that id: it, not the one that had it)
        book.remotes.insert(old.into(), Remote::new(99, old.into(), ssh_where("attic").unwrap(), FoundBy::Hand));
        assert_eq!(book.name_of(old), Some("attic"));
        // (an id nothing's known of is no name; where a host is, is)
        assert_eq!((book.name_of("11111111-2222-4333-8444-555555555555"), book.name_of("ssh:loft")), (None, Some("ssh:loft")));
    }

    #[test]
    fn a_host_stopping_says_how_far_along_it_is() {
        assert_eq!(stopping_line("Daemon", false, Some(2), Some(5)), "Daemon stopping — 2 of 5 processes to stop");
        assert_eq!(stopping_line("lab", true, Some(1), Some(1)), "lab restarting — 1 of 1 process to stop");
        assert_eq!(stopping_line("Daemon", false, Some(0), Some(5)), "Daemon stopping — every process stopped");
        assert_eq!(stopping_line("Daemon", true, None, None), "Daemon restarting…");
    }
}

#[cfg(test)]
mod mesh_tests {
    use super::*;

    const HERE: &str = "11111111-1111-4111-8111-111111111111";
    const THERE: &str = "22222222-2222-4222-8222-222222222222";

    /// A host this app goes to by ssh, down: tried again as this machine's host process lists it once more, not each
    /// time it's listed after (a try under way is left to finish), nor while it's deactivated.
    #[test]
    fn a_host_back_in_the_mesh_is_tried_however_its_reached() {
        let info = |members: serde_json::Value| -> Option<Info> {
            Some(serde_json::from_value(serde_json::json!({"id": HERE, "mesh": {"members": members}})).unwrap())
        };
        let listed = || info(serde_json::json!([{"id": THERE, "name": "there", "hops": 1}]));
        let mut book = HostBook::default();
        let local = Where { via: WhereVia::Local, ..Where::default() };
        book.remotes.insert(HERE.into(), Remote::new(1, HERE.into(), local, FoundBy::Local));
        let mut there = Remote::new(2, THERE.into(), ssh_where("me@there").unwrap(), FoundBy::Mesh);
        there.state.info = Some(serde_json::from_value(serde_json::json!({"id": THERE})).unwrap());
        there.lost("timed out".into());
        book.remotes.insert(THERE.into(), there);
        let mut wakes = |info: Option<Info>| {
            book.remotes.get_mut(HERE).unwrap().state.info = info;
            book.meshed(HERE).wake
        };
        assert!(wakes(info(serde_json::json!([]))).is_empty());
        assert_eq!(wakes(listed()), [THERE], "back");
        assert!(wakes(listed()).is_empty(), "still listed");
        assert!(wakes(info(serde_json::json!([]))).is_empty(), "gone again");
        assert_eq!(wakes(listed()), [THERE], "and back again");
        assert!(wakes(info(serde_json::json!([]))).is_empty());
        book.remotes.get_mut(THERE).unwrap().deactivated = true;
        book.remotes.get_mut(THERE).unwrap().toggled = Some(crate::rt::Instant::now());
        book.remotes.get_mut(HERE).unwrap().state.info = listed();
        assert!(book.meshed(HERE).wake.is_empty(), "deactivated");
    }

    /// A host with a way of its own can be reached by the mesh while this machine's host process lists it; one it had a
    /// link to and has no more is checked on.
    #[test]
    fn a_host_with_its_own_way_is_offered_the_mesh_too() {
        let info = |members: serde_json::Value| -> Option<Info> {
            Some(serde_json::from_value(serde_json::json!({"id": HERE, "mesh": {"members": members}})).unwrap())
        };
        let at = |hops: i64| info(serde_json::json!([{"id": THERE, "name": "there", "hops": hops}]));
        let mut book = HostBook::default();
        let mut here = Remote::new(1, HERE.into(), Where { via: WhereVia::Local, ..Where::default() }, FoundBy::Local);
        here.state.link = LinkState::Connected;
        book.remotes.insert(HERE.into(), here);
        let mut there = Remote::new(2, THERE.into(), ssh_where("me@there").unwrap(), FoundBy::Hand);
        there.state.info = Some(serde_json::from_value(serde_json::json!({"id": THERE})).unwrap());
        there.state.link = LinkState::Connected;
        book.remotes.insert(THERE.into(), there);
        let hear = |book: &mut HostBook, info: Option<Info>| {
            book.remotes.get_mut(HERE).unwrap().state.info = info;
            let wake = book.meshed(HERE).wake;
            (!wake.is_empty(), book.by_mesh(&book.remotes[THERE]).is_some())
        };
        assert_eq!(hear(&mut book, at(1)), (false, true));
        assert_eq!(hear(&mut book, at(1)), (false, true), "nothing new");
        assert_eq!(hear(&mut book, at(2)), (true, true), "its link lost, there's another way");
        assert_eq!(hear(&mut book, at(2)), (false, true), "said once");
        assert_eq!(hear(&mut book, at(1)), (false, true));
        assert_eq!(hear(&mut book, info(serde_json::json!([]))), (true, false), "gone");
        book.remotes.get_mut(THERE).unwrap().by_mesh = true;
        assert_eq!(hear(&mut book, at(2)), (false, true));
        assert_eq!(hear(&mut book, at(1)), (true, true), "linked to again: its own way tried");
        book.remotes.get_mut(THERE).unwrap().deactivated = true;
        assert!(book.by_mesh(&book.remotes[THERE]).is_none(), "deactivated");
        book.remotes.get_mut(THERE).unwrap().deactivated = false;
        book.remotes.get_mut(HERE).unwrap().lost("gone".into());
        assert!(book.by_mesh(&book.remotes[THERE]).is_none(), "no host process here to go by");
    }

    /// Only a link this machine's host process has, wants and hasn't made is one to have it try.
    #[test]
    fn a_link_down_is_one_it_has_and_wants() {
        let there = ssh_where("me@there").unwrap();
        let down = |links: serde_json::Value| {
            let mut here = Remote::new(1, HERE.into(), Where { via: WhereVia::Local, ..Where::default() }, FoundBy::Local);
            here.state.info = Some(serde_json::from_value(serde_json::json!({"id": HERE, "mesh": {"links": links}})).unwrap());
            here.link_down(&there)
        };
        let link = |state: &str, active: bool| serde_json::json!([{"where": there, "state": state, "active": active}]);
        assert!(down(link("dropped", true)));
        assert!(!down(link("linked", true)) && !down(link("inactive", false)));
        assert!(!down(serde_json::json!([])), "unlinked there");
    }
}

#[cfg(test)]
mod removed_tests {
    use super::*;

    /// Record's removal, met first by a save here (which reads the file, and keeps what it says is removed), then by the
    /// look for hosts removed: the host stayed listed, and connected, till the app restarted (BaudeInternal#762).
    #[test]
    fn a_host_the_other_app_removed_is_let_go_of_though_a_save_here_read_so_first() {
        let mut book = HostBook::default();
        let at = |name: &str| Where { via: WhereVia::Unix, path: Some(format!("/tmp/{name}.sock")), ..Where::default() };
        let (gone, stays) = (book.add(at("gone"), true), book.add(at("stays"), true));
        let on_disk = File { removed: BTreeSet::from([gone.clone()]), ..File::default() };
        book.to_file(&on_disk);
        assert!(book.take_removed(&on_disk.removed));
        assert!(!book.remotes.contains_key(&gone) && book.remotes.contains_key(&stays));
        assert!(!book.take_removed(&on_disk.removed));
        // (added again by hand: kept, though the file's yet to be told)
        book.add(at("gone"), true);
        assert!(!book.take_removed(&on_disk.removed) && book.remotes.contains_key(&gone));
    }
}
