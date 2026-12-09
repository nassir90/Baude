use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    env, fs, io,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::{Duration, Instant},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use baude_wire::{LineReader, constants, write_line};
use ring::{
    rand::{SecureRandom, SystemRandom},
    signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey},
};
use baude_wire::types::{self as wire, Where, WhereVia};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader},
    process::{Child, Command},
    sync::{Notify, mpsc, watch},
    time::{interval, timeout},
};

use crate::{
    server::{
        Host, Origin, PING, Sender, Server, behind, error, mesh_commit, req_of, send, serve_channel,
    },
    state::{
        encode, id, new_id, now, output, own_socket, read_json, shorten, text, timestamp,
        write_json, write_strict,
    },
    wording::{say, say_with},
};

const OPEN: Duration = Duration::from_secs(constants::OPEN_S as u64);
/// A member linked to straight before: remembered, and tried, till it's been out of reach this long.
const KEEP_FOUND_S: f64 = 7.0 * 86_400.0;
const SILENT: Duration = Duration::from_secs(constants::SILENT_S as u64);

pub(crate) struct Mesh {
    key: Ed25519KeyPair,
    pub bonjour: Option<String>,
    pins: BTreeMap<String, String>,
    inactive: BTreeSet<String>,
    unlinked: BTreeSet<String>,
    nonces: BTreeMap<String, f64>,
    records: BTreeMap<String, Record>,
    lost: BTreeMap<String, Instant>,
    seq: u128,
    links: BTreeMap<u64, Link>,
    configured: BTreeMap<u64, Outgoing>,
    found: Vec<Found>,
    /// Members that refused a link straight from here (unlinked or deactivated this host), this run: not tried again
    /// till they're activated here.
    refused: BTreeSet<String>,
    /// Other members' HTTP providers here (meshproxy): started once a member has providers; Some(None) if it
    /// couldn't be.
    proxy: Option<Option<crate::meshproxy::Proxy>>,
    /// Each member's waits for a link straight to it (Mesh.backoff_of), kept from one try at it to the next.
    backoffs: BTreeMap<String, crate::backoff::Backoff>,
}

struct Link {
    peer: Value,
    send: Sender,
    close: watch::Sender<bool>,
    seq: u64,
    tunnels: BTreeMap<Tunnel, End>,
    straight: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Tunnel {
    outgoing: bool,
    serial: u64,
}

impl Tunnel {
    fn frame(self, mut frame: Value) -> Value {
        frame[if self.outgoing { "t" } else { "r" }] = json!(self.serial);
        frame
    }

    fn from_frame(frame: &Value) -> Option<Self> {
        if let Some(serial) = frame["t"].as_u64() {
            Some(Self {
                outgoing: false,
                serial,
            })
        } else {
            frame["r"].as_u64().map(|serial| Self {
                outgoing: true,
                serial,
            })
        }
    }
}

enum End {
    Here(Sender, String),
    Passed(u64, Tunnel),
}

/// A member's record, as the mesh passes it on: what it says of itself, the members it's linked to, and its
/// sequence (a newer one replaces it).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Record {
    pub id: String,
    pub seq: baude_wire::Integer,
    pub info: wire::MemberInfo,
    #[serde(default)]
    pub links: Vec<String>,
}

/// What a member says of itself (cleaned JSON: a hello, its providers, deciders and heads) as the wire's MemberInfo:
/// each of its lists read item by item, one that isn't what its list holds left out rather than the member with it.
fn member_info(info: &Value) -> Option<wire::MemberInfo> {
    fn each<T: serde::de::DeserializeOwned>(list: &Value) -> Option<Vec<T>> {
        Some(list.as_array()?.iter().filter_map(|x| serde_json::from_value(x.clone()).ok()).collect())
    }
    let mut base = info.clone();
    for list in ["providers", "deciders", "heads"] {
        base.as_object_mut()?.shift_remove(list);
    }
    let mut out: wire::MemberInfo = serde_json::from_value(base).ok()?;
    out.providers = each(&info["providers"]);
    out.deciders = each(&info["deciders"]);
    out.heads = each(&info["heads"]);
    Some(out)
}

/// A record's sequence as a number (a timestamp's, wider than 64 bits).
fn seq_of(seq: &baude_wire::Integer) -> u128 {
    seq.as_number().as_str().parse().unwrap_or(0)
}

fn seq_said(seq: u128) -> baude_wire::Integer {
    serde_json::from_str(&seq.to_string()).unwrap_or_default()
}

/// A link made from here, as links.json keeps it.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct KeptLink {
    #[serde(rename = "where")]
    where_: Where,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    active: bool,
}

fn yes() -> bool {
    true
}

fn is_true(b: &bool) -> bool {
    *b
}

/// A member linked to straight before, remembered (found): its names to dial it by, when it was last near.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Found {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    seen: f64,
    #[serde(default)]
    names: Vec<String>,
}

/// links.json: the links made from here, the members switched off or unlinked here, and those found.
#[derive(Default, Deserialize)]
struct LinksFile {
    #[serde(default)]
    links: Vec<Value>,
    #[serde(default)]
    inactive: Vec<String>,
    #[serde(default)]
    found: Vec<Found>,
    #[serde(default)]
    unlinked: Vec<String>,
}

struct Outgoing {
    where_: Where,
    id: Option<String>,
    name: Option<String>,
    active: bool,
    state: &'static str,
    error: Option<String>,
    link: Option<u64>,
    wake: Arc<Notify>,
    direct: bool,
    /// Its waits after it fails (a link made from here; one straight to a member: Mesh.backoffs').
    backoff: crate::backoff::Backoff,
}

impl Outgoing {
    fn new(where_: Where, id: Option<String>, name: Option<String>, active: bool) -> Self {
        Self {
            where_,
            id,
            name,
            active,
            state: if active { "connecting" } else { "inactive" },
            error: None,
            link: None,
            wake: Arc::default(),
            direct: false,
            backoff: crate::backoff::Backoff::new(crate::backoff::RETRY_S),
        }
    }

    fn keep(&self) -> KeptLink {
        KeptLink { where_: self.where_.clone(), id: self.id.clone(), name: self.name.clone(), active: self.active }
    }

    fn view(&self) -> wire::OutLink {
        let state = match self.state {
            "linked" => Some(wire::OutLinkState::Linked),
            "connecting" => Some(wire::OutLinkState::Connecting),
            "dropped" => Some(wire::OutLinkState::Dropped),
            "inactive" => Some(wire::OutLinkState::Inactive),
            _ => None,
        };
        wire::OutLink {
            r#where: Some(self.where_.clone()),
            id: Some(self.id.clone()),
            name: Some(self.name.clone()),
            state,
            error: Some(self.error.clone()),
            active: Some(self.active),
        }
    }
}

