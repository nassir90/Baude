//! A pending restart paused while what it waits for is shown (restart_status::Shown), against a scripted host.
#![cfg(unix)]

use std::{
    os::unix::fs::PermissionsExt,
    sync::{Arc, Mutex},
    time::Duration,
};

use client_core::{
    network::{Network, NetworkOptions},
    restart_status::{self, Shown},
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::{UnixListener, UnixStream};
use tokio_util::codec::{Framed, LinesCodec};

const HOST: &str = "11111111-1111-4111-8111-111111111111";

/// The host: whether a restart's pending there, and each restart asked of it (pause, free, now).
#[derive(Default)]
struct Host {
    pending: bool,
    asked: Vec<String>,
    /// Paused, by this app's connection.
    held: bool,
    /// Its connection to be dropped.
    drop: bool,
}

async fn serve(socket: UnixStream, host: Arc<Mutex<Host>>) {
    let mut channel = Framed::new(socket, LinesCodec::new());
    loop {
        let line = tokio::select! {
            line = channel.next() => line,
            () = tokio::time::sleep(Duration::from_millis(20)) => {
                let mut host = host.lock().unwrap();
                if std::mem::take(&mut host.drop) { host.held = false; return; }
                continue;
            }
        };
        let Some(Ok(line)) = line else { return };
        let Ok(asked) = serde_json::from_str::<Value>(&line) else { continue };
        let req = asked["req"].clone();
        let answer = match asked["op"].as_str() {
            Some("hello") => json!({"op": "hello", "req": req, "server": {"id": HOST, "name": "Desk", "restart": null}}),
            Some("subscribe") => json!({"op": "sessions", "req": req, "sessions": []}),
            Some("restart_status") => {
                let (pending, held) = { let host = host.lock().unwrap(); (host.pending, host.held) };
                json!({"op": "restart_status", "req": req, "commit": null, "to": null, "pending": pending, "paused": held, "may_restart": true, "blockers": [], "left": [], "cuts": 0})
            }
            Some("restart") => {
                let to = asked["do"].as_str().unwrap().to_owned();
                let mut host = host.lock().unwrap();
                host.held = to == "pause";
                host.asked.push(to);
                drop(host);
                json!({"op": "restart_pending", "req": req, "restart": null})
            }
            _ => continue,
        };
        if channel.send(answer.to_string()).await.is_err() { return; }
    }
}

/// Waits (5 s at most) till this is so.
async fn till(what: &str, so: impl Fn() -> bool) {
    for _ in 0..100 {
        if so() { return; }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("not in 5 s: {what}");
}

// (one test: where this machine's host is comes from the environment)
#[test]
fn a_pending_restart_is_paused_while_its_dialog_is_open() {
    let dir = tempfile::Builder::new().prefix("bp").tempdir_in("/tmp").unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    // SAFETY: no other thread reads the environment yet.
    unsafe { std::env::set_var("BAUDE_RUNTIME_DIR", dir.path()) };
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let listener = UnixListener::bind(dir.path().join("host.sock")).unwrap();
        std::fs::set_permissions(dir.path().join("host.sock"), std::fs::Permissions::from_mode(0o600)).unwrap();
        let host = Arc::new(Mutex::new(Host::default()));
        let serving = tokio::spawn({
            let host = host.clone();
            async move {
                while let Ok((socket, _)) = listener.accept().await {
                    tokio::spawn(serve(socket, host.clone()));
                }
            }
        });
        let network = Network::start(NetworkOptions { home: Some(dir.path().join("network")), readonly: true, ..Default::default() }).unwrap();
        till("connected", || network.client(HOST).is_some()).await;
        let asked = || host.lock().unwrap().asked.clone();

        // None pending: nothing's asked of the host by the dialog, open or closed.
        let shown = Shown::new(&network, HOST);
        restart_status::look(&network, HOST).await;
        assert!(!shown.pausing());
        drop(shown);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(asked(), Vec::<String>::new());

        // One pending, only looked at (Mesh): not paused.
        host.lock().unwrap().pending = true;
        restart_status::look(&network, HOST).await;
        assert_eq!(asked(), Vec::<String>::new());

        // Its dialog open: paused, once, however often it's looked at, and by a second view of it.
        let shown = Shown::new(&network, HOST);
        restart_status::look(&network, HOST).await;
        restart_status::look(&network, HOST).await;
        assert!(shown.pausing());
        assert_eq!(asked(), ["pause"]);
        let toast = Shown::new(&network, HOST);
        drop(shown);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(toast.pausing());
        assert_eq!(asked(), ["pause"]);

        // The host's restart let go of elsewhere on this connection (☰ → Restart Daemon): paused again.
        host.lock().unwrap().held = false;
        restart_status::look(&network, HOST).await;
        assert!(toast.pausing());
        assert_eq!(asked(), ["pause", "pause"]);
        host.lock().unwrap().asked.pop();

        // The connection lost and made again: paused again on the new one.
        host.lock().unwrap().drop = true;
        for _ in 0..50 {
            restart_status::look(&network, HOST).await;
            assert!(toast.pausing(), "still said while it's away");
            if asked().len() == 2 { break; }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(asked(), ["pause", "pause"]);

        // Closed: let go of. (The host's info, which comes after its answers, has said nothing of a restart yet.)
        drop(toast);
        till("let go of", || asked().len() == 3).await;
        assert_eq!(asked(), ["pause", "pause", "free"]);

        // Withdrawn while it's paused: closing it doesn't ask for another ("free" would).
        let shown = Shown::new(&network, HOST);
        restart_status::look(&network, HOST).await;
        assert_eq!(asked().len(), 4);
        host.lock().unwrap().pending = false;
        restart_status::look(&network, HOST).await;
        assert!(!shown.pausing());
        drop(shown);
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(asked(), ["pause", "pause", "free", "pause"]);
        serving.abort();
    });
}
