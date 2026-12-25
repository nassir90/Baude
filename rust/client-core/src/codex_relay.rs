//! This machine's 127.0.0.1 at a port while a Codex browser sign-in runs on another machine's host:
//! the sign-in page there sends the browser back to that host's own 127.0.0.1 at the port,
//! which is this machine's here, so each request the browser makes to it is passed on to the sign-in (an accounts
//! callback on its connection) and the page it answers given back.

use std::collections::HashMap;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

use baude_wire::types::{AccountsReply, CallbackPage, ChatLogin, ChatLoginMethod, ChatLoginState};
#[cfg(not(target_arch = "wasm32"))]
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
use tokio::sync::{mpsc, oneshot};

use crate::copy::say;

/// What a callback came to: the page to give the browser, or why there's none.
type CallbackResult = Result<CallbackPage, String>;

/// A request the browser made: its address, whole as the host reads it, and where its page goes once the sign-in answers.
pub type Asked = (String, oneshot::Sender<CallbackResult>);

/// Listening while it's kept.
pub struct Relay {
    asked: mpsc::UnboundedReceiver<Asked>,
    /// The requests passed on and not answered yet, by their callback's cb.
    waiting: HashMap<i64, oneshot::Sender<CallbackResult>>,
    /// (stopped as it's dropped)
    _task: crate::rt::Task,
}

/// The port a sign-in of another machine's host has its page send the browser back to, while it waits for that.
pub fn port(login: &ChatLogin) -> Option<u16> {
    let waits = login.state == ChatLoginState::SigningIn
        && login.method != Some(ChatLoginMethod::Device)
        && login.url.as_deref().is_some_and(|u| !u.is_empty());
    login.port.as_ref().filter(|_| waits)?.as_i64()?.try_into().ok()
}

impl Relay {
    /// Listening on 127.0.0.1:port; None where the port's taken here (the address is pasted instead, then).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn start(port: u16) -> Option<Self> {
        let listener = std::net::TcpListener::bind(("127.0.0.1", port)).ok()?;
        listener.set_nonblocking(true).ok()?;
        let listener = TcpListener::from_std(listener).ok()?;
        let (tx, asked) = mpsc::unbounded_channel();
        let task = crate::rt::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((peer, _)) => drop(tokio::spawn(one(peer, port, tx.clone()))),
                    // (one that went before it was taken, no files free just now: the next may do)
                    Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
                }
            }
        });
        Some(Self { asked, waiting: HashMap::new(), _task: task })
    }

    /// (a page can't listen)
    #[cfg(target_arch = "wasm32")]
    pub fn start(_port: u16) -> Option<Self> {
        None
    }

    /// The next request the browser makes of it; none ever where there's no relay.
    pub async fn next(relay: &mut Option<Self>) -> Asked {
        if let Some(relay) = relay
            && let Some(asked) = relay.asked.recv().await
        {
            return asked;
        }
        std::future::pending().await
    }

    /// The page callback cb is answered with goes to page.
    pub fn wait(&mut self, cb: i64, page: oneshot::Sender<CallbackResult>) {
        self.waiting.insert(cb, page);
    }

    /// Whether a request passed on is still to be answered.
    pub fn owes(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// A callback's answer given to the request it was for; false: it was for none of its.
    pub fn answer(&mut self, reply: &AccountsReply) -> bool {
        let cb = reply.cb.as_ref().and_then(baude_wire::Integer::as_i64);
        let Some(page) = cb.and_then(|cb| self.waiting.remove(&cb)) else { return false };
        let _ = page.send(match &reply.page {
            Some(page) => Ok(page.clone()),
            None => Err(reply.error.clone().unwrap_or_else(|| say("host_status.no_answer", &[]))),
        });
        true
    }
}

#[cfg(not(target_arch = "wasm32"))]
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
    if asked.send((format!("http://localhost:{port}{path}"), tx)).is_err() {
        let why = say("host_status.connection_dropped", &[]);
        return answer(&mut peer, 502, "text/plain", &why, None).await;
    }
    let Ok(Ok(res)) = tokio::time::timeout(Duration::from_secs(150), rx).await else {
        let why = say("host_status.no_answer", &[]);
        return answer(&mut peer, 504, "text/plain", &why, None).await;
    };
    let page = match res {
        Ok(page) => page,
        Err(why) => return answer(&mut peer, 502, "text/plain", &why, None).await,
    };
    let status = page
        .status
        .as_i64()
        .and_then(|s| u16::try_from(s).ok())
        .unwrap_or(200);
    answer(
        &mut peer,
        status,
        page.r#type.as_deref().unwrap_or("text/html; charset=utf-8"),
        &page.body,
        page.location.as_deref(),
    )
    .await;
}

#[cfg(not(target_arch = "wasm32"))]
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
