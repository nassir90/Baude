//! Links straight between members on one Tailscale network or one LAN, with no ssh: two Macs with Remote Login off can't
//! be linked by ssh from either end, and were only ever as well linked as the host between them.
//!
//! A host in a mesh listens on its Tailscale address, and on its address on the LAN its traffic goes out by (those
//! alone: never every address, one that isn't a private network's, or a VPN's), and says so in its record (addresses).
//! Tailscale carries what's said encrypted, between machines of its own; on a LAN it goes over TLS, which only a member
//! whose key the mesh has gets through (lantls.rs). On top of either, each end signs the other's nonce with the key the
//! mesh has pinned for it, so what's there is the member it says it is. All a connection here can become is a link
//! between members (Mesh::join), as the one through others already gives them: it's never a head's connection, and a
//! member unlinked, deactivated or not yet known by its key is turned away.

use std::{
    collections::BTreeMap,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

use baude_wire::{LineReader, types as wire};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::{OwnedSemaphorePermit, Semaphore},
    time::timeout,
};
use tokio_rustls::{TlsAcceptor, TlsConnector, rustls::pki_types::ServerName};

use crate::{mesh::Mesh, meshlink::read_within, ownwatch::ServerLock, server::Host, state::new_id};

/// Each step of a meeting has this long.
const STEP: Duration = Duration::from_secs(10);
/// An address on the same LAN answers sooner than this, if it's there.
const LAN_REACH: Duration = Duration::from_secs(3);
/// The longest line before both ends are known.
const LINE_MAX: usize = 16 * 1024;
/// Connections not yet known, at most.
const MEETING_MAX: usize = 32;
/// Of those, from one address.
const CALLER_MAX: usize = 8;
/// How often this machine's addresses are looked at.
const LOOK: Duration = Duration::from_secs(5);

/// The address to listen on instead of Tailscale's (a test's 127.0.0.1), or "off" for none.
fn given() -> Option<String> {
    std::env::var("BAUDE_MESH_ADDRESS").ok().filter(|a| !a.is_empty())
}

/// Tailscale's addresses are out of 100.64.0.0/10.
fn tailscale(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 100 && b & 0xc0 == 64
}

/// One of this machine's IPv4 addresses, as its interfaces have it.
#[cfg(unix)]
struct Held {
    interface: String,
    flags: libc::c_uint,
    ip: Ipv4Addr,
    mask: Ipv4Addr,
}

#[cfg(unix)]
impl Held {
    fn is(&self, flag: libc::c_int) -> bool {
        self.flags & flag as libc::c_uint != 0
    }

    /// Is it one on its own LAN: a private network's, with others on it to call out to, and no tunnel's? (A VPN's
    /// interface goes from point to point, whatever it's called; one that acts as a network card is told by its name.)
    fn on_a_lan(&self) -> bool {
        const TUNNELS: &[&str] = &["utun", "tun", "tap", "wg", "ppp", "ipsec", "tailscale", "zt", "feth", "gif", "stf"];
        self.ip.is_private()
            && u32::from(self.mask).leading_ones() < 31
            && self.is(libc::IFF_BROADCAST)
            && !self.is(libc::IFF_POINTOPOINT)
            && !self.is(libc::IFF_LOOPBACK)
            && !TUNNELS.iter().any(|t| self.interface.starts_with(t))
    }
}

/// This machine's IPv4 addresses, of the interfaces that are up.
#[cfg(unix)]
fn held() -> Vec<Held> {
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    let mut out = Vec::new();
    // SAFETY: getifaddrs fills list, let go of below; each entry's pointers are looked at only if they aren't null, an
    // address read as IPv4 only if its family says so.
    unsafe {
        if libc::getifaddrs(&raw mut list) != 0 {
            return out;
        }
        let ipv4 = |at: *const libc::sockaddr| {
            (!at.is_null() && i32::from((*at).sa_family) == libc::AF_INET)
                .then(|| Ipv4Addr::from(u32::from_be((*at.cast::<libc::sockaddr_in>()).sin_addr.s_addr)))
        };
        let mut at = list;
        while !at.is_null() {
            let entry = &*at;
            if let (Some(ip), Some(mask)) = (ipv4(entry.ifa_addr), ipv4(entry.ifa_netmask)) {
                let interface = std::ffi::CStr::from_ptr(entry.ifa_name).to_string_lossy().into_owned();
                out.push(Held { interface, flags: entry.ifa_flags, ip, mask });
            }
            at = entry.ifa_next;
        }
        libc::freeifaddrs(list);
    }
    out.retain(|h| h.is(libc::IFF_UP));
    out
}

