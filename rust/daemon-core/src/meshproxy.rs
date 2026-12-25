//! Other members' HTTP providers (Ollama's, MLX's, an OpenAI-style endpoint's) on 127.0.0.1 for what runs here, as
//! a proxy: at {url}/{member}/{provider}/..., each an OpenAI-compatible server's address for a member's
//! models, run there. A request, with the proxy's key (Authorization: Bearer, or x-api-key), is carried to the member
//! through this host's own socket (infer, answered by infer.rs there) and its answer streamed back as it comes. Also
//! /files/{member}/... (a member's model files) and /v2/{namespace}/... with no key (a registry this machine's Ollama
//! pulls a member's model from).

use std::{
    collections::BTreeMap,
    convert::Infallible,
    path::PathBuf,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
};

use base64::Engine;
use baude_wire::{Message, constants, types as wire, write_line};
use bytes::Bytes;
use http_body_util::{BodyExt, Empty, Full, combinators::BoxBody};
use hyper::{
    Method, Request, Response, StatusCode,
    body::{Body, Frame, Incoming},
    header::{self, HeaderValue},
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde::Serialize;
use tokio::{io::AsyncWriteExt, sync::mpsc};

use crate::proxied::next_frame;

/// A request's body, at most (it's carried whole, base64, in one message).
const BODY_MAX: usize = 256 << 20;

type Reply = Response<BoxBody<Bytes, std::io::Error>>;

/// The proxy, once it's listening.
pub(crate) struct Proxy {
    pub url: String,
    pub key: String,
    /// The members reached now (the mesh's, kept by Mesh::changed): whose namespaces /v2/ knows.
    members: Arc<Mutex<Vec<String>>>,
}

struct Shared {
    key: String,
    port: u16,
    socket: PathBuf,
    members: Arc<Mutex<Vec<String>>>,
}

impl Proxy {
    /// Listening on 127.0.0.1 (a port of its own), its requests carried through the host's socket. In the runtime.
    pub(crate) fn start(socket: PathBuf) -> std::io::Result<Self> {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let listener = tokio::net::TcpListener::from_std(listener)?;
        let mut key = [0u8; 24];
        ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut key)
            .map_err(|_| std::io::Error::other("no random bytes for the proxy's key"))?;
        let key = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(key);
        let members = Arc::new(Mutex::new(vec![]));
        let shared = Arc::new(Shared {
            key: key.clone(),
            port,
            socket,
            members: members.clone(),
        });
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    // (out of descriptors, mostly: a moment, not a spin)
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    continue;
                };
                let shared = shared.clone();
                tokio::spawn(async move {
                    let service = service_fn(move |req| {
                        let shared = shared.clone();
                        async move { Ok::<_, Infallible>(carry(&shared, req).await) }
                    });
                    let _ = http1::Builder::new()
                        .timer(TokioTimer::new())
                        .header_read_timeout(std::time::Duration::from_secs(30))
                        .serve_connection(TokioIo::new(stream), service)
                        .await;
                });
            }
        });
        Ok(Self {
            url: format!("http://127.0.0.1:{port}/mesh"),
            key,
            members,
        })
    }

    pub(crate) fn reached(&self, members: Vec<String>) {
        *self.members.lock().unwrap() = members;
    }
}

/// The namespace a member's Ollama models have at /v2/ (the proxy's key's mark for it, so what doesn't know the key
/// can't name one).
pub(crate) fn namespace(key: &str, member: &str) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, format!("{key}/{member}").as_bytes());
    format!("m{}", &hex::encode(digest)[..24])
}

/// The id another member's provider has here as an OpenAI-compatible endpoint: the same every run,
pub(crate) use baude_wire::endpoint_id;

/// A provider's id: a word, or two with a slash between (openai/<endpoint>).
fn is_provider_id(value: &str) -> bool {
    let word = |w: &str| {
        (1..=64).contains(&w.len())
            && w.as_bytes()[0].is_ascii_alphanumeric()
            && w.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.:-".contains(&c))
    };
    let mut parts = value.splitn(2, '/');
    parts.next().is_some_and(word) && parts.next().is_none_or(word) && !value.contains("..")
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// What went wrong, as an OpenAI-compatible server says it.
#[derive(Serialize)]
struct Failure<'a> {
    error: FailureSaid<'a>,
}

#[derive(Serialize)]
struct FailureSaid<'a> {
    message: &'a str,
}