impl Mesh {
    pub fn load(dir: &Path) -> io::Result<Self> {
        let path = dir.join("mesh-key");
        let saved = fs::read_to_string(&path)
            .ok()
            .and_then(|text| hex::decode(text.trim()).ok())
            .filter(|seed| seed.len() == 32);
        let seed = if let Some(saved) = saved {
            saved
        } else {
            let mut secret = vec![0; 32];
            SystemRandom::new()
                .fill(&mut secret)
                .map_err(|_| io::Error::other("could not generate mesh key"))?;
            write_strict(&path, hex::encode(&secret).as_bytes(), Some(0o600))?;
            secret
        };
        let key = Ed25519KeyPair::from_seed_unchecked(&seed)
            .map_err(|_| io::Error::other("invalid mesh key"))?;
        let pins = read_json(&dir.join("mesh-pins.json")).unwrap_or(Value::Null);
        let pins = pins
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(member, key)| {
                id(&json!(member))?;
                Some((member.clone(), valid_key(key)?.to_owned()))
            })
            .collect();
        let saved: LinksFile = fs::read(dir.join("links.json"))
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default();
        let set = |ids: &[String]| ids.iter().filter(|m| crate::state::is_id(m)).cloned().collect();
        // (each read alone: one that isn't a link, or goes nowhere this host can dial, left out)
        let configured = saved
            .links
            .iter()
            .filter_map(|link| serde_json::from_value::<KeptLink>(link.clone()).ok())
            .filter(|link| dialable(&link.where_))
            .map(|link| Outgoing::new(link.where_, link.id, link.name, link.active))
            .enumerate()
            .map(|(index, out)| (index as u64, out))
            .collect();
        Ok(Self {
            key,
            bonjour: cfg!(target_os = "macos")
                .then(|| output("scutil", &["--get", "LocalHostName"]))
                .flatten()
                .filter(|name| valid_dest(name) && !name.contains(['.', '@']))
                .map(|name| format!("{name}.local")),
            pins,
            configured,
            inactive: set(&saved.inactive),
            unlinked: set(&saved.unlinked),
            nonces: BTreeMap::new(),
            records: BTreeMap::new(),
            lost: BTreeMap::new(),
            seq: timestamp(),
            links: BTreeMap::new(),
            found: saved.found,
            refused: BTreeSet::new(),
            proxy: None,
            backoffs: BTreeMap::new(),
        })
    }

    pub fn start(host: &Host) {
        let tokens = {
            let mut server = host.lock().unwrap();
            server.next = server
                .mesh
                .configured
                .keys()
                .next_back()
                .copied()
                .unwrap_or(0);
            Self::publish(&mut server);
            server.mesh.configured.keys().copied().collect::<Vec<_>>()
        };
        for token in tokens {
            tokio::spawn(Self::dial(host.clone(), token));
        }
        tokio::spawn(Self::network(std::sync::Arc::downgrade(host)));
    }

    /// This machine's network changed (its address), or it's woken from sleep (the wall clock jumped past the
    /// monotonic one), looked at every NET_S: every link that's down for the network tried again now (Mesh._network,
    /// network_changed).
    async fn network(host: std::sync::Weak<crate::ownwatch::ServerLock>) {
        const NET_S: u64 = 5;
        let gap = || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64())
                - crate::backoff::uptime()
        };
        let look = || async {
            tokio::task::spawn_blocking(crate::backoff::local_address)
                .await
                .ok()
                .flatten()
        };
        let (mut address, mut was_gap) = (look().await, gap());
        for tick in 1u64.. {
            tokio::time::sleep(Duration::from_secs(NET_S)).await;
            // (every minute: members out of reach too long let go of)
            if tick % 12 == 0 {
                let Some(host) = host.upgrade() else {
                    return;
                };
                let mut server = host.lock().unwrap();
                if server.stopped {
                    return;
                }
                Self::reroute(&mut server);
            }
            let now = look().await;
            let woke = (gap() - was_gap).abs() > 30.0;
            let changed = now != address || woke;
            (address, was_gap) = (now, gap());
            if !changed {
                continue;
            }
            let Some(host) = host.upgrade() else {
                return;
            };
            let mut server = host.lock().unwrap();
            if server.stopped {
                return;
            }
            let mesh = &mut server.mesh;
            let mut again = 0;
            let down: BTreeSet<String> = mesh
                .configured
                .values()
                .filter(|o| o.direct && o.state != "linked" && o.state != "waiting")
                .filter_map(|o| o.id.as_deref().filter(|m| crate::state::is_id(m)).map(str::to_owned))
                .collect();
            let mut now_due = BTreeSet::new();
            for (m, b) in mesh.backoffs.iter_mut() {
                if b.network_changed() && down.contains(m) {
                    now_due.insert(m.clone());
                }
            }
            for out in mesh.configured.values_mut() {
                let now = if out.direct {
                    out.id.as_deref().filter(|m| crate::state::is_id(m)).is_some_and(|m| now_due.contains(m))
                } else {
                    out.state == "dropped" && out.backoff.network_changed()
                };
                if now {
                    again += 1;
                    out.wake.notify_one();
                }
            }
            if again > 0 {
                let why = if woke { "woke" } else { "the network changed" };
                eprintln!(
                    "mesh: {why}: {again} link{} tried again",
                    if again > 1 { "s" } else { "" }
                );
            }
        }
    }

    /// (Python's Mesh.reroute, once a minute) Records of members out of reach for an hour let go of; members linked
    /// to straight before kept while in reach (seen again, an hour at a time), let go of after KEEP_FOUND_S out of
    /// it; and links straight to members no longer wanted told to look again.
    fn reroute(server: &mut Server) {
        let local = server.id().to_owned();
        let mesh = &mut server.mesh;
        let known = mesh.records.len();
        mesh.expire(&local);
        let routes = mesh.routes(&local);
        let at = now();
        let mut old = false;
        mesh.found.retain_mut(|r| {
            let seen = r.seen;
            let near = routes.contains_key(&r.id);
            if near && at - seen > 3600.0 {
                r.seen = at;
                old = true;
            } else if !near && at - seen > KEEP_FOUND_S {
                old = true;
                return false;
            }
            true
        });
        if old && let Err(issue) = mesh.save(&server.dir) {
            eprintln!("mesh: links.json: {issue}");
        }
        let mesh = &server.mesh;
        for (&token, out) in &mesh.configured {
            if out.direct && out.id.as_deref().filter(|m| crate::state::is_id(m)).is_none_or(|m| !mesh.wants(&local, m, Some(token))) {
                out.wake.notify_one();
            }
        }
        if old || server.mesh.records.len() != known {
            server.info_dirty = true;
            Self::changed(server);
        }
    }

    /// Is a link straight to member still wanted (Python's Mesh.wants): it's known (its record here, or it's been
    /// linked to straight within KEEP_FOUND_S), not deactivated or unlinked here, hasn't refused one, isn't this host,
    /// and isn't linked to otherwise (by a link other than except's own, or another being made from here).
    fn wants(&self, local: &str, member: &str, except: Option<u64>) -> bool {
        // (except's own link to it, if it's linked: not one of another's)
        let mine = except
            .and_then(|t| self.configured.get(&t))
            .and_then(|out| out.link);
        member != local
            && (self.records.contains_key(member)
                || self.found.iter().any(|r| {
                    r.id == member && now() - r.seen <= KEEP_FOUND_S
                }))
            && !self.inactive.contains(member)
            && !self.unlinked.contains(member)
            && !self.refused.contains(member)
            && !self
                .links
                .iter()
                .any(|(t, link)| Some(*t) != mine && link.peer["id"] == member)
            && !self
                .configured
                .iter()
                .any(|(t, out)| Some(*t) != except && out.id.as_deref() == Some(member))
    }

    pub fn discover(host: &Host) {
        let mut server = host.lock().unwrap();
        if server.stopped {
            return;
        }
        let local = server.id().to_owned();
        let routes = server.mesh.routes(&local);
        let mesh = &server.mesh;
        let mut candidates: BTreeSet<_> = routes
            .iter()
            .filter(|(_, (hops, _))| *hops > 1)
            .map(|(id, _)| id.clone())
            .collect();
        candidates.extend(
            mesh.found
                .iter()
                .filter(|r| now() - r.seen <= KEEP_FOUND_S)
                .map(|r| r.id.clone()),
        );
        let starts: Vec<_> = candidates
            .into_iter()
            .filter(|id| mesh.wants(&local, id, None))
            .filter_map(|member| {
                let places = mesh.places(&member);
                let name = mesh.name(&local, server.name(), &member);
                places
                    .into_iter()
                    .next()
                    .map(|where_| (member, name, where_))
            })
            .collect();
        for (member, name, where_) in starts {
            let token = server.token();
            let mut out = Outgoing::new(where_, Some(member.clone()), Some(name), true);
            out.direct = true;
            out.state = "waiting";
            server.mesh.configured.insert(token, out);
            server.info_dirty = true;
            Self::changed(&mut server);
            let host = host.clone();
            let delay = if member > local { 5 } else { 0 };
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(delay)).await;
                Self::dial(host, token).await;
            });
        }
    }

    fn places(&self, member: &str) -> Vec<Where> {
        let none = wire::MemberInfo::default();
        let info = self.records.get(member).map_or(&none, |record| &record.info);
        if info.dial == Some(false) {
            return Vec::new();
        }
        let remembered = self.found.iter().find(|r| r.id == member);
        fn filled(t: &Option<String>) -> Option<&str> {
            t.as_deref().filter(|t| !t.is_empty())
        }
        let name = filled(&info.name);
        let local = name
            .filter(|name| !name.contains('.'))
            .map(|name| format!("{name}.local"));
        let names = remembered
            .into_iter()
            .flat_map(|r| r.names.iter().map(String::as_str))
            .chain(
                [
                    filled(&info.bonjour),
                    filled(&info.host),
                    name,
                    local.as_deref(),
                ]
                .into_iter()
                .flatten(),
            );
        let mut seen = BTreeSet::new();
        names
            .filter(|name| valid_dest(name) && !name.contains('@') && seen.insert(*name))
            .map(|name| Where { via: WhereVia::Ssh, dest: Some(name.to_owned()), strict: Some(true), ..Default::default() })
            .collect()
    }

    /// The members reached now, nearest first (by hops, then id), as Python's Shared.find walks them.
    pub(crate) fn nearest(&self, local: &str) -> Vec<String> {
        let mut members: Vec<(usize, String)> = self
            .routes(local)
            .into_iter()
            .map(|(id, (hops, _))| (hops, id))
            .collect();
        members.sort();
        members.into_iter().map(|(_, id)| id).collect()
    }

    /// The deciders of the members reached, as their records say them: [(member id, its name, [decider])], by name.
    pub(crate) fn member_deciders(
        &self,
        local: &str,
        own: &str,
    ) -> Vec<(String, String, Vec<baude_wire::types::Decider>)> {
        let mut members: Vec<String> = self.routes(local).into_keys().collect();
        members.sort_by_key(|m| self.name(local, own, m).to_lowercase());
        members
            .into_iter()
            .filter_map(|m| {
                let info = &self.records.get(&m)?.info;
                let decs = crate::deciders::from_record(info.deciders.as_deref().unwrap_or_default());
                (!decs.is_empty()).then(|| (m, info.name.clone().unwrap_or_default(), decs))
            })
            .collect()
    }

    /// A member reached, by its id or its name (any case): its id.
    pub(crate) fn member_named(&self, local: &str, own: &str, name: &str) -> Option<String> {
        let routes = self.routes(local);
        if routes.contains_key(name) {
            return Some(name.to_owned());
        }
        let low = name.to_lowercase();
        routes
            .into_keys()
            .find(|m| self.name(local, own, m).to_lowercase() == low)
    }

    /// Are there links made from here (Python's mesh.outs)?
    pub(crate) fn has_outs(&self) -> bool {
        !self.configured.is_empty()
    }

    pub fn is_empty(&self) -> bool {
        self.links.is_empty() && self.configured.is_empty()
    }

    pub fn public_key(&self) -> String {
        STANDARD.encode(self.key.public_key().as_ref())
    }

    fn save(&self, dir: &Path) -> io::Result<()> {
        let links: Vec<_> = self
            .configured
            .values()
            .filter(|out| !out.direct)
            .map(Outgoing::keep)
            .collect();
        write_json(
            &dir.join("links.json"),
            &json!({
                "links":links,"inactive":self.inactive,"found":self.found,"unlinked":self.unlinked
            }),
        )
    }

    fn pin(&mut self, dir: &Path, peer: &Value) -> io::Result<bool> {
        let Some(key) = valid_key(&peer["key"]) else {
            return Ok(true);
        };
        let Some(member) = id(&peer["id"]) else {
            return Ok(false);
        };
        if let Some(had) = self.pins.get(member) {
            return Ok(had == key);
        }
        self.pins.insert(member.to_owned(), key.to_owned());
        if let Err(issue) = write_json(&dir.join("mesh-pins.json"), &json!(self.pins)) {
            self.pins.remove(member);
            return Err(issue);
        }
        Ok(true)
    }

    fn peers(&self) -> BTreeMap<&str, u64> {
        let mut peers = BTreeMap::new();
        for (&token, link) in &self.links {
            if let Some(peer) = id(&link.peer["id"]).filter(|id| !self.inactive.contains(*id)) {
                peers.entry(peer).or_insert(token);
            }
        }
        peers
    }

    fn routes(&self, this: &str) -> BTreeMap<String, (usize, u64)> {
        let mut routes = BTreeMap::new();
        let mut queue = VecDeque::new();
        for (peer, token) in self.peers() {
            routes.insert(peer.to_owned(), (1, token));
            queue.push_back((peer, 1, token));
        }
        while let Some((at, hops, link)) = queue.pop_front() {
            let Some(record) = self.records.get(at) else {
                continue;
            };
            for next in record.links.iter().map(String::as_str).filter(|m| crate::state::is_id(m)) {
                if next == this || routes.contains_key(next) || self.inactive.contains(next) {
                    continue;
                }
                if self.records.get(next).is_some_and(|record| record.links.iter().any(|id| id == at)) {
                    routes.insert(next.to_owned(), (hops + 1, link));
                    queue.push_back((next, hops + 1, link));
                }
            }
        }
        routes
    }

    fn expire(&mut self, this: &str) {
        let reachable = self.routes(this);
        self.records.retain(|member, _| {
            if member == this || reachable.contains_key(member) || self.inactive.contains(member) {
                self.lost.remove(member);
                true
            } else {
                self.lost
                    .entry(member.clone())
                    .or_insert_with(Instant::now)
                    .elapsed()
                    < Duration::from_secs(3600)
            }
        });
        self.lost
            .retain(|member, _| self.records.contains_key(member));
    }

    pub(crate) fn name(&self, own: &str, name: &str, member: &str) -> String {
        if member == own {
            return name.to_owned();
        }
        self.records
            .get(member)
            .and_then(|record| record.info.name.as_deref().filter(|n| !n.is_empty()))
            .or_else(|| {
                self.found
                    .iter()
                    .find(|r| r.id == member)
                    .and_then(|r| r.name.as_deref().filter(|n| !n.is_empty()))
            })
            .or_else(|| {
                self.links
                    .values()
                    .find(|link| link.peer["id"] == member)
                    .and_then(|link| text(&link.peer["name"]))
            })
            .map(str::to_owned)
            .unwrap_or_else(|| shorten(member, 8))
    }

    pub fn view(&self, server: &Server) -> wire::MeshView {
        let routes = self.routes(server.id());
        let mut newest = server.made.zip(server.commit.clone());
        let mut older = |made: Option<i64>, commit: Option<&str>| {
            if let (Some(made), Some(commit)) = (made, commit.filter(|c| crate::server::is_commit(c)))
                && newest.as_ref().is_none_or(|(t, _)| made > *t)
            {
                newest = Some((made, commit.to_owned()));
            }
        };
        let made = |m: &Option<Option<baude_wire::Integer>>| m.clone().flatten().and_then(|m| m.as_i64());
        // Include app commits published as part of each reachable host record.
        for member in std::iter::once(server.id()).chain(routes.keys().map(String::as_str)) {
            if let Some(record) = self.records.get(member) {
                let info = &record.info;
                older(made(&info.made), info.commit.clone().flatten().as_deref());
                for head in info.heads.iter().flatten() {
                    older(made(&head.made), head.commit.clone().flatten().as_deref());
                }
            }
        }
        let newest = newest.map(|(_, commit)| commit);
        let behind_by = |commit: Option<&str>| {
            Some(behind(&server.checkout, commit, newest.as_deref()).map(|n| (n as i64).into()))
        };
        let mut members: Vec<wire::Member> = routes
            .iter()
            .map(|(id, (hops, token))| {
                let link = &self.links[token];
                // (a member reached with no record yet: what its link said of it, with no providers)
                let info: wire::MemberInfo = self.records.get(id).map_or_else(
                    || wire::MemberInfo { providers: Some(vec![]), ..crate::state::from_json(&link.peer) },
                    |record| record.info.clone(),
                );
                let commit = info.commit.clone().flatten();
                let heads = info
                    .heads
                    .unwrap_or_default()
                    .into_iter()
                    .map(|head| {
                        let commit = head.commit.clone().flatten();
                        wire::Head { behind: behind_by(commit.as_deref().filter(|c| crate::server::is_commit(c))), ..head }
                    })
                    .collect();
                wire::Member {
                    id: info.id,
                    name: info.name,
                    group: info.group,
                    host: info.host,
                    version: info.version,
                    bonjour: info.bonjour,
                    dial: info.dial,
                    key: info.key,
                    providers: info.providers,
                    hops: Some((*hops as i64).into()),
                    through: Some((*hops > 1).then(|| link.peer["name"].as_str().map(str::to_owned)).flatten()),
                    commit: info.commit,
                    made: info.made,
                    heads: Some(heads),
                    behind: behind_by(commit.as_deref()),
                    deciders: info.deciders,
                }
            })
            .collect();
        members.sort_by_key(|m| {
            (
                m.hops.as_ref().and_then(baude_wire::Integer::as_i64),
                m.name.clone().unwrap_or_default().to_lowercase(),
            )
        });
        let gone = self
            .records
            .iter()
            .filter(|(id, _)| *id != server.id() && !routes.contains_key(*id) && !self.inactive.contains(*id))
            .map(|(id, rec)| wire::Gone { id: Some(id.clone()), name: rec.info.name.clone() })
            .collect();
        let links = self.configured.values().filter(|out| !out.direct).map(Outgoing::view).collect();
        let found = self
            .configured
            .values()
            .filter(|out| out.direct)
            .map(|out| {
                let state = match out.state {
                    "waiting" => Some(wire::FoundLinkState::Waiting),
                    "connecting" => Some(wire::FoundLinkState::Connecting),
                    "linked" => Some(wire::FoundLinkState::Linked),
                    "dropped" => Some(wire::FoundLinkState::Dropped),
                    _ => None,
                };
                wire::FoundLink {
                    id: out.id.clone(),
                    name: Some(out.name.clone()),
                    state,
                    error: Some(out.error.clone()),
                }
            })
            .collect();
        let proxy = match &self.proxy {
            Some(Some(p)) => Some(wire::Proxy { url: Some(p.url.clone()), key: Some(p.key.clone()) }),
            _ => None,
        };
        wire::MeshView {
            members: Some(members),
            links: Some(links),
            found: Some(found),
            proxy: Some(proxy),
            inactive: Some(self.inactive.iter().cloned().collect()),
            gone: Some(gone),
            newest: Some(newest),
        }
    }

    /// The mesh has changed (Python's Mesh.changed): what runs here told of other members' providers, if that's news:
    /// those that serve HTTP as endpoints (through the proxy: meshproxy), those that serve no API (Apple's) as agents
    /// (agentproxy).
    pub fn changed(server: &mut Server) {
        let mut view = server.mesh.view(server);
        let reached: Vec<String> =
            view.members.iter().flatten().map(|m| m.id.clone()).filter(|m| crate::state::is_id(m)).collect();
        let wanted = view.members.iter().flatten().any(|m| m.providers.as_ref().is_some_and(|p| !p.is_empty()));
        if server.mesh.proxy.is_none() && wanted && tokio::runtime::Handle::try_current().is_ok() {
            let started = crate::meshproxy::Proxy::start(server.setup.socket.clone());
            if let Err(e) = &started {
                eprintln!("mesh: no proxy for other members' models: {e}");
            }
            server.mesh.proxy = Some(started.ok());
            view = server.mesh.view(server);
        }
        if let Some(Some(p)) = &server.mesh.proxy {
            p.reached(reached);
        }
        let proxy = json!(view.proxy.clone().flatten());
        let keep = [
            "value",
            "displayName",
            "id",
            "window",
            "version",
            "digest",
            "tools",
            "input",
            "thinking",
        ];
        // (the endpoints file other programs read: its JSON written from the members' providers)
        let members = json!(view.members.clone().unwrap_or_default());
        let agents: Vec<Value> = members
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|m| {
                m["providers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|p| !crate::state::truthy(&p["http"]))
                    .map(move |p| {
                        let models: Vec<Value> = p["models"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|x| {
                                let mut out = serde_json::Map::new();
                                for k in keep {
                                    if let Some(v) = x.get(k) {
                                        out.insert(k.into(), v.clone());
                                    }
                                }
                                Value::Object(out)
                            })
                            .collect();
                        json!({"provider": p["id"], "provider_name": p["name"], "host": m["id"],
                               "host_name": m["name"], "models": models})
                    })
            })
            .collect();
        let endpoints: Vec<Value> = if proxy.is_null() {
            vec![]
        } else {
            members
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|m| {
                    let proxy = &proxy;
                    m["providers"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|p| crate::state::truthy(&p["http"]))
                        .map(move |p| {
                            let (member, provider) = (
                                m["id"].as_str().unwrap_or_default(),
                                p["id"].as_str().unwrap_or_default(),
                            );
                            const QUOTE: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
                                .remove(b'-')
                                .remove(b'.')
                                .remove(b'_')
                                .remove(b'~');
                            let quoted = percent_encoding::utf8_percent_encode(provider, QUOTE);
                            let models: Vec<Value> = p["models"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .map(|x| {
                                    let mut out = serde_json::Map::new();
                                    for k in ["id", "displayName", "window", "digest", "tools", "input", "thinking"] {
                                        if let Some(v) = x.get(k) {
                                            out.insert(k.into(), v.clone());
                                        }
                                    }
                                    Value::Object(out)
                                })
                                .collect();
                            json!({"id": crate::meshproxy::endpoint_id(member, provider),
                                   "name": format!("{} on {}", crate::text::str_of(&p["name"]), crate::text::str_of(&m["name"])),
                                   "provider": p["id"], "provider_name": p["name"], "host": m["id"],
                                   "host_name": m["name"],
                                   "url": format!("{}/{member}/{quoted}", proxy["url"].as_str().unwrap_or_default()),
                                   "key": proxy["key"], "models": models})
                        })
                })
                .collect()
        };
        let told = json!({"endpoints": endpoints, "agents": agents, "proxy": proxy});
        if server.endpoints_told.as_ref() == Some(&told) {
            return;
        }
        server.endpoints_told = Some(told);
        let body = json!({"pid": std::process::id(), "endpoints": endpoints, "agents": agents, "proxy": proxy,
                          "me": {"id": server.id(), "name": server.name()}});
        let options = crate::atomic::Options {
            mode: Some(0o600),
            strict: false,
        };
        if let Err(issue) = crate::atomic::write_json(&server.endpoints, &body, None, options) {
            eprintln!("mesh: {}: {issue}", server.endpoints.display());
        }
    }

    pub fn publish(server: &mut Server) {
        let local = server.id().to_owned();
        // (what this host says of itself: its hello, its providers, deciders and heads as the mesh passes them on)
        let mut info = server.hello();
        info["providers"] = json!(crate::hostsetup::providers_published(server));
        info["deciders"] = json!(crate::deciders::published(server));
        info["commit"] = json!(server.commit);
        info["made"] = json!(server.made);
        info["heads"] = json!(server.heads());
        let Some(info) = member_info(&info) else {
            eprintln!("mesh: this host's own record isn't one: {info}");
            return;
        };
        let mesh = &mut server.mesh;
        mesh.seq = mesh.seq.saturating_add(1).max(timestamp());
        let neighbors: Vec<String> = mesh.peers().keys().map(|m| (*m).to_owned()).collect();
        let record = Record { id: local.clone(), seq: seq_said(mesh.seq), info, links: neighbors };
        mesh.records.insert(local.clone(), record.clone());
        for link in mesh.links.values() {
            let _ = link.send.send(json!({"op":"mesh","records":[record]}));
        }
        mesh.expire(&local);
        server.info_dirty = true;
    }

    pub fn change(host: &Host, msg: &Value) -> Value {
        let mut server = host.lock().unwrap();
        let dir = server.dir.clone();
        let op = msg["op"].as_str().unwrap_or_default();
        // (link's and unlink's where, as the request gives it: a place this host can dial, or none)
        let where_ = serde_json::from_value::<Where>(msg["where"].clone()).ok().filter(dialable);
        if op == "link" {
            let Some(where_) = where_ else {
                return error(
                    msg,
                    format!(
                        "nowhere to link to: {}",
                        crate::text::json_str(&msg["where"])
                    ),
                );
            };
            if let Some(out) = server
                .mesh
                .configured
                .values()
                .find(|out| !out.direct && out.where_ == where_)
            {
                if out.link.is_none() {
                    out.wake.notify_one();
                }
            } else {
                let token = server.token();
                server
                    .mesh
                    .configured
                    .insert(token, Outgoing::new(where_, None, None, true));
                if let Err(issue) = server.mesh.save(&dir) {
                    server.mesh.configured.remove(&token);
                    return error(msg, issue.to_string());
                }
                tokio::spawn(Self::dial(host.clone(), token));
                server.info_dirty = true;
                Self::changed(&mut server);
            }
            return encode(wire::Linking {
                req: req_of(msg),
                r#where: serde_json::from_value(msg["where"].clone()).ok(),
                ..Default::default()
            });
        }

        let member = id(&msg["id"]);
        let mesh = &mut server.mesh;
        let matched: Vec<_> = mesh
            .configured
            .iter()
            .filter(|(_, out)| {
                where_.as_ref().is_some_and(|where_| *where_ == out.where_)
                    || member.is_some() && out.id.as_deref() == member
            })
            .map(|(&token, _)| token)
            .collect();
        let mut members: BTreeSet<_> = matched
            .iter()
            .filter_map(|token| mesh.configured[token].id.as_deref().filter(|m| crate::state::is_id(m)))
            .map(str::to_owned)
            .collect();
        members.extend(member.map(str::to_owned));
        let changed = !matched.is_empty()
            || match op {
                "activate" => members.iter().any(|m| mesh.inactive.contains(m)),
                _ => !members.is_empty(),
            };
        if changed {
            match op {
                "unlink" => {
                    mesh.unlinked.extend(members.iter().cloned());
                    for token in matched {
                        if let Some(out) = mesh.configured.remove(&token) {
                            if let Some(link) = out.link.and_then(|id| mesh.links.get(&id)) {
                                let _ = link.close.send(true);
                            }
                            out.wake.notify_one();
                        }
                    }
                    mesh.found
                        .retain(|r| !members.contains(&r.id));
                    mesh.pins.retain(|id, _| !members.contains(id));
                    let _ = write_json(&dir.join("mesh-pins.json"), &json!(mesh.pins));
                }
                "activate" | "deactivate" => {
                    let active = op == "activate";
                    if active {
                        mesh.inactive.retain(|id| !members.contains(id));
                        mesh.refused.retain(|id| !members.contains(id));
                    } else {
                        mesh.inactive.extend(members.iter().cloned());
                    }
                    for token in matched {
                        let out = mesh.configured.get_mut(&token).unwrap();
                        out.active = active;
                        out.state = if active { "connecting" } else { "inactive" };
                        out.error = None;
                        if !active && let Some(link) = out.link.and_then(|id| mesh.links.get(&id)) {
                            let _ = link.close.send(true);
                        }
                        out.wake.notify_one();
                    }
                }
                _ => {}
            }
            for link in mesh.links.values() {
                if id(&link.peer["id"]).is_some_and(|id| members.contains(id))
                    && (op == "deactivate" || op == "unlink" && link.straight)
                {
                    let _ = link.close.send(true);
                }
            }
            if op == "deactivate" {
                let detail = format!("deactivated on {}", server.name());
                let mesh = &mut server.mesh;
                let members = &members;
                let dead: Vec<_> = mesh
                    .links
                    .iter()
                    .flat_map(|(&link, state)| {
                        state
                            .tunnels
                            .iter()
                            .filter_map(move |(&tunnel, end)| match end {
                                End::Here(_, host) if members.contains(host) => {
                                    Some((link, tunnel))
                                }
                                _ => None,
                            })
                    })
                    .collect();
                for (link, tunnel) in dead {
                    mesh.frame_to(link, tunnel, json!({"op":"close","error":detail}));
                    mesh.close_tunnel(link, tunnel, Some(&detail));
                }
            }
            let _ = server.mesh.save(&dir);
            Self::publish(&mut server);
            Self::changed(&mut server);
        }
        match op {
            "activate" => encode(wire::Activated {
                req: req_of(msg),
                any: Some(changed),
                ..Default::default()
            }),
            "deactivate" => encode(wire::Deactivated {
                req: req_of(msg),
                any: Some(changed),
                ..Default::default()
            }),
            _ => encode(wire::Unlinked {
                req: req_of(msg),
                any: Some(changed),
                ..Default::default()
            }),
        }
    }

    pub async fn join<R, W>(host: Host, input: LineReader<BufReader<R>>, mut writer: W, msg: Value)
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let peer = peer_hello(&msg["host"]);
        let straight = msg["straight"] == true;
        let result = {
            let mut server = host.lock().unwrap();
            let dir = server.dir.clone();
            match peer.as_ref() {
                None => Err("no host given".to_owned()),
                Some(peer) => {
                    let member = peer["id"].as_str().unwrap();
                    if member == server.id() {
                        Err("that's this host".into())
                    } else if server.mesh.inactive.contains(member) {
                        Err(format!("deactivated on {}", server.name()))
                    } else if straight && server.mesh.unlinked.contains(member) {
                        Err(format!("unlinked on {}", server.name()))
                    } else {
                        match server.mesh.pin(&dir, peer) {
                            Ok(true) => Ok(server.hello()),
                            Ok(false) => Err(wrong_key(peer)),
                            Err(issue) => Err(issue.to_string()),
                        }
                    }
                }
            }
        };
        match result {
            Ok(hello) => {
                let joined = encode(wire::Joined {
                    req: req_of(&msg),
                    host: serde_json::from_value(hello).ok(),
                    ..Default::default()
                });
                if send(&mut writer, &joined).await {
                    Self::run_link(host, input, writer, peer.unwrap(), None, straight).await;
                }
            }
            Err(detail) => {
                send(&mut writer, &error(&msg, detail)).await;
            }
        }
    }

    async fn dial(host: Host, token: u64) {
        let mut first = true;
        loop {
            let (places, direct, active, wake, member) = {
                let mut server = host.lock().unwrap();
                if server.stopped {
                    return;
                }
                let mesh = &mut server.mesh;
                let Some(out) = mesh.configured.get(&token) else {
                    return;
                };
                let direct = out.direct;
                let local = server.id().to_owned();
                let mesh = &mut server.mesh;
                let out = &mesh.configured[&token];
                if direct && out.id.as_deref().filter(|m| crate::state::is_id(m)).is_none_or(|m| !mesh.wants(&local, m, Some(token))) {
                    mesh.configured.remove(&token);
                    server.info_dirty = true;
                    Self::changed(&mut server);
                    return;
                }
                let member = out.id.as_deref().filter(|m| crate::state::is_id(m)).map(str::to_owned);
                let places = if direct {
                    member
                        .as_deref()
                        .map(|id| mesh.places(id))
                        .unwrap_or_default()
                } else {
                    vec![out.where_.clone()]
                };
                (places, direct, out.active, out.wake.clone(), member)
            };
            if !active {
                wake.notified().await;
                continue;
            }
            // (straight to a member: what's left of the last try's wait first)
            if direct && std::mem::take(&mut first) {
                let left = {
                    let mut server = host.lock().unwrap();
                    let b = server
                        .mesh
                        .backoffs
                        .entry(member.clone().unwrap_or_default())
                        .or_insert_with(|| {
                            crate::backoff::Backoff::new(crate::backoff::FOUND_RETRY_S)
                        });
                    b.left()
                };
                if left > 0.0 {
                    let _ = timeout(Duration::from_secs_f64(left), wake.notified()).await;
                }
            }
            // (this pass's names: those that didn't resolve skipped; after a network change, only those that failed
            // for it, when others failed otherwise)
            let (skip, only, changes) = {
                let mut server = host.lock().unwrap();
                if direct {
                    let b = server
                        .mesh
                        .backoffs
                        .entry(member.clone().unwrap_or_default())
                        .or_insert_with(|| {
                            crate::backoff::Backoff::new(crate::backoff::FOUND_RETRY_S)
                        });
                    b.named(
                        places
                            .iter()
                            .filter_map(|p| p.dest.clone())
                            .collect(),
                    );
                    (
                        b.skip.clone(),
                        b.only.take().map(|o| (o, b.errors.clone())),
                        b.changes,
                    )
                } else {
                    (BTreeMap::new(), None, 0)
                }
            };
            let (mut detail, mut failed) = (None, Vec::new());
            let (mut net, mut linked_for) = (false, None);
            for place in &places {
                let dest = place.dest.clone().unwrap_or_default();
                let kept = skip.get(&dest).cloned().or_else(|| {
                    only.as_ref()
                        .filter(|(o, _)| !o.contains(&dest))
                        .and_then(|(_, errors)| errors.get(&dest).cloned())
                });
                if let Some((error, reached)) = kept.filter(|_| direct) {
                    net |= crate::backoff::network(&error);
                    failed.push((place.clone(), error.clone(), reached));
                    detail = Some(error);
                    continue;
                }
                let made = Instant::now();
                match Self::dial_once(&host, token, place, direct).await {
                    Ok(()) => break,
                    Err((error, reached)) => {
                        if error.starts_with("the link to ") {
                            // (it was linked, and dropped: mostly the network; said as it is)
                            (failed, net, linked_for) =
                                (vec![], true, Some(made.elapsed().as_secs_f64()));
                            detail = Some(error);
                            break;
                        }
                        net |= crate::backoff::network(&error);
                        if direct
                            && !reached
                            && crate::backoff::unresolved(&error)
                            && dest.ends_with(".local")
                        {
                            // (a .local name, mostly a guess, that didn't resolve on this network: not again till it
                            // changes)
                            let mut server = host.lock().unwrap();
                            if let Some(b) = member
                                .as_deref()
                                .and_then(|m| server.mesh.backoffs.get_mut(m))
                                && b.changes == changes
                            {
                                b.skip.insert(dest.clone(), (error.clone(), false));
                            }
                        }
                        failed.push((place.clone(), error.clone(), reached));
                        let refused =
                            error.starts_with("unlinked on") || error.starts_with("deactivated on");
                        detail = Some(error);
                        if refused || made.elapsed() > Duration::from_secs(60) {
                            break;
                        }
                    }
                }
            }
            if direct && !failed.is_empty() {
                detail = telling(&failed);
            }
            // (refused there: not tried again this run, till it's activated here)
            if direct
                && let Some(member) = member.as_deref()
                && let Some((_, refusal, _)) = failed.iter().find(|(_, e, _)| {
                    e.starts_with("unlinked on") || e.starts_with("deactivated on")
                })
            {
                let mut server = host.lock().unwrap();
                let local = server.id().to_owned();
                let name = server.mesh.name(&local, server.name(), member);
                eprintln!("mesh: no link straight to {name}: {refusal}");
                server.mesh.refused.insert(member.to_owned());
                server.mesh.configured.remove(&token);
                server.info_dirty = true;
                Self::changed(&mut server);
                return;
            }
            let errors: BTreeMap<String, crate::backoff::Failure> = failed
                .iter()
                .map(|(p, e, r)| {
                    (
                        p.dest.clone().unwrap_or_default(),
                        (e.clone(), *r),
                    )
                })
                .collect();
            let wait = {
                let mut server = host.lock().unwrap();
                let Some(out) = server.mesh.configured.get_mut(&token) else {
                    return;
                };
                if !out.active {
                    continue;
                }
                out.state = "dropped";
                let off = detail
                    .as_deref()
                    .is_some_and(|d| d.starts_with("deactivated on"));
                out.error = detail;
                let wait = if direct {
                    let b = server
                        .mesh
                        .backoffs
                        .entry(member.clone().unwrap_or_default())
                        .or_insert_with(|| {
                            crate::backoff::Backoff::new(crate::backoff::FOUND_RETRY_S)
                        });
                    if let Some(held) = linked_for {
                        b.errors.clear();
                        b.held(held);
                    }
                    if only.is_some() && !failed.is_empty() {
                        b.partly(errors)
                    } else {
                        b.failed(net, None, errors)
                    }
                } else {
                    if let Some(held) = linked_for {
                        out.backoff.held(held);
                    }
                    out.backoff
                        .failed(net, off.then_some(crate::backoff::OFF_S), BTreeMap::new())
                };
                server.info_dirty = true;
                Self::changed(&mut server);
                wait
            };
            let _ = timeout(Duration::from_secs_f64(wait), wake.notified()).await;
        }
    }

    /// One try at a place; its failure says whether a host process there answered (and turned it down).
    async fn dial_once(
        host: &Host,
        token: u64,
        place: &Where,
        direct: bool,
    ) -> Result<(), (String, bool)> {
        let mut transport = Transport::open(place).await.map_err(|e| (e, false))?;
        let mut input = LineReader::new(BufReader::new(transport.read));
        let remote = if place.via == WhereVia::Unix { place.path.as_deref() } else { place.dest.as_deref() };
        let remote = remote.unwrap_or_default();
        let hello = json!({"op":"hello","version":constants::VERSION,"client":"host"});
        let hello = async {
            write_line(&mut transport.write, &hello).await.ok()?;
            answer(&mut input, Duration::from_secs(10)).await
        }
        .await;
        let Some(info) = hello.filter(|reply| reply["op"] == "hello") else {
            let detail = format!("{remote} isn't a Baude host");
            return Err((
                transport
                    .ssh
                    .as_mut()
                    .map_or_else(|| detail.clone(), |ssh| ssh.message(remote, &detail)),
                false,
            ));
        };
        Self::joined(host, token, place, direct, transport.write, input, info)
            .await
            .map_err(|e| (e, true))
    }

    /// The rest of dial_once, once a host process there has answered.
    async fn joined(
        host: &Host,
        token: u64,
        place: &Where,
        direct: bool,
        mut write: Box<dyn AsyncWrite + Unpin + Send>,
        mut input: LineReader<BufReader<Box<dyn AsyncRead + Unpin + Send>>>,
        info: Value,
    ) -> Result<(), String> {
        let Some(peer) = peer_hello(&info["server"]) else {
            return Err("it gave no id Baude can use".into());
        };
        let hello = {
            let mut server = host.lock().unwrap();
            let member = peer["id"].as_str().unwrap();
            if member == server.id() {
                return Err("that's this host".into());
            }
            let dir = server.dir.clone();
            if direct
                && !server
                    .mesh
                    .configured
                    .get(&token)
                    .is_some_and(|out| out.id.as_deref() == Some(member))
            {
                return Err(format!(
                    "another host, {}, is there",
                    peer["name"].as_str().unwrap_or_default()
                ));
            }
            if server.mesh.inactive.contains(member) {
                if let Some(out) = server.mesh.configured.get_mut(&token) {
                    out.id = peer["id"].as_str().map(str::to_owned);
                    out.name = peer["name"].as_str().map(str::to_owned);
                    out.active = false;
                    out.state = "inactive";
                    let _ = server.mesh.save(&dir);
                }
                return Ok(());
            }
            server.hello()
        };
        let mut join = json!({"op":"join","req":0,"host":hello});
        if direct {
            join["straight"] = json!(true);
        }
        write_line(&mut write, &join)
            .await
            .map_err(|e| e.to_string())?;
        let joined = answer(&mut input, OPEN).await.unwrap_or(Value::Null);
        let Some(theirs) = peer_hello(&joined["host"])
            .filter(|theirs| joined["op"] == "joined" && theirs["id"] == peer["id"])
        else {
            return Err(text(&joined["error"])
                .unwrap_or("it didn't answer")
                .to_owned());
        };
        {
            let mut server = host.lock().unwrap();
            let dir = server.dir.clone();
            if !server
                .mesh
                .configured
                .get(&token)
                .is_some_and(|out| out.active)
            {
                return Ok(());
            }
            if !server.mesh.pin(&dir, &theirs).map_err(|e| e.to_string())? {
                return Err(wrong_key(&theirs));
            }
            let out = server.mesh.configured.get_mut(&token).unwrap();
            out.where_ = place.clone();
            out.id = peer["id"].as_str().map(str::to_owned);
            out.name = peer["name"].as_str().map(str::to_owned);
            out.error = None;
            out.state = "linked";
            server.mesh.unlinked.remove(peer["id"].as_str().unwrap());
            let _ = server.mesh.save(&dir);
        }
        Self::run_link(host.clone(), input, write, theirs, Some(token), direct).await;
        Err(format!(
            "the link to {} dropped",
            peer["name"].as_str().unwrap_or_default()
        ))
    }

    async fn run_link<R, W>(
        host: Host,
        mut input: LineReader<BufReader<R>>,
        mut writer: W,
        peer: Value,
        configured: Option<u64>,
        straight: bool,
    ) where
        R: AsyncRead + Unpin,
        W: AsyncWrite + Unpin,
    {
        let (send_frames, mut frames) = mpsc::unbounded_channel();
        let (close, mut closed) = watch::channel(false);
        let token = {
            let mut server = host.lock().unwrap();
            let id = peer["id"].as_str().unwrap();
            if server.stopped || server.mesh.inactive.contains(id) {
                return;
            }
            let token = server.token();
            if let Some(out) = configured {
                let Some(out) = server
                    .mesh
                    .configured
                    .get_mut(&out)
                    .filter(|out| out.active)
                else {
                    return;
                };
                out.link = Some(token);
            }
            let others: Vec<_> = server
                .mesh
                .records
                .values()
                .filter(|record| record.id != server.id())
                .cloned()
                .collect();
            let _ = send_frames.send(json!({"op":"mesh","records":others}));
            if straight {
                let names = configured
                    .and_then(|key| server.mesh.configured.get(&key))
                    .and_then(|out| out.where_.dest.as_deref().filter(|d| !d.is_empty()))
                    .into_iter()
                    .chain(
                        [text(&peer["bonjour"]), text(&peer["host"])]
                            .into_iter()
                            .flatten(),
                    )
                    .filter(|name| valid_dest(name) && !name.contains('@'))
                    .take(4)
                    .collect::<Vec<_>>();
                let saved = Found {
                    id: id.to_owned(),
                    name: peer["name"].as_str().map(str::to_owned),
                    seen: now(),
                    names: names.into_iter().map(str::to_owned).collect(),
                };
                server.mesh.found.retain(|r| r.id != id);
                server.mesh.found.push(saved);
                let _ = server.mesh.save(&server.dir);
            }
            server.mesh.links.insert(
                token,
                Link {
                    peer: peer.clone(),
                    send: send_frames,
                    close,
                    seq: 0,
                    tunnels: BTreeMap::new(),
                    straight,
                },
            );
            Self::publish(&mut server);
            Self::changed(&mut server);
            token
        };
        let mut ping = interval(PING);
        let silent = tokio::time::sleep(SILENT);
        tokio::pin!(silent);
        loop {
            tokio::select! {
                _ = closed.changed() => break,
                _ = &mut silent => break,
                _ = ping.tick() => if !send(&mut writer,&json!({"op":"ping"})).await { break; },
                Some(frame) = frames.recv() => if !send(&mut writer, &frame).await { break; },
                frame = input.read() => {
                    let Ok(Some(frame)) = frame else { break };
                    silent.as_mut().reset(tokio::time::Instant::now() + SILENT);
                    Self::frame(&host, token, frame);
                }
            }
        }
        let mut server = host.lock().unwrap();
        if let Some(link) = server.mesh.links.remove(&token) {
            let detail = format!(
                "the link to {} dropped",
                peer["name"].as_str().unwrap_or_default()
            );
            for end in link.tunnels.into_values() {
                server.mesh.end(end, Some(&detail));
            }
            if let Some(out) = configured.and_then(|id| server.mesh.configured.get_mut(&id)) {
                out.link = None;
            }
            Self::publish(&mut server);
            Self::changed(&mut server);
        }
    }

    fn frame(host: &Host, link: u64, frame: Value) {
        let mut server = host.lock().unwrap();
        match frame["op"].as_str() {
            Some("mesh") => {
                Self::learn(&mut server, link, &frame["records"]);
                return;
            }
            Some("open") => {
                Self::open(host, &mut server, link, frame);
                return;
            }
            Some("opened" | "data" | "close") => {}
            _ => return,
        }
        let Some(tunnel) = Tunnel::from_frame(&frame) else {
            return;
        };
        let mesh = &mut server.mesh;
        if frame["op"] == "close" {
            mesh.close_tunnel(link, tunnel, frame["error"].as_str());
        } else if let Some(end) = mesh
            .links
            .get(&link)
            .and_then(|link| link.tunnels.get(&tunnel))
        {
            match end {
                End::Here(tx, _) => {
                    let _ = tx.send(frame);
                }
                End::Passed(other, id) => {
                    let msg = if frame["op"] == "data" {
                        json!({"op":"data","msg":frame["msg"]})
                    } else {
                        json!({"op":"opened"})
                    };
                    mesh.frame_to(*other, *id, msg);
                }
            }
        }
    }

    fn learn(server: &mut Server, link: u64, records: &Value) {
        let local = server.id().to_owned();
        let mut fresh = Vec::new();
        let mut republish = false;
        for raw in records.as_array().into_iter().flatten() {
            let Some(member) = id(&raw["id"]) else {
                continue;
            };
            let Some(seq) = raw["seq"]
                .as_number()
                .and_then(|seq| seq.as_str().parse::<u128>().ok())
            else {
                continue;
            };
            let Some(mut info) = peer_hello(&raw["info"]).filter(|info| info["id"] == member)
            else {
                continue;
            };
            if member == local {
                if seq > server.mesh.seq {
                    server.mesh.seq = seq;
                    republish = true;
                }
                continue;
            }
            if server
                .mesh
                .records
                .get(member)
                .is_some_and(|r| seq_of(&r.seq) >= seq)
            {
                continue;
            }
            for field in ["providers", "deciders", "heads"] {
                info[field] = json!(
                    raw["info"][field]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .take(32)
                        .collect::<Vec<_>>()
                );
            }
            info["commit"] = json!(mesh_commit(&raw["info"]["commit"]));
            info["made"] = json!(raw["info"]["made"].as_u64().filter(|n| *n > 0));
            let peers: BTreeSet<String> = raw["links"]
                .as_array()
                .into_iter()
                .flatten()
                .take(256)
                .filter_map(id)
                .map(str::to_owned)
                .collect();
            let _ = server.mesh.pin(&server.dir, &info);
            // (another member's info, as cleaned above from what it sent: the wire's MemberInfo)
            let Some(info) = member_info(&info) else {
                continue;
            };
            let record = Record { id: member.to_owned(), seq: seq_said(seq), info, links: peers.into_iter().collect() };
            server
                .mesh
                .records
                .insert(member.to_owned(), record.clone());
            fresh.push(record);
        }
        if republish {
            Self::publish(server);
        }
        if !fresh.is_empty() {
            for (&token, out) in &server.mesh.links {
                if token != link && server.mesh.links[&link].peer["id"] != out.peer["id"] {
                    let _ = out.send.send(json!({"op":"mesh","records":fresh}));
                }
            }
            server.mesh.expire(&local);
            server.info_dirty = true;
            Self::changed(server);
        }
    }

    fn frame_to(&self, link: u64, tunnel: Tunnel, frame: Value) {
        if let Some(link) = self.links.get(&link) {
            let _ = link.send.send(tunnel.frame(frame));
        }
    }

    fn tunnel(&mut self, link: u64, end: End) -> Option<Tunnel> {
        let link = self.links.get_mut(&link)?;
        link.seq += 1;
        let tunnel = Tunnel {
            outgoing: true,
            serial: link.seq,
        };
        link.tunnels.insert(tunnel, end);
        Some(tunnel)
    }

    fn close_tunnel(&mut self, link: u64, tunnel: Tunnel, error: Option<&str>) {
        if let Some(end) = self
            .links
            .get_mut(&link)
            .and_then(|link| link.tunnels.remove(&tunnel))
        {
            self.end(end, error);
        }
    }

    fn end(&mut self, end: End, error: Option<&str>) {
        let mut close = json!({"op":"close"});
        if let Some(error) = error {
            close["error"] = json!(error);
        }
        match end {
            End::Here(tx, _) => {
                let _ = tx.send(close);
            }
            End::Passed(link, tunnel) => {
                self.frame_to(link, tunnel, close);
                if let Some(link) = self.links.get_mut(&link) {
                    link.tunnels.remove(&tunnel);
                }
            }
        }
    }

    fn forget_local(&mut self, link: u64, tunnel: Tunnel) {
        if self
            .links
            .get_mut(&link)
            .and_then(|link| link.tunnels.remove(&tunnel))
            .is_some()
        {
            self.frame_to(link, tunnel, json!({"op":"close"}));
        }
    }

    fn open(host: &Host, server: &mut Server, link: u64, mut frame: Value) {
        let Some(tunnel) = Tunnel::from_frame(&frame).filter(|t| !t.outgoing) else {
            return;
        };
        let local = server.id().to_owned();
        let name = server.name().to_owned();
        let mesh = &mut server.mesh;
        let member_name = |member| mesh.name(&local, &name, member);
        let Some(to) = id(&frame["to"]) else {
            mesh.frame_to(
                link,
                tunnel,
                json!({"op":"close","error":format!("{name} has no way to None")}),
            );
            return;
        };
        if to == local {
            let origin = if id(&frame["from"]).is_some_and(|from| mesh.inactive.contains(from)) {
                Err(format!("deactivated on {name}"))
            } else {
                mesh.opener(&local, &frame)
                    .ok_or_else(|| "not signed by the member it says it's from".into())
            };
            let origin = match origin {
                Ok(origin) => origin,
                Err(detail) => {
                    mesh.frame_to(link, tunnel, json!({"op":"close","error":detail}));
                    return;
                }
            };
            let (mine, theirs) = tokio::io::duplex(64 * 1024);
            let (input, output) = tokio::io::split(theirs);
            let (tx, rx) = mpsc::unbounded_channel();
            mesh.links
                .get_mut(&link)
                .unwrap()
                .tunnels
                .insert(tunnel, End::Here(tx, origin.member.clone()));
            mesh.frame_to(link, tunnel, json!({"op":"opened"}));
            tokio::spawn(serve_channel(host.clone(), input, output, Some(origin)));
            let (input, output) = tokio::io::split(mine);
            let host = host.clone();
            tokio::spawn(async move {
                pump(
                    &host,
                    link,
                    tunnel,
                    LineReader::new(BufReader::new(input)),
                    output,
                    rx,
                )
                .await;
            });
            return;
        }
        let ttl = frame["ttl"].as_u64().unwrap_or(0);
        let next = mesh
            .routes(&local)
            .get(to)
            .map(|(_, token)| *token)
            .filter(|next| *next != link && ttl > 1);
        let Some(next) = next else {
            mesh.frame_to(
                link,
                tunnel,
                json!({"op":"close","error":format!("{name} has no way to {}",member_name(to))}),
            );
            return;
        };
        let Some(remote) = mesh.tunnel(next, End::Passed(link, tunnel)) else {
            return;
        };
        mesh.links
            .get_mut(&link)
            .unwrap()
            .tunnels
            .insert(tunnel, End::Passed(next, remote));
        frame.as_object_mut().unwrap().shift_remove("r");
        frame["ttl"] = json!(ttl - 1);
        mesh.frame_to(next, remote, frame);
    }

    fn opener(&mut self, local: &str, frame: &Value) -> Option<Origin> {
        let member = id(&frame["from"])?;
        let key = self.pins.get(member);
        let unverified = || Origin {
            member: member.to_owned(),
            verified: false,
            sender: clean_sender(&frame["sender"]),
        };
        if frame["signed"].is_null() && frame["sig"].is_null() {
            return key.is_none().then(unverified);
        }
        let signed = frame["signed"].as_str()?;
        let sig = STANDARD.decode(frame["sig"].as_str()?).ok()?;
        let body: Value = serde_json::from_str(signed).ok()?;
        if body["from"] != member || body["to"] != local {
            return None;
        }
        let Some(key) = key else {
            return Some(unverified());
        };
        let at = body["time"].as_i64()?;
        let nonce = body["nonce"]
            .as_str()
            .filter(|n| (16..=64).contains(&n.chars().count()))?;
        let now = now();
        if (now - at as f64).abs() > constants::SIGNED_S as f64 || self.nonces.contains_key(nonce) {
            return None;
        }
        UnparsedPublicKey::new(&ED25519, STANDARD.decode(key).ok()?)
            .verify(signed.as_bytes(), &sig)
            .ok()?;
        self.nonces
            .retain(|_, when| now - *when <= constants::SIGNED_S as f64);
        self.nonces.insert(nonce.to_owned(), now);
        Some(Origin {
            member: member.to_owned(),
            verified: true,
            sender: clean_sender(&body["sender"]),
        })
    }

    /// A tunnel opened from here to member to (its open frame sent, signed): (link, tunnel, its frames, to's name), or
    /// why there's none.
    fn open_tunnel(
        server: &mut Server,
        to: Option<&str>,
        sender: Value,
    ) -> Result<(u64, Tunnel, mpsc::UnboundedReceiver<Value>, String), String> {
        let local = server.id().to_owned();
        let name = server.name().to_owned();
        let mesh = &mut server.mesh;
        match to {
            None => Err("no such host".to_owned()),
            Some(to) if to == local => Err("that's this host".to_owned()),
            Some(to) if mesh.inactive.contains(to) => Err(format!(
                "{} is deactivated here",
                mesh.name(&local, &name, to)
            )),
            Some(to) => {
                let label = mesh.name(&local, &name, to);
                let Some(&(_, link)) = mesh.routes(&local).get(to) else {
                    return Err(format!("{label} isn't in the mesh now"));
                };
                let (tx, rx) = mpsc::unbounded_channel();
                let tunnel = mesh
                    .tunnel(link, End::Here(tx, to.to_owned()))
                    .expect("live link");
                let mut body = json!({"to":to,"from":local,"time":now() as i64,"nonce":new_id().replace('-', "")});
                let mut frame = json!({"op":"open","to":to,"from":local,"ttl":constants::TTL});
                if sender.is_object() {
                    body["sender"] = sender.clone();
                    frame["sender"] = sender;
                }
                let signed = body.to_string();
                frame["sig"] = json!(STANDARD.encode(mesh.key.sign(signed.as_bytes()).as_ref()));
                frame["signed"] = json!(signed);
                mesh.frame_to(link, tunnel, frame);
                Ok((link, tunnel, rx, label))
            }
        }
    }

    /// Requests to member to's host, sent in turn on one tunnel past hello, as Python's mesh.channel and
    /// Shared._ask_all have it: their answers in order (an error answer's text as Err in its place); Err if it can't
    /// be reached, or the tunnel's lost before they're answered.
    pub(crate) async fn ask_all(
        host: &Host,
        to: &str,
        msgs: &[Value],
        wait: Duration,
    ) -> Result<Vec<Result<Value, String>>, String> {
        let (link, tunnel, mut rx, label) = {
            let mut server = host.lock().unwrap();
            Self::open_tunnel(&mut server, Some(to), Value::Null)?
        };
        let result = async {
            match timeout(OPEN, rx.recv()).await {
                Ok(Some(frame)) if frame["op"] == "opened" => {}
                answer => {
                    let frame = answer.ok().flatten().unwrap_or(Value::Null);
                    return Err(text(&frame["error"])
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("{label} didn't answer")));
                }
            }
            let hello = json!({"op":"hello","client":"tool","version":constants::VERSION});
            let asked: Vec<Value> = std::iter::once(hello)
                .chain(msgs.iter().enumerate().map(|(n, msg)| {
                    let mut msg = msg.clone();
                    msg["req"] = json!(n + 1);
                    msg
                }))
                .collect();
            let mut out = Vec::new();
            for (n, msg) in asked.into_iter().enumerate() {
                host.lock()
                    .unwrap()
                    .mesh
                    .frame_to(link, tunnel, json!({"op":"data","msg":msg}));
                let got = loop {
                    let frame = match timeout(wait.max(Duration::from_secs(10)), rx.recv()).await {
                        Ok(Some(frame)) => frame,
                        _ => {
                            return Err(
                                "lost the connection to its host before it answered".to_owned()
                            );
                        }
                    };
                    if frame["op"] == "close" {
                        return Err("lost the connection to its host before it answered".to_owned());
                    }
                    let got = &frame["msg"];
                    if frame["op"] == "data"
                        && (n == 0 && got["op"] == "hello" || n > 0 && got["req"] == json!(n))
                    {
                        break got.clone();
                    }
                };
                if n > 0 {
                    out.push(if got["op"] == "error" {
                        Err(text(&got["error"]).unwrap_or("refused").to_owned())
                    } else {
                        Ok(got)
                    });
                }
            }
            Ok(out)
        }
        .await;
        host.lock().unwrap().mesh.forget_local(link, tunnel);
        result
    }

    pub async fn relay<R, W>(host: Host, input: LineReader<BufReader<R>>, mut writer: W, msg: Value)
    where
        R: AsyncRead + Unpin,
        W: AsyncWrite + Unpin,
    {
        let destination = {
            let mut server = host.lock().unwrap();
            let sender = relay_sender(&server, &msg);
            Self::open_tunnel(&mut server, id(&msg["to"]), sender)
        };
        let (link, tunnel, mut rx, label) = match destination {
            Ok(dest) => dest,
            Err(detail) => {
                send(&mut writer, &error(&msg, detail)).await;
                return;
            }
        };
        match timeout(OPEN, rx.recv()).await {
            Ok(Some(frame)) if frame["op"] == "opened" => {
                let relayed = encode(wire::Relayed {
                    req: req_of(&msg),
                    to: msg["to"].as_str().map(str::to_owned),
                    ..Default::default()
                });
                if send(&mut writer, &relayed).await {
                    pump(&host, link, tunnel, input, writer, rx).await;
                    return;
                }
            }
            answer => {
                let frame = answer.ok().flatten().unwrap_or(Value::Null);
                let detail = text(&frame["error"])
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("{label} didn't answer"));
                send(&mut writer, &error(&msg, detail)).await;
            }
        }
        host.lock().unwrap().mesh.forget_local(link, tunnel);
    }
}

