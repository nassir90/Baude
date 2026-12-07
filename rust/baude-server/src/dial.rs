//! A host's side of a Baude server: pairing with an account, then dialling out to the server and keeping a
//! control WebSocket open, so the host needs no port of its own open. For every connection an app asks for,
//! the server says `{"op":"open","stream":…}`; the host runs its host command's `connect` (as ssh does) and
//! carries its lines over a WebSocket for that stream.

use std::{
    io,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use baude_wire::{
    constants,
    types::{ServerPair, ServerPaired},
};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    time,
};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest, http::HeaderValue},
};

/// One server this host dials out to, as kept in dial.json.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Paired {
    pub url: String,
    pub id: String,
    pub token: String,
}

#[derive(Default, Serialize, Deserialize)]
pub struct DialFile {
    #[serde(default)]
    pub servers: Vec<Paired>,
}

impl DialFile {
    pub fn load(path: &Path) -> io::Result<Self> {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let mut bytes = serde_json::to_vec_pretty(self)?;
        bytes.push(b'\n');
        let fresh = path.with_extension("json.new");
        crate::store::write_private(&fresh, &bytes)?;
        std::fs::rename(fresh, path)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Socket(#[from] tokio_tungstenite::tungstenite::Error),
    #[error("{0}")]
    Refused(String),
}

/// http(s)://server → ws(s)://server, with no slash at the end.
fn socket_url(url: &str) -> Result<String, Error> {
    let url = url.trim_end_matches('/');
    if let Some(rest) = url.strip_prefix("https://") {
        Ok(format!("wss://{rest}"))
    } else if let Some(rest) = url.strip_prefix("http://") {
        Ok(format!("ws://{rest}"))
    } else {
        Err(Error::Refused(format!("{url} is not a web address")))
    }
}

/// Pairs with the account that made the code (POST /api/pair); the server's answer, to keep.
pub async fn pair(url: &str, code: &str, name: &str) -> Result<Paired, Error> {
    let url = url.trim_end_matches('/').to_owned();
    socket_url(&url)?;
    let ask = ServerPair {
        code: code.into(),
        name: name.into(),
    };
    let address = format!("{url}/api/pair");
    let answer = tokio::task::spawn_blocking(move || {
        let mut response = ureq::post(&address)
            .config()
            .http_status_as_error(false)
            .build()
            .send_json(&ask)?;
        let status = response.status();
        let body: Value = response.body_mut().read_json()?;
        Ok::<_, ureq::Error>((status, body))
    })
    .await
    .map_err(io::Error::other)?;
    let (status, body) = answer.map_err(|error| Error::Refused(error.to_string()))?;
    if !status.is_success() {
        let said = body["error"]
            .as_str()
            .unwrap_or("the server refused the pairing");
        return Err(Error::Refused(said.into()));
    }
    let paired: ServerPaired =
        serde_json::from_value(body).map_err(|error| Error::Refused(error.to_string()))?;
    Ok(Paired {
        url,
        id: paired.id,
        token: paired.token,
    })
}

/// The host command on this machine: HOST_COMMAND with its ~ as this user's home.
pub fn host_command() -> PathBuf {
    let command = constants::HOST_COMMAND;
    match (command.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => Path::new(&home).join(rest),
        _ => PathBuf::from(command),
    }
}

/// Dials the server for as long as this runs, again after each drop, the wait growing to 30 seconds.
pub async fn run(paired: Paired, command: PathBuf) {
    let mut wait = Duration::from_secs(1);
    loop {
        let since = time::Instant::now();
        let ended = once(&paired, &command).await;
        if let Err(error) = &ended {
            tracing::warn!(server = %paired.url, "dialling the server: {error}");
        }
        if since.elapsed() > Duration::from_secs(constants::SILENT_S as u64) {
            wait = Duration::from_secs(1);
        }
        time::sleep(wait).await;
        wait = (wait * 2).min(Duration::from_secs(30));
    }
}

async fn open(
    paired: &Paired,
    path: &str,
) -> Result<
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    Error,
> {
    let mut request = format!("{}{path}", socket_url(&paired.url)?).into_client_request()?;
    let bearer = HeaderValue::from_str(&format!("Bearer {}", paired.token))
        .map_err(|_| Error::Refused("the kept token isn't valid".into()))?;
    request.headers_mut().insert("authorization", bearer);
    Ok(connect_async(request).await?.0)
}

/// One control connection, until it drops.
async fn once(paired: &Paired, command: &Path) -> Result<(), Error> {
    let socket = open(paired, "/api/dial").await?;
    let (mut tx, mut rx) = socket.split();
    let mut ping = time::interval(Duration::from_secs(constants::PING_S as u64));
    let silent = Duration::from_secs(constants::SILENT_S as u64);
    let mut heard = time::Instant::now();
    loop {
        tokio::select! {
            _ = ping.tick() => {
                if heard.elapsed() > silent {
                    return Err(Error::Refused("the server went silent".into()));
                }
                tx.send(Message::Ping(Default::default())).await?;
            }
            message = rx.next() => {
                heard = time::Instant::now();
                match message {
                    Some(Ok(Message::Text(text))) => {
                        let frame: Value = serde_json::from_str(&text).unwrap_or_default();
                        if frame["op"] == "open"
                            && let Some(stream) = frame["stream"].as_str()
                        {
                            let (paired, command, stream) =
                                (paired.clone(), command.to_path_buf(), stream.to_owned());
                            tokio::spawn(async move {
                                if let Err(error) = carry(&paired, &command, &stream).await {
                                    tracing::warn!("a connection through the server: {error}");
                                }
                            });
                        }
                    }
                    Some(Ok(Message::Close(frame))) => {
                        let reason = frame.map(|frame| frame.reason.to_string()).unwrap_or_default();
                        return Err(Error::Refused(reason));
                    }
                    Some(Ok(_)) => {}
                    Some(Err(error)) => return Err(error.into()),
                    None => return Ok(()),
                }
            }
        }
    }
}

/// One app's connection: the host command's `connect` lines carried both ways over the stream's WebSocket.
async fn carry(paired: &Paired, command: &Path, stream: &str) -> Result<(), Error> {
    let mut child = Command::new(command)
        .arg("connect")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut stdin = child.stdin.take().expect("piped");
    let mut lines = BufReader::new(child.stdout.take().expect("piped")).lines();
    let socket = open(paired, &format!("/api/dial/{stream}")).await?;
    let (mut tx, mut rx) = socket.split();
    loop {
        tokio::select! {
            line = lines.next_line() => match line? {
                Some(line) => tx.send(Message::Text(line.into())).await?,
                None => break,
            },
            message = rx.next() => match message {
                Some(Ok(Message::Text(text))) => {
                    stdin.write_all(text.as_bytes()).await?;
                    stdin.write_all(b"\n").await?;
                }
                Some(Ok(Message::Close(_))) | None => break,
                Some(Ok(_)) => {}
                Some(Err(error)) => return Err(error.into()),
            },
        }
    }
    let _ = tx.send(Message::Close(None)).await;
    Ok(())
}