fn fail(status: StatusCode, error: &str) -> Reply {
    let body = serde_json::to_string(&Failure { error: FailureSaid { message: error } }).unwrap_or_default();
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CONNECTION, "close")
        .body(Full::new(Bytes::from(body)).map_err(|n| match n {}).boxed())
        .unwrap()
}

fn headers(req: &Request<Incoming>, names: &[&str]) -> BTreeMap<String, String> {
    names
        .iter()
        .filter_map(|name| Some(((*name).to_owned(), req.headers().get(*name)?.to_str().ok()?.to_owned())))
        .collect()
}

/// files, asked of a member (its req: relay's one).
fn files(method: &Method, path: String, headers: BTreeMap<String, String>) -> wire::Files {
    wire::Files {
        req: Some(Some(1.into())),
        method: Some(method.to_string()),
        path: Some(path),
        headers: Some(headers),
        ..Default::default()
    }
}

async fn carry(shared: &Shared, req: Request<Incoming>) -> Reply {
    let method = req.method().clone();
    let read = matches!(method, Method::GET | Method::HEAD);
    if !read && method != Method::POST {
        return fail(StatusCode::METHOD_NOT_ALLOWED, "GET, HEAD or POST");
    }
    // (its query kept, as it was asked: the member checks the path)
    let path = req
        .uri()
        .path_and_query()
        .map_or_else(|| req.uri().path().to_owned(), |p| p.as_str().to_owned());
    let parts: Vec<&str> = path.splitn(5, '/').collect();
    let part = |i: usize| parts.get(i).copied();
    let rest = |from: usize| parts.get(from..).map(|p| p.join("/")).unwrap_or_default();
    if part(1) == Some("v2") && read {
        // (this machine's Ollama pulling a member's model: no key, the namespace says whose)
        let ns = part(2).unwrap_or_default().to_owned();
        let members = shared.members.lock().unwrap().clone();
        let Some(member) = members
            .into_iter()
            .find(|m| same(&namespace(&shared.key, m), &ns))
        else {
            return fail(StatusCode::NOT_FOUND, "not a member's models");
        };
        let tail = rest(4);
        let tail = if tail.is_empty() { tail } else { format!("/{tail}") };
        let path = format!("/v2/library/{}{tail}", part(3).unwrap_or_default());
        let ask = files(&method, path, headers(&req, &["Range", "Accept"]));
        // (127.0.0.1 by another name: Ollama follows a redirect to the host it asked, and stops only at one elsewhere)
        let port = shared.port;
        let moved = move |to: &str| {
            format!(
                "http://[::ffff:127.0.0.1]:{port}{}",
                to.replacen("/v2/library/", &format!("/v2/{ns}/"), 1)
            )
        };
        return relay(shared, &member, ask, method == Method::HEAD, &moved).await;
    }
    let given = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.strip_prefix("Bearer ").unwrap_or(v).trim())
        .filter(|v| !v.is_empty())
        .or_else(|| req.headers().get("x-api-key").and_then(|v| v.to_str().ok()))
        .unwrap_or_default();
    if !same(given, &shared.key) {
        return fail(StatusCode::UNAUTHORIZED, "not this proxy's key");
    }
    let is_member = |p: Option<&str>| p.is_some_and(crate::state::is_id);
    if part(1) == Some("files") && parts.len() >= 4 && is_member(part(2)) && read {
        let member = part(2).unwrap().to_owned();
        let ask = files(&method, format!("/{}", rest(3)), headers(&req, &["Range"]));
        return relay(shared, &member, ask, method == Method::HEAD, &|to| {
            to.to_owned()
        })
        .await;
    }
    let provider = part(3).map(|p| {
        percent_encoding::percent_decode_str(p)
            .decode_utf8_lossy()
            .into_owned()
    });
    if parts.len() < 4
        || part(1) != Some("mesh")
        || !is_member(part(2))
        || !provider.as_deref().is_some_and(is_provider_id)
    {
        return fail(
            StatusCode::NOT_FOUND,
            "not a member's provider: /mesh/<member>/<provider>/...",
        );
    }
    let member = part(2).unwrap().to_owned();
    let path = format!("/{}", part(4).unwrap_or_default());
    let kept = headers(&req, &["Content-Type", "Accept"]);
    let head = method == Method::HEAD;
    let body = if method == Method::POST {
        match http_body_util::Limited::new(req.into_body(), BODY_MAX)
            .collect()
            .await
        {
            Ok(b) => b.to_bytes(),
            Err(e) if e.is::<http_body_util::LengthLimitError>() => {
                return fail(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "the request's body is too big",
                );
            }
            Err(_) => return fail(StatusCode::BAD_REQUEST, "the request's body didn't come"),
        }
    } else {
        Bytes::new()
    };
    let ask = wire::Infer {
        req: Some(Some(1.into())),
        provider,
        method: Some(method.to_string()),
        path: Some(path),
        headers: Some(kept),
        body: Some(base64::engine::general_purpose::STANDARD.encode(&body)),
        ..Default::default()
    };
    relay(shared, &member, ask, head, &|to| to.to_owned()).await
}