async fn pump<R, W>(
    host: &Host,
    link: u64,
    tunnel: Tunnel,
    mut input: LineReader<BufReader<R>>,
    mut writer: W,
    mut rx: mpsc::UnboundedReceiver<Value>,
) where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    loop {
        tokio::select! {
            frame = rx.recv() => {
                match frame {
                    Some(frame) if frame["op"] == "data" && frame["msg"].is_object() => {
                        if !send(&mut writer, &frame["msg"]).await { break; }
                    }
                    Some(frame) if frame["op"] == "close" => break,
                    Some(_) => {},
                    None => break,
                }
            }
            msg = input.read() => {
                let Ok(Some(msg)) = msg else { break };
                host.lock().unwrap().mesh.frame_to(link, tunnel, json!({"op":"data","msg":msg}));
            }
        }
    }
    host.lock().unwrap().mesh.forget_local(link, tunnel);
}

pub(crate) fn relay_sender(server: &Server, msg: &Value) -> Value {
    let source = id(&msg["as"]).and_then(|id| server.sessions.get(id));
    if msg["as_meta"] == true || (text(&msg["as"]).is_none() && text(&msg["as_agent"]).is_some()) {
        return clean_sender(
            &json!({"kind":"chat","name":if msg["as_meta"] == true { "Meta" } else { msg["as_agent"].as_str().unwrap() },
            "host":server.id(),"host_name":server.name()}),
        );
    }
    if let Some(source) = source {
        let bot = source.meta.bot_name().filter(|n| !n.is_empty());
        return clean_sender(&json!({"kind":if bot.is_some() {"bot"} else {"chat"},
            "name":bot.map(str::to_owned).or_else(|| source.title()),
            "host":server.id(),"host_name":server.name(),"session":source.session_id()}));
    }
    Value::Null
}

