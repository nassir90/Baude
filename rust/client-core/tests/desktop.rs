#![cfg(unix)]

use baude_wire::types::{
    Hello, Inbox, InboxReply, InboxReplyOp, Relay, Subscribe, Terminal, TerminalOp, TerminalOpened,
    TerminalOpenedOp, TerminalOut, TerminalOutOp,
};
use client_core::{
    connection::{Connection, Endpoint, Error, Identity},
    state::HostState,
};
use futures_util::{SinkExt, StreamExt};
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
        let relay: Relay =
            baude_wire::decode_line(channel.next().await.unwrap().unwrap().as_bytes()).unwrap();
        assert_eq!(relay.to.as_deref(), Some("remote"));
        assert_eq!(
            relay.req.as_ref().and_then(Option::as_ref).and_then(baude_wire::Integer::as_i64),
            Some(0)
        );
        channel.send(r#"{"op":"relayed","req":0}"#).await.unwrap();
        let hello: Hello =
            baude_wire::decode_line(channel.next().await.unwrap().unwrap().as_bytes()).unwrap();
        assert!(hello.here.is_none());
        channel.send("").await.unwrap();
        channel
            .send(r#"{"op":"hello","server":{"id":"remote"}}"#)
            .await
            .unwrap();

        let subscribe: Subscribe =
            baude_wire::decode_line(channel.next().await.unwrap().unwrap().as_bytes()).unwrap();
        assert_eq!(subscribe.archived, Some(true));
        let inbox: Inbox =
            baude_wire::decode_line(channel.next().await.unwrap().unwrap().as_bytes()).unwrap();
        let request: Terminal =
            baude_wire::decode_line(channel.next().await.unwrap().unwrap().as_bytes()).unwrap();
        let inbox_reply = InboxReply {
            op: InboxReplyOp::Value,
            req: inbox.req,
            asks: Vec::new(),
        };
        let opened = TerminalOpened {
            op: TerminalOpenedOp::Value,
            req: request.req.clone(),
            id: None,
            title: None,
            argv: None,
            cwd: None,
        };
        let out = TerminalOut {
            op: TerminalOutOp::Value,
            req: request.req,
            data: None,
        };
        for packet in [
            r#"{"op":"sessions","sessions":[{"id":"chat"}]}"#.to_owned(),
            serde_json::to_string(&inbox_reply).unwrap(),
            r#"{"op":"sessions","server":{"id":"remote","name":"Renamed"}}"#.to_owned(),
            serde_json::to_string(&opened).unwrap(),
            serde_json::to_string(&out).unwrap(),
        ] {
            channel.send(packet).await.unwrap();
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
        .stream(&Terminal {
            op: TerminalOp::Value,
            req: None,
            trace: None,
            argv: None,
            cwd: None,
            title: None,
            columns: None,
            rows: None,
            attach: None,
        })
        .await
        .unwrap();
    let inbox_reply: InboxReply = inbox.recv().await.unwrap().decode().unwrap();
    assert!(inbox_reply.asks.is_empty());
    for expected in ["sessions", "inbox_reply", "sessions"] {
        let update = connection.updates.recv().await.unwrap();
        assert_eq!(update.op(), expected);
        state.apply(update, false).unwrap();
    }
    assert_eq!(state.chats[0].id, "chat");
    assert_eq!(
        state.info.as_ref().unwrap().name.as_deref(),
        Some("Renamed")
    );
    let _: TerminalOpened = stream.recv().await.unwrap().decode().unwrap();
    let _: TerminalOut = stream.recv().await.unwrap().decode().unwrap();
    assert!(matches!(stream.recv().await, Err(Error::Closed)));
    host.await.unwrap();
}
