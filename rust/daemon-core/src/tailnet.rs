//! Links straight between members on one Tailscale network, with no ssh: two Macs with Remote Login off can't be linked
//! by ssh from either end, and were only ever as well linked as the host between them.
//!
//! A host in a mesh listens on its Tailscale address (that alone: never the LAN's, or every address), and says so in
//! its record (addresses). Tailscale carries it encrypted, between machines of its own; on top, each end signs the
//! other's nonce with the key the mesh has pinned for it, so what's there is the member it says it is. All a
//! connection here can become is a link between members (Mesh::join), as the one through others already gives them:
//! it's never a head's connection, and a member unlinked, deactivated or not yet known by its key is turned away.

use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{Arc, Weak},
    time::Duration,
};

use baude_wire::{LineReader, types as wire};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, BufReader},
    net::{
        TcpListener, TcpStream,
        tcp::{OwnedReadHalf, OwnedWriteHalf},
    },
    sync::Semaphore,
    time::timeout,
};

use crate::{mesh::Mesh, meshlink::read_within, ownwatch::ServerLock, server::Host, state::new_id};

/// Each step of a meeting has this long.
const STEP: Duration = Duration::from_secs(10);
/// The longest line before both ends are known.
const LINE_MAX: usize = 16 * 1024;
/// Connections not yet known, at most.
const MEETING_MAX: usize = 32;
/// How often this machine's Tailscale address is looked at.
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

/// This machine's address on its Tailscale network, if it's on one.
#[cfg(unix)]
fn address() -> Option<IpAddr> {
    if let Some(given) = given() {
        return given.parse().ok();
    }
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills list, let go of below; each entry's pointers are looked at only if they aren't null, an
    // address read as IPv4 only if its family says so.
    unsafe {
        if libc::getifaddrs(&raw mut list) != 0 {
            return None;
        }
        let ipv4 = |at: *const libc::sockaddr| {
            (!at.is_null() && i32::from((*at).sa_family) == libc::AF_INET)
                .then(|| Ipv4Addr::from(u32::from_be((*at.cast::<libc::sockaddr_in>()).sin_addr.s_addr)))
        };
        let mut at = list;
        let mut found = None;
        while !at.is_null() && found.is_none() {
            let entry = &*at;
            let name = std::ffi::CStr::from_ptr(entry.ifa_name).to_string_lossy();
            // (a carrier's own network hands out the same range: only a tunnel's interface, an address of its own)
            if (name.starts_with("tailscale") || name.starts_with("utun"))
                && entry.ifa_flags & libc::IFF_UP as libc::c_uint != 0
                && ipv4(entry.ifa_netmask) == Some(Ipv4Addr::BROADCAST)
            {
                found = ipv4(entry.ifa_addr).filter(|ip| tailscale(*ip));
            }
            at = entry.ifa_next;
        }
        libc::freeifaddrs(list);
        found.map(IpAddr::V4)
    }
}

/// (not looked for on Windows yet: it links to others' addresses, and isn't linked to at one)
#[cfg(not(unix))]
fn address() -> Option<IpAddr> {
    given()?.parse().ok()
}

/// Is it an address a member can be linked to at, as its record gives it?
pub(crate) fn valid(text: &str) -> Option<SocketAddr> {
    let at: SocketAddr = text.parse().ok()?;
    let ours = match at.ip() {
        IpAddr::V4(ip) => tailscale(ip) || given().is_some() && ip.is_loopback(),
        IpAddr::V6(_) => false,
    };
    (ours && at.port() != 0).then_some(at)
}

/// The port a member listens on, the same each time it starts: one that remembers it finds it again.
fn port(member: &str) -> u16 {
    let hash = sha1_smol::Sha1::from(member).digest().bytes();
    47_000 + u16::from_be_bytes([hash[0], hash[1]]) % 1000
}