pub(crate) fn clean_sender(value: &Value) -> Value {
    if !value.is_object() {
        return Value::Null;
    }
    let mut clean = json!({});
    for field in [
        "name",
        "host",
        "host_name",
        "session",
        "bot",
        "task",
        "task_name",
        "run",
    ] {
        if let Some(value) = text(&value[field]).filter(|v| !v.trim().is_empty()) {
            clean[field] = json!(crate::state::tidy(value, 120));
        }
    }
    if matches!(
        value["over"].as_str(),
        Some("finished" | "stopped" | "failed")
    ) {
        clean["over"] = value["over"].clone();
    }
    clean["kind"] = if matches!(
        value["kind"].as_str(),
        Some("bot" | "chat" | "subagent" | "host")
    ) {
        value["kind"].clone()
    } else {
        json!("host")
    };
    clean
}

fn peer_hello(value: &Value) -> Option<Value> {
    let member = id(&value["id"])?;
    let mut hello = json!({
        "id":member,"name":text(&value["name"]).map(|name|shorten(name,64)).unwrap_or_else(||shorten(member,8)),
        "group":shorten(value["group"].as_str().unwrap_or_default(),64),
        "host":shorten(value["host"].as_str().unwrap_or_default(),255),
        "version":if value["version"].is_i64() || value["version"].is_u64() {value["version"].clone()} else {json!(0)}
    });
    if let Some(name) = value["bonjour"].as_str() {
        hello["bonjour"] = json!(shorten(name, 255));
    }
    if value["dial"] == false {
        hello["dial"] = json!(false);
    }
    if let Some(key) = valid_key(&value["key"]) {
        hello["key"] = json!(key);
    }
    Some(hello)
}

