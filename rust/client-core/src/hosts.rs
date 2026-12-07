//! The hosts Baude knows: saved, found on this machine or through the mesh, renamed, deactivated or removed.
//! Mirrors `Network` and `Remote` in baudelib/client.py, and the servers.json they keep.

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::{Deref, DerefMut},
    time::Duration,
};

use baude_wire::types::{Member, OutLink, ServerHost, Session, Where, WhereVia};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    connection::{Client, valid_destination, valid_id},
    copy::say,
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

impl Remote {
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
            tried: None,
            toggled: None,
            was: BTreeSet::new(),
            state: HostState::default(),
        }
    }

    /// Rebuild a host from what servers.json kept of it. Parts that no longer parse are left out.
    fn from_cached(slot: u64, key: String, address: Where, cached: &Value) -> Self {
        let mut remote = Self::new(
            slot,
            key,
            address,
            serde_json::from_value(cached["found_by"].clone()).unwrap_or_default(),
        );
        remote.state.info = serde_json::from_value(cached["info"].clone()).ok();
        remote.state.chats = cached["sessions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|session| serde_json::from_value::<Session>(session.clone()).ok())
            .filter(|session| valid_id(&session.id))
            .collect();
        remote.seen = cached["seen"].as_f64().unwrap_or(0.0);
        remote.by_hand = cached["by_hand"].as_bool().unwrap_or(false);
        remote.alias = cached["alias"]
            .as_str()
            .filter(|alias| !alias.trim().is_empty())
            .map(str::to_owned);
        remote.deactivated = cached["deactivated"].as_bool().unwrap_or(false);
        remote.untold = cached["untold"].as_bool().unwrap_or(false);
        if remote.deactivated {
            remote.state.link = LinkState::Deactivated;
        }
        remote
    }

    /// What servers.json keeps of it.
    pub fn cached(&self) -> Value {
        let mut cached = json!({
            "where": self.address,
            "info": self.info,
            "seen": self.seen,
            "by_hand": self.by_hand,
            "found_by": self.found_by,
            "sessions": self.chats,
        });
        if cached["info"].is_null() {
            cached["info"] = json!({});
        }
        if let Some(alias) = &self.alias {
            cached["alias"] = json!(alias);
        }
        if self.deactivated {
            cached["deactivated"] = json!(true);
        }
        if self.untold {
            cached["untold"] = json!(true);
        }
        cached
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

    pub fn alive(&self) -> bool {
        self.link == LinkState::Connected
    }

    /// Its connection ended: what was attached or streaming is gone, what was listed stays.
    pub fn lost(&mut self, reason: String) {
        self.client = None;
        self.state.link = LinkState::Disconnected(reason);
        self.state.attached.clear();
        for transcript in self.state.transcripts.values_mut() {
            transcript.live.clear();
        }
    }
}

/// Does this say somewhere a connection can go?
pub fn valid_where(address: &Where) -> bool {
    match address.via {
        WhereVia::Local => true,
        WhereVia::Unix => address.path.is_some(),
        WhereVia::Ssh => address.dest.as_deref().is_some_and(valid_destination),
        WhereVia::Mesh => address.host.as_deref().is_some_and(valid_id),
        WhereVia::Server => address.host.as_deref().is_some_and(valid_id) && address.url.is_some(),
    }
}

fn parse_where(value: &Value) -> Option<Where> {
    let known = ["via", "dest", "host", "path", "strict", "url"];
    let place: Map<_, _> = value
        .as_object()?
        .iter()
        .filter(|(key, _)| known.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    serde_json::from_value(Value::Object(place))
        .ok()
        .filter(valid_where)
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

pub struct File {
    pub servers: BTreeMap<String, Value>,
    pub removed: BTreeSet<String>,
}

impl File {
    pub fn parse(value: &Value) -> Self {
        let servers = value["servers"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, cached)| parse_where(&cached["where"]).is_some())
            .map(|(key, cached)| (key.clone(), cached.clone()))
            .collect();
        let removed = value["removed"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|key| key.as_str().map(str::to_owned))
            .collect();
        Self { servers, removed }
    }

    pub fn to_value(&self) -> Value {
        let mut file = json!({"servers": self.servers});
        if !self.removed.is_empty() {
            file["removed"] = json!(self.removed);
        }
        file
    }
}

impl HostBook {
    /// The hosts servers.json kept, and those given as ssh destinations.
    pub fn load(file: &File, destinations: &[String], now: f64) -> Self {
        let mut book = Self {
            removed: file.removed.clone(),
            removed_known: file.removed.clone(),
            ..Self::default()
        };
        for (key, cached) in &file.servers {
            if book.is_removed(key, cached["info"]["id"].as_str()) {
                continue;
            }
            let recent = now - cached["seen"].as_f64().unwrap_or(0.0) < FORGET.as_secs_f64();
            if recent || cached["by_hand"] == true || cached["deactivated"] == true {
                let address = parse_where(&cached["where"]).unwrap();
                let slot = book.slot();
                book.remotes.insert(
                    key.clone(),
                    Remote::from_cached(slot, key.clone(), address, cached),
                );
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
        for host in hosts.iter().filter(|host| valid_id(&host.id)) {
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

    /// A host removed here: it is not reached, listed or kept from now on, even while the mesh reaches it through
    /// another member, until it is added again by hand. Nothing on the host changes. Returns what this machine's
    /// host process should let go of.
    pub fn remove(&mut self, key: &str) -> Option<Unlink> {
        let remote = self.remotes.get(key)?;
        if remote.mine() {
            return None;
        }
        let id = remote.id().filter(|id| valid_id(id)).map(str::to_owned);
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
            .filter(|member| valid_id(&member.id))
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
                remote.state.info = serde_json::from_value(json!({
                    "id": member.id,
                    "name": member.name,
                    "group": member.group,
                    "host": member.host,
                }))
                .ok();
                self.remotes.insert(member.id.clone(), remote);
                out.changed = true;
            }
            let Some(remote) = self.remotes.get_mut(&member.id) else {
                continue;
            };
            let back = remote.mesh.is_none();
            remote.mesh = Some(member);
            if remote.address.via == WhereVia::Mesh
                && !remote.alive()
                && (back || remote.tried.is_none_or(|at| at.elapsed() > MESH_RETRY))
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
        let new: BTreeSet<_> = on_disk
            .difference(&self.unremoved)
            .filter(|key| !self.removed.contains(*key))
            .cloned()
            .collect();
        self.removed
            .extend(on_disk.difference(&self.unremoved).cloned());
        let gone: Vec<_> = self
            .remotes
            .values()
            .filter(|remote| {
                !remote.mine()
                    && (new.contains(&remote.key) || remote.id().is_some_and(|id| new.contains(id)))
            })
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
            let address = parse_where(&cached["where"]).unwrap();
            if self.remotes.contains_key(key)
                || self.forgotten.contains(key)
                || self.is_removed(key, cached["info"]["id"].as_str())
                || self
                    .remotes
                    .values()
                    .any(|remote| remote.address == address)
            {
                continue;
            }
            let slot = self.slot();
            self.remotes.insert(
                key.clone(),
                Remote::from_cached(slot, key.clone(), address, cached),
            );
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
            let address = parse_where(&cached["where"]).unwrap();
            if !self.remotes.contains_key(key)
                && !self.forgotten.contains(key)
                && !self.is_removed(key, cached["info"]["id"].as_str())
                && !self
                    .remotes
                    .values()
                    .any(|remote| remote.address == address)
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
                !removed.contains(*key)
                    && !cached["info"]["id"]
                        .as_str()
                        .is_some_and(|id| removed.contains(id))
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

/// What New session's host picker's right-click offers (sessionsidebar.host_menu, BaudeInternal#166, #203, #246).
#[derive(Clone, Debug, PartialEq)]
pub enum HostAction {
    /// Deactivate (true) or Activate (false) another machine's host, by its key.
    Deactivate(String, bool),
    /// Add Host…: another machine's host, by where ssh goes.
    AddHost,
}

impl HostBook {
    /// A host as the views' bars name it (kubehost.Host's name): this machine's "local", another by its name.
    pub fn view_label(&self, key: &str) -> String {
        match self.remotes.get(key) {
            Some(remote) if remote.is_local() => say("senders.local", &[]),
            Some(remote) => remote.label().unwrap_or(&remote.key).to_owned(),
            None => key.to_owned(),
        }
    }

    /// The host picker's right-click menu for the host picked (its key): Deactivate, or Activate for one that's
    /// deactivated, on another machine's; then Add Host…, always. Each with its label.
    pub fn host_menu(&self, picked: Option<&str>) -> Vec<Vec<(HostAction, String)>> {
        let mut out = vec![];
        if let Some(remote) = picked
            .and_then(|k| self.remotes.get(k))
            .filter(|r| !r.mine())
        {
            let label = say(
                if remote.deactivated {
                    "hosts.activate"
                } else {
                    "hosts.deactivate"
                },
                &[],
            );
            out.push(vec![(
                HostAction::Deactivate(remote.key.clone(), !remote.deactivated),
                label,
            )]);
        }
        out.push(vec![(HostAction::AddHost, say("sidebar.add_host", &[]))]);
        out
    }
}

/// What Deactivate or Activate toasts: "<host> deactivated", "<host> activated".
pub fn deactivated_note(host: &str, off: bool) -> String {
    say(
        if off {
            "hosts.now_deactivated"
        } else {
            "hosts.now_activated"
        },
        &[("host", host.into())],
    )
}

/// Add Host…'s form (windowremote.host_form): its heading, the field's placeholder, its verb; check(text) says why
/// it can't be added yet (None: it can).
pub struct AddHost;

impl AddHost {
    pub fn heading() -> String {
        say("new_session.add_host", &[])
    }

    pub fn placeholder() -> String {
        say("new_session.host_placeholder", &[])
    }

    pub fn verb() -> String {
        say("common.add", &[])
    }

    /// Where ssh goes, if the text is somewhere it can.
    pub fn destination(text: &str) -> Option<Where> {
        let dest = text.trim();
        valid_destination(dest).then(|| Where {
            via: WhereVia::Ssh,
            dest: Some(dest.to_owned()),
            host: None,
            path: None,
            strict: None,
            url: None,
        })
    }

    /// What's toasted once it's added: Looking for Baude on <dest>.
    pub fn looking(text: &str) -> String {
        say("hosts.looking_for_baude", &[("dest", text.trim().into())])
    }
}
