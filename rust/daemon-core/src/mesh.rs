use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    env, fs, io,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use baude_wire::text::is_ssh_dest;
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
    time::timeout,
};

use crate::{
    access::Level,
    meshlink::{LinkOut, SILENT, read_within},
    server::{
        Host, Origin, PING, Server, behind, send, serve_channel,
    },
    state::{
        encode, new_id, now, output, own_socket, shorten, timestamp,
        write_json, write_strict,
    },
    tunnels::{End, Frame, Msg, Told, Tunnel, Tunnels, goes},
    wording::{say, say_with},
};

const OPEN: Duration = Duration::from_secs(constants::OPEN_S as u64);
/// A member linked to straight before: remembered, and tried, till it's been out of reach this long.
const KEEP_FOUND_S: f64 = 7.0 * 86_400.0;
/// A member that's gone this lately is waited for: its link is most often made again in seconds.
const JUST_LOST: Duration = Duration::from_secs(45);
/// How long what's asked of a member waits for a way there to come back.
const HOLD: Duration = Duration::from_secs(15);
/// How long one way's given to answer, when there's another.
const TRY_ANOTHER: Duration = Duration::from_secs(6);
/// A link heard from within this is one to go by, rather than one gone quiet (two pings missed).
const LIVELY: Duration = Duration::from_secs(2 * constants::PING_S as u64 + 1);
/// A link asked (Mesh::ask) as this machine's network changes is given this long to be heard from: one that's there
/// answers at once, and has a ping of its own due within it.
const ANSWERS: Duration = Duration::from_secs(constants::PING_S as u64 + 1);
/// A link that's held this long says the network's back, for the others.
const HOLDS: Duration = Duration::from_secs(3);
/// A try at a link begun this lately goes on when there's news of the network: it's as good as a new one.
const FRESH: Duration = Duration::from_secs(2);
/// The operator a chat's tools act for where who started it has none: an id nobody's key makes, so no host lets it do
/// anything.
const NOBODY: &str = "00000000-0000-0000-0000-000000000000";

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
    /// A host on a state folder of its own (a sandbox's `--state`, without `--mesh`): in no mesh. Its saved links
    /// aren't dialed, it links to nothing and no member joins it, so a test host never joins the real mesh.
    pub isolated: bool,
    /// Where this host takes links straight from other members (tailnet.rs), as its record says.
    pub(crate) addresses: Vec<String>,
    /// The tunnels over the links, with state of their own.
    pub tunnels: Arc<Tunnels>,
    started: Instant,
    /// When each pinned member was last reached (mesh-seen.json): a pin unseen for KEEP_FOUND_S is let go of.
    seen: BTreeMap<String, f64>,
    /// The last number given to a link, or to one to be made (configured).
    last: u64,
    /// What this host is, settled as it starts.
    me: Arc<Me>,
    own: Own,
    endpoints_told: Option<crate::meshfile::EndpointsFile>,
}

/// The mesh, its state its own: linking to a member, its records, a tunnel's opening and what's asked of the mesh need
/// no lock of the host's (BaudeInternal#618). It's never held while the host's is taken; the host's may be held as it's
/// taken.
pub(crate) struct Meshed(Mutex<Mesh>);

impl Meshed {
    pub(crate) fn new(mesh: Mesh, me: Me) -> Self {
        Self(Mutex::new(Mesh { me: Arc::new(me), ..mesh }))
    }

    pub(crate) fn state(&self) -> MutexGuard<'_, Mesh> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What this host is, as the mesh needs it: settled as it starts.
#[derive(Default)]
pub(crate) struct Me {
    pub id: String,
    pub name: String,
    pub group: Option<String>,
    pub host: String,
    pub commit: Option<String>,
    pub made: Option<i64>,
    pub dir: PathBuf,
    pub checkout: PathBuf,
    /// Its socket: where the proxy for other members' models asks it.
    pub socket: PathBuf,
    /// mesh-endpoints.json, beside the socket: what runs here is told of the mesh's endpoints, written the first time
    /// the mesh changes and again only if what it says does.
    pub endpoints: PathBuf,
    pub info_dirty: Arc<crate::flag::Flag>,
    pub stopped: Arc<crate::flag::Flag>,
    /// Who each member acts for (its own state).
    pub operators: Arc<crate::operators::Operators>,
}

/// What this host says of itself in its record that changes as it runs: each part set by whoever keeps it (Mesh::say).
#[derive(Default)]
pub(crate) struct Own {
    pub providers: Vec<wire::Provider>,
    pub deciders: Vec<wire::Decider>,
    pub heads: Vec<wire::Head>,
}

/// Who a chat's tools act for on another host, and the most they may do there.
struct Acts {
    /// (None: this machine's own operator)
    acting: Option<String>,
    most: Option<Level>,
}

impl Acts {
    /// None: as this machine itself.
    fn of(server: &Server, origin: &Origin) -> Option<Self> {
        // (a chat's from a machine with no operator that may do it all here: as it may on this machine, so with this
        // machine's name elsewhere. Else a machine of the owner's not yet said to be theirs has no mesh)
        if origin.chat && origin.acting.is_none() && server.access.level(Some(origin)) == Level::HostWrite {
            return None;
        }
        // (a chat's of somebody with no operator: nobody that a host elsewhere knows)
        let acting = (!origin.ours).then(|| server.access.who(origin).unwrap_or(NOBODY).to_owned());
        Some(Self { acting, most: origin.most })
    }
}

struct Link {
    /// The member at its other end, as its hello said itself.
    peer: wire::HostHello,
    out: Arc<LinkOut>,
    close: watch::Sender<bool>,
    straight: bool,
}

/// A frame as a link reads it: the mesh's records, a tunnel's open, or what a tunnel's end is told.
enum FrameIn {
    Mesh(Vec<RecordGiven>),
    Open(Box<wire::Open>),
    Tunnel(Tunnel, Told),
}

impl FrameIn {
    /// A line read off a link (any of the frames, till its op says which), as the frame its op says it is (None: one
    /// this version doesn't take).
    /// (a line as another host sent it, any JSON: read here)
    fn read(line: &Value) -> Option<FrameIn> {
        #[derive(Deserialize)]
        struct Op {
            #[serde(default, deserialize_with = "crate::given::string")]
            op: Option<String>,
        }
        let op = Op::deserialize(line).ok()?.op?;
        Some(match op.as_str() {
            "mesh" => {
                #[derive(Deserialize)]
                struct Records {
                    #[serde(default, deserialize_with = "crate::given::each")]
                    records: Vec<RecordGiven>,
                }
                FrameIn::Mesh(Records::deserialize(line).ok()?.records)
            }
            "open" => FrameIn::Open(Box::new(wire::Open::deserialize(line).ok()?)),
            "opened" => {
                let f = wire::Opened::deserialize(line).ok()?;
                FrameIn::Tunnel(Tunnel::of(f.t.as_ref(), f.r.as_ref())?, Told::Opened)
            }
            "data" => {
                let f = wire::Data::deserialize(line).ok()?;
                FrameIn::Tunnel(Tunnel::of(f.t.as_ref(), f.r.as_ref())?, Told::Data(f.msg.unwrap_or_default()))
            }
            "close" => {
                let f = wire::Close::deserialize(line).ok()?;
                FrameIn::Tunnel(Tunnel::of(f.t.as_ref(), f.r.as_ref())?, Told::Close(f.error))
            }
            _ => return None,
        })
    }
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

/// The mesh's records, as a frame.
fn records_frame(records: Vec<Record>) -> Frame {
    Frame::Mesh(wire::MeshFrame { records: Some(records.into_iter().map(Record::wire).collect()), ..Default::default() })
}

impl Record {
    fn wire(self) -> wire::Record {
        wire::Record { id: self.id, seq: self.seq, info: Some(self.info), links: Some(self.links) }
    }
}

/// A record as another member passes it on, read leniently: what's wrong with one is left out, not the frame.
#[derive(Default, Deserialize)]
#[serde(default)]
struct RecordGiven {
    #[serde(deserialize_with = "crate::given::string")]
    id: Option<String>,
    seq: Option<serde_json::Number>,
    #[serde(deserialize_with = "crate::given::lenient")]
    info: InfoGiven,
    #[serde(deserialize_with = "crate::given::every")]
    links: Vec<crate::given::Scalar>,
}

/// What a member says of itself, as given: its hello, and its providers, deciders and heads (each read alone).
#[derive(Default, Deserialize)]
#[serde(default)]
struct InfoGiven {
    #[serde(flatten)]
    hello: HelloGiven,
    #[serde(deserialize_with = "crate::given::each")]
    providers: Vec<wire::Provider>,
    #[serde(deserialize_with = "crate::given::each")]
    deciders: Vec<wire::Decider>,
    #[serde(deserialize_with = "crate::given::each")]
    heads: Vec<wire::Head>,
    #[serde(deserialize_with = "crate::given::string")]
    commit: Option<String>,
    made: Option<serde_json::Number>,
}

/// A host's hello as another gives it, read leniently (peer_hello cleans it).
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub(crate) struct HelloGiven {
    #[serde(deserialize_with = "crate::given::string")]
    id: Option<String>,
    #[serde(deserialize_with = "crate::given::string")]
    name: Option<String>,
    #[serde(deserialize_with = "crate::given::string")]
    group: Option<String>,
    #[serde(deserialize_with = "crate::given::string")]
    host: Option<String>,
    version: Option<crate::given::Scalar>,
    #[serde(deserialize_with = "crate::given::string")]
    bonjour: Option<String>,
    dial: Option<crate::given::Scalar>,
    #[serde(deserialize_with = "crate::given::string")]
    key: Option<String>,
    #[serde(deserialize_with = "crate::given::each")]
    addresses: Vec<String>,
    parts: Option<crate::given::Scalar>,
    acts: Option<crate::given::Scalar>,
    /// Its operator's card (checked by operators::take before it says anything).
    #[serde(deserialize_with = "crate::given::lenient")]
    operator: Option<wire::OperatorCard>,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    addresses: Vec<String>,
}

/// Where a link's tried: a place the wire names (ssh's, a socket), or a member's own address (tailnet.rs).
#[derive(Clone, Debug, PartialEq)]
enum Place {
    At(Where),
    Direct(std::net::SocketAddr),
}

impl Place {
    /// What its failures are kept by: ssh's destination, or the address.
    fn key(&self) -> String {
        match self {
            Place::At(place) => place.dest.clone().unwrap_or_default(),
            Place::Direct(at) => at.to_string(),
        }
    }
}

/// links.json: the links made from here, the members switched off or unlinked here, and those found.
#[derive(Default, Deserialize)]
struct LinksFile {
    #[serde(default, deserialize_with = "crate::given::each")]
    links: Vec<KeptLink>,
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
    /// Told when this machine's network changes in the middle of a try: it's begun anew.
    anew: Arc<Notify>,
    /// It's being tried now, not waiting to be.
    trying: bool,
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
            anew: Arc::default(),
            trying: false,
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
    pub fn load(dir: &Path, isolated: bool) -> io::Result<Self> {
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
        let pins: BTreeMap<String, String> = crate::state::read_kept::<BTreeMap<String, crate::given::Lenient<String>>>(&dir.join("mesh-pins.json"))
            .unwrap_or_default()
            .into_iter()
            .filter(|(member, _)| crate::state::is_id(member))
            .filter_map(|(member, key)| Some((member, valid_key(&key.0)?.to_owned())))
            .collect();
        // (a pin with no time yet counts as seen now: kept KEEP_FOUND_S from here)
        let at = now();
        let mut seen: BTreeMap<String, f64> =
            crate::state::read_kept::<BTreeMap<String, f64>>(&dir.join("mesh-seen.json")).unwrap_or_default();
        seen.retain(|member, _| pins.contains_key(member));
        for member in pins.keys() {
            seen.entry(member.clone()).or_insert(at);
        }
        let saved: LinksFile = fs::read(dir.join("links.json"))
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default();
        let set = |ids: &[String]| ids.iter().filter(|m| crate::state::is_id(m)).cloned().collect();
        // (each read alone: one that isn't a link, or goes nowhere this host can dial, left out)
        let configured = saved
            .links
            .into_iter()
            .filter(|_| !isolated)
            .filter(|link| dialable(&link.where_) && !leftover(link))
            .map(|link| Outgoing::new(link.where_, link.id, link.name, link.active))
            .enumerate()
            .map(|(index, out)| (index as u64, out))
            .collect::<BTreeMap<_, _>>();
        let last = configured.keys().next_back().copied().unwrap_or(0);
        Ok(Self {
            key,
            bonjour: cfg!(target_os = "macos")
                .then(|| output("scutil", &["--get", "LocalHostName"]))
                .flatten()
                .filter(|name| is_ssh_dest(name) && !name.contains(['.', '@']))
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
            found: if isolated { Vec::new() } else { saved.found },
            refused: BTreeSet::new(),
            proxy: None,
            backoffs: BTreeMap::new(),
            isolated,
            addresses: Vec::new(),
            tunnels: Arc::default(),
            started: Instant::now(),
            seen,
            last,
            me: Arc::default(),
            own: Own::default(),
            endpoints_told: None,
        })
    }