fn valid_key(value: &Value) -> Option<&str> {
    let key = value.as_str()?;
    (key.len() == 44 && STANDARD.decode(key).ok()?.len() == 32).then_some(key)
}

fn wrong_key(peer: &Value) -> String {
    format!(
        "{} has another key than the one it was first linked with: unlink it to link it again",
        peer["name"].as_str().unwrap_or_default()
    )
}

pub(crate) fn valid_dest(dest: &str) -> bool {
    !dest.is_empty()
        && !dest.starts_with('-')
        && dest
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.@%:[]+-".contains(&c))
}

/// Whether where is a place a link can be made to from here: a socket's path, or an ssh destination.
fn dialable(where_: &Where) -> bool {
    match where_.via {
        WhereVia::Unix => where_.path.is_some(),
        WhereVia::Ssh => where_.dest.as_deref().is_some_and(valid_dest),
        _ => false,
    }
}

async fn answer<R: AsyncRead + Unpin>(
    input: &mut LineReader<BufReader<R>>,
    wait: Duration,
) -> Option<Value> {
    timeout(wait, async {
        while let Ok(Some(frame)) = input.read().await {
            if frame["op"] != "ping" {
                return Some(frame);
            }
        }
        None
    })
    .await
    .ok()
    .flatten()
}

