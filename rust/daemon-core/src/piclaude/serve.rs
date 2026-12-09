//! `pi-claude --serve`: keeps mlx_vlm.server, which holds one model at a time, on a port of its own behind a gate on
//! MLX_PORT. A request for the model it has goes ahead; one for another waits for those running to finish (a swap
//! stops what's generating), and once one waits, more for the one it has wait behind it. The keeper unloads the
//! model after UNLOAD_AFTER without a request, and stops IDLE after the last user has gone (mlxserver's run/users).
//! It reads the server's log for each request's prompt tokens (Flight), which a chat asks for by /baude/flight.

use std::{
    collections::{HashMap, VecDeque},
    convert::Infallible,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicI32, Ordering},
    },
    task::{Context, Poll},
    time::{Duration, Instant},
};

use bytes::Bytes;
use http_body_util::{BodyExt, Full, combinators::BoxBody};
use hyper::{
    Request, Response, StatusCode,
    body::{Body, Frame, Incoming},
    service::service_fn,
};
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::Notify,
};

use super::model::MAX_OUT;
use crate::{mlxserver, models};

const IDLE: Duration = Duration::from_secs(60);
const UNLOAD_AFTER: Duration = Duration::from_secs(600);
const TICK: Duration = Duration::from_secs(5);

// ---- the gate

#[derive(Debug)]
struct GateState {
    model: Option<String>,
    running: usize,
    waiting: HashMap<String, usize>,
    last: Instant,
}

impl GateState {
    fn open_to(&self, want: &str) -> bool {
        self.running == 0
            || self.model.as_deref() == Some(want)
                && !self.waiting.iter().any(|(m, n)| m != want && *n > 0)
    }
}

/// Requests for the model the server has go ahead together; one for another waits for them to finish.
#[derive(Debug)]
pub(crate) struct Gate {
    state: Mutex<GateState>,
    changed: Notify,
}

/// A request through the gate: let go of as it's dropped (its reply's last byte sent, or the chat gone).
pub(crate) struct Through(Arc<Gate>);

/// A request waiting at the gate (counted, so others for the model held wait behind it), till it's through or gone.
struct Waiting<'a> {
    gate: &'a Gate,
    want: String,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        let mut st = self.gate.state.lock().unwrap();
        if let Some(n) = st.waiting.get_mut(&self.want) {
            *n -= 1;
            if *n == 0 {
                st.waiting.remove(&self.want);
            }
        }
        drop(st);
        self.gate.changed.notify_waiters();
    }
}

impl Drop for Through {
    fn drop(&mut self) {
        let mut st = self.0.state.lock().unwrap();
        st.running -= 1;
        st.last = Instant::now();
        drop(st);
        self.0.changed.notify_waiters();
    }
}

impl Gate {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(GateState {
                model: None,
                running: 0,
                waiting: HashMap::new(),
                last: Instant::now(),
            }),
            changed: Notify::new(),
        })
    }

    pub(crate) async fn enter(self: &Arc<Self>, want: &str) -> Through {
        *self
            .state
            .lock()
            .unwrap()
            .waiting
            .entry(want.to_owned())
            .or_default() += 1;
        let waiting = Waiting {
            gate: self,
            want: want.to_owned(),
        };
        loop {
            let changed = self.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            {
                let mut st = self.state.lock().unwrap();
                if st.open_to(want) {
                    st.model = Some(want.to_owned());
                    st.running += 1;
                    drop(st);
                    drop(waiting);
                    return Through(self.clone());
                }
            }
            changed.await;
        }
    }

    pub(crate) fn held(&self) -> Option<String> {
        self.state.lock().unwrap().model.clone()
    }

    /// The model let go of, if nothing's been asked of it for `after` (Some: it was held).
    fn unload_if_idle(&self, after: Duration) -> bool {
        let mut st = self.state.lock().unwrap();
        if st.model.is_some() && st.running == 0 && st.last.elapsed() > after {
            st.model = None;
            return true;
        }
        false
    }
}

// ---- the requests in flight

/// A request the server's working on: its prompt's tokens as the server logs them before it reads them, how many it's
/// read, and whether it's sure to be this one's (when more than one came before the server said what the first
/// held, the order it says them in may not be theirs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct InFlight {
    pub prompt_tokens: Option<i64>,
    pub read: i64,
    pub sure: bool,
}

