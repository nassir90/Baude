//! This machine's 127.0.0.1 at a port while a Codex browser sign-in runs on another machine's host
//! (subscriptionpage.Relay): the sign-in page there sends the browser back to that host's own 127.0.0.1 at the port,
//! which is this machine's here, so each request the browser makes to it is passed on to the sign-in (an accounts
//! callback on its connection) and the page it answers given back.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use serde_json::Value;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{mpsc, oneshot},
    task::JoinHandle,
};

use crate::copy::say;

type Waiters = Arc<Mutex<HashMap<i64, oneshot::Sender<Value>>>>;

/// A request the browser made: its path, and where its page goes once the sign-in answers.
pub type Asked = (String, oneshot::Sender<Value>);

pub struct Relay {
    task: JoinHandle<()>,
    waiters: Waiters,
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Relay {
    /// Listening on 127.0.0.1:port, each callback request given to asked; None where the port's taken here (the
    /// address is pasted instead, then). Must be called within the tokio runtime's context.
    pub fn start(port: u16, asked: mpsc::UnboundedSender<Asked>) -> Option<Self> {
        let std_listener = std::net::TcpListener::bind(("127.0.0.1", port)).ok()?;
        std_listener.set_nonblocking(true).ok()?;
        let listener = TcpListener::from_std(std_listener).ok()?;
        let task = tokio::spawn(async move {
            while let Ok((peer, _)) = listener.accept().await {
                tokio::spawn(one(peer, port, asked.clone()));
            }
        });
        Some(Self {
            task,
            waiters: Arc::default(),
        })
    }

    /// The page for callback cb goes to waiter when it comes.
    pub fn wait(&self, cb: i64, waiter: oneshot::Sender<Value>) {
        self.waiters.lock().unwrap().insert(cb, waiter);
    }

    /// A callback's answer (its cb carried back), to the request that asked it.
    pub fn answer(&self, m: &Value) {
        if let Some(cb) = m["cb"].as_i64()
            && let Some(waiter) = self.waiters.lock().unwrap().remove(&cb)
        {
            let _ = waiter.send(m.clone());
        }
    }
}

async fn one(mut peer: TcpStream, port: u16, asked: mpsc::UnboundedSender<Asked>) {
    let mut head = Vec::new();
    let mut buf = [0u8; 4096];
    let read = tokio::time::timeout(Duration::from_secs(30), async {
        while !head.windows(4).any(|w| w == b"\r\n\r\n") && head.len() < 65536 {
            let n = peer.read(&mut buf).await.ok()?;
            if n == 0 {
                return None;
            }
            head.extend_from_slice(&buf[..n]);
        }
        Some(())
    })
    .await;
    if !matches!(read, Ok(Some(()))) {
        return;
    }
    let text = String::from_utf8_lossy(&head);
    let mut lines = text.split("\r\n");
    let first: Vec<&str> = lines.next().unwrap_or_default().split(' ').collect();
    let hosts: Vec<String> = lines
        .filter(|l| l.to_lowercase().starts_with("host:"))
        .map(|l| l[5..].trim().to_owned())
        .collect();
    if hosts != [format!("127.0.0.1:{port}")] && hosts != [format!("localhost:{port}")] {
        return answer(&mut peer, 400, "text/plain", "Bad Request", None).await;
    }
    let path = if first.len() == 3 && first[0] == "GET" {
        first[1]
    } else {
        ""
    };
    if !path.starts_with("/auth/callback?") {
        return answer(&mut peer, 404, "text/plain", "Not Found", None).await;
    }
    let (tx, rx) = oneshot::channel();
    if asked.send((path.to_owned(), tx)).is_err() {
        let why = say("host_status.connection_dropped", &[]);
        return answer(&mut peer, 502, "text/plain", &why, None).await;
    }
    let Ok(Ok(m)) = tokio::time::timeout(Duration::from_secs(150), rx).await else {
        let why = say("host_status.no_answer", &[]);
        return answer(&mut peer, 504, "text/plain", &why, None).await;
    };
    let page = &m["page"];
    if page.is_null() {
        let why = m["error"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| say("host_status.no_answer", &[]));
        return answer(&mut peer, 502, "text/plain", &why, None).await;
    }
    answer(
        &mut peer,
        page["status"].as_u64().unwrap_or(200) as u16,
        page["type"].as_str().unwrap_or("text/html; charset=utf-8"),
        page["body"].as_str().unwrap_or_default(),
        page["location"].as_str(),
    )
    .await;
}

async fn answer(peer: &mut TcpStream, status: u16, kind: &str, body: &str, location: Option<&str>) {
    let reason = if status == 200 {
        "OK"
    } else if location.is_some() {
        "Found"
    } else {
        "Error"
    };
    let mut head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    if let Some(location) = location {
        head.push_str(&format!("Location: {location}\r\n"));
    }
    head.push_str("\r\n");
    let _ = peer.write_all(head.as_bytes()).await;
    let _ = peer.write_all(body.as_bytes()).await;
}