/// This machine's address on its Tailscale network, if it's on one.
#[cfg(unix)]
fn address() -> Option<IpAddr> {
    if let Some(given) = given() {
        return given.parse().ok();
    }
    // (a carrier's own network hands out the same range: only a tunnel's interface, an address of its own)
    held()
        .into_iter()
        .find(|h| {
            (h.interface.starts_with("tailscale") || h.interface.starts_with("utun"))
                && h.mask == Ipv4Addr::BROADCAST
                && tailscale(h.ip)
        })
        .map(|h| IpAddr::V4(h.ip))
}

/// (not looked for on Windows yet: it links to others' addresses, and isn't linked to at one)
#[cfg(not(unix))]
fn address() -> Option<IpAddr> {
    given()?.parse().ok()
}

/// As BAUDE_MESH_ADDRESS, for the LAN's: a test's 127.0.0.1, or "off" for none. With only that one given, none.
fn given_lan() -> Option<String> {
    let given_lan = std::env::var("BAUDE_MESH_LAN").ok().filter(|a| !a.is_empty());
    given_lan.or_else(|| given().map(|_| "off".into()))
}

/// This machine's address on a LAN, and how many of its bits are the LAN's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Lan {
    ip: Ipv4Addr,
    bits: u8,
}

impl Lan {
    /// Is ip on it too? (One like it may be on another LAN altogether: a member's told by its key, not by this.)
    pub(crate) fn has(self, ip: IpAddr) -> bool {
        let mask = u32::MAX.checked_shl(32 - u32::from(self.bits.min(32))).unwrap_or(0);
        matches!(ip, IpAddr::V4(ip) if u32::from(ip) & mask == u32::from(self.ip) & mask)
    }
}

/// The LAN this machine's traffic goes out by, if it does by one: a private network's address, not a VPN's.
#[cfg(unix)]
fn lan() -> Option<Lan> {
    if let Some(given) = given_lan() {
        return Some(Lan { ip: given.parse().ok()?, bits: 8 });
    }
    // (only the way there's looked up: nothing's sent)
    let out = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    out.connect("192.0.2.1:9").ok()?;
    let IpAddr::V4(ip) = out.local_addr().ok()?.ip() else { return None };
    let held = held().into_iter().find(|h| h.ip == ip)?;
    held.on_a_lan().then(|| Lan { ip, bits: u32::from(held.mask).leading_ones() as u8 })
}

/// (not looked for on Windows yet: no links over a LAN there, to it or from it)
#[cfg(not(unix))]
fn lan() -> Option<Lan> {
    Some(Lan { ip: given_lan()?.parse().ok()?, bits: 8 })
}

/// How what's said to an address is protected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Way {
    /// By Tailscale.
    Tailscale,
    /// By TLS (lantls).
    Lan,
}

/// Which an address goes by; None for one that's neither Tailscale's nor a private network's.
pub(crate) fn way(ip: IpAddr) -> Option<Way> {
    let IpAddr::V4(ip) = ip else { return None };
    if tailscale(ip) {
        return Some(Way::Tailscale);
    }
    let a_tests = |given: Option<String>| ip.is_loopback() && given.is_some_and(|g| g != "off");
    if ip.is_private() || a_tests(given_lan()) {
        return Some(Way::Lan);
    }
    a_tests(given()).then_some(Way::Tailscale)
}