#[derive(Debug, Default)]
struct FlightState {
    next: u64,
    entries: HashMap<u64, InFlight>,
    /// Requests the server hasn't said it's queued yet, the oldest first.
    unsaid: VecDeque<u64>,
    /// The server's id of a request -> its entry.
    ids: HashMap<String, u64>,
    /// A chat (its pid) -> its entry (one in flight at a time: pi waits on each).
    chats: HashMap<String, u64>,
}

/// The requests in flight, by the chat that sent each (its pid, from the path it's sent by: /c/<pid>).
#[derive(Debug, Default)]
pub(crate) struct Flight(Mutex<FlightState>);

/// A request counted in flight till it's dropped.
pub(crate) struct Counted {
    flight: Arc<Flight>,
    id: u64,
    chat: Option<String>,
}

impl Drop for Counted {
    fn drop(&mut self) {
        let mut st = self.flight.0.lock().unwrap();
        st.entries.remove(&self.id);
        st.unsaid.retain(|e| *e != self.id);
        st.ids.retain(|_, e| *e != self.id);
        if let Some(chat) = &self.chat
            && st.chats.get(chat) == Some(&self.id)
        {
            st.chats.remove(chat);
        }
    }
}

struct Patterns {
    queued: regex::Regex,
    progress: regex::Regex,
    read: regex::Regex,
}

fn patterns() -> &'static Patterns {
    static P: std::sync::OnceLock<Patterns> = std::sync::OnceLock::new();
    P.get_or_init(|| Patterns {
        queued: regex::Regex::new(
            r"(?:Generation queued|Prefill started): request=(\w+)\b.*?\bprompt_tokens=(\d+)",
        )
        .unwrap(),
        progress: regex::Regex::new(r"Prefill progress: request=(\w+) tokens=(\d+)/(\d+)").unwrap(),
        read: regex::Regex::new(r"Prefill completed: request=(\w+) prompt_tokens=(\d+)").unwrap(),
    })
}

/// The paths the server logs as it queues them (its others, counting tokens and the like, it doesn't).
const GENERATES: [&str; 4] = [
    "/chat/completions",
    "/completions",
    "/responses",
    "/messages",
];

impl Flight {
    pub(crate) fn start(self: &Arc<Self>, chat: Option<&str>) -> Counted {
        let mut st = self.0.lock().unwrap();
        let id = st.next;
        st.next += 1;
        let mut e = InFlight {
            prompt_tokens: None,
            read: 0,
            sure: true,
        };
        if !st.unsaid.is_empty() {
            let others: Vec<u64> = st.unsaid.iter().copied().collect();
            for o in others {
                if let Some(o) = st.entries.get_mut(&o) {
                    o.sure = false;
                }
            }
            e.sure = false;
        }
        st.entries.insert(id, e);
        st.unsaid.push_back(id);
        if let Some(chat) = chat {
            st.chats.insert(chat.to_owned(), id);
        }
        Counted {
            flight: self.clone(),
            id,
            chat: chat.map(str::to_owned),
        }
    }

    /// A line of the server's log.
    pub(crate) fn line(&self, text: &str) {
        let p = patterns();
        let mut st = self.0.lock().unwrap();
        if let Some(c) = p.queued.captures(text) {
            if !st.ids.contains_key(&c[1])
                && let Some(id) = st.unsaid.pop_front()
            {
                st.ids.insert(c[1].to_owned(), id);
                if let Some(e) = st.entries.get_mut(&id) {
                    e.prompt_tokens = c[2].parse().ok();
                }
            }
        } else if let Some(c) = p.progress.captures(text).or_else(|| p.read.captures(text))
            && let Some(id) = st.ids.get(&c[1]).copied()
            && let Some(e) = st.entries.get_mut(&id)
        {
            e.read = c[2].parse().unwrap_or(e.read);
        }
    }

    pub(crate) fn of(&self, chat: &str) -> Option<InFlight> {
        let st = self.0.lock().unwrap();
        st.chats
            .get(chat)
            .and_then(|id| st.entries.get(id))
            .copied()
    }

    fn all(&self) -> HashMap<String, InFlight> {
        let st = self.0.lock().unwrap();
        st.chats
            .iter()
            .filter_map(|(c, id)| st.entries.get(id).map(|e| (c.clone(), *e)))
            .collect()
    }
}