struct Ssh {
    _child: Child,
    messages: Arc<std::sync::Mutex<VecDeque<String>>>,
}

/// ssh's own prefix to what it says (ssh: connect to host … port 22: ), left out of a failure said with its name.
static SSH_SAID: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"^(?:ssh: )?(?:connect to host \S+ port \d+: )?").unwrap()
});

use crate::backoff::unresolved;

/// Where a host process is, as people say it: user@host, through the mesh, or local (Python's wire.said_where).
pub(crate) fn said_where(place: &Where) -> String {
    match place.via {
        WhereVia::Mesh => say("senders.through_mesh", &[]),
        WhereVia::Ssh => place.dest.clone().unwrap_or_default(),
        _ => say("senders.local", &[]),
    }
}

/// Of a pass's failures ((place, error, reached), in the order tried; reached: a host process answered, and turned
/// it down), the error that says most of why there's no link: a host's own word; else a name that resolved and
/// answered (refused, keys, timed out); else that none resolved. Said with the name it was (Python's mesh.telling).
fn telling(failed: &[(Where, String, bool)]) -> Option<String> {
    if failed.is_empty() {
        return None;
    }
    if failed
        .iter()
        .all(|(_, e, reached)| unresolved(e) && !reached)
    {
        let names: Vec<String> = failed.iter().map(|(w, _, _)| said_where(w)).collect();
        return Some(say_with(
            "host_status.none_resolved",
            &[("names", (names.join(", ")).into())],
        ));
    }
    let (place, error, reached) = failed
        .iter()
        .find(|f| f.2)
        .or_else(|| failed.iter().find(|f| !unresolved(&f.1)))?;
    if *reached {
        return Some(error.clone());
    }
    let said = said_where(place);
    if error.to_lowercase().contains("port 22: connection refused") {
        return Some(say_with(
            "host_status.remote_login_off",
            &[("where", said.into())],
        ));
    }
    Some(say_with(
        "host_status.failed_at",
        &[
            ("where", said.into()),
            (
                "why",
                (SSH_SAID.replace(error.trim(), "").into_owned()).into(),
            ),
        ],
    ))
}