/// Listens at this machine's Tailscale address, whatever it is by now, for as long as host runs.
pub(crate) async fn listen(host: Weak<ServerLock>, member: String) {
    let mut at: Option<IpAddr> = None;
    let mut task: Option<tokio::task::JoinHandle<()>> = None;
    loop {
        let now = tokio::task::spawn_blocking(address).await.ok().flatten();
        if now != at || now.is_some() && task.as_ref().is_none_or(tokio::task::JoinHandle::is_finished) {
            if let Some(task) = task.take() {
                task.abort();
            }
            let listener = match now {
                Some(ip) => match TcpListener::bind((ip, port(&member))).await {
                    Ok(l) => Some(l),
                    Err(_) => TcpListener::bind((ip, 0)).await.ok(),
                },
                None => None,
            };
            let Some(host) = host.upgrade() else { return };
            let said = listener.as_ref().and_then(|l| l.local_addr().ok()).map(|a| a.to_string());
            Mesh::listening(&host, said.into_iter().collect());
            // (one that couldn't be listened on is tried again)
            at = now.filter(|_| listener.is_some());
            task = listener.map(|l| tokio::spawn(accept(Arc::downgrade(&host), l)));
        }
        tokio::time::sleep(LOOK).await;
        if host.upgrade().is_none_or(|h| h.lock().unwrap().stopped) {
            if let Some(task) = task.take() {
                task.abort();
            }
            return;
        }
    }
}

async fn accept(host: Weak<ServerLock>, listener: TcpListener) {
    let room = Arc::new(Semaphore::new(MEETING_MAX));
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(200)).await;
            continue;
        };
        // (as many strangers as there's room for: one more is let go of)
        let (Some(host), Ok(seat)) = (host.upgrade(), room.clone().try_acquire_owned()) else {
            continue;
        };
        tokio::spawn(async move {
            let _ = stream.set_nodelay(true);
            let (read, mut write) = stream.into_split();
            match met(&host, BufReader::new(read), &mut write).await {
                Ok((input, join)) => {
                    drop(seat);
                    Mesh::join(host, input, write, join).await;
                }
                Err(why) => {
                    let _ = say(&mut write, &Meeting { error: Some(why), ..Default::default() }).await;
                }
            }
        });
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

async fn say(write: &mut OwnedWriteHalf, msg: &impl Serialize) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(msg)?;
    line.push(b'\n');
    timeout(STEP, write.write_all(&line)).await.map_err(std::io::Error::other)?
}

/// The next line, no longer than LINE_MAX, as T.
async fn hear<T: DeserializeOwned>(read: &mut BufReader<OwnedReadHalf>) -> Option<T> {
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
async fn met(
    host: &Host,
    mut read: BufReader<OwnedReadHalf>,
    write: &mut OwnedWriteHalf,
) -> Result<(LineReader<BufReader<OwnedReadHalf>>, wire::Join), String> {
    let no = || "that's not a member of the mesh".to_owned();
    let meet: Meet = hear(&mut read).await.ok_or_else(no)?;
    if !(16..=64).contains(&meet.nonce.len()) {
        return Err(no());
    }
    let nonce = new_id();
    let (answer, key, own) = {
        let server = host.lock().unwrap();
        let key = server.mesh.welcome(&server, &meet.meet)?;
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

/// The dialer's side: a connection to member at an address, each end known to the other by its key. Its failure says
/// whether a host process there answered.
pub(crate) async fn dial(
    host: &Host,
    at: SocketAddr,
    member: &str,
) -> Result<(OwnedReadHalf, OwnedWriteHalf, wire::HostHello), (String, bool)> {
    let failed = |e: std::io::Error| (format!("{at}: {}", crate::state::os_text(&e, None)), false);
    let stream = timeout(STEP, TcpStream::connect(at))
        .await
        .map_err(|_| (format!("{at}: timed out"), false))?
        .map_err(failed)?;
    let _ = stream.set_nodelay(true);
    let (read, mut write) = stream.into_split();
    let mut read = BufReader::new(read);
    let nonce = new_id();
    let own = host.lock().unwrap().id().to_owned();
    say(&mut write, &Meet { meet: own.clone(), nonce: nonce.clone() }).await.map_err(failed)?;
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
    fn only_a_tailscale_address_is_one_to_link_to() {
        assert!(valid("100.101.102.103:47001").is_some());
        for no in ["100.101.102.103", "100.101.102.103:0", "100.128.0.1:47001", "192.168.1.4:22", "8.8.8.8:47001", "[::1]:4", "x:1"] {
            assert!(valid(no).is_none(), "{no}");
        }
    }

    #[test]
    fn a_member_listens_on_the_same_port_each_time() {
        let id = "11111111-1111-4111-8111-111111111111";
        assert_eq!(port(id), port(id));
        assert!((47_000..48_000).contains(&port(id)));
    }
}