/// Is it an address a member can be linked to at, as its record gives it?
pub(crate) fn valid(text: &str) -> Option<SocketAddr> {
    let at: SocketAddr = text.parse().ok()?;
    // (a LAN has other machines on it: a member's record can't send this host to their usual services)
    match way(at.ip())? {
        Way::Tailscale => at.port() != 0,
        Way::Lan => at.port() >= 32_768,
    }
    .then_some(at)
}

/// The port a member listens on, the same each time it starts: one that remembers it finds it again.
fn port(member: &str) -> u16 {
    let hash = sha1_smol::Sha1::from(member).digest().bytes();
    47_000 + u16::from_be_bytes([hash[0], hash[1]]) % 1000
}

/// Listens at this machine's addresses (its LAN's and Tailscale's), whatever they are by now, for as long as host runs.
pub(crate) async fn listen(host: Weak<ServerLock>, member: String) {
    let mut at: BTreeMap<IpAddr, (SocketAddr, tokio::task::JoinHandle<()>)> = BTreeMap::new();
    let mut said = (Vec::new(), None);
    loop {
        let (tailscale, lan) = tokio::task::spawn_blocking(|| (address(), lan())).await.unwrap_or_default();
        // (on a LAN only once there's a member who could come: a machine on its own isn't there for anyone)
        let lan = lan.filter(|_| host.upgrade().is_some_and(|h| h.lock().unwrap().mesh.knows_members()));
        // (the LAN's first: nearer, and there with Tailscale off)
        let now: Vec<IpAddr> = lan.map(|l| IpAddr::V4(l.ip)).into_iter().chain(tailscale).collect();
        at.retain(|ip, (_, task)| {
            let keep = now.contains(ip) && !task.is_finished();
            if !keep {
                task.abort();
            }
            keep
        });
        let Some(host) = host.upgrade() else {
            at.values().for_each(|(_, task)| task.abort());
            return;
        };
        for ip in &now {
            let Some(way) = way(*ip).filter(|_| !at.contains_key(ip)) else { continue };
            // (one that couldn't be listened on is tried again)
            let listener = match TcpListener::bind((*ip, port(&member))).await {
                Ok(l) => l,
                Err(_) => match TcpListener::bind((*ip, 0)).await {
                    Ok(l) => l,
                    Err(_) => continue,
                },
            };
            let Ok(local) = listener.local_addr() else { continue };
            at.insert(*ip, (local, tokio::spawn(accept(Arc::downgrade(&host), listener, way))));
        }
        let saying = (now.iter().filter_map(|ip| Some(at.get(ip)?.0.to_string())).collect(), lan);
        if saying != said {
            Mesh::listening(&host, saying.0.clone(), lan);
            said = saying;
        }
        let (stopped, moved) = {
            let server = host.lock().unwrap();
            (server.stopped, server.mesh.network_moved())
        };
        drop(host);
        if stopped {
            at.values().for_each(|(_, task)| task.abort());
            return;
        }
        // (looked at again at once as the network changes: the links tried then go by the LAN it's on now)
        let _ = timeout(LOOK, moved.notified()).await;
    }
}

/// How many connections not yet known there are from each address, so one machine can't take every seat (MEETING_MAX).
#[derive(Clone, Default)]
struct Callers(Arc<Mutex<BTreeMap<IpAddr, usize>>>);

struct Caller(Callers, IpAddr);

impl Callers {
    fn come(&self, from: IpAddr) -> Option<Caller> {
        let mut callers = self.0.lock().unwrap();
        let count = callers.entry(from).or_default();
        if *count >= CALLER_MAX {
            return None;
        }
        *count += 1;
        Some(Caller(self.clone(), from))
    }
}

impl Drop for Caller {
    fn drop(&mut self) {
        let mut callers = self.0.0.lock().unwrap();
        if let Some(count) = callers.get_mut(&self.1) {
            *count -= 1;
            if *count == 0 {
                callers.remove(&self.1);
            }
        }
    }
}