impl Ssh {
    fn message(&self, dest: &str, fallback: &str) -> String {
        let messages = self.messages.lock().unwrap();
        if messages
            .iter()
            .any(|s| s.contains("No such file or directory") || s.contains("not found"))
        {
            return format!("Baude's commands aren't installed on {dest}");
        }
        if messages.is_empty() {
            fallback.to_owned()
        } else {
            messages.iter().cloned().collect::<Vec<_>>().join("; ")
        }
    }
}

pub(crate) struct Transport {
    pub(crate) read: Box<dyn AsyncRead + Unpin + Send>,
    pub(crate) write: Box<dyn AsyncWrite + Unpin + Send>,
    ssh: Option<Ssh>,
}

impl Transport {
    pub(crate) async fn open(place: &Where) -> Result<Self, String> {
        if let Some(path) = place.path.as_deref().filter(|_| place.via == WhereVia::Unix) {
            own_socket(Path::new(path)).map_err(|e| e.to_string())?;
            let stream = crate::platform::connect_local(Path::new(path))
                .await
                .map_err(|e| crate::state::os_text(&e, None))?;
            let (r, w) = crate::platform::split_client(stream);
            return Ok(Self {
                read: Box::new(r),
                write: Box::new(w),
                ssh: None,
            });
        }
        let dest = place
            .dest
            .as_deref()
            .filter(|dest| valid_dest(dest))
            .ok_or_else(|| "nowhere ssh can go".to_owned())?;
        let exe = env::var_os("BAUDE_SSH")
            .filter(|exe| !exe.is_empty())
            .unwrap_or_else(|| "ssh".into());
        let mut ssh = Command::new(exe);
        ssh.args([
            "-T",
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=10",
            "-o",
            "ServerAliveInterval=15",
            "-o",
            "ServerAliveCountMax=3",
        ]);
        if let Some(control) = control_path(dest) {
            ssh.args(["-o", "ControlMaster=auto", "-o"])
                .arg(format!("ControlPath={}", control.display()))
                .args(["-o", "ControlPersist=60"]);
        } else {
            ssh.args(["-o", "ControlMaster=no", "-o", "ControlPath=none"]);
        }
        if place.strict == Some(true) {
            ssh.args(["-o", "StrictHostKeyChecking=yes"]);
        }
        ssh.args(["--", dest, &format!("{} connect", constants::HOST_COMMAND)])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = ssh.spawn().map_err(|e| e.to_string())?;
        let mut stderr = BufReader::new(child.stderr.take().unwrap()).lines();
        let messages = Arc::new(std::sync::Mutex::new(VecDeque::<String>::new()));
        let said = messages.clone();
        tokio::spawn(async move {
            while let Ok(Some(line)) = stderr.next_line().await {
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                let mut said = said.lock().unwrap();
                if said.len() >= 3 {
                    said.pop_front();
                }
                said.push_back(line.to_owned());
            }
        });
        Ok(Self {
            read: Box::new(child.stdout.take().unwrap()),
            write: Box::new(child.stdin.take().unwrap()),
            ssh: Some(Ssh {
                _child: child,
                messages,
            }),
        })
    }
}

