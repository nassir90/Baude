#![cfg(unix)]

use client_core::{
    connection::{Connection, Endpoint, Error, Identity},
    state::HostState,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::UnixListener;
use tokio_util::codec::{Framed, LinesCodec};

#[tokio::test]
async fn relay_preserves_state_order_and_correlates_streamed_replies() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("host.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let host = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut channel = Framed::new(socket, LinesCodec::new());
        let relay: Value = serde_json::from_str(&channel.next().await.unwrap().unwrap()).unwrap();
        assert_eq!(relay, json!({"op":"relay","req":0,"to":"remote"}));
        channel.send(r#"{"op":"relayed","req":0}"#).await.unwrap();
        let hello: Value = serde_json::from_str(&channel.next().await.unwrap().unwrap()).unwrap();
        assert_eq!(hello["op"], "hello");
        assert!(hello.get("here").is_none());
        channel.send("").await.unwrap();
        channel
            .send(r#"{"op":"hello","server":{"id":"remote"}}"#)
            .await
            .unwrap();

        let subscribe: Value =
            serde_json::from_str(&channel.next().await.unwrap().unwrap()).unwrap();
        assert_eq!(subscribe, json!({"op":"subscribe","archived":true}));
        let inbox: Value = serde_json::from_str(&channel.next().await.unwrap().unwrap()).unwrap();
        assert_eq!(inbox["op"], "inbox");
        let request: Value = serde_json::from_str(&channel.next().await.unwrap().unwrap()).unwrap();
        for packet in [
            json!({"op":"sessions","sessions":[{"id":"chat"}]}),
            json!({"op":"inbox_reply","req":inbox["req"],"asks":[]}),
            json!({"op":"sessions","server":{"id":"remote","name":"Renamed"}}),
            json!({"op":"terminal_opened","req":request["req"]}),
            json!({"op":"terminal_out","req":request["req"]}),
        ] {
            channel.send(packet.to_string()).await.unwrap();
        }
    });
    let mut connection = Connection::connect(
        &Endpoint::Mesh {
            member: "remote".into(),
            socket: Some(socket),
        },
        &Identity::default(),
    )
    .await
    .unwrap();
    let mut state = HostState {
        info: Some(connection.server.clone()),
        ..HostState::default()
    };
    let mut inbox = connection.client.subscribe_desktop().await.unwrap();
    let mut stream = connection
        .client
        .request(json!({"op":"terminal"}))
        .await
        .unwrap();
    assert_eq!(inbox.recv().await.unwrap()["op"], "inbox_reply");
    for expected in ["sessions", "inbox_reply", "sessions"] {
        let update = connection.updates.recv().await.unwrap();
        assert_eq!(update["op"], expected);
        state.apply(update, false).unwrap();
    }
    assert_eq!(state.chats[0].id, "chat");
    assert_eq!(
        state.info.as_ref().unwrap().name.as_deref(),
        Some("Renamed")
    );
    assert_eq!(stream.recv().await.unwrap()["op"], "terminal_opened");
    assert_eq!(stream.recv().await.unwrap()["op"], "terminal_out");
    assert!(matches!(stream.recv().await, Err(Error::Closed)));
    host.await.unwrap();
}