enum Idle {
    Used,
    Since(Instant),
    Stop,
}

// ---- the proxy

/// /baude/status: the model the server holds, its process's memory, and each chat's request in flight (Settings →
/// Telemetry's Local Models).
#[derive(Serialize)]
struct Status {
    model: Option<String>,
    bytes: Option<u64>,
    flight: HashMap<String, InFlight>,
}

/// A body that holds what it's given (the gate, the count in flight) till it's done or dropped.
struct Holding<B> {
    body: Pin<Box<B>>,
    _held: (Option<Through>, Option<Counted>),
}

impl<B: Body> Body for Holding<B> {
    type Data = B::Data;
    type Error = B::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        self.body.as_mut().poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }
}

type Reply = Response<BoxBody<Bytes, hyper::Error>>;

fn full(status: StatusCode, json: Vec<u8>) -> Reply {
    let mut r = Response::new(
        Full::new(Bytes::from(json))
            .map_err(|n: Infallible| match n {})
            .boxed(),
    );
    *r.status_mut() = status;
    r.headers_mut().insert(
        "Content-Type",
        hyper::header::HeaderValue::from_static("application/json"),
    );
    r
}

#[derive(Deserialize)]
struct Asked {
    #[serde(default)]
    model: Option<String>,
}

struct Proxy {
    inner: u16,
    gate: Arc<Gate>,
    flight: Arc<Flight>,
    server_pid: AtomicI32,
}

impl Proxy {
    async fn handle(self: Arc<Self>, req: Request<Incoming>) -> Result<Reply, Infallible> {
        let path = req
            .uri()
            .path_and_query()
            .map_or("/", |p| p.as_str())
            .to_owned();
        if req.method() == hyper::Method::GET {
            if let Some(chat) = path.strip_prefix("/baude/flight?chat=") {
                let said = self
                    .flight
                    .of(chat)
                    .map_or_else(|| b"{}".to_vec(), |e| serde_json::to_vec(&e).unwrap());
                return Ok(full(StatusCode::OK, said));
            }
            if path == "/baude/status" {
                let pid = self.server_pid.load(Ordering::Relaxed);
                let status = Status {
                    model: self.gate.held(),
                    bytes: (pid > 0).then(|| footprint(pid)).flatten(),
                    flight: self.flight.all(),
                };
                return Ok(full(StatusCode::OK, serde_json::to_vec(&status).unwrap()));
            }
        }
        let (parts, body) = req.into_parts();
        let body = match body.collect().await {
            Ok(b) => b.to_bytes(),
            Err(_) => return Ok(full(StatusCode::BAD_REQUEST, b"{}".to_vec())),
        };
        let posted = parts.method == hyper::Method::POST;
        let through = match posted
            .then(|| {
                serde_json::from_slice::<Asked>(&body)
                    .ok()
                    .and_then(|a| a.model)
            })
            .flatten()
        {
            Some(want) => Some(self.gate.enter(&want).await),
            None => None,
        };
        // (a chat's: /c/<its pid>/v1/...)
        let (chat, path) = match path.strip_prefix("/c/").and_then(|r| r.split_once('/')) {
            Some((pid, rest)) if !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()) => {
                (Some(pid.to_owned()), format!("/{rest}"))
            }
            _ => (None, path),
        };
        let route = path.split('?').next().unwrap_or("").trim_end_matches('/');
        let counted = (posted && GENERATES.iter().any(|g| route.ends_with(g)))
            .then(|| self.flight.start(chat.as_deref()));
        match self.forward(parts, path, body).await {
            Ok(resp) => {
                let (mut rp, rb) = resp.into_parts();
                for h in ["transfer-encoding", "connection", "content-length"] {
                    rp.headers.remove(h);
                }
                let held = Holding {
                    body: Box::pin(rb),
                    _held: (through, counted),
                };
                Ok(Response::from_parts(rp, held.boxed()))
            }
            Err(e) => Ok(full(
                StatusCode::BAD_GATEWAY,
                serde_json::to_vec(&ErrorSaid { error: e }).unwrap(),
            )),
        }
    }

    async fn forward(
        &self,
        parts: hyper::http::request::Parts,
        path: String,
        body: Bytes,
    ) -> Result<Response<Incoming>, String> {
        let stream = TcpStream::connect(("127.0.0.1", self.inner))
            .await
            .map_err(|e| e.to_string())?;
        let (mut send, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|e| e.to_string())?;
        tokio::spawn(conn);
        let mut req = Request::builder().method(parts.method).uri(path);
        for (k, v) in &parts.headers {
            if !matches!(k.as_str(), "host" | "connection") {
                req = req.header(k, v);
            }
        }
        let req = req
            .header("host", format!("127.0.0.1:{}", self.inner))
            .body(Full::new(body))
            .map_err(|e| e.to_string())?;
        send.send_request(req).await.map_err(|e| e.to_string())
    }
}

