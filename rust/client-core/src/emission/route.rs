//! One SSH dynamic forward per browser profile. No changes to the OS proxy,
//! no TLS termination and no daemon listener. Dropping the owner closes SSH.
use crate::copy::say;
use crate::{hosts::File, network::default_home};
use std::{
    io::Read,
    net::TcpListener,
    process::{Child, Command, Stdio},
    time::Duration,
};
/// No exit node: the key it is asked for by, in nodes() and exit_node (its name is the copy's this_device).
pub const LOCAL: &str = "This device";

pub fn nodes() -> Vec<(String, String)> {
    let mut list = default_home()
        .and_then(|d| std::fs::read(d.join("servers.json")))
        .map(|bytes| File::parse_bytes(&bytes))
        .unwrap_or_default()
        .servers
        .into_values()
        .filter(|s| !s.deactivated && matches!(s.address.via, baude_wire::types::WhereVia::Ssh))
        .filter_map(|s| {
            let dest = s.address.dest?;
            let label = s
                .alias
                .or_else(|| s.info.and_then(|i| i.name))
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| dest.clone());
            Some((dest, label))
        })
        .collect::<Vec<_>>();
    list.sort();
    list.dedup();
    list.sort_by_key(|(_, name)| name.to_lowercase());
    list.insert(0, (LOCAL.into(), say("emission.this_device", &[])));
    list
}

pub struct Route {
    #[cfg(target_os = "macos")]
    bridge: Bridge,
    child: Child,
    pub port: u16,
    pub name: String,
}
impl Drop for Route {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Route {
    pub fn connect(name: String) -> Result<Option<Self>, String> {
        if name == LOCAL {
            return Ok(None);
        }
        if !nodes().iter().any(|(key, _)| key == &name) {
            return Err(say("emission.route_gone", &[]));
        }
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let mut ssh = Command::new(
            std::env::var_os("BAUDE_SSH")
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "ssh".into()),
        );
        // A private connection: a master could retain the listener after the window goes away.
        ssh.args([
            "-T",
            "-oBatchMode=yes",
            "-oStrictHostKeyChecking=yes",
            "-oExitOnForwardFailure=yes",
            "-oConnectTimeout=10",
            "-oServerAliveInterval=15",
            "-oServerAliveCountMax=2",
            "-oControlMaster=no",
            "-oControlPath=none",
            "-D",
            &format!("127.0.0.1:{port}"),
            "--",
            &name,
            "printf R; cat >/dev/null",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
        drop(listener);
        let mut child = ssh.spawn().map_err(|e| e.to_string())?;
        let mut out = child.stdout.take().unwrap();
        let route = Self {
            child,
            port,
            name,
            #[cfg(target_os = "macos")]
            bridge: Bridge::default(),
        };
        let (send, recv) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut b = [0];
            let _ = send.send(out.read_exact(&mut b).is_ok() && b == [b'R']);
        });
        if recv.recv_timeout(Duration::from_secs(15)) != Ok(true) {
            return Err(say("emission.route_unopened", &[("name", route.name.to_string().into())]));
        }
        Ok(Some(route))
    }
}
#[derive(Default)]
pub struct Routing {
    pub active: Option<Route>,
    pub pending: bool,
    disconnected: bool,
}
impl Routing {
    pub fn reply(&self, asked: crate::lines::Asked) {
        asked.answer_typed(&serde_json::json!({"exit_nodes":nodes(),"exit_node": self.label()}));
    }
    pub fn label(&self) -> &str {
        self.active.as_ref().map_or(LOCAL, |r| r.name.as_str())
    }
    /// Leave WebKit on its failed route until the user explicitly changes it.
    pub fn check(&mut self) -> bool {
        if !self.disconnected
            && self
                .active
                .as_mut()
                .is_some_and(|r| matches!(r.child.try_wait(), Ok(Some(_))))
        {
            self.disconnected = true;
            return true;
        }
        false
    }
    pub fn title(&self, profile: &str) -> String {
        if self.pending {
            say("emission.route_connecting", &[("profile", profile.to_string().into())])
        } else if self.disconnected {
            say("emission.route_offline", &[("profile", profile.to_string().into()), ("node", self.label().to_string().into())])
        } else if self.active.is_some() {
            say("emission.route_through", &[("profile", profile.to_string().into()), ("node", self.label().to_string().into())])
        } else {
            profile.into()
        }
    }
    pub fn apply(
        &mut self,
        result: Result<Option<Route>, String>,
        set: impl FnOnce(Option<u16>) -> Result<(), String>,
    ) -> Result<(), String> {
        self.pending = false;
        let next = result?;
        set(next.as_ref().map(|r| r.port))?;
        self.disconnected = false;
        self.active = next;
        Ok(())
    }
}

