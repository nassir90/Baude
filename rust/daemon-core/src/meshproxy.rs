//! Other members' HTTP providers (Ollama's, MLX's, an OpenAI-style endpoint's) on 127.0.0.1 for what runs here, as
//! Python's mesh.Proxy: at {url}/{member}/{provider}/..., each an OpenAI-compatible server's address for a member's
//! models, run there. A request, with the proxy's key (Authorization: Bearer, or x-api-key), is carried to the member
//! through this host's own socket (infer, answered by infer.rs there) and its answer streamed back as it comes. Also
//! /files/{member}/... (a member's model files) and /v2/{namespace}/... with no key (a registry this machine's Ollama
//! pulls a member's model from).

use std::{
    convert::Infallible,
    path::PathBuf,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
};

use base64::Engine;
use baude_wire::{constants, write_line};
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
use serde_json::{Value, json};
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
/// mesh-<the member's id's first 8>-<the provider's>, 31 characters at most.
pub(crate) fn endpoint_id(member: &str, provider: &str) -> String {
    let mut slug: String = provider
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    if slug.chars().count() > 17 {
        let hash = sha1_smol::Sha1::from(provider).digest().to_string();
        slug = format!(
            "{}-{}",
            slug.chars().take(10).collect::<String>(),
            &hash[..6]
        );
    }
    let member: String = member
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .take(8)
        .collect();
    format!("mesh-{member}-{slug}")
}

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

fn fail(status: StatusCode, error: &str) -> Reply {
    let body = json!({"error": {"message": error}}).to_string();
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CONNECTION, "close")
        .body(Full::new(Bytes::from(body)).map_err(|n| match n {}).boxed())
        .unwrap()
}

fn headers(req: &Request<Incoming>, names: &[&str]) -> Value {
    let mut out = serde_json::Map::new();
    for name in names {
        if let Some(v) = req.headers().get(*name).and_then(|v| v.to_str().ok()) {
            out.insert((*name).to_owned(), json!(v));
        }
    }
    Value::Object(out)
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
        let ask = json!({"op": "files", "method": method.as_str(),
            "path": format!("/v2/library/{}{}", part(3).unwrap_or_default(),
                            if tail.is_empty() { String::new() } else { format!("/{tail}") }),
            "headers": headers(&req, &["Range", "Accept"])});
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
    let is_member = |p: Option<&str>| crate::state::id(&json!(p)).is_some();
    if part(1) == Some("files") && parts.len() >= 4 && is_member(part(2)) && read {
        let member = part(2).unwrap().to_owned();
        let ask = json!({"op": "files", "method": method.as_str(), "path": format!("/{}", rest(3)),
                         "headers": headers(&req, &["Range"])});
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
    let mut ask = json!({"op": "infer", "provider": provider, "method": method.as_str(),
        "path": format!("/{}", part(4).unwrap_or_default()),
        "headers": headers(&req, &["Content-Type", "Accept"])});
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
    ask["body"] = json!(base64::engine::general_purpose::STANDARD.encode(&body));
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
    mut ask: Value,
    head: bool,
    moved: &(dyn Fn(&str) -> String + Sync),
) -> Reply {
    let silent = std::time::Duration::from_secs(constants::SILENT_S as u64);
    let (mut r, mut w, info) = match crate::proxied::reach(&shared.socket, member).await {
        Ok(got) => got,
        Err(e) => return fail(StatusCode::BAD_GATEWAY, &e),
    };
    ask["req"] = json!(1);
    if write_line(&mut w, &ask).await.is_err() {
        return fail(StatusCode::BAD_GATEWAY, "the connection to it went");
    }
    // (its head first: the status and the headers kept)
    let msg = loop {
        let Some(msg) = next_frame(&mut r, silent).await else {
            let name = crate::state::text(&info["name"]).unwrap_or(member);
            return fail(StatusCode::BAD_GATEWAY, &format!("{name} went"));
        };
        match msg["op"].as_str() {
            Some("infer_head") => break msg,
            Some("error") => {
                return fail(StatusCode::BAD_GATEWAY, &crate::tools::client::said(&msg));
            }
            _ => {}
        }
    };
    let status = msg["status"]
        .as_u64()
        .and_then(|s| u16::try_from(s).ok())
        .and_then(|s| StatusCode::from_u16(s).ok())
        .unwrap_or(StatusCode::BAD_GATEWAY);
    let mut res = Response::builder()
        .status(status)
        .header(header::CONNECTION, "close");
    for (k, v) in msg["headers"].as_object().into_iter().flatten() {
        let v = crate::state::text(v).map_or_else(|| v.to_string(), str::to_owned);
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
            match msg["op"].as_str() {
                Some("infer_data") => {
                    let data = base64::engine::general_purpose::STANDARD
                        .decode(msg["data"].as_str().unwrap_or_default())
                        .unwrap_or_default();
                    if !data.is_empty() && tx.send(Ok(Bytes::from(data))).await.is_err() {
                        break; // (the client's gone)
                    }
                }
                Some("infer_end") => {
                    whole = true;
                    break;
                }
                Some("error") => break,
                _ => {}
            }
        }
        if !whole {
            let _ = tx.send(Err(std::io::Error::other("cut short"))).await;
        }
        let _ = w.shutdown().await;
    });
    res.body(Streamed { rx, cut: None }.boxed()).unwrap()
}