async fn accept(host: Weak<ServerLock>, listener: TcpListener, way: Way) {
    let room = Arc::new(Semaphore::new(MEETING_MAX));
    let callers = Callers::default();
    loop {
        let Ok((stream, from)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(200)).await;
            continue;
        };
        // (as many strangers as there's room for: one more is let go of)
        let (Some(host), Some(caller), Ok(seat)) =
            (host.upgrade(), callers.come(from.ip()), room.clone().try_acquire_owned())
        else {
            continue;
        };
        let seat = (seat, caller);
        tokio::spawn(async move {
            let _ = stream.set_nodelay(true);
            match way {
                Way::Tailscale => {
                    let (read, write) = stream.into_split();
                    welcome(host, read, write, seat, |_| true).await;
                }
                Way::Lan => {
                    let Some((own, members)) = host.lock().unwrap().mesh.lan_members() else { return };
                    let Ok(config) = own.listener(&members) else { return };
                    // (one that isn't a member gets no further than this: it's seen this host's key, as TLS shows it
                    // before it asks for the other end's, and nothing else)
                    let Ok(Ok(stream)) = timeout(STEP, TlsAcceptor::from(config).accept(stream)).await else { return };
                    let shown = stream.get_ref().1.peer_certificates().map(<[_]>::to_vec);
                    let (read, write) = tokio::io::split(stream);
                    // (the member it goes on to say it is, not another whose word it passes on)
                    welcome(host, read, write, seat, move |key| crate::lantls::is(shown.as_deref(), key)).await;
                }
            }
        });
    }
}

/// A connection come here, met and made a link; or told why not. same: is a member's key the one it came in with?
async fn welcome<R, W>(host: Host, read: R, mut write: W, seat: (OwnedSemaphorePermit, Caller), same: impl Fn(&str) -> bool)
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    match met(&host, BufReader::new(read), &mut write, same).await {
        Ok((input, join)) => {
            drop(seat);
            Mesh::join(host, input, write, join).await;
        }
        Err(why) => {
            let _ = say(&mut write, &Meeting { error: Some(why), ..Default::default() }).await;
        }
    }
}

/// The dialer's first line: who it is, and what the other end's to sign.
#[derive(Default, Serialize, Deserialize)]
struct Meet {
    meet: String,
    nonce: String,
}

/// The listener's answer: who it is, its proof, and what the dialer's to sign; or why not.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Meeting {
    #[serde(skip_serializing_if = "Option::is_none")]
    host: Option<wire::HostHello>,
    nonce: String,
    sig: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

/// The dialer's proof.
#[derive(Default, Serialize, Deserialize)]
struct Met {
    sig: String,
}

/// What an end signs: which end it is, both members, both nonces (so it's good for this meeting, this way round, only).
pub(crate) fn signed(end: &str, listener: &str, dialer: &str, nonces: (&str, &str)) -> Vec<u8> {
    format!("baude mesh meeting 1\n{end}\n{listener}\n{dialer}\n{}\n{}", nonces.0, nonces.1).into_bytes()
}

async fn say(write: &mut (impl AsyncWrite + Unpin), msg: &impl Serialize) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(msg)?;
    line.push(b'\n');
    timeout(STEP, async {
        write.write_all(&line).await?;
        write.flush().await
    })
    .await
    .map_err(std::io::Error::other)?
}

/// The next line, no longer than LINE_MAX, as T.
async fn hear<T: DeserializeOwned>(read: &mut BufReader<impl AsyncRead + Unpin>) -> Option<T> {
    let line = timeout(STEP, async {
        let mut line = Vec::new();
        loop {
            match read.read_u8().await.ok()? {
                b'\n' => return Some(line),
                _ if line.len() >= LINE_MAX => return None,
                b => line.push(b),
            }
        }
    })
    .await
    .ok()??;
    serde_json::from_slice(&line).ok()
}