#[cfg(target_os = "macos")]
pub fn set_proxy(profile: &str, port: Option<u16>) -> Result<(), String> {
    use objc2::{MainThreadMarker, msg_send, rc::Retained, runtime::NSObject};
    use objc2_foundation::{NSArray, NSString, NSUUID};
    use objc2_web_kit::WKWebsiteDataStore;
    use std::ffi::{CString, c_char};
    #[link(name = "Network", kind = "framework")]
    unsafe extern "C" {
        fn nw_endpoint_create_host(host: *const c_char, port: *const c_char) -> *mut NSObject;
        fn nw_proxy_config_create_socksv5(endpoint: *mut NSObject) -> *mut NSObject;
    }
    if !objc2::available!(macos = 14.0) {
        return Err(say("emission.route_macos", &[]));
    }
    let id = NSUUID::from_string(&NSString::from_str(profile)).ok_or_else(|| say("emission.route_profile", &[]))?;
    let store = unsafe {
        WKWebsiteDataStore::dataStoreForIdentifier(
            &id,
            MainThreadMarker::new().ok_or_else(|| say("emission.route_thread", &[]))?,
        )
    };
    let proxies: Retained<NSArray<NSObject>> = if let Some(port) = port {
        let port = CString::new(port.to_string()).unwrap();
        let endpoint = unsafe {
            Retained::from_raw(nw_endpoint_create_host(
                c"127.0.0.1".as_ptr(),
                port.as_ptr(),
            ))
        }
        .ok_or_else(|| say("emission.route_endpoint", &[]))?;
        let config = unsafe {
            Retained::from_raw(nw_proxy_config_create_socksv5(
                Retained::as_ptr(&endpoint).cast_mut(),
            ))
        }
        .ok_or_else(|| say("emission.route_proxy", &[]))?;
        NSArray::arrayWithObject(&config)
    } else {
        NSArray::new()
    };
    unsafe {
        let _: () = msg_send![&*store,setProxyConfigurations:&*proxies];
    }
    Ok(())
}

// WKWebView bypasses even an explicit proxy configuration for loopback.
// Preserve the exact callback origin. Only lease the loopback ports actually
// visited in this profile. Binding both families prevents ambiguous localhost.
#[cfg(target_os = "macos")]
#[derive(Default)]
struct Bridge {
    runtime: Option<tokio::runtime::Runtime>,
    ports: std::collections::BTreeSet<u16>,
}
#[cfg(target_os = "macos")]
impl Bridge {
    fn listen(&mut self, proxy: u16, port: u16) -> Result<(), String> {
        if self.ports.contains(&port) {
            return Ok(());
        }
        if self.ports.len() >= 16 || port == 0 || port == proxy {
            return Err(say("emission.route_ports", &[]));
        }
        let mut listeners = vec![];
        for host in ["127.0.0.1", "::1"] {
            let l = TcpListener::bind((host, port))
                .map_err(|_| say("emission.route_port_taken", &[("port", port.to_string().into())]))?;
            l.set_nonblocking(true).map_err(|e| e.to_string())?;
            listeners.push(l);
        }
        if self.runtime.is_none() {
            self.runtime = Some(
                tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(1)
                    .enable_all()
                    .build()
                    .map_err(|e| e.to_string())?,
            );
        }
        let rt = self.runtime.as_ref().unwrap();
        let _entered = rt.enter();
        for l in listeners {
            let listener = tokio::net::TcpListener::from_std(l).map_err(|e| e.to_string())?;
            rt.spawn(async move {
                let slots = std::sync::Arc::new(tokio::sync::Semaphore::new(64));
                while let Ok((mut client, _)) = listener.accept().await {
                    let Ok(permit) = slots.clone().try_acquire_owned() else {
                        continue;
                    };
                    tokio::spawn(async move {
                        let _permit = permit;
                        if let Ok(mut remote) = tokio_socks::tcp::Socks5Stream::connect(
                            ("127.0.0.1", proxy),
                            ("127.0.0.1", port),
                        )
                        .await
                        {
                            let _ = tokio::io::copy_bidirectional(&mut client, &mut remote).await;
                        }
                    });
                }
            });
        }
        self.ports.insert(port);
        Ok(())
    }
}
#[cfg(target_os = "macos")]
impl Drop for Bridge {
    fn drop(&mut self) {
        if let Some(rt) = self.runtime.take() {
            rt.shutdown_background()
        }
    }
}