/// A response body that's what comes on a channel, as it comes; an error cuts it short (no last chunk), once
/// what came before it is flushed.
struct Streamed {
    rx: mpsc::Receiver<std::io::Result<Bytes>>,
    cut: Option<std::io::Error>,
}

impl Body for Streamed {
    type Data = Bytes;
    type Error = std::io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<std::io::Result<Frame<Bytes>>>> {
        if let Some(e) = self.cut.take() {
            return Poll::Ready(Some(Err(e)));
        }
        match self.rx.poll_recv(cx) {
            Poll::Ready(Some(Err(e))) => {
                self.cut = Some(e);
                cx.waker().wake_by_ref();
                Poll::Pending
            }
            got => got.map(|b| b.map(|b| b.map(Frame::data))),
        }
    }
}

/// A request (ask: infer's, or files') carried to member, its answer back as it comes (a Location it gives, as
/// moved has it here).
async fn relay(
    shared: &Shared,
    member: &str,
    ask: impl Message,
    head: bool,
    moved: &(dyn Fn(&str) -> String + Sync),
) -> Reply {
    let silent = std::time::Duration::from_secs(constants::SILENT_S as u64);
    let (mut r, mut w, name) = match crate::proxied::reach(&shared.socket, member).await {
        Ok(got) => got,
        Err(e) => return fail(StatusCode::BAD_GATEWAY, &e),
    };
    if write_line(&mut w, &ask).await.is_err() {
        return fail(StatusCode::BAD_GATEWAY, "the connection to it went");
    }
    // (its head first: the status and the headers kept)
    let msg = loop {
        let Some(msg) = next_frame(&mut r, silent).await else {
            return fail(StatusCode::BAD_GATEWAY, &format!("{} went", name.as_deref().unwrap_or(member)));
        };
        if msg.is("error") {
            return fail(StatusCode::BAD_GATEWAY, &msg.said());
        }
        if msg.is(wire::InferHead::OP) {
            break msg.msg::<wire::InferHead>().unwrap_or_default();
        }
    };
    let status = msg
        .status
        .and_then(|s| s.as_i64())
        .and_then(|s| u16::try_from(s).ok())
        .and_then(|s| StatusCode::from_u16(s).ok())
        .unwrap_or(StatusCode::BAD_GATEWAY);
    let mut res = Response::builder()
        .status(status)
        .header(header::CONNECTION, "close");
    for (k, v) in msg.headers.into_iter().flatten() {
        let v = match k.as_str() {
            "Content-Type" | "Content-Range" | "Accept-Ranges" => v,
            "Content-Length" if head => v,
            "Location" => moved(&v),
            _ => continue,
        };
        if let Ok(v) = HeaderValue::from_str(&v) {
            res = res.header(k.as_str(), v);
        }
    }
    if head {
        let _ = w.shutdown().await;
        return res
            .body(Empty::new().map_err(|n| match n {}).boxed())
            .unwrap();
    }
    let (tx, rx) = mpsc::channel(8);
    tokio::spawn(async move {
        let mut whole = false;
        while let Some(msg) = next_frame(&mut r, silent).await {
            if let Some(some) = msg.msg::<wire::InferData>() {
                let data = base64::engine::general_purpose::STANDARD
                    .decode(some.data.unwrap_or_default())
                    .unwrap_or_default();
                if !data.is_empty() && tx.send(Ok(Bytes::from(data))).await.is_err() {
                    break; // (the client's gone)
                }
            } else if msg.is(wire::InferEnd::OP) {
                whole = true;
                break;
            } else if msg.is("error") {
                break;
            }
        }
        if !whole {
            let _ = tx.send(Err(std::io::Error::other("cut short"))).await;
        }
        let _ = w.shutdown().await;
    });
    res.body(Streamed { rx, cut: None }.boxed()).unwrap()
}