/// The listener's side: the dialer known by its key, and the join it sent; or why it's turned away.
async fn met<R: AsyncRead + Unpin>(
    host: &Host,
    mut read: BufReader<R>,
    write: &mut (impl AsyncWrite + Unpin),
    same: impl Fn(&str) -> bool,
) -> Result<(LineReader<BufReader<R>>, wire::Join), String> {
    let no = || "that's not a member of the mesh".to_owned();
    let meet: Meet = hear(&mut read).await.ok_or_else(no)?;
    if !(16..=64).contains(&meet.nonce.len()) {
        return Err(no());
    }
    let nonce = new_id();
    let (answer, key, own) = {
        let server = host.lock().unwrap();
        let key = server.mesh.welcome(&server, &meet.meet)?;
        if !same(&key) {
            return Err("it isn't the member it says it is".into());
        }
        let own = server.id().to_owned();
        let sig = server.mesh.sign(&signed("listener", &own, &meet.meet, (&meet.nonce, &nonce)));
        (Meeting { host: Some(server.hello()), nonce: nonce.clone(), sig, error: None }, key, own)
    };
    say(write, &answer).await.map_err(|e| e.to_string())?;
    let proof: Met = hear(&mut read).await.ok_or_else(no)?;
    if !crate::mesh::signed_by(&key, &signed("dialer", &own, &meet.meet, (&meet.nonce, &nonce)), &proof.sig) {
        return Err("it isn't the member it says it is".into());
    }
    let mut input = LineReader::new(read);
    let join = read_within(&mut input, STEP).await.ok().flatten().ok_or_else(no)?;
    let join = wire::Join::deserialize(&join).map_err(|_| no())?;
    // (the member that proved itself, not another it names)
    if join.host.as_ref().is_none_or(|h| h.id != meet.meet || h.key.as_deref() != Some(key.as_str())) {
        return Err("it isn't the member it says it is".into());
    }
    Ok((input, join))
}

type Read = Box<dyn AsyncRead + Unpin + Send>;
type Write = Box<dyn AsyncWrite + Unpin + Send>;