#[cfg(target_os = "macos")]
impl Routing {
    pub fn navigation(&mut self, address: &str) -> Result<(), String> {
        let Some(route) = self.active.as_mut() else {
            return Ok(());
        };
        if self.disconnected {
            return Err(say("emission.route_lost", &[]));
        }
        let Ok(url) = url::Url::parse(address) else {
            return Ok(());
        };
        for dest in std::iter::once(url.clone()).chain(
            url.query_pairs()
                .filter(|(k, _)| k == "redirect_uri")
                .filter_map(|(_, v)| url::Url::parse(&v).ok()),
        ) {
            if matches!(dest.scheme(), "http" | "https")
                && matches!(dest.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
            {
                route
                    .bridge
                    .listen(route.port, dest.port_or_known_default().unwrap())?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_unknown_destinations_and_preserves_pending_state() {
        assert!(Route::connect("-oProxyCommand=bad".into()).is_err());
        let mut r = Routing {
            pending: true,
            ..Default::default()
        };
        assert!(
            r.apply(Err("offline".into()), |_| panic!(
                "must not change the proxy"
            ))
            .is_err()
        );
        assert!(!r.pending);
        assert_eq!(r.label(), LOCAL);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn callback_tunnel_preserves_bytes_and_refuses_port_conflicts() {
        use std::{io::Write, net::TcpStream};
        let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
        let socks = proxy.local_addr().unwrap().port();
        let mut bridge = Bridge::default();
        // (let go of, a port is anyone's: another test may have it before the bridge does)
        let port = (0..20)
            .find_map(|_| {
                let occupied = TcpListener::bind("127.0.0.1:0").unwrap();
                let port = occupied.local_addr().unwrap().port();
                assert!(bridge.listen(socks, port).is_err());
                drop(occupied);
                bridge.listen(socks, port).ok().map(|()| port)
            })
            .expect("a port let go of listened on");
        bridge.listen(socks, port).unwrap();
        // (long: a busy machine's threads can wait seconds for their turn)
        let patience = Some(Duration::from_secs(60));
        let fake = std::thread::spawn(move || {
            let (mut client, _) = proxy.accept().unwrap();
            client.set_read_timeout(patience).unwrap();
            let mut hello = [0; 3];
            client.read_exact(&mut hello).unwrap();
            assert_eq!(hello, [5, 1, 0]);
            client.write_all(&[5, 0]).unwrap();
            let mut header = [0; 4];
            client.read_exact(&mut header).unwrap();
            assert_eq!(&header[..3], &[5, 1, 0]);
            match header[3] {
                1 => {
                    let mut host = [0; 4];
                    client.read_exact(&mut host).unwrap();
                    assert_eq!(host, [127, 0, 0, 1]);
                }
                3 => {
                    let mut host = [0; 10];
                    client.read_exact(&mut host).unwrap();
                    assert_eq!(&host, b"\x09127.0.0.1");
                }
                _ => panic!(),
            }
            let mut dest = [0; 2];
            client.read_exact(&mut dest).unwrap();
            assert_eq!(u16::from_be_bytes(dest), port);
            client.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 1, 1]).unwrap();
            let mut request = [0; 13];
            client.read_exact(&mut request).unwrap();
            assert_eq!(&request, b"GET /callback");
            client.write_all(b"ok").unwrap();
        });
        let mut browser = TcpStream::connect(("127.0.0.1", port)).unwrap();
        browser.set_read_timeout(patience).unwrap();
        browser.write_all(b"GET /callback").unwrap();
        let mut reply = [0; 2];
        browser.read_exact(&mut reply).unwrap();
        assert_eq!(&reply, b"ok");
        fake.join().unwrap();
    }
}