#[derive(Serialize)]
struct ErrorSaid {
    error: String,
}

/// A process's memory in bytes: macOS's physical footprint (what Activity Monitor says, the GPU's buffers in it, as
/// a model's weights and cache are on Apple silicon), elsewhere its resident memory.
fn footprint(pid: i32) -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        let mut info = std::mem::MaybeUninit::<libc::rusage_info_v2>::zeroed();
        // SAFETY: proc_pid_rusage fills a rusage_info_v2 for RUSAGE_INFO_V2 (2).
        let r = unsafe { libc::proc_pid_rusage(pid, 2, info.as_mut_ptr().cast()) };
        // SAFETY: zeroed, and filled when r is 0.
        let info = unsafe { info.assume_init() };
        (r == 0 && info.ri_phys_footprint > 0).then_some(info.ri_phys_footprint)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let statm = std::fs::read_to_string(format!("/proc/{pid}/statm")).ok()?;
        let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
        // SAFETY: sysconf only reads.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64;
        Some(pages * page)
    }
}

fn free_port() -> std::io::Result<u16> {
    Ok(std::net::TcpListener::bind("127.0.0.1:0")?
        .local_addr()?
        .port())
}

/// Keep mlx_vlm.server on a port of its own, behind the gate on MLX_PORT, while chats use it.
pub(crate) async fn serve() -> std::io::Result<()> {
    let Some(server) = models::mlx_server() else {
        return Err(std::io::Error::other("mlx_vlm.server isn't installed"));
    };
    let inner = free_port()?;
    let logs = models::pi_dir().join("logs");
    std::fs::create_dir_all(&logs)?;
    let mut log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(logs.join("server.log"))?;
    // (sh waits on its stdin, a pipe from here, and stops the server when it closes: when this exits, however)
    let mut child = tokio::process::Command::new("sh")
        .args([
            "-c",
            r#"exec 2>&1; "$@" & pid=$!; echo "baude-server-pid $pid"; cat > /dev/null; kill $pid 2>/dev/null; wait $pid"#,
            "sh",
        ])
        .arg(server)
        .args(["--host", "127.0.0.1", "--port", &inner.to_string(), "--max-tokens", &MAX_OUT.to_string()])
        .env("HF_HUB_OFFLINE", "1")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(false)
        .spawn()?;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take().expect("piped");
    let proxy = Arc::new(Proxy {
        inner,
        gate: Gate::new(),
        flight: Arc::new(Flight::default()),
        server_pid: AtomicI32::new(0),
    });
    {
        // (what the server says, to its log, and read for the tokens of what it's asked)
        let proxy = proxy.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(text)) = lines.next_line().await {
                if let Some(pid) = text.strip_prefix("baude-server-pid ")
                    && proxy.server_pid.load(Ordering::Relaxed) == 0
                {
                    proxy
                        .server_pid
                        .store(pid.trim().parse().unwrap_or(0), Ordering::Relaxed);
                    continue;
                }
                let _ = std::io::Write::write_all(&mut log, format!("{text}\n").as_bytes());
                proxy.flight.line(&text);
            }
        });
    }
    let listener = TcpListener::bind(("127.0.0.1", models::mlx_port())).await?;
    {
        let proxy = proxy.clone();
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    continue;
                };
                let proxy = proxy.clone();
                tokio::spawn(async move {
                    let service = service_fn(move |req| proxy.clone().handle(req));
                    let _ = hyper::server::conn::http1::Builder::new()
                        .serve_connection(TokioIo::new(stream), service)
                        .await;
                });
            }
        });
    }
    let me = std::process::id() as i32;
    let mut idle_since: Option<Instant> = None;
    let mut tick = tokio::time::interval(TICK);
    tick.tick().await;
    while child.try_wait()?.is_none() {
        tick.tick().await;
        if proxy.gate.unload_if_idle(UNLOAD_AFTER) {
            // (nothing asked of it for a while: the memory back)
            let url = format!("http://127.0.0.1:{inner}/unload");
            let _ = tokio::task::spawn_blocking(move || {
                crate::providers::fetch::<crate::providers::Nothing>(&url, None::<&()>, Duration::from_secs(30), None, Some("POST"))
            })
            .await;
        }
        let since = idle_since;
        let idle = tokio::task::spawn_blocking(move || {
            let Ok(lock) = mlxserver::run_lock() else {
                return Idle::Used;
            };
            if lock.users() > 0 {
                return Idle::Used;
            }
            let since = since.unwrap_or_else(Instant::now);
            if since.elapsed() < IDLE {
                return Idle::Since(since);
            }
            // (under the same lock as a join: one that comes now starts a keeper of its own)
            mlxserver::forget_keeper(me);
            Idle::Stop
        })
        .await
        .unwrap_or(Idle::Used);
        match idle {
            Idle::Used => idle_since = None,
            Idle::Since(at) => idle_since = Some(at),
            Idle::Stop => break,
        }
    }
    let _ = tokio::task::spawn_blocking(move || {
        let _lock = mlxserver::run_lock();
        mlxserver::forget_keeper(me);
    })
    .await;
    drop(stdin);
    let _ = tokio::time::timeout(Duration::from_secs(30), child.wait()).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_gate_holds_one_model_at_a_time() {
        let gate = Gate::new();
        let a = gate.enter("m1").await;
        // another for the one it has goes ahead
        let a2 = tokio::time::timeout(Duration::from_millis(50), gate.enter("m1"))
            .await
            .unwrap();
        // one for another waits for them to finish
        let g = gate.clone();
        let b = tokio::spawn(async move { g.enter("m2").await });
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!b.is_finished());
        // once one waits, more for the one it has wait behind it
        assert!(
            tokio::time::timeout(Duration::from_millis(50), gate.enter("m1"))
                .await
                .is_err()
        );
        drop(a);
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!b.is_finished());
        drop(a2);
        let b = tokio::time::timeout(Duration::from_millis(200), b)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(gate.held().as_deref(), Some("m2"));
        drop(b);
        assert!(!gate.unload_if_idle(Duration::from_secs(60)));
        assert!(gate.unload_if_idle(Duration::ZERO));
        assert_eq!(gate.held(), None);
    }

    #[tokio::test]
    async fn a_waiter_that_goes_lets_the_others_through() {
        let gate = Gate::new();
        let a = gate.enter("m1").await;
        let g = gate.clone();
        let b = tokio::spawn(async move { g.enter("m2").await });
        tokio::time::sleep(Duration::from_millis(20)).await;
        b.abort();
        let _ = b.await;
        tokio::time::timeout(Duration::from_millis(50), gate.enter("m1"))
            .await
            .unwrap();
        drop(a);
    }

    #[test]
    fn flight_reads_the_servers_log() {
        let flight = Arc::new(Flight::default());
        let one = flight.start(Some("101"));
        assert_eq!(
            flight.of("101"),
            Some(InFlight {
                prompt_tokens: None,
                read: 0,
                sure: true
            })
        );
        flight.line("INFO Generation queued: request=abc model=x prompt_tokens=1234 max=4096");
        flight.line("INFO Prefill progress: request=abc tokens=512/1234");
        assert_eq!(
            flight.of("101"),
            Some(InFlight {
                prompt_tokens: Some(1234),
                read: 512,
                sure: true
            })
        );
        // two before the server says the first's: neither sure
        let two = flight.start(Some("202"));
        let three = flight.start(Some("303"));
        assert!(!flight.of("202").unwrap().sure && !flight.of("303").unwrap().sure);
        flight.line("Prefill started: request=def prompt_tokens=77");
        assert_eq!(flight.of("202").unwrap().prompt_tokens, Some(77));
        flight.line("Prefill completed: request=def prompt_tokens=77");
        assert_eq!(flight.of("202").unwrap().read, 77);
        drop(one);
        assert_eq!(flight.of("101"), None);
        drop((two, three));
        assert!(flight.all().is_empty());
    }
}
