//! A session started on a host through the app's network (Network::start_session), against a scripted host.
#![cfg(unix)]

use std::{
    os::unix::fs::PermissionsExt,
    sync::{Arc, Mutex},
    time::Duration,
};

use client_core::{
    chat::{ChatOptions, start_request},
    network::{Network, NetworkOptions},
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::{UnixListener, UnixStream};
use tokio_util::codec::{Framed, LinesCodec};

const HOST: &str = "11111111-1111-4111-8111-111111111111";
const CHAT: &str = "22222222-2222-4222-8222-222222222222";

/// The host: a start for /lose is taken and its connection dropped with no answer; any other is refused.
async fn serve(socket: UnixStream, starts: Arc<Mutex<Vec<Value>>>) {
    let mut channel = Framed::new(socket, LinesCodec::new());
    while let Some(Ok(line)) = channel.next().await {
        let Ok(asked) = serde_json::from_str::<Value>(&line) else { continue };
        let req = asked["req"].clone();
        let answer = match asked["op"].as_str() {
            Some("hello") => json!({"op": "hello", "req": req, "server": {"id": HOST, "name": "Desk"}}),
            Some("subscribe") => {
                let made: Vec<Value> = starts.lock().unwrap().iter().filter(|s| s["cwd"] == "/lose")
                    .map(|s| json!({"id": CHAT, "start_key": s["start_key"]})).collect();
                json!({"op": "sessions", "req": req, "sessions": made})
            }
            Some("start") => {
                starts.lock().unwrap().push(asked.clone());
                if asked["cwd"] == "/lose" { return; }
                json!({"op": "error", "req": req, "error": "not a folder here: /refuse"})
            }
            _ => continue,
        };
        if channel.send(answer.to_string()).await.is_err() { return; }
    }
}

// (one test: where this machine's host is comes from the environment)
#[test]
fn a_start_is_made_once_and_a_failed_one_says_why() {
    let dir = tempfile::Builder::new().prefix("bs").tempdir_in("/tmp").unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    // SAFETY: no other thread reads the environment yet.
    unsafe { std::env::set_var("BAUDE_RUNTIME_DIR", dir.path()) };
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let listener = UnixListener::bind(dir.path().join("host.sock")).unwrap();
        std::fs::set_permissions(dir.path().join("host.sock"), std::fs::Permissions::from_mode(0o600)).unwrap();
        let starts = Arc::new(Mutex::new(Vec::new()));
        let host = tokio::spawn({
            let starts = starts.clone();
            async move {
                while let Ok((socket, _)) = listener.accept().await {
                    tokio::spawn(serve(socket, starts.clone()));
                }
            }
        });
        let network = Network::start(NetworkOptions { home: Some(dir.path().join("network")), readonly: true, ..Default::default() }).unwrap();
        for _ in 0..100 {
            if network.client(HOST).is_some() { break; }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let start = |cwd: &str| start_request(Some(cwd), &ChatOptions::default(), "hello", None, None);

        let made = network.start_session(HOST, "Desk", start("/lose")).await.unwrap();
        assert_eq!(made.id, CHAT, "the one whose answer was lost");
        assert_eq!(starts.lock().unwrap().len(), 1, "asked once");

        let why = network.start_session(HOST, "Desk", start("/refuse")).await.unwrap_err();
        assert_eq!(why.to_string(), "not a folder here: /refuse");
        assert_eq!(starts.lock().unwrap().len(), 2, "a refusal isn't asked again");

        network.deactivate(HOST, true);
        let why = network.start_session(HOST, "Desk", start("/x")).await.unwrap_err();
        assert_eq!(why.to_string(), "Desk is deactivated");
        host.abort();
    });
}