#[cfg(unix)]
fn control_path(dest: &str) -> Option<PathBuf> {
    use crate::state::{own_dir, runtime_dir, uid};
    let name = format!(
        "c-{}",
        &sha1_smol::Sha1::from(dest).digest().to_string()[..12]
    );
    [
        runtime_dir(),
        PathBuf::from(format!("/tmp/baude-{}", uid())),
    ]
    .into_iter()
    .find_map(|dir| {
        let path = dir.join(&name);
        (path.as_os_str().len() + 17 < 104 && own_dir(&dir).is_ok()).then_some(path)
    })
}

#[cfg(not(unix))]
fn control_path(_dest: &str) -> Option<PathBuf> {
    // OpenSSH on Windows doesn't support ControlMaster Unix sockets.
    None
}

#[cfg(test)]
mod kept_tests {
    use super::*;

    /// This machine's links.json reads as typed links, and what's kept of them is what it said.
    #[test]
    fn kept_links_load_and_save_what_they_said() {
        let Some(home) = std::env::var_os("HOME") else {
            return;
        };
        let Ok(text) = fs::read(Path::new(&home).join(".local/share/baude/server/links.json")) else {
            return;
        };
        let was: Value = serde_json::from_slice(&text).unwrap();
        let file: LinksFile = serde_json::from_value(was.clone()).unwrap();
        let links: Vec<KeptLink> =
            file.links.iter().map(|l| serde_json::from_value(l.clone()).unwrap()).collect();
        assert_eq!(json!(links), was["links"]);
        assert_eq!(json!(file.found).as_array().map(Vec::len), was["found"].as_array().map(Vec::len));
        assert!(links.iter().all(|l| dialable(&l.where_)));
    }
}