    fn token(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    pub fn start(host: &Host) {
        let (tokens, isolated) = {
            let deciders = host.fixed.deciders.published();
            let mut mesh = host.fixed.mesh.state();
            let mesh = &mut *mesh;
            mesh.say(|own| own.deciders = deciders);
            (mesh.configured.keys().copied().collect::<Vec<_>>(), mesh.isolated)
        };
        for token in tokens {
            tokio::spawn(Self::dial(host.clone(), token));
        }
        tokio::spawn(Self::network(Arc::downgrade(host)));
        if !isolated {
            tokio::spawn(crate::tailnet::listen(Arc::downgrade(host), host.fixed.id.clone()));
        }
    }

    /// Where this host takes links straight from other members now: said to all of them.
    pub(crate) fn listening(host: &Host, addresses: Vec<String>) {
        let mut mesh = host.fixed.mesh.state();
        let mesh = &mut *mesh;
        if mesh.addresses != addresses {
            mesh.addresses = addresses;
            mesh.publish();
        }
    }

    pub(crate) fn sign(&self, body: &[u8]) -> String {
        STANDARD.encode(self.key.sign(body).as_ref())
    }

    /// The key a member's known by here.
    pub(crate) fn pinned(&self, member: &str) -> Option<&str> {
        self.pins.get(member).map(String::as_str)
    }

    /// The key a member that's come to this host's address must have, or why it's turned away.
    pub(crate) fn welcome(&self, member: &str) -> Result<String, String> {
        if self.inactive.contains(member) {
            return Err(format!("deactivated on {}", self.me.name));
        }
        if self.unlinked.contains(member) {
            return Err(format!("unlinked on {}", self.me.name));
        }
        self.pinned(member)
            .filter(|_| !self.isolated && !self.me.stopped.is_set())
            .map(str::to_owned)
            .ok_or_else(|| format!("not known on {} yet", self.me.name))
    }

    /// This machine's network changed, or it's woken from sleep (netchange): every link that's down for the network
    /// tried again now, and one that's gone quiet let go of.
    async fn network(host: std::sync::Weak<crate::ownwatch::ServerLock>) {
        let mut changes = crate::netchange::watch();
        // (every minute: members out of reach too long let go of)
        let mut minute = tokio::time::interval(Duration::from_secs(60));
        minute.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        minute.tick().await;
        loop {
            let change = tokio::select! {
                change = changes.recv() => match change {
                    Some(change) => Some(change),
                    None => return,
                },
                _ = minute.tick() => None,
            };
            let Some(host) = host.upgrade() else {
                return;
            };
            if host.fixed.stopped.is_set() {
                return;
            }
            let Some(change) = change else {
                let gone = host.fixed.mesh.state().reroute();
                if !gone.is_empty() {
                    Self::forget_gone(&mut host.lock().unwrap(), gone);
                }
                continue;
            };
            let mut mesh = host.fixed.mesh.state();
            let mesh = &mut *mesh;
            // (a link that doesn't answer went with the network it was on: not waited SILENT for)
            let was: Vec<_> = mesh
                .links
                .iter()
                .map(|(&token, link)| {
                    mesh.ask(token);
                    (link.out.clone(), link.close.clone())
                })
                .collect();
            tokio::spawn(async move {
                tokio::time::sleep(ANSWERS).await;
                for (out, close) in was {
                    if out.quiet() >= ANSWERS {
                        let _ = close.send(true);
                    }
                }
            });
            let again = mesh.network_changed();
            if again > 0 {
                let why = match change {
                    crate::netchange::Change::Woke => "woke",
                    crate::netchange::Change::Network => "the network changed",
                };
                eprintln!("mesh: {why}: {again} link{} tried again", if again > 1 { "s" } else { "" });
            }
        }
    }

    /// This machine's network changed: every member's names that didn't resolve to be tried again, and every link
    /// that's down for the network tried now, one in the middle of a try begun anew. How many?
    fn network_changed(&mut self) -> usize {
        let due: BTreeSet<String> =
            self.backoffs.iter_mut().filter_map(|(m, b)| b.network_changed().then(|| m.clone())).collect();
        let mut again = 0;
        for out in self.configured.values_mut().filter(|o| o.active && o.state != "linked") {
            let now = if out.direct {
                out.id.as_deref().is_some_and(|m| due.contains(m))
            } else {
                out.backoff.network_changed()
            };
            if out.trying {
                out.anew.notify_one();
            } else if now {
                out.wake.notify_one();
            }
            again += usize::from(out.trying || now);
        }
        again
    }

    /// Links that are down and waiting (only: to that member, and those made by hand, by which it may be reached)
    /// tried now, if due says so of their waits. One being tried is left to it: a slow one that's asked for again and
    /// again would never be made.
    fn hasten(&mut self, only: Option<&str>, due: fn(&mut crate::backoff::Backoff) -> bool) {
        for out in self.configured.values_mut().filter(|o| o.active && o.state != "linked" && !o.trying) {
            let now = if out.direct {
                out.id
                    .as_deref()
                    .filter(|m| only.is_none_or(|only| only == *m))
                    .and_then(|m| self.backoffs.get_mut(m))
                    .is_some_and(due)
            } else {
                due(&mut out.backoff)
            };
            if now {
                out.wake.notify_one();
            }
        }
    }

    /// (once a minute) Records of members out of reach for an hour let go of; members linked
    /// to straight before kept while in reach (seen again, an hour at a time), let go of after KEEP_FOUND_S out of
    /// it; and links straight to members no longer wanted told to look again. The members gone for KEEP_FOUND_S are what
    /// it gives back (forget_gone).
    fn reroute(&mut self) -> Vec<String> {
        let me = self.me.clone();
        let local = me.id.clone();
        let mesh = &mut *self;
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
        if old && let Err(issue) = mesh.save(&me.dir) {
            eprintln!("mesh: links.json: {issue}");
        }
        let gone = mesh.gone(&me.dir, &routes, at);
        for (&token, out) in &mesh.configured {
            if out.direct && out.id.as_deref().filter(|m| crate::state::is_id(m)).is_none_or(|m| !mesh.wants(&local, m, Some(token))) {
                out.wake.notify_one();
            }
        }
        if old || mesh.records.len() != known {
            me.info_dirty.set();
            mesh.changed();
        }
        gone
    }

    /// Members gone too long forgotten, but those a level names or a chat's shared with: whoever came by the id next
    /// would have it.
    fn forget_gone(server: &mut Server, mut gone: Vec<String>) {
        let mesh = server.mesh.clone();
        let mut mesh = mesh.state();
        let routes = mesh.routes(server.id());
        gone.retain(|member| {
            !routes.contains_key(member)
                && !server.access.names(member)
                && !server.sessions.values().any(|s| crate::access::lent_to(s, member))
        });
        if gone.is_empty() {
            return;
        }
        mesh.forget(&server.dir, &gone);
        Self::let_go(server, &mesh);
        server.info_dirty.set();
        mesh.changed();
    }

    /// Pins forgotten: with a member's key goes what was known of it by it, who it acts for.
    fn let_go(server: &mut Server, mesh: &Mesh) {
        server.operators.keep(|member| member == mesh.me.id || mesh.pins.contains_key(member));
        crate::policy::hold(server);
    }

    /// Is a link straight to member still wanted: it's known (its record here, or it's been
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
                .any(|(t, link)| Some(*t) != mine && link.peer.id == member)
            && !self
                .configured
                .iter()
                .any(|(t, out)| Some(*t) != except && out.id.as_deref() == Some(member))
    }