/// The dialer's side: a connection to member at an address, each end known to the other by its key. Its failure says
/// whether a host process there answered.
pub(crate) async fn dial(
    host: &Host,
    at: SocketAddr,
    member: &str,
) -> Result<(Read, Write, wire::HostHello), (String, bool)> {
    let failed = |e: std::io::Error| (format!("{at}: {}", crate::state::os_text(&e, None)), false);
    let late = |_| (format!("{at}: timed out"), false);
    let way = way(at.ip()).ok_or_else(|| (format!("{at}: not an address of the mesh's"), false))?;
    let reach = if way == Way::Lan { LAN_REACH } else { STEP };
    let stream = timeout(reach, TcpStream::connect(at)).await.map_err(late)?.map_err(failed)?;
    let _ = stream.set_nodelay(true);
    let (read, mut write): (Read, Write) = match way {
        Way::Tailscale => {
            let (read, write) = stream.into_split();
            (Box::new(read), Box::new(write))
        }
        Way::Lan => {
            let config = host.lock().unwrap().mesh.lan_dialer(member);
            let config = config.ok_or_else(|| (format!("{at}: its key isn't known"), false))?;
            // (no name's looked at: the key is all that counts)
            let name = ServerName::IpAddress(at.ip().into());
            let tls = timeout(STEP, TlsConnector::from(config).connect(name, stream)).await.map_err(late)?.map_err(failed)?;
            let (read, write) = tokio::io::split(tls);
            (Box::new(read), Box::new(write))
        }
    };
    let mut read = BufReader::new(read);
    let nonce = new_id();
    let own = host.lock().unwrap().id().to_owned();
    say(&mut write, &Meet { meet: own.clone(), nonce: nonce.clone() }).await.map_err(failed)?;
    // (over TLS this end's done before the other's looked at its key: turned down for it, this is where that's heard)
    if way == Way::Lan
        && let Ok(Err(e)) = timeout(STEP, read.fill_buf()).await
        && e.kind() == std::io::ErrorKind::InvalidData
    {
        return Err((format!("{at}: it doesn't take links from this host"), false));
    }
    let answer: Meeting = hear(&mut read).await.ok_or_else(|| (format!("{at}: it didn't answer"), false))?;
    if let Some(why) = answer.error {
        return Err((why, true));
    }
    let nonces = (nonce.as_str(), answer.nonce.as_str());
    let hello = answer.host.filter(|h| h.id == member);
    let sig = {
        let server = host.lock().unwrap();
        let known = server
            .mesh
            .pinned(member)
            .is_some_and(|key| crate::mesh::signed_by(key, &signed("listener", member, &own, nonces), &answer.sig));
        known.then(|| server.mesh.sign(&signed("dialer", member, &own, nonces)))
    };
    let (Some(hello), Some(sig)) = (hello, sig) else {
        return Err((format!("{at}: another host is there"), false));
    };
    say(&mut write, &Met { sig }).await.map_err(failed)?;
    // (nothing's sent by the listener till it's joined: what's buffered is empty)
    Ok((read.into_inner(), write, hello))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_tailscale_or_private_address_is_one_to_link_to() {
        for (at, by) in [
            ("100.101.102.103:47001", Way::Tailscale),
            ("192.168.1.4:47001", Way::Lan),
            ("10.0.0.9:47001", Way::Lan),
            ("172.31.0.9:47001", Way::Lan),
        ] {
            assert_eq!(valid(at).and_then(|at| way(at.ip())), Some(by), "{at}");
        }
        let nots = ["100.101.102.103", "100.101.102.103:0", "100.128.0.1:47001", "172.32.0.1:47001", "8.8.8.8:47001"];
        let odd = ["0.0.0.0:47001", "169.254.1.1:47001", "127.0.0.1:47001", "192.168.1.4:9100", "[::1]:4", "x:1"];
        for no in nots.into_iter().chain(odd) {
            assert!(valid(no).is_none(), "{no}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_lan_is_a_private_network_and_no_tunnel() {
        let on = |interface: &str, ip: &str, bits: u32, flags: libc::c_int| {
            let mask = Ipv4Addr::from(u32::MAX << (32 - bits));
            Held { interface: interface.into(), flags: flags as libc::c_uint, ip: ip.parse().unwrap(), mask }.on_a_lan()
        };
        let (card, tunnel) = (libc::IFF_UP | libc::IFF_BROADCAST, libc::IFF_UP | libc::IFF_POINTOPOINT);
        assert!(on("en0", "192.168.1.4", 24, card) && on("eth0", "10.1.2.3", 16, card));
        assert!(!on("en0", "203.0.113.7", 24, card), "a public address, right on this machine");
        assert!(!on("office", "10.8.0.2", 24, tunnel), "a VPN's, called anything");
        assert!(!on("tap0", "10.8.0.2", 24, card) && !on("en0", "10.0.0.2", 32, card));
        let lan = Lan { ip: "192.168.1.4".parse().unwrap(), bits: 24 };
        assert!(lan.has("192.168.1.77".parse().unwrap()));
        assert!(!lan.has("192.168.2.77".parse().unwrap()) && !lan.has("10.0.0.1".parse().unwrap()));
    }

    #[test]
    fn one_machine_cant_take_every_seat() {
        let (callers, one, other) = (Callers::default(), "10.0.0.1".parse().unwrap(), "10.0.0.2".parse().unwrap());
        let mut in_seats: Vec<Caller> = (0..CALLER_MAX).filter_map(|_| callers.come(one)).collect();
        assert_eq!(in_seats.len(), CALLER_MAX);
        assert!(callers.come(one).is_none() && callers.come(other).is_some());
        in_seats.pop();
        assert!(callers.come(one).is_some());
        drop(in_seats);
        assert!(callers.0.lock().unwrap().is_empty());
    }

    #[test]
    fn a_member_listens_on_the_same_port_each_time() {
        let id = "11111111-1111-4111-8111-111111111111";
        assert_eq!(port(id), port(id));
        assert!((47_000..48_000).contains(&port(id)));
    }
}