    pub fn discover(host: &Host) {
        let mut mesh = host.fixed.mesh.state();
        let mesh = &mut *mesh;
        if host.fixed.stopped.is_set() || mesh.isolated {
            return;
        }
        let local = host.fixed.id.clone();
        let routes = mesh.routes(&local);
        let mut candidates: BTreeSet<_> = routes
            .iter()
            .filter(|(_, (hops, _))| *hops > 1)
            .map(|(id, _)| id.clone())
            .collect();
        // (and one that was reached and isn't now, that says where it can be linked to: not left till whoever was between
        // is back)
        candidates.extend(
            mesh.records
                .keys()
                .filter(|m| !routes.contains_key(*m) && !mesh.straight_to(m).is_empty())
                .cloned(),
        );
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
                let name = mesh.name(&local, &host.fixed.name, &member);
                // (where_: the first of its names, for one with any)
                let named = places.iter().find_map(|p| match p {
                    Place::At(place) => Some(place.clone()),
                    Place::Direct(_) => None,
                });
                (!places.is_empty()).then(|| (member, name, named.unwrap_or_default()))
            })
            .collect();
        for (member, name, where_) in starts {
            let token = mesh.token();
            let mut out = Outgoing::new(where_, Some(member.clone()), Some(name), true);
            out.direct = true;
            out.state = "waiting";
            mesh.configured.insert(token, out);
            host.fixed.info_dirty.set();
            mesh.changed();
            let host = host.clone();
            let delay = if member > local { 5 } else { 0 };
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(delay)).await;
                Self::dial(host, token).await;
            });
        }
    }

    /// A connection straight to a member, made by an invitation, taken as the link to it (as discover's are).
    pub(crate) async fn take_link(
        host: &Host,
        read: tokio::net::tcp::OwnedReadHalf,
        write: tokio::net::tcp::OwnedWriteHalf,
        hello: wire::HostHello,
    ) -> Result<(), String> {
        let token = {
            let mut mesh = host.fixed.mesh.state();
            // (discover may have begun one of its own to it since: this one's in its place)
            mesh.configured.retain(|_, out| !(out.direct && out.id.as_deref() == Some(hello.id.as_str())));
            let token = mesh.token();
            let mut out = Outgoing::new(Where::default(), Some(hello.id.clone()), hello.name.clone(), true);
            out.direct = true;
            mesh.configured.insert(token, out);
            token
        };
        let host = host.clone();
        let input: LineReader<BufReader<Box<dyn AsyncRead + Unpin + Send>>> = LineReader::new(BufReader::new(Box::new(read)));
        let (linked, mut said) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            let ended = Self::joined(&host, token, None, true, Box::new(write), input, HelloGiven::from(&hello)).await;
            let _ = linked.send(ended.err().unwrap_or_default());
            host.fixed.mesh.state().configured.remove(&token);
            Self::discover(&host);
        });
        // (it says nothing while it holds: refused, it says so at once)
        match timeout(HOLDS, said.recv()).await {
            Ok(Some(why)) => Err(why),
            _ => Ok(()),
        }
    }

    /// The addresses a member says it takes links at, if its key's known here to tell it by.
    fn straight_to(&self, member: &str) -> Vec<Place> {
        let said = self.records.get(member).and_then(|r| r.info.addresses.as_ref());
        let kept = self.found.iter().find(|r| r.id == member).map(|r| &r.addresses);
        said.or(kept)
            .into_iter()
            .flatten()
            .filter(|_| self.pins.contains_key(member))
            .filter_map(|a| crate::tailnet::valid(a))
            .map(Place::Direct)
            .collect()
    }

    /// Where a member can be linked to straight: its own addresses, then ssh by the names it's known by.
    fn places(&self, member: &str) -> Vec<Place> {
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
        let by_name = names
            .filter(|name| is_ssh_dest(name) && !name.contains('@') && seen.insert(*name))
            .map(|name| Where { via: WhereVia::Ssh, dest: Some(name.to_owned()), strict: Some(true), ..Default::default() })
            .map(Place::At);
        self.straight_to(member).into_iter().chain(by_name).collect()
    }

    /// The members reached now, nearest first (by hops, then id).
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

    /// Are there links made from here?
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

    /// Pinned members reached now marked seen (kept to the hour): those not reached for KEEP_FOUND_S, to be forgotten.
    /// A member a link from here names isn't one of them.
    fn gone(&mut self, dir: &Path, routes: &BTreeMap<String, (usize, u64)>, at: f64) -> Vec<String> {
        let mut moved = false;
        for member in routes.keys() {
            if self.pins.contains_key(member) {
                let seen = self.seen.entry(member.clone()).or_insert(0.0);
                if at - *seen > 3600.0 {
                    *seen = at;
                    moved = true;
                }
            }
        }
        if moved {
            self.save_seen(dir);
        }
        let named: BTreeSet<&str> = self.configured.values().filter_map(|out| out.id.as_deref()).collect();
        self.pins
            .keys()
            .filter(|member| {
                !routes.contains_key(*member)
                    && !named.contains(member.as_str())
                    && at - self.seen.get(*member).copied().unwrap_or(at) > KEEP_FOUND_S
            })
            .cloned()
            .collect()
    }

    /// Members forgotten, pin and all: one that's gone (a test host, a machine wiped) isn't kept, and tried, for ever.
    fn forget(&mut self, dir: &Path, gone: &[String]) {
        for member in gone {
            self.pins.remove(member);
            self.seen.remove(member);
            self.records.remove(member);
            self.lost.remove(member);
            self.backoffs.remove(member);
        }
        if let Err(issue) = write_json(&dir.join("mesh-pins.json"), &json!(self.pins)) {
            eprintln!("mesh: mesh-pins.json: {issue}");
        }
        self.save_seen(dir);
    }

    fn save_seen(&self, dir: &Path) {
        if let Err(issue) = write_json(&dir.join("mesh-seen.json"), &json!(self.seen)) {
            eprintln!("mesh: mesh-seen.json: {issue}");
        }
    }

    fn pin(&mut self, dir: &Path, peer: &wire::HostHello) -> io::Result<bool> {
        let Some(key) = peer.key.as_deref().and_then(valid_key) else {
            return Ok(true);
        };
        let member = peer.id.as_str();
        if !crate::state::is_id(member) {
            return Ok(false);
        }
        if let Some(had) = self.pins.get(member) {
            return Ok(had == key);
        }
        self.pins.insert(member.to_owned(), key.to_owned());
        if let Err(issue) = write_json(&dir.join("mesh-pins.json"), &json!(self.pins)) {
            self.pins.remove(member);
            return Err(issue);
        }
        self.seen.insert(member.to_owned(), now());
        let _ = write_json(&dir.join("mesh-seen.json"), &json!(self.seen));
        Ok(true)
    }

    fn peers(&self) -> BTreeMap<&str, u64> {
        self.peers_but(&BTreeSet::new())
    }

    /// Each member linked to, by the link to go by: of several, the last made of those that aren't quiet. (An end that's
    /// come back makes a new one while its old one, dead, is still waited on here.)
    fn peers_but(&self, avoid: &BTreeSet<u64>) -> BTreeMap<&str, u64> {
        let mut peers: BTreeMap<&str, (bool, u64)> = BTreeMap::new();
        for (&token, link) in self.links.iter().filter(|(token, _)| !avoid.contains(token)) {
            if let Some(peer) = Some(link.peer.id.as_str()).filter(|id| crate::state::is_id(id) && !self.inactive.contains(*id)) {
                let this = (link.out.quiet() < LIVELY, token);
                let best = peers.entry(peer).or_insert(this);
                *best = this.max(*best);
            }
        }
        peers.into_iter().map(|(peer, (_, token))| (peer, token)).collect()
    }

    fn routes(&self, this: &str) -> BTreeMap<String, (usize, u64)> {
        self.routes_but(this, &BTreeSet::new())
    }

    /// The way to each member reached: how many links, and the first of them; by none of the links to avoid.
    fn routes_but(&self, this: &str, avoid: &BTreeSet<u64>) -> BTreeMap<String, (usize, u64)> {
        let mut routes = BTreeMap::new();
        let mut queue = VecDeque::new();
        for (peer, token) in self.peers_but(avoid) {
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

    /// Links straight to members no longer reached, that were waiting to be tried again: tried now.
    fn hurry(&mut self, this: &str, only: Option<&str>) {
        let routes = self.routes(this);
        for out in self.configured.values().filter(|o| o.state == "dropped" && o.active) {
            let Some(member) = out.id.as_deref().filter(|m| only.is_none_or(|o| o == *m)) else {
                continue;
            };
            if only.is_none() && (!out.direct || routes.contains_key(member)) {
                continue;
            }
            if let Some(b) = self.backoffs.get_mut(member) {
                b.soon();
            }
            out.wake.notify_one();
        }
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
                    .find(|link| link.peer.id == member)
                    .and_then(|link| link.peer.name.as_deref().filter(|n| !n.is_empty()))
            })
            .map(str::to_owned)
            .unwrap_or_else(|| shorten(member, 8))
    }

    /// A peer supplies its own display name. Compare what will actually
    /// be shown, including after shortening and removing direction controls.
    pub(crate) fn member_label(&self, own: &str, name: &str, id: &str) -> Option<(String, bool)> {
        use unicode_normalization::UnicodeNormalization;

        fn clean(name: &str) -> String {
            // Some invisible fillers are themselves Unicode letters.
            static DISPLAY: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
                // Keep a letter's vowel signs and accents, never standalone marks.
                regex::Regex::new(concat!(
                    r"[\p{L}&&\P{Default_Ignorable_Code_Point}]",
                    r"[\p{M}&&\P{Default_Ignorable_Code_Point}]*",
                    r"|[\p{Nd} .,_'’()\-]",
                )).unwrap()
            });
            let normalized: String = name.nfc().collect();
            let plain: String = DISPLAY.find_iter(&normalized).map(|m| m.as_str()).collect();
            let mut short = crate::state::tidy(&plain, 33);
            if short.chars().count() > 32 {
                short = format!("{}…", shorten(&short, 31).trim_end());
            }
            short
        }
        let skeleton = |label: &str| {
            // Fold accents consistently whether NFC composed them or not.
            let letters: String = label.nfd().filter(|c| {
                c.is_alphanumeric() && !unicode_normalization::char::is_combining_mark(*c)
            }).collect();
            unicase::UniCase::new(letters).to_folded_case()
        };
        let members = self.records.keys().map(String::as_str)
            .chain(self.found.iter().map(|m| m.id.as_str()))
            .chain(self.links.values().map(|l| l.peer.id.as_str()))
            .chain(std::iter::once(own));
        if !members.clone().any(|other| other == id) {
            return None;
        }
        let label = clean(&self.name(own, name, id));
        let folded = skeleton(&label);
        if folded.is_empty() {
            return Some((shorten(id, 8), false));
        }
        let ambiguous = matches!(folded.as_str(), "you" | "host" | "owner")
            || members.filter(|other| *other != id)
                .any(|other| skeleton(&clean(&self.name(own, name, other))) == folded);
        Some((label, ambiguous))
    }

    pub fn view(&self) -> wire::MeshView {
        let me = &self.me;
        let routes = self.routes(&me.id);
        let mut newest = me.made.zip(me.commit.clone());
        let mut older = |made: Option<i64>, commit: Option<&str>| {
            if let (Some(made), Some(commit)) = (made, commit.filter(|c| crate::server::is_commit(c)))
                && newest.as_ref().is_none_or(|(t, _)| made > *t)
            {
                newest = Some((made, commit.to_owned()));
            }
        };
        let made = |m: &Option<Option<baude_wire::Integer>>| m.clone().flatten().and_then(|m| m.as_i64());
        // Include app commits published as part of each reachable host record.
        for member in std::iter::once(me.id.as_str()).chain(routes.keys().map(String::as_str)) {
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
            Some(behind(&me.checkout, commit, newest.as_deref()).map(|n| (n as i64).into()))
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
                    through: Some((*hops > 1).then(|| link.peer.name.clone()).flatten()),
                    commit: info.commit,
                    made: info.made,
                    heads: Some(heads),
                    behind: behind_by(commit.as_deref()),
                    deciders: info.deciders,
                    operator: Some(me.operators.of_member(id)),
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
            .filter(|(id, _)| **id != me.id && !routes.contains_key(*id) && !self.inactive.contains(*id))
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
            operators: Some(me.operators.roster()),
        }
    }

    /// The members whose keys are known here.
    pub(crate) fn known(&self) -> Vec<String> {
        self.pins.keys().cloned().collect()
    }

    /// The operator a member's card says it acts for, taken if it checks against the key it's known by.
    fn meet_operator(&self, member: &str, card: Option<&wire::OperatorCard>) {
        if let (Some(card), Some(key)) = (card, self.pinned(member))
            && self.me.operators.take(member, key, card)
        {
            self.me.info_dirty.set();
        }
    }

    /// An invitation used: the joiner's key pinned, and it's let link again if it was unlinked here once.
    pub(crate) fn admit(&mut self, hello: &wire::HostHello) -> Result<(), String> {
        let dir = self.me.dir.clone();
        if !matches!(self.pin(&dir, hello), Ok(true)) {
            return Err(wrong_key(hello));
        }
        self.unlinked.remove(&hello.id);
        self.save(&dir).map_err(|e| e.to_string())?;
        self.meet_operator(&hello.id, hello.operator.as_ref());
        Ok(())
    }

    /// The host an invitation is to: known by the key the invitation gives, and linked to where it says it is.
    pub(crate) fn invited_to(&mut self, id: &str, key: &str, name: Option<String>, addresses: &[String]) -> Result<(), String> {
        let hello = wire::HostHello { id: id.to_owned(), key: Some(key.to_owned()), name: name.clone(), ..Default::default() };
        let dir = self.me.dir.clone();
        if !matches!(self.pin(&dir, &hello), Ok(true)) {
            return Err(wrong_key(&hello));
        }
        self.unlinked.remove(id);
        self.refused.remove(id);
        self.found.retain(|f| f.id != id);
        self.found.push(Found { id: id.to_owned(), name, seen: now(), names: Vec::new(), addresses: addresses.to_vec() });
        self.save(&dir).map_err(|e| e.to_string())
    }

    /// The mesh has changed: what runs here told of other members' providers, if that's news:
    /// those that serve HTTP as endpoints (through the proxy: meshproxy), those that serve no API (Apple's) as agents.
    pub fn changed(&mut self) {
        let me = self.me.clone();
        self.tunnels.moved.notify_waiters();
        let mut view = self.view();
        let reached: Vec<String> =
            view.members.iter().flatten().map(|m| m.id.clone()).filter(|m| crate::state::is_id(m)).collect();
        let wanted = view.members.iter().flatten().any(|m| m.providers.as_ref().is_some_and(|p| !p.is_empty()));
        if self.proxy.is_none() && wanted && tokio::runtime::Handle::try_current().is_ok() {
            let started = crate::meshproxy::Proxy::start(me.socket.clone());
            if let Err(e) = &started {
                eprintln!("mesh: no proxy for other members' models: {e}");
            }
            self.proxy = Some(started.ok());
            view = self.view();
        }
        if let Some(Some(p)) = &self.proxy {
            p.reached(reached);
        }
        use crate::meshfile::{EndpointsFile, Me, MeshAgents, MeshEndpoint, MeshModel};
        let proxy: Option<wire::Proxy> = view.proxy.clone().flatten();
        let members = view.members.clone().unwrap_or_default();
        let providers = |m: &wire::Member| m.providers.clone().unwrap_or_default();
        // (those that serve no API (Apple's): their models run there as agents)
        let agents: Vec<MeshAgents> = members
            .iter()
            .flat_map(|m| {
                providers(m).into_iter().filter(|p| p.http != Some(true)).map(move |p| MeshAgents {
                    provider: Some(p.id.clone()),
                    provider_name: p.name.clone(),
                    host: m.id.clone(),
                    host_name: m.name.clone(),
                    models: p.models.iter().flatten().map(MeshModel::of).collect(),
                })
            })
            .collect();
        // (those that serve HTTP: endpoints here, through the proxy, if there's one)
        let endpoints: Vec<MeshEndpoint> = match &proxy {
            None => vec![],
            Some(proxy) => members
                .iter()
                .flat_map(|m| {
                    providers(m).into_iter().filter(|p| p.http == Some(true)).map(move |p| {
                        const QUOTE: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
                            .remove(b'-')
                            .remove(b'.')
                            .remove(b'_')
                            .remove(b'~');
                        let quoted = percent_encoding::utf8_percent_encode(&p.id, QUOTE);
                        MeshEndpoint {
                            id: crate::meshproxy::endpoint_id(&m.id, &p.id),
                            name: Some(format!(
                                "{} on {}",
                                p.name.as_deref().unwrap_or("None"),
                                m.name.as_deref().unwrap_or("None")
                            )),
                            provider: Some(p.id.clone()),
                            provider_name: p.name.clone(),
                            host: Some(m.id.clone()),
                            host_name: m.name.clone(),
                            url: format!("{}/{}/{quoted}", proxy.url.as_deref().unwrap_or_default(), m.id),
                            key: proxy.key.clone(),
                            models: p.models.iter().flatten().map(MeshModel::served).collect(),
                        }
                    })
                })
                .collect(),
        };
        let told = EndpointsFile { pid: None, endpoints, agents, proxy, me: None };
        if self.endpoints_told.as_ref() == Some(&told) {
            return;
        }
        let body = EndpointsFile {
            pid: i32::try_from(std::process::id()).ok(),
            me: Some(Me { id: me.id.clone(), name: me.name.clone() }),
            ..told.clone()
        };
        self.endpoints_told = Some(told);
        let options = crate::atomic::Options {
            mode: Some(0o600),
            strict: false,
        };
        if let Err(issue) = crate::atomic::write_json(&me.endpoints, &body, None, options) {
            eprintln!("mesh: {}: {issue}", me.endpoints.display());
        }
    }

    /// This host as it says itself to another.
    pub fn hello(&self) -> wire::HostHello {
        wire::HostHello {
            id: self.me.id.clone(),
            name: Some(self.me.name.clone()),
            group: self.me.group.clone(),
            host: Some(self.me.host.clone()),
            version: Some(constants::VERSION.into()),
            bonjour: self.bonjour.clone(),
            dial: None,
            key: Some(self.public_key()),
            addresses: Some(self.addresses.clone()).filter(|a| !a.is_empty()),
            parts: Some(true),
            acts: Some(true),
            operator: self.me.operators.card(&self.me.id),
        }
    }

    /// What this host says of itself beside its hello, changed as set does: every member told.
    pub(crate) fn say(&mut self, set: impl FnOnce(&mut Own)) {
        set(&mut self.own);
        self.publish();
    }

    /// This host's record made anew and said to every member: its hello, its providers, deciders and heads as they're
    /// passed on, and the members it's linked to.
    pub(crate) fn publish(&mut self) {
        let me = self.me.clone();
        let local = me.id.clone();
        let hello = self.hello();
        let info = wire::MemberInfo {
            id: hello.id,
            name: hello.name,
            group: hello.group,
            host: hello.host,
            version: hello.version,
            bonjour: hello.bonjour,
            dial: hello.dial,
            key: hello.key,
            addresses: hello.addresses,
            acts: hello.acts,
            providers: Some(self.own.providers.clone()),
            deciders: Some(self.own.deciders.clone()),
            commit: Some(me.commit.clone()),
            made: Some(me.made.map(Into::into)),
            heads: Some(self.own.heads.clone()),
            operator: hello.operator,
        };
        let mesh = self;
        mesh.seq = mesh.seq.saturating_add(1).max(timestamp());
        let neighbors: Vec<String> = mesh.peers().keys().map(|m| (*m).to_owned()).collect();
        let record = Record { id: local.clone(), seq: seq_said(mesh.seq), info, links: neighbors };
        mesh.records.insert(local.clone(), record.clone());
        let line = records_frame(vec![record]).line();
        for link in mesh.links.values() {
            link.out.first(line.clone());
        }
        mesh.expire(&local);
        me.info_dirty.set();
    }

    /// link, unlink, activate and deactivate: what they change, answered.
    pub fn change(host: &Host, conn: u64, request: &baude_wire::Request) -> baude_wire::Outgoing {
        use baude_wire::Request as Q;
        // (what a machine was let do here goes with it: the host's lock before the mesh's)
        let mut server = matches!(request, Q::Unlink(_)).then(|| host.lock().unwrap());
        let mut mesh = host.fixed.mesh.state();
        let mesh = &mut *mesh;
        let dir = host.fixed.dir.clone();
        let req = request.req().cloned().map(Some);
        let (op, given_where, given_id) = match request {
            Q::Link(l) => ("link", l.r#where.clone(), None),
            Q::Unlink(u) => ("unlink", u.r#where.clone(), u.id.clone()),
            Q::Activate(a) => ("activate", a.r#where.clone(), a.id.clone()),
            Q::Deactivate(d) => ("deactivate", d.r#where.clone(), d.id.clone()),
            _ => return crate::server::failed(req, "not a change of the mesh").into(),
        };
        // (link's and unlink's where, as the request gives it: a place this host can dial, or none)
        let where_ = given_where.clone().filter(dialable);
        if op == "link" && mesh.isolated {
            return crate::server::failed(req, isolated_text(&dir)).into();
        }
        if op == "link" {
            let Some(where_) = where_ else {
                return crate::server::failed(
                    req,
                    format!(
                        "nowhere to link to: {}",
                        given_where.map_or_else(|| "null".into(), |w| serde_json::to_string(&w).unwrap_or_default())
                    ),
                )
                .into();
            };
            if let Some(out) = mesh
                .configured
                .values()
                .find(|out| !out.direct && out.where_ == where_)
            {
                if out.link.is_none() {
                    out.wake.notify_one();
                }
            } else {
                let token = mesh.token();
                mesh
                    .configured
                    .insert(token, Outgoing::new(where_, None, None, true));
                if let Err(issue) = mesh.save(&dir) {
                    mesh.configured.remove(&token);
                    return crate::server::failed(req, issue.to_string()).into();
                }
                tokio::spawn(Self::dial(host.clone(), token));
                host.fixed.info_dirty.set();
                mesh.changed();
            }
            return wire::Linking { req, r#where: given_where, ..Default::default() }.into();
        }

        let member = given_id.as_deref().filter(|m| crate::state::is_id(m));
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
                    mesh.seen.retain(|id, _| !members.contains(id));
                    let _ = write_json(&dir.join("mesh-seen.json"), &json!(mesh.seen));
                    let _ = write_json(&dir.join("mesh-pins.json"), &serde_json::to_value(&mesh.pins).unwrap_or_default());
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
                if members.contains(&link.peer.id)
                    && (op == "deactivate" || op == "unlink" && link.straight)
                {
                    let _ = link.close.send(true);
                }
            }
            if op == "deactivate" {
                let detail = format!("deactivated on {}", &host.fixed.name);
                mesh.tunnels.close_with(&members, &detail);
            }
            if let Some(server) = &mut server {
                for member in &members {
                    crate::access::unlinked(server, conn, member);
                }
                Self::let_go(server, mesh);
            }
            let _ = mesh.save(&dir);
            mesh.publish();
            mesh.changed();
        }
        match op {
            "activate" => wire::Activated { req, any: Some(changed), ..Default::default() }.into(),
            "deactivate" => wire::Deactivated { req, any: Some(changed), ..Default::default() }.into(),
            _ => wire::Unlinked { req, any: Some(changed), ..Default::default() }.into(),
        }
    }

    /// (by_socket: on this host's own socket, not one straight from another member)
    pub async fn join<R, W>(host: Host, input: LineReader<BufReader<R>>, mut writer: W, j: wire::Join, by_socket: bool)
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let peer = j.host.as_ref().and_then(|h| peer_hello(&HelloGiven::from(h)));
        let straight = j.straight == Some(true);
        let req = j.req.clone();
        let result = {
            let mut mesh = host.fixed.mesh.state();
            let mesh = &mut *mesh;
            let dir = host.fixed.dir.clone();
            match peer.as_ref() {
                None => Err("no host given".to_owned()),
                Some(peer) => {
                    let member = peer.id.as_str();
                    if member == host.fixed.id {
                        Err("that's this host".into())
                    } else if mesh.isolated {
                        Err(isolated_text(&dir))
                    } else if mesh.inactive.contains(member) {
                        Err(format!("deactivated on {}", &host.fixed.name))
                    } else if straight && mesh.unlinked.contains(member) {
                        Err(format!("unlinked on {}", &host.fixed.name))
                    } else {
                        match mesh.pin(&dir, peer) {
                            Ok(true) => {
                                mesh.meet_operator(member, peer.operator.as_ref());
                                Ok(mesh.hello())
                            }
                            Ok(false) => Err(wrong_key(peer)),
                            Err(issue) => Err(issue.to_string()),
                        }
                    }
                }
            }
        };
        match result {
            Ok(hello) => {
                // (it came to this host's own socket: by ssh, whose user has a shell here)
                if let Some(peer) = peer.as_ref().filter(|_| by_socket) {
                    host.lock().unwrap().access.has_shell(&peer.id);
                }
                let joined = encode(wire::Joined { req, host: Some(hello), ..Default::default() });
                if send(&mut writer, &joined).await {
                    Self::run_link(host, input, writer, peer.unwrap(), None, straight).await;
                }
            }
            Err(detail) => {
                send(&mut writer, &encode(crate::server::failed(req, detail))).await;
            }
        }
    }

    async fn dial(host: Host, token: u64) {
        let mut first = true;
        'tries: loop {
            let (places, direct, active, wake, anew, member) = {
                let mut mesh = host.fixed.mesh.state();
                let mesh = &mut *mesh;
                if host.fixed.stopped.is_set() {
                    return;
                }
                let Some(out) = mesh.configured.get(&token) else {
                    return;
                };
                let direct = out.direct;
                let local = host.fixed.id.clone();
                let out = &mesh.configured[&token];
                if direct && out.id.as_deref().filter(|m| crate::state::is_id(m)).is_none_or(|m| !mesh.wants(&local, m, Some(token))) {
                    mesh.configured.remove(&token);
                    host.fixed.info_dirty.set();
                    mesh.changed();
                    return;
                }
                let member = out.id.as_deref().filter(|m| crate::state::is_id(m)).map(str::to_owned);
                // (one made by hand: where it says, else the member's own address)
                let places = match member.as_deref() {
                    Some(id) if direct => mesh.places(id),
                    member => std::iter::once(Place::At(out.where_.clone()))
                        .chain(member.map(|id| mesh.straight_to(id)).unwrap_or_default())
                        .collect(),
                };
                (places, direct, out.active, out.wake.clone(), out.anew.clone(), member)
            };
            if !active {
                wake.notified().await;
                continue;
            }
            // (straight to a member: what's left of the last try's wait first)
            if direct && std::mem::take(&mut first) {
                let left = {
                    let mut mesh = host.fixed.mesh.state();
                    let mesh = &mut *mesh;
                    let b = mesh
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
                let mut mesh = host.fixed.mesh.state();
                let mesh = &mut *mesh;
                if direct {
                    let b = mesh
                        .backoffs
                        .entry(member.clone().unwrap_or_default())
                        .or_insert_with(|| {
                            crate::backoff::Backoff::new(crate::backoff::FOUND_RETRY_S)
                        });
                    b.named(
                        places
                            .iter()
                            .map(Place::key)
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
            if let Some(out) = host.fixed.mesh.state().configured.get_mut(&token) {
                out.trying = true;
            }
            for place in &places {
                let dest = place.key();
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
                match Self::dial_once(&host, token, place, direct, &anew).await {
                    Ok(()) => break,
                    // (news of the network, a while into this try: begun anew, on the network as it is now)
                    Err((error, _)) if error == ANEW => continue 'tries,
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
                            let mut mesh = host.fixed.mesh.state();
                            let mesh = &mut *mesh;
                            if let Some(b) = member
                                .as_deref()
                                .and_then(|m| mesh.backoffs.get_mut(m))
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
            } else if let Some((_, first, _)) = failed.first() {
                detail = Some(first.clone());
            }
            // (refused there: not tried again this run, till it's activated here)
            if direct
                && let Some(member) = member.as_deref()
                && let Some((_, refusal, _)) = failed.iter().find(|(_, e, _)| {
                    e.starts_with("unlinked on") || e.starts_with("deactivated on")
                })
            {
                let mut mesh = host.fixed.mesh.state();
                let mesh = &mut *mesh;
                let local = host.fixed.id.clone();
                let name = mesh.name(&local, &host.fixed.name, member);
                eprintln!("mesh: no link straight to {name}: {refusal}");
                mesh.refused.insert(member.to_owned());
                mesh.configured.remove(&token);
                host.fixed.info_dirty.set();
                mesh.changed();
                return;
            }
            let errors: BTreeMap<String, crate::backoff::Failure> = failed
                .iter()
                .map(|(p, e, r)| {
                    (
                        p.key(),
                        (e.clone(), *r),
                    )
                })
                .collect();
            let wait = {
                let mut mesh = host.fixed.mesh.state();
                let mesh = &mut *mesh;
                let Some(out) = mesh.configured.get_mut(&token) else {
                    return;
                };
                out.trying = false;
                if !out.active {
                    continue;
                }
                // (told of only as it's news: one that fails as it did before is no change for every app to be sent)
                let news = out.state != "dropped" || out.error != detail;
                out.state = "dropped";
                let off = detail
                    .as_deref()
                    .is_some_and(|d| d.starts_with("deactivated on"));
                out.error = detail;
                let wait = if direct {
                    let b = mesh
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
                        let steps = places.iter().any(|p| matches!(p, Place::Direct(_))).then_some(crate::backoff::STRAIGHT_S);
                        b.failed(net, steps, errors)
                    }
                } else {
                    if let Some(held) = linked_for {
                        out.backoff.held(held);
                    }
                    // (turned down by ssh, say, and its own address not answering: not asked again every few seconds)
                    let settled = failed.iter().any(|(_, e, _)| !crate::backoff::network(e));
                    out.backoff.turned_down(settled);
                    let steps = if off {
                        Some(crate::backoff::OFF_S)
                    } else {
                        settled.then_some(crate::backoff::SETTLED_S)
                    };
                    out.backoff.failed(net, steps, BTreeMap::new())
                };
                if news {
                    host.fixed.info_dirty.set();
                    mesh.changed();
                }
                wait
            };
            let _ = timeout(Duration::from_secs_f64(wait), wake.notified()).await;
        }
    }

    /// One try at a place; its failure says whether a host process there answered (and turned it down).
    async fn dial_once(
        host: &Host,
        token: u64,
        place: &Place,
        direct: bool,
        anew: &Notify,
    ) -> Result<(), (String, bool)> {
        let place = match place {
            Place::At(place) => place,
            Place::Direct(at) => {
                let member = host.fixed.mesh.state().configured.get(&token).and_then(|out| out.id.clone());
                let (read, write, hello) =
                    or_anew(anew, crate::tailnet::dial(host, *at, member.as_deref().unwrap_or_default())).await?;
                let input: LineReader<BufReader<Box<dyn AsyncRead + Unpin + Send>>> =
                    LineReader::new(BufReader::new(Box::new(read)));
                return Self::joined(host, token, None, direct, Box::new(write), input, HelloGiven::from(&hello))
                    .await
                    .map_err(|e| (e, true));
            }
        };
        let mut transport = Transport::open(place, true).await.map_err(|e| (e, false))?;
        let mut input = LineReader::new(BufReader::new(transport.read));
        let remote = if place.via == WhereVia::Unix { place.path.as_deref() } else { place.dest.as_deref() };
        let remote = remote.unwrap_or_default();
        let hello = encode(wire::Hello {
            version: Some(constants::VERSION.into()),
            client: Some("host".into()),
            ..Default::default()
        });
        /// A hello's answer, as far as a link reads it: the host that's there.
        #[derive(Deserialize)]
        struct Hello {
            #[serde(default, deserialize_with = "crate::given::string")]
            op: Option<String>,
            #[serde(default, deserialize_with = "crate::given::lenient")]
            server: HelloGiven,
        }
        let hello = or_anew(anew, async {
            write_line(&mut transport.write, &hello).await.ok();
            Ok(answer::<_, Hello>(&mut input, OPEN).await)
        })
        .await?;
        let silent = hello.is_none();
        let Some(info) = hello
            .filter(|reply| reply.op.as_deref() == Some("hello"))
            .map(|reply| reply.server)
        else {
            let detail = if silent { format!("{remote} didn't answer") } else { format!("{remote} isn't a Baude host") };
            return Err((
                transport
                    .ssh
                    .as_mut()
                    .map_or_else(|| detail.clone(), |ssh| ssh.message(remote, &detail)),
                false,
            ));
        };
        Self::joined(host, token, Some(place), direct, transport.write, input, info)
            .await
            .map_err(|e| (e, true))
    }

    /// The rest of dial_once, once a host process there has answered.
    async fn joined(
        host: &Host,
        token: u64,
        place: Option<&Where>,
        direct: bool,
        mut write: Box<dyn AsyncWrite + Unpin + Send>,
        mut input: LineReader<BufReader<Box<dyn AsyncRead + Unpin + Send>>>,
        info: HelloGiven,
    ) -> Result<(), String> {
        let Some(peer) = peer_hello(&info) else {
            return Err("it gave no id Baude can use".into());
        };
        let hello = {
            let mut mesh = host.fixed.mesh.state();
            let mesh = &mut *mesh;
            let member = peer.id.as_str();
            if member == host.fixed.id {
                return Err("that's this host".into());
            }
            let dir = host.fixed.dir.clone();
            if direct
                && !mesh
                    .configured
                    .get(&token)
                    .is_some_and(|out| out.id.as_deref() == Some(member))
            {
                return Err(format!("another host, {}, is there", peer.name.as_deref().unwrap_or_default()));
            }
            if mesh.inactive.contains(member) {
                if let Some(out) = mesh.configured.get_mut(&token) {
                    out.id = Some(peer.id.clone());
                    out.name = peer.name.clone();
                    out.active = false;
                    out.state = "inactive";
                    let _ = mesh.save(&dir);
                }
                return Ok(());
            }
            mesh.hello()
        };
        let join = wire::Join { req: Some(Some(0.into())), host: Some(hello), straight: direct.then_some(true), ..Default::default() };
        write_line(&mut write, &encode(join)).await.map_err(|e| e.to_string())?;
        /// What a join's answered with: joined (the host that's there), or why not.
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct JoinAnswer {
            #[serde(deserialize_with = "crate::given::string")]
            op: Option<String>,
            #[serde(deserialize_with = "crate::given::lenient")]
            host: Option<HelloGiven>,
            #[serde(deserialize_with = "crate::given::text")]
            error: Option<String>,
        }
        let joined: JoinAnswer = answer(&mut input, OPEN).await.unwrap_or_default();
        let Some(theirs) = joined
            .host
            .as_ref()
            .and_then(peer_hello)
            .filter(|theirs| joined.op.as_deref() == Some("joined") && theirs.id == peer.id)
        else {
            return Err(joined.error.unwrap_or_else(|| "it didn't answer".into()));
        };
        {
            let mut mesh = host.fixed.mesh.state();
            let mesh = &mut *mesh;
            let dir = host.fixed.dir.clone();
            if !mesh
                .configured
                .get(&token)
                .is_some_and(|out| out.active)
            {
                return Ok(());
            }
            if !mesh.pin(&dir, &theirs).map_err(|e| e.to_string())? {
                return Err(wrong_key(&theirs));
            }
            mesh.meet_operator(&theirs.id, theirs.operator.as_ref());
            let out = mesh.configured.get_mut(&token).unwrap();
            if let Some(place) = place {
                out.where_ = place.clone();
            }
            out.id = Some(peer.id.clone());
            out.name = peer.name.clone();
            out.error = None;
            out.state = "linked";
            mesh.unlinked.remove(&peer.id);
            let _ = mesh.save(&dir);
        }
        Self::run_link(host.clone(), input, write, theirs, Some(token), direct).await;
        Err(format!("the link to {} dropped", peer.name.as_deref().unwrap_or_default()))
    }

    async fn run_link<R, W>(
        host: Host,
        mut input: LineReader<BufReader<R>>,
        mut writer: W,
        peer: wire::HostHello,
        configured: Option<u64>,
        straight: bool,
    ) where
        R: AsyncRead + Unpin,
        W: AsyncWrite + Unpin,
    {
        let sending = LinkOut::new(peer.parts == Some(true));
        let (close, mut closed) = watch::channel(false);
        let token = {
            let mut mesh = host.fixed.mesh.state();
            let mesh = &mut *mesh;
            let id = peer.id.as_str();
            if host.fixed.stopped.is_set() || mesh.inactive.contains(id) {
                return;
            }
            let token = mesh.token();
            if let Some(out) = configured {
                let Some(out) = mesh
                    .configured
                    .get_mut(&out)
                    .filter(|out| out.active)
                else {
                    return;
                };
                out.link = Some(token);
            }
            let others: Vec<_> = mesh
                .records
                .values()
                .filter(|record| record.id != host.fixed.id)
                .cloned()
                .collect();
            sending.first(records_frame(others).line());
            if straight {
                let names = configured
                    .and_then(|key| mesh.configured.get(&key))
                    .and_then(|out| out.where_.dest.as_deref().filter(|d| !d.is_empty()))
                    .into_iter()
                    .chain(
                        [peer.bonjour.as_deref(), peer.host.as_deref()]
                            .into_iter()
                            .flatten()
                            .filter(|n| !n.is_empty()),
                    )
                    .filter(|name| is_ssh_dest(name) && !name.contains('@'))
                    .take(4)
                    .collect::<Vec<_>>();
                let saved = Found {
                    id: id.to_owned(),
                    name: peer.name.clone(),
                    seen: now(),
                    names: names.into_iter().map(str::to_owned).collect(),
                    addresses: peer.addresses.clone().unwrap_or_default(),
                };
                mesh.found.retain(|r| r.id != id);
                mesh.found.push(saved);
                let _ = mesh.save(&host.fixed.dir);
            }
            mesh.tunnels.link(token, sending.clone());
            mesh.links.insert(
                token,
                Link {
                    peer: peer.clone(),
                    out: sending.clone(),
                    close,
                    straight,
                },
            );
            mesh.publish();
            mesh.changed();
            token
        };
        // (one's made, and holds: what kept the others down may be over too)
        let holds = async {
            tokio::time::sleep(HOLDS).await;
            host.fixed.mesh.state().hasten(None, crate::backoff::Backoff::may_be_back);
            std::future::pending::<()>().await;
        };
        tokio::select! {
            _ = closed.changed() => {}
            () = holds => {}
            () = sending.write(&mut writer) => {}
            () = sending.read(&mut input, |line| {
                if let Some(frame) = FrameIn::read(&line) {
                    Self::frame(&host, token, frame);
                }
            }) => {}
        }
        let mut mesh = host.fixed.mesh.state();
        let mesh = &mut *mesh;
        if mesh.links.remove(&token).is_some() {
            let detail = format!("the link to {} dropped", peer.name.as_deref().unwrap_or_default());
            mesh.tunnels.unlink(token, &detail);
            if let Some(out) = configured.and_then(|id| mesh.configured.get_mut(&id)) {
                out.link = None;
            }
            mesh.publish();
            let local = host.fixed.id.clone();
            mesh.hurry(&local, None);
            mesh.changed();
        }
    }

    fn frame(host: &Host, link: u64, frame: FrameIn) {
        match frame {
            FrameIn::Tunnel(tunnel, told) => host.fixed.tunnels.carry(link, tunnel, told),
            FrameIn::Mesh(records) => host.fixed.mesh.state().learn(link, records),
            FrameIn::Open(open) => host.fixed.mesh.state().open(host, link, *open),
        }
    }

    fn learn(&mut self, link: u64, records: Vec<RecordGiven>) {
        let me = self.me.clone();
        let local = me.id.clone();
        let mesh = self;
        let mut fresh = Vec::new();
        let mut republish = false;
        for raw in records {
            let Some(member) = raw.id.clone().filter(|m| crate::state::is_id(m)) else {
                continue;
            };
            let member = member.as_str();
            let Some(seq) = raw.seq.as_ref().and_then(|seq| seq.as_str().parse::<u128>().ok()) else {
                continue;
            };
            let Some(hello) = peer_hello(&raw.info.hello).filter(|info| info.id == member) else {
                continue;
            };
            if member == local {
                if seq > mesh.seq {
                    mesh.seq = seq;
                    republish = true;
                }
                continue;
            }
            if mesh
                .records
                .get(member)
                .is_some_and(|r| seq_of(&r.seq) >= seq)
            {
                continue;
            }
            let moved_to = mesh
                .records
                .get(member)
                .is_none_or(|r| r.info.addresses != hello.addresses)
                && hello.addresses.is_some();
            let given = raw.info;
            let peers: BTreeSet<String> = raw
                .links
                .iter()
                .take(256)
                .filter_map(|l| match l {
                    crate::given::Scalar::Text(t) if crate::state::is_id(t) => Some(t.clone()),
                    _ => None,
                })
                .collect();
            // (another key than the one it's known by: somebody else's record under its id)
            if !matches!(mesh.pin(&me.dir, &hello), Ok(true)) {
                continue;
            }
            mesh.meet_operator(member, hello.operator.as_ref());
            let info = wire::MemberInfo {
                // (the last card that checked, where the record came without one, or with one that doesn't)
                operator: me.operators.card(member),
                id: hello.id,
                name: hello.name,
                group: hello.group,
                host: hello.host,
                version: hello.version,
                bonjour: hello.bonjour,
                dial: hello.dial,
                key: hello.key,
                addresses: hello.addresses,
                acts: hello.acts,
                providers: Some(given.providers.into_iter().take(32).collect()),
                deciders: Some(given.deciders.into_iter().take(32).collect()),
                heads: Some(given.heads.into_iter().take(32).collect()),
                commit: Some(given.commit.filter(|c| crate::server::is_commit(c))),
                made: Some(given.made.and_then(|n| n.as_u64()).filter(|n| *n > 0).map(|n| (n as i64).into())),
            };
            let record = Record { id: member.to_owned(), seq: seq_said(seq), info, links: peers.into_iter().collect() };
            mesh
                .records
                .insert(member.to_owned(), record.clone());
            fresh.push(record);
            // (it says where it can be linked to, or that's changed: a link to it that's down tried now)
            if moved_to {
                mesh.hurry(&local, Some(member));
            }
        }
        if republish {
            mesh.publish();
        }
        if !fresh.is_empty() {
            let line = records_frame(fresh).line();
            for (&token, out) in &mesh.links {
                if token != link && mesh.links[&link].peer.id != out.peer.id {
                    out.out.first(line.clone());
                }
            }
            mesh.expire(&local);
            me.info_dirty.set();
            mesh.changed();
        }
    }

    /// Has a link's other end say something now, if it's there: a tunnel opened to nowhere, which a host of any version
    /// closes at once.
    fn ask(&self, link: u64) {
        self.tunnels.say(link, Tunnel::NOWHERE, Frame::Open(wire::Open::default()));
    }

    fn open(&mut self, host: &Host, link: u64, mut frame: wire::Open) {
        let Some(tunnel) = Tunnel::of(frame.t.as_ref(), None) else {
            return;
        };
        let local = host.fixed.id.clone();
        let name = self.me.name.clone();
        let mesh = self;
        let member_name = |member: &str| mesh.name(&local, &name, member);
        let Some(to) = frame.to.clone().filter(|t| crate::state::is_id(t)) else {
            mesh.tunnels.say(link, tunnel, Frame::close(Some(format!("{name} has no way to None"))));
            return;
        };
        let to = to.as_str();
        if to == local {
            let origin = if frame.from.as_deref().is_some_and(|from| mesh.inactive.contains(from)) {
                Err(format!("deactivated on {name}"))
            } else {
                mesh.opener(&local, &frame)
                    .ok_or_else(|| "not signed by the member it says it's from".into())
            };
            let (mut origin, card) = match origin {
                Ok(origin) => origin,
                Err(detail) => {
                    mesh.tunnels.say(link, tunnel, Frame::close(Some(detail)));
                    return;
                }
            };
            if origin.verified {
                mesh.meet_operator(&origin.member, card.as_ref());
                origin.operator = mesh.me.operators.of_member(&origin.member);
            }
            let (mine, theirs) = tokio::io::duplex(64 * 1024);
            let (input, output) = tokio::io::split(theirs);
            let (tx, rx) = mpsc::unbounded_channel();
            mesh.tunnels.opened(link, tunnel, End::Here(tx, origin.member.clone()));
            mesh.tunnels.say(link, tunnel, Frame::opened());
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
        let ttl = frame.ttl.as_ref().and_then(|t| t.as_i64()).and_then(|t| u64::try_from(t).ok()).unwrap_or(0);
        let next = mesh
            .routes(&local)
            .get(to)
            .map(|(_, token)| *token)
            .filter(|next| *next != link && ttl > 1);
        let Some(next) = next else {
            mesh.tunnels.say(link, tunnel, Frame::close(Some(format!("{name} has no way to {}", member_name(to)))));
            return;
        };
        let Some(remote) = mesh.tunnels.open(next, End::Passed(link, tunnel)) else {
            return;
        };
        mesh.tunnels.opened(link, tunnel, End::Passed(next, remote));
        frame.ttl = Some(((ttl - 1) as i64).into());
        mesh.tunnels.say(next, remote, Frame::Open(frame));
    }

    /// Who a tunnel opened to here is from: the member whose key signed it, once and now. One not signed, or by a member
    /// not known, is somebody not verified, who has nothing here (it can say hello, and that's all). None: refused.
    fn opener(&mut self, local: &str, frame: &wire::Open) -> Option<(Origin, Option<wire::OperatorCard>)> {
        let member = frame.from.as_deref().filter(|f| crate::state::is_id(f))?;
        let key = self.pins.get(member);
        let unverified = || {
            let sender = frame.sender.clone().map(|s| clean_sender(&SenderGiven::from(&s)));
            (Origin { member: member.to_owned(), sender, ..Default::default() }, None)
        };
        if frame.signed.is_none() && frame.sig.is_none() {
            return key.is_none().then(unverified);
        }
        let signed = frame.signed.as_deref()?;
        let sig = frame.sig.as_deref()?;
        let body: Signed = serde_json::from_str(signed).ok()?;
        if body.from.as_deref() != Some(member) || body.to.as_deref() != Some(local) {
            return None;
        }
        let Some(key) = key else {
            return Some(unverified());
        };
        let at = body.time?;
        let nonce = body.nonce.as_deref().filter(|n| (16..=64).contains(&n.chars().count()))?;
        let now = now();
        if (now - at as f64).abs() > constants::SIGNED_S as f64 || self.nonces.contains_key(nonce) {
            return None;
        }
        if !signed_by(key, signed.as_bytes(), sig) {
            return None;
        }
        self.nonces.retain(|_, when| now - *when <= constants::SIGNED_S as f64);
        self.nonces.insert(nonce.to_owned(), now);
        let origin = Origin {
            member: member.to_owned(),
            verified: true,
            acting: body.acting.filter(|a| crate::state::is_id(a)),
            // (a level this version doesn't know: none)
            most: body.most.map(|most| most.0.unwrap_or_default()),
            sender: body.sender.as_ref().map(clean_sender),
            ..Default::default()
        };
        Some((origin, body.card))
    }

    /// A tunnel opened from here to member to (its open frame sent, signed): (link, tunnel, its frames, to's name), or
    /// why there's none.
    fn open_tunnel(
        &mut self,
        to: Option<&str>,
        sender: Option<wire::Sender>,
        acts: Option<&Acts>,
        avoid: &BTreeSet<u64>,
    ) -> Result<Opening, NotOpened> {
        let local = self.me.id.clone();
        let name = self.me.name.clone();
        let card = self.me.operators.card(&local);
        let mesh = self;
        match to {
            None => Err(NotOpened::Never("no such host".to_owned())),
            Some(to) if to == local => Err(NotOpened::Never("that's this host".to_owned())),
            Some(to) if mesh.inactive.contains(to) => Err(NotOpened::Never(format!(
                "{} is deactivated here",
                mesh.name(&local, &name, to)
            ))),
            Some(to) => {
                let label = mesh.name(&local, &name, to);
                let Some(&(_, link)) = mesh.routes_but(&local, avoid).get(to) else {
                    let detail = format!("{label} isn't in the mesh now");
                    // (gone a moment ago, or not back yet since this host started: its link's most likely being made)
                    // (and whatever could reach it is tried now, not at its next retry: someone wants it)
                    mesh.hasten(Some(to), crate::backoff::Backoff::asked_for);
                    let soon = mesh.routes(&local).contains_key(to)
                        || mesh.lost.get(to).is_some_and(|at| at.elapsed() < JUST_LOST)
                        || mesh.started.elapsed() < JUST_LOST && mesh.pins.contains_key(to);
                    return Err(if soon { NotOpened::Yet(detail) } else { NotOpened::Never(detail) });
                };
                // (a host whose code is from before operators would take this chat's tools for this machine's own)
                let told = mesh.records.get(to).is_some_and(|r| r.info.acts == Some(true))
                    || mesh.links.get(&link).is_some_and(|l| l.peer.id == to && l.peer.acts == Some(true));
                if acts.is_some() && !told {
                    return Err(NotOpened::Never(say_with("access.host_older", &[("host", label.into())])));
                }
                let mut others = avoid.clone();
                others.insert(link);
                let another = mesh.routes_but(&local, &others).contains_key(to);
                let (tx, rx) = mpsc::unbounded_channel();
                let tunnel = mesh
                    .tunnels
                    .open(link, End::Here(tx, to.to_owned()))
                    .expect("live link");
                let body = SignedOut {
                    to,
                    from: &local,
                    time: now() as i64,
                    nonce: new_id().replace('-', ""),
                    sender: sender.as_ref(),
                    card,
                    acting: acts.and_then(|a| a.acting.as_deref()),
                    most: acts.and_then(|a| a.most),
                };
                let signed = serde_json::to_string(&body).unwrap_or_default();
                let frame = wire::Open {
                    to: Some(to.to_owned()),
                    from: Some(local.clone()),
                    ttl: Some(constants::TTL.into()),
                    sender,
                    sig: Some(STANDARD.encode(mesh.key.sign(signed.as_bytes()).as_ref())),
                    signed: Some(signed),
                    ..Default::default()
                };
                mesh.tunnels.say(link, tunnel, Frame::Open(frame));
                Ok(Opening { link, tunnel, rx, label, another })
            }
        }
    }

    /// A tunnel to member to, open: by another way if one drops or doesn't answer, waiting a while (HOLD) for one to
    /// come back if there's none. Nothing's been asked over it yet, so trying again asks nothing twice.
    async fn reach(
        host: &Host,
        to: Option<&str>,
        sender: Option<wire::Sender>,
        acts: Option<&Origin>,
    ) -> Result<(u64, Tunnel, mpsc::UnboundedReceiver<Told>, String), String> {
        let began = Instant::now();
        // (only for a chat's tools: what this machine's own user opens takes no lock of the host's)
        let acts = acts.and_then(|a| Acts::of(&host.lock().unwrap(), a));
        let mut avoid = BTreeSet::new();
        let mut said = None;
        loop {
            let moved = host.fixed.tunnels.moved.notified();
            tokio::pin!(moved);
            moved.as_mut().enable();
            let opening = host.fixed.mesh.state().open_tunnel(to, sender.clone(), acts.as_ref(), &avoid);
            let mut way = match opening {
                Ok(way) => way,
                Err(NotOpened::Never(why)) => return Err(said.unwrap_or(why)),
                Err(NotOpened::Yet(why)) => {
                    if began.elapsed() > HOLD {
                        return Err(said.unwrap_or(why));
                    }
                    // (each way's been tried: from the first again, as the mesh changes, or in a moment)
                    let wait = Duration::from_millis(if avoid.is_empty() { 1000 } else { 250 });
                    avoid.clear();
                    let _ = timeout(wait, moved).await;
                    continue;
                }
            };
            let left = OPEN.saturating_sub(began.elapsed()).max(Duration::from_secs(1));
            let wait = if way.another { TRY_ANOTHER.min(left) } else { left };
            let late = match timeout(wait, way.rx.recv()).await {
                Ok(Some(Told::Opened)) => return Ok((way.link, way.tunnel, way.rx, way.label)),
                Ok(Some(Told::Close(Some(why)))) if !passing(&why) && !why.is_empty() => return Err(why),
                Ok(Some(Told::Close(why))) => {
                    said = why.or(said);
                    began.elapsed() > HOLD
                }
                _ => {
                    said = Some(format!("{} didn't answer", way.label));
                    !way.another
                }
            };
            host.fixed.tunnels.done(way.link, way.tunnel);
            if late {
                return Err(said.unwrap_or_else(|| format!("{} didn't answer", way.label)));
            }
            avoid.insert(way.link);
        }
    }

    /// Requests to member to's host, sent in turn on one tunnel past
    /// hello: their answers in order (an error answer's text as Err in its place); Err if it can't
    /// be reached, or the tunnel's lost before they're answered.
    pub(crate) async fn ask_all<M: baude_wire::Message + Clone>(
        host: &Host,
        to: &str,
        msgs: &[M],
        wait: Duration,
    ) -> Result<Vec<Result<Answer, String>>, String> {
        let (link, tunnel, mut rx, _) = Self::reach(host, Some(to), None, None).await?;
        let result = async {
            let hello = encode(wire::Hello {
                client: Some("tool".into()),
                version: Some(constants::VERSION.into()),
                ..Default::default()
            });
            // (each request as it's sent: the wire's own, numbered in turn)
            let asked: Vec<Msg> = std::iter::once(hello)
                .chain(msgs.iter().enumerate().map(|(n, msg)| {
                    let mut msg = encode(msg.clone());
                    if let Some(m) = msg.as_object_mut() {
                        m.insert("req".into(), Value::from(n as u64 + 1));
                    }
                    msg
                }))
                .filter_map(|m| serde_json::from_value(m).ok())
                .collect();
            let mut out = Vec::new();
            for (n, msg) in asked.into_iter().enumerate() {
                host.fixed.tunnels.say(link, tunnel, Frame::data(msg));
                let got = loop {
                    let lost = || "lost the connection to its host before it answered".to_owned();
                    let msg = match timeout(wait.max(Duration::from_secs(10)), rx.recv()).await {
                        Ok(Some(Told::Data(msg))) => msg,
                        Ok(Some(Told::Opened)) => continue,
                        _ => return Err(lost()),
                    };
                    let got = Answer(msg);
                    let head = got.head();
                    if n == 0 && head.op.as_deref() == Some("hello") || n > 0 && head.req == Some(n as i64) {
                        break got;
                    }
                };
                if n > 0 {
                    let head = got.head();
                    out.push(if head.op.as_deref() == Some("error") {
                        Err(head.error.unwrap_or_else(|| "refused".into()))
                    } else {
                        Ok(got)
                    });
                }
            }
            Ok(out)
        }
        .await;
        host.fixed.tunnels.done(link, tunnel);
        result
    }

    /// (acts: the chat whose tools ask it, where it acts for another than this machine's user, or for less)
    pub async fn relay<R, W>(host: Host, input: LineReader<BufReader<R>>, mut writer: W, r: wire::Relay, acts: Option<Origin>)
    where
        R: AsyncRead + Unpin,
        W: AsyncWrite + Unpin,
    {
        let sender = relay_sender(&host.lock().unwrap(), r.r#as.as_deref(), r.as_meta == Some(true), r.as_agent.as_deref());
        match Self::reach(&host, r.to.as_deref().filter(|t| crate::state::is_id(t)), sender, acts.as_ref()).await {
            Ok((link, tunnel, rx, _)) => {
                let relayed = encode(wire::Relayed { req: r.req.clone(), to: r.to.clone(), ..Default::default() });
                if send(&mut writer, &relayed).await {
                    pump(&host, link, tunnel, input, writer, rx).await;
                } else {
                    host.fixed.tunnels.done(link, tunnel);
                }
            }
            Err(detail) => {
                send(&mut writer, &encode(crate::server::failed(r.req.clone(), detail))).await;
            }
        }
    }
}

/// A try at a link let go of for a new one (dial_once's failure).
const ANEW: &str = "tried anew";

/// What trying comes to; or ANEW, if there's news of the network once it's been tried FRESH: a connection begun with no
/// network waits out its time however soon the network's back.
async fn or_anew<T>(anew: &Notify, trying: impl Future<Output = Result<T, (String, bool)>>) -> Result<T, (String, bool)> {
    let began = Instant::now();
    tokio::pin!(trying);
    loop {
        tokio::select! {
            biased;
            got = &mut trying => return got,
            () = anew.notified() => if began.elapsed() >= FRESH { return Err((ANEW.into(), false)) },
        }
    }
}

/// A tunnel being opened: its link and number, what's told of it, the member's name, and whether there's another way.
struct Opening {
    link: u64,
    tunnel: Tunnel,
    rx: mpsc::UnboundedReceiver<Told>,
    label: String,
    another: bool,
}

/// Why there's no tunnel: there's no way there yet, or it's no use waiting for one.
enum NotOpened {
    Yet(String),
    Never(String),
}

/// Is why a tunnel wasn't opened that a link on the way went, or a member on it hadn't heard of one yet (what another
/// way, or another try, may not meet)?
fn passing(why: &str) -> bool {
    why.starts_with("the link to ") && why.ends_with(" dropped") || why.contains(" has no way to ")
}

/// A tunnel's end here, from its frames to input and output's program, till either's done.
/// (Reading what the program says never waits for it to read what it's told: both can have much to say at once. It's
/// told this host is there (a ping) whatever's on the way: a tunnel whose link is gone is closed, so one that isn't
/// is only slow.)
async fn pump<R, W>(
    host: &Host,
    link: u64,
    tunnel: Tunnel,
    mut input: LineReader<BufReader<R>>,
    mut writer: W,
    mut rx: mpsc::UnboundedReceiver<Told>,
) where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let out = host.fixed.tunnels.out(link);
    if let Some(out) = out {
        let told = async {
            let mut ping = tokio::time::interval(PING);
            ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                let msg = tokio::select! {
                    frame = rx.recv() => match frame {
                        Some(Told::Data(msg)) => Value::Object(msg.into_iter().collect()),
                        Some(Told::Close(_)) | None => break,
                        Some(Told::Opened) => continue,
                    },
                    _ = ping.tick() => encode(wire::Ping::default()),
                };
                if !send(&mut writer, &msg).await {
                    break;
                }
            }
        };
        let says = async {
            loop {
                // (what the tunnel has waiting goes first: the program's held up, not this host's memory filled; never
                // so long that it takes this end for gone)
                let _ = timeout(SILENT / 2, out.room(tunnel.queue())).await;
                let Ok(Some(msg)) = read_within(&mut input, SILENT).await else { break };
                // (a line to the host at the tunnel's other end: any of its messages, passed on unread)
                let Ok(msg) = serde_json::from_value::<Msg>(msg) else { continue };
                let goes = goes(&msg);
                out.push(tunnel.queue(), Frame::data(msg).of(tunnel).line(), goes);
            }
        };
        tokio::select! {
            () = told => {}
            () = says => {}
        }
    }
    host.fixed.tunnels.done(link, tunnel);
}

/// Who a relay's from (its as, as_meta or as_agent), as the host at its other end is told.
pub(crate) fn relay_sender(server: &Server, as_: Option<&str>, as_meta: bool, as_agent: Option<&str>) -> Option<wire::Sender> {
    let source = as_.filter(|a| crate::state::is_id(a)).and_then(|id| server.sessions.get(id));
    let host = || SenderGiven {
        host: Some(server.id().to_owned()),
        host_name: Some(server.name().to_owned()),
        ..Default::default()
    };
    if as_meta || (as_.is_none_or(str::is_empty) && as_agent.is_some_and(|a| !a.is_empty())) {
        return Some(clean_sender(&SenderGiven {
            kind: Some("chat".into()),
            name: Some(if as_meta { "Meta".to_owned() } else { as_agent.unwrap_or_default().to_owned() }),
            ..host()
        }));
    }
    let source = source?;
    let bot = source.meta.bot_name().filter(|n| !n.is_empty());
    Some(clean_sender(&SenderGiven {
        kind: Some(if bot.is_some() { "bot" } else { "chat" }.into()),
        name: bot.map(str::to_owned).or_else(|| source.title()),
        session: Some(source.session_id().to_owned()),
        ..host()
    }))
}

/// Who a message or tunnel's from, as given (another member's, a head's): each field read leniently.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct SenderGiven {
    #[serde(deserialize_with = "crate::given::string")]
    pub kind: Option<String>,
    #[serde(deserialize_with = "crate::given::string")]
    pub name: Option<String>,
    #[serde(deserialize_with = "crate::given::string")]
    pub host: Option<String>,
    #[serde(deserialize_with = "crate::given::string")]
    pub host_name: Option<String>,
    #[serde(deserialize_with = "crate::given::string")]
    pub session: Option<String>,
    #[serde(deserialize_with = "crate::given::string")]
    pub bot: Option<String>,
    #[serde(deserialize_with = "crate::given::string")]
    pub task: Option<String>,
    #[serde(deserialize_with = "crate::given::string")]
    pub task_name: Option<String>,
    #[serde(deserialize_with = "crate::given::string")]
    pub run: Option<String>,
    #[serde(deserialize_with = "crate::given::string")]
    pub over: Option<String>,
    /// (never as another member says it: its connection's own, put on here)
    #[serde(skip)]
    pub operator: Option<String>,
}

impl From<&wire::Sender> for SenderGiven {
    fn from(s: &wire::Sender) -> Self {
        SenderGiven {
            kind: Some(crate::state::tag(&s.kind)),
            name: s.name.clone(),
            host: s.host.clone(),
            host_name: s.host_name.clone(),
            session: s.session.clone(),
            bot: s.bot.clone(),
            task: s.task.clone(),
            task_name: s.task_name.clone(),
            run: s.run.clone(),
            over: s.over.map(|o| crate::state::tag(&o)),
            operator: s.operator.clone().flatten(),
        }
    }
}

/// A sender as it's passed on: each of its texts tidied (120 characters, a blank one left out), its kind one of the
/// wire's (a host's, else).
pub(crate) fn clean_sender(s: &SenderGiven) -> wire::Sender {
    let tidy = |t: &Option<String>| t.as_deref().filter(|t| !t.trim().is_empty()).map(|t| crate::state::tidy(t, 120));
    fn read<T: serde::de::DeserializeOwned>(t: &Option<String>) -> Option<T> {
        t.as_deref().and_then(|t| serde_json::from_value(Value::String(t.to_owned())).ok())
    }
    wire::Sender {
        kind: read(&s.kind).unwrap_or(wire::SenderKind::Host),
        name: tidy(&s.name),
        host: tidy(&s.host),
        host_name: tidy(&s.host_name),
        session: tidy(&s.session),
        bot: tidy(&s.bot),
        task: tidy(&s.task),
        task_name: tidy(&s.task_name),
        run: tidy(&s.run),
        over: read(&s.over),
        operator: s.operator.clone().map(Some),
    }
}

impl From<&wire::HostHello> for HelloGiven {
    fn from(h: &wire::HostHello) -> Self {
        HelloGiven {
            id: Some(h.id.clone()),
            name: h.name.clone(),
            group: h.group.clone(),
            host: h.host.clone(),
            version: h.version.as_ref().and_then(|v| v.as_i64()).map(crate::given::Scalar::Int),
            bonjour: h.bonjour.clone(),
            dial: h.dial.map(crate::given::Scalar::Flag),
            key: h.key.clone(),
            addresses: h.addresses.clone().unwrap_or_default(),
            parts: h.parts.map(crate::given::Scalar::Flag),
            acts: h.acts.map(crate::given::Scalar::Flag),
            operator: h.operator.clone(),
        }
    }
}

/// A host's hello as another gives it, cleaned: its id (one), name, group, host, version, how it's dialed, its key.
fn peer_hello(value: &HelloGiven) -> Option<wire::HostHello> {
    let member = value.id.as_deref().filter(|m| crate::state::is_id(m))?;
    Some(wire::HostHello {
        id: member.to_owned(),
        name: Some(value.name.as_deref().filter(|n| !n.is_empty()).map_or_else(|| shorten(member, 8), |n| shorten(n, 64))),
        group: Some(shorten(value.group.as_deref().unwrap_or_default(), 64)),
        host: Some(shorten(value.host.as_deref().unwrap_or_default(), 255)),
        version: Some(match value.version {
            Some(crate::given::Scalar::Int(v)) => v.into(),
            _ => 0.into(),
        }),
        bonjour: value.bonjour.as_deref().map(|b| shorten(b, 255)),
        dial: (value.dial == Some(crate::given::Scalar::Flag(false))).then_some(false),
        key: value.key.as_deref().and_then(valid_key).map(str::to_owned),
        addresses: Some(value.addresses.iter().filter(|a| crate::tailnet::valid(a).is_some()).take(4).cloned().collect::<Vec<_>>())
            .filter(|a| !a.is_empty()),
        parts: (value.parts == Some(crate::given::Scalar::Flag(true))).then_some(true),
        acts: (value.acts == Some(crate::given::Scalar::Flag(true))).then_some(true),
        operator: value.operator.clone(),
    })
}

/// A signed open's body, as its opener wrote it.
#[derive(Deserialize)]
struct Signed {
    #[serde(default, deserialize_with = "crate::given::string")]
    to: Option<String>,
    #[serde(default, deserialize_with = "crate::given::string")]
    from: Option<String>,
    #[serde(default, deserialize_with = "crate::given::whole")]
    time: Option<i64>,
    #[serde(default, deserialize_with = "crate::given::string")]
    nonce: Option<String>,
    #[serde(default, deserialize_with = "crate::given::lenient")]
    sender: Option<SenderGiven>,
    #[serde(default, deserialize_with = "crate::given::lenient")]
    card: Option<wire::OperatorCard>,
    #[serde(default, deserialize_with = "crate::given::string")]
    acting: Option<String>,
    #[serde(default)]
    most: Option<crate::given::Lenient<Option<Level>>>,
}

/// A signed open's body, as this host writes it.
#[derive(Serialize)]
struct SignedOut<'a> {
    to: &'a str,
    from: &'a str,
    time: i64,
    nonce: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    sender: Option<&'a wire::Sender>,
    #[serde(skip_serializing_if = "Option::is_none")]
    card: Option<wire::OperatorCard>,
    #[serde(skip_serializing_if = "Option::is_none")]
    acting: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    most: Option<Level>,
}

/// Another host's answer, as a tunnel brings it: one of the wire's replies (any of them), read by its asker as the
/// type it expects.
pub(crate) struct Answer(Msg);

/// What every answer says of itself.
#[derive(Default, Deserialize)]
#[serde(default)]
struct AnswerHead {
    #[serde(deserialize_with = "crate::given::string")]
    op: Option<String>,
    #[serde(deserialize_with = "crate::given::whole")]
    req: Option<i64>,
    #[serde(deserialize_with = "crate::given::string")]
    error: Option<String>,
}

impl Answer {
    fn head(&self) -> AnswerHead {
        serde_json::to_value(&self.0).ok().and_then(|v| AnswerHead::deserialize(v).ok()).unwrap_or_default()
    }

    /// The answer as T (the reply its request's answered with).
    pub fn as_<T: serde::de::DeserializeOwned>(&self) -> Result<T, String> {
        serde_json::from_value(Value::Object(self.0.clone().into_iter().collect())).map_err(|e| e.to_string())
    }
}

fn valid_key(key: &str) -> Option<&str> {
    (key.len() == 44 && STANDARD.decode(key).ok()?.len() == 32).then_some(key)
}

/// Is sig (base64) body's, signed with key (Ed25519's public half, in base64)?
pub(crate) fn signed_by(key: &str, body: &[u8], sig: &str) -> bool {
    let (Ok(key), Ok(sig)) = (STANDARD.decode(key), STANDARD.decode(sig)) else {
        return false;
    };
    UnparsedPublicKey::new(&ED25519, key).verify(body, &sig).is_ok()
}

fn wrong_key(peer: &wire::HostHello) -> String {
    format!(
        "{} has another key than the one it was first linked with: unlink it to link it again",
        peer.name.as_deref().unwrap_or_default()
    )
}

/// Why an isolated host (Mesh.isolated) links to nothing.
fn isolated_text(dir: &Path) -> String {
    format!(
        "this host keeps its state in {} rather than this user's own, so it's in no mesh (start it with --mesh to link it)",
        dir.display()
    )
}

/// A link to a socket in a folder that's gone, never once made: a test host's, left behind. (300 of them, from a test
/// that found the real host, were each tried for ever, and every try told to every app: they're let go of as they're
/// read.)
fn leftover(link: &KeptLink) -> bool {
    link.where_.via == WhereVia::Unix
        && link.id.is_none()
        && link
            .where_
            .path
            .as_deref()
            .is_some_and(|p| Path::new(p).parent().is_some_and(|dir| !dir.as_os_str().is_empty() && !dir.exists()))
}

/// Whether where is a place a link can be made to from here: a socket's path, or an ssh destination.
fn dialable(where_: &Where) -> bool {
    match where_.via {
        WhereVia::Unix => where_.path.is_some(),
        WhereVia::Ssh => where_.dest.as_deref().is_some_and(is_ssh_dest),
        _ => false,
    }
}

async fn answer<R: AsyncRead + Unpin, T: serde::de::DeserializeOwned>(
    input: &mut LineReader<BufReader<R>>,
    wait: Duration,
) -> Option<T> {
    #[derive(Deserialize)]
    struct Op {
        #[serde(default, deserialize_with = "crate::given::string")]
        op: Option<String>,
    }
    timeout(wait, async {
        while let Ok(Some(frame)) = input.read().await {
            if Op::deserialize(&frame).ok()?.op.as_deref() != Some("ping") {
                return T::deserialize(frame).ok();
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

/// Where a host process is, as people say it: user@host, through the mesh, or local.
pub(crate) fn said_where(place: &Where) -> String {
    match place.via {
        WhereVia::Mesh => say("senders.through_mesh", &[]),
        WhereVia::Ssh => place.dest.clone().unwrap_or_default(),
        _ => say("senders.local", &[]),
    }
}

/// Of a pass's failures ((place, error, reached), in the order tried; reached: a host process answered, and turned
/// it down), the error that says most of why there's no link: a host's own word; else a name that resolved and
/// answered (refused, keys, timed out); else that none resolved. Said with the name it was.
fn telling(failed: &[(Place, String, bool)]) -> Option<String> {
    if failed.is_empty() {
        return None;
    }
    if failed
        .iter()
        .all(|(_, e, reached)| unresolved(e) && !reached)
    {
        let names: Vec<String> = failed.iter().map(|(p, _, _)| p.key()).collect();
        return Some(say_with(
            "host_status.none_resolved",
            &[("names", (names.join(", ")).into())],
        ));
    }
    let (place, error, reached) = failed
        .iter()
        .find(|f| f.2)
        .or_else(|| failed.iter().find(|f| matches!(f.0, Place::At(_)) && !unresolved(&f.1)))
        .or_else(|| failed.iter().find(|f| !unresolved(&f.1)))?;
    if *reached {
        return Some(error.clone());
    }
    let Place::At(place) = place else {
        return Some(error.clone());
    };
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
    /// (link: one between members, kept for days: a connection of its own, not one shared with an app's (whose bytes it
    /// would wait behind, and with whose end it would go), compressed: it's JSON.)
    pub(crate) async fn open(place: &Where, link: bool) -> Result<Self, String> {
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
            .filter(|dest| is_ssh_dest(dest))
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
        if link {
            ssh.args(["-o", "Compression=yes"]);
        }
        if let Some(control) = control_path(dest).filter(|_| !link) {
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
        let links: Vec<KeptLink> = file.links;
        assert_eq!(json!(links), was["links"]);
        assert_eq!(json!(file.found).as_array().map(Vec::len), was["found"].as_array().map(Vec::len));
        assert!(links.iter().all(|l| dialable(&l.where_)));
    }
}

#[cfg(test)]
mod gone_tests {
    use super::*;

    const A: &str = "11111111-1111-4111-8111-111111111111";
    const B: &str = "22222222-2222-4222-8222-222222222222";
    const C: &str = "33333333-3333-4333-8333-333333333333";

    fn state() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let key = STANDARD.encode([7u8; 32]);
        fs::write(dir.path().join("mesh-pins.json"), json!({A: key, B: key, C: key}).to_string()).unwrap();
        fs::write(
            dir.path().join("links.json"),
            json!({"links":[{"where":{"via":"ssh","dest":"me@far"},"id":B,"name":"far"}],
                   "found":[{"id":C,"name":"near","seen":now(),"names":["near"]}]})
            .to_string(),
        )
        .unwrap();
        dir
    }

    /// P201: a member learned of through another (its record come over a link) is one to link to directly, over
    /// ssh at the names it's known by; not one unlinked, refused, turned off, already linked or being dialled.
    #[test]
    fn a_member_learned_through_another_is_linked_to_directly() {
        let dir = state();
        let mut mesh = Mesh::load(dir.path(), false).unwrap();
        let local = "local-host-id";
        let far = "a-member-learned-of";
        assert!(!mesh.wants(local, far, None), "never heard of");
        let info = wire::MemberInfo { name: Some("studio".into()), host: Some("studio.lan".into()), ..Default::default() };
        mesh.records.insert(far.into(), Record { id: far.into(), seq: 1.into(), info, links: vec![B.into()] });
        assert!(mesh.wants(local, far, None));
        assert!(!mesh.wants(local, local, None), "not itself");
        let places: Vec<String> = mesh.places(far).iter().map(Place::key).collect();
        assert!(places.iter().any(|d| d.contains("studio.lan")) && places.iter().any(|d| d.contains("studio.local")), "{places:?}");
        for gone in [&mut mesh.unlinked, &mut mesh.refused, &mut mesh.inactive] {
            gone.insert(far.into());
        }
        assert!(!mesh.wants(local, far, None), "unlinked, refused or turned off by hand: left");
    }

    /// A host on a state folder of its own keeps its pins but dials none of the links saved there.
    #[test]
    fn an_isolated_host_dials_no_saved_link() {
        let dir = state();
        let mesh = Mesh::load(dir.path(), true).unwrap();
        assert!(mesh.isolated && mesh.configured.is_empty() && mesh.found.is_empty());
        let mesh = Mesh::load(dir.path(), false).unwrap();
        assert_eq!(mesh.configured.len(), 1);
        assert_eq!(mesh.found.len(), 1);
    }

    /// A socket never linked to, in a folder that's gone, is let go of as the links are read; one whose host is only
    /// stopped, or that's been linked to, is kept.
    #[test]
    fn links_a_test_left_behind_are_let_go_of() {
        let dir = state();
        let here = dir.path().join("stopped.sock");
        let unix = |path: &str, id: Option<&str>| json!({"where": {"via": "unix", "path": path}, "id": id, "name": null});
        let links = json!({"links": [
            unix("/gone-with-its-test/gone-1.sock", None),
            unix("/gone-with-its-test/known.sock", Some(A)),
            unix(here.to_str().unwrap(), None),
        ]});
        fs::write(dir.path().join("links.json"), links.to_string()).unwrap();
        let mesh = Mesh::load(dir.path(), false).unwrap();
        let kept: Vec<_> = mesh.configured.values().filter_map(|o| o.where_.path.clone()).collect();
        assert_eq!(kept, ["/gone-with-its-test/known.sock", here.to_str().unwrap()]);
    }

    /// A pin not reached for KEEP_FOUND_S is forgotten (and its time with it); one reached now, or named by a link
    /// made from here, is kept.
    #[test]
    fn members_gone_a_week_are_forgotten() {
        let dir = state();
        let mut mesh = Mesh::load(dir.path(), false).unwrap();
        let later = now() + KEEP_FOUND_S + 60.0;
        let reached = BTreeMap::from([(C.to_owned(), (2, 0))]);
        let gone = mesh.gone(dir.path(), &reached, later);
        assert_eq!(gone, [A]);
        mesh.forget(dir.path(), &gone);
        assert_eq!(mesh.pins.keys().collect::<Vec<_>>(), [B, C]);
        let kept: BTreeMap<String, String> =
            serde_json::from_slice(&fs::read(dir.path().join("mesh-pins.json")).unwrap()).unwrap();
        assert_eq!(kept.keys().collect::<Vec<_>>(), [B, C]);
        let seen: BTreeMap<String, f64> =
            serde_json::from_slice(&fs::read(dir.path().join("mesh-seen.json")).unwrap()).unwrap();
        // (as near as JSON's numbers are read back)
        assert!((seen[C] - later).abs() < 0.001);
        assert!(!seen.contains_key(A));
        // (reloaded: the times kept, not taken as new)
        let mut mesh = Mesh::load(dir.path(), false).unwrap();
        let gone = mesh.gone(dir.path(), &BTreeMap::new(), later + 2.0 * KEEP_FOUND_S);
        mesh.forget(dir.path(), &gone);
        assert_eq!(mesh.pins.keys().collect::<Vec<_>>(), [B]);
    }
}
