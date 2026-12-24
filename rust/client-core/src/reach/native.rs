//! Native ways to a host: this machine's socket, another one, or ssh running the host command there.

use baude_wire::text::is_ssh_dest;
use std::{
    env, io,
    path::{Path, PathBuf},
    pin::Pin,
    process::Stdio,
    sync::Arc,
    task::{Context, Poll},
};

#[cfg(unix)]
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::{FileTypeExt, MetadataExt};
#[cfg(unix)]
use tokio::net::UnixStream;

use baude_wire::constants;
use futures_util::{SinkExt, TryStreamExt};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, ReadBuf},
    process::{Child, Command},
};
use tokio_util::{
    bytes::BytesMut,
    codec::{Decoder, Encoder, Framed, LinesCodec, LinesCodecError},
};

use super::{Diagnostics, Heard, Opened};
use crate::{
    connection::{Endpoint, Error, HELLO_TIMEOUT},
    rt,
};

// Transcript replies can carry a 64 MiB JSONL line, plus one final read and base64 expansion.
const MAX_LINE: usize = 128 * 1024 * 1024;
/// The most room the read buffer keeps once it's empty.
const KEEP: usize = 64 * 1024;

/// The host's lines, its read buffer's room given back once it's read out, past KEEP. A host's session list is a
/// line of a megabyte or more, sent whole on each change, and the buffer grew to hold several of them at once and
/// kept that room for as long as the app ran (BaudeInternal#646).
struct Lines(LinesCodec);

impl Decoder for Lines {
    type Item = String;
    type Error = LinesCodecError;

    fn decode(&mut self, buf: &mut BytesMut) -> Result<Option<String>, LinesCodecError> {
        let line = self.0.decode(buf)?;
        if buf.is_empty() && buf.capacity() > KEEP {
            *buf = BytesMut::new();
        }
        Ok(line)
    }

    fn decode_eof(&mut self, buf: &mut BytesMut) -> Result<Option<String>, LinesCodecError> {
        self.0.decode_eof(buf)
    }
}

impl Encoder<String> for Lines {
    type Error = LinesCodecError;

    fn encode(&mut self, line: String, buf: &mut BytesMut) -> Result<(), LinesCodecError> {
        self.0.encode(line, buf)
    }
}

trait Transport: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Transport for T {}

/// A transport that says when bytes come (Opened's heard).
struct Listened {
    inner: Box<dyn Transport>,
    heard: Arc<Heard>,
}

impl AsyncRead for Listened {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let had = buf.filled().len();
        let got = Pin::new(&mut self.inner).poll_read(cx, buf);
        if buf.filled().len() > had {
            self.heard.hear();
        }
        got
    }
}

impl AsyncWrite for Listened {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

pub(super) async fn open(endpoint: &Endpoint) -> Result<Opened, Error> {
    let (transport, mut child): (Box<dyn Transport>, Option<Child>) = match endpoint {
        Endpoint::Local => (local(&socket_path()?).await?, None),
        Endpoint::Unix(path) => (local(path).await?, None),
        Endpoint::Mesh { socket, .. } => {
            let path = match socket {
                Some(path) => path.clone(),
                None => socket_path()?,
            };
            (local(&path).await?, None)
        }
        Endpoint::Ssh {
            destination,
            strict,
        } => ssh(destination, *strict)?,
        Endpoint::Server { .. } => {
            return Err(Error::Protocol(
                "this app can't reach hosts through a server yet".into(),
            ));
        }
    };
    let diagnostics = Diagnostics::default();
    let stderr = child.as_mut().and_then(|child| child.stderr.take());
    let stderr_task = stderr.map(|mut stderr| {
        let diagnostics = Arc::clone(&diagnostics);
        rt::spawn(async move {
            let mut chunk = [0; 1024];
            while let Ok(count @ 1..) = stderr.read(&mut chunk).await {
                let mut tail = diagnostics.lock().unwrap();
                tail.extend_from_slice(&chunk[..count]);
                let excess = tail.len().saturating_sub(4096);
                tail.drain(..excess);
            }
        })
    });
    let heard = Arc::<Heard>::default();
    let transport = Listened { inner: transport, heard: heard.clone() };
    let framed = Framed::new(transport, Lines(LinesCodec::new_with_max_length(MAX_LINE)));
    let channel = SinkExt::<String>::sink_map_err(framed, |error| Error::Frame(error.to_string()))
        .map_err(|error| Error::Frame(error.to_string()));
    Ok(Opened {
        channel: Box::pin(channel),
        diagnostics,
        heard,
        keep: Box::new((child, stderr_task)),
    })
}

/// Resolve the same local socket name as the Python desktop without creating directories.
#[cfg(unix)]
pub fn socket_path() -> io::Result<PathBuf> {
    Ok(runtime_dir()?.join("host.sock"))
}

/// Where the host process listens and ssh keeps its shared connections, as `wire.runtime_dir` has it.
#[cfg(unix)]
pub fn runtime_dir() -> io::Result<PathBuf> {
    // (a test's own, with no host process there: one that found this user's had it link to places the test made up)
    if cfg!(test) {
        return Ok(env::temp_dir().join(format!("baude-test-{}/run", std::process::id())));
    }
    fn configured(key: &str) -> Option<PathBuf> {
        env::var_os(key)
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
    }
    if let Some(path) = configured("BAUDE_RUNTIME_DIR") {
        return Ok(path);
    }
    if let Some(path) = configured("XDG_RUNTIME_DIR") {
        return Ok(path.join("baude"));
    }
    let state = configured("XDG_STATE_HOME")
        .or_else(|| configured("HOME").map(|home| home.join(".local/state")))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "no Baude state directory configured",
            )
        })?;
    let run = state.join("baude/run");
    Ok(
        if run
            .join("host.sock.lock")
            .as_os_str()
            .as_encoded_bytes()
            .len()
            <= 100
        {
            run
        } else {
            PathBuf::from(format!("/tmp/baude-{}", rustix::process::getuid().as_raw()))
        },
    )
}

#[cfg(unix)]
async fn local(path: &Path) -> Result<Box<dyn Transport>, Error> {
    let uid = rustix::process::getuid().as_raw();
    let parent = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let folder = parent.symlink_metadata()?;
    let socket = path.symlink_metadata()?;
    if !folder.is_dir()
        || folder.uid() != uid
        || folder.mode() & 0o022 != 0
        || !socket.file_type().is_socket()
        || socket.uid() != uid
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the Baude socket is not owned by this user in a private directory",
        )
        .into());
    }
    let socket = rt::timeout(HELLO_TIMEOUT, UnixStream::connect(path))
        .await
        .map_err(|_| Error::Timeout)??;
    Ok(Box::new(socket))
}

/// Where the host process keeps runtime state on Windows: `BAUDE_RUNTIME_DIR`, else `%LOCALAPPDATA%\Baude\run`.
#[cfg(windows)]
pub fn runtime_dir() -> io::Result<PathBuf> {
    if let Some(path) = env::var_os("BAUDE_RUNTIME_DIR").filter(|p| !p.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    let base = env::var_os("LOCALAPPDATA")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            use etcetera::BaseStrategy;
            etcetera::choose_base_strategy().ok().map(|s| s.data_dir())
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "no Baude local data directory configured",
            )
        })?;
    Ok(base.join("Baude").join("run"))
}

/// The per-user named pipe the native Windows daemon listens on (`baude-<SID>-host`): baude_pipe's.
#[cfg(windows)]
pub fn socket_path() -> io::Result<PathBuf> {
    baude_pipe::default_pipe()
}

#[cfg(windows)]
async fn local(path: &Path) -> Result<Box<dyn Transport>, Error> {
    use std::time::Duration;
    use tokio::net::windows::named_pipe::ClientOptions;

    const ERROR_PIPE_BUSY: i32 = 231;
    let pipe = baude_pipe::pipe_name_for(path);
    let client = rt::timeout(HELLO_TIMEOUT, async {
        loop {
            match ClientOptions::new().open(&pipe) {
                Ok(client) => {
                    // (a pipe another user made under this name first isn't our daemon: nothing's sent to it)
                    if !baude_pipe::owned_by_me(&client)? {
                        return Err(io::Error::new(
                            io::ErrorKind::PermissionDenied,
                            format!(
                                "{} belongs to another user, not this machine's daemon",
                                pipe.display()
                            ),
                        ));
                    }
                    return Ok(client);
                }
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                Err(e) => return Err(e),
            }
        }
    })
    .await
    .map_err(|_| Error::Timeout)??;
    Ok(Box::new(client))
}

#[cfg(not(any(unix, windows)))]
pub fn runtime_dir() -> io::Result<PathBuf> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "local Baude runtime directory is not supported on this platform",
    ))
}

#[cfg(not(any(unix, windows)))]
pub fn socket_path() -> io::Result<PathBuf> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "local Baude connections are not supported on this platform",
    ))
}

#[cfg(not(unix))]
fn control_path(_destination: &str) -> Option<PathBuf> {
    None
}

#[cfg(not(any(unix, windows)))]
async fn local(_path: &Path) -> Result<Box<dyn Transport>, Error> {
    Err(socket_path().unwrap_err().into())
}

/// Where ssh keeps its shared connection to a destination, as `wire.control_path` has it: short enough for the
/// socket ssh makes beside it, in a folder only this user can use. None if no folder has room.
#[cfg(unix)]
fn control_path(destination: &str) -> Option<PathBuf> {
    use sha1::{Digest, Sha1};
    const SOCKET_PATH_ROOM: usize = 104;
    let hash = Sha1::digest(destination.as_bytes());
    let hex: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
    let name = format!("c-{}", &hex[..12]);
    let uid = rustix::process::getuid().as_raw();
    [
        runtime_dir().ok(),
        Some(PathBuf::from(format!("/tmp/baude-{uid}"))),
    ]
    .into_iter()
    .flatten()
    .map(|folder| folder.join(&name))
    .find(|path| {
        path.as_os_str().as_encoded_bytes().len() + 17 < SOCKET_PATH_ROOM
            && path.parent().is_some_and(own_folder)
    })
}

#[cfg(unix)]
fn own_folder(path: &Path) -> bool {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    if fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .is_err()
    {
        return false;
    }
    let Ok(meta) = path.symlink_metadata() else {
        return false;
    };
    if !meta.is_dir() || meta.uid() != rustix::process::getuid().as_raw() {
        return false;
    }
    meta.mode() & 0o077 == 0 || fs::set_permissions(path, fs::Permissions::from_mode(0o700)).is_ok()
}

fn ssh_binary() -> std::ffi::OsString {
    env::var_os("BAUDE_SSH").filter(|path| !path.is_empty()).unwrap_or_else(|| "ssh".into())
}

/// (ssh -O stop: its master takes no more sessions, and those it has go on)
pub(super) async fn retire(endpoint: &Endpoint) {
    let Endpoint::Ssh { destination, .. } = endpoint else { return };
    let Some(path) = control_path(destination).filter(|path| path.exists() && is_ssh_dest(destination)) else {
        return;
    };
    let mut command = Command::new(ssh_binary());
    command
        .args(["-O", "stop", "-o"])
        .arg(format!("ControlPath={}", path.display()))
        .args(["--", destination])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let _ = rt::timeout(HELLO_TIMEOUT, command.status()).await;
}

fn ssh(destination: &str, strict: bool) -> Result<(Box<dyn Transport>, Option<Child>), Error> {
    if !is_ssh_dest(destination) {
        return Err(Error::Protocol("invalid SSH destination".into()));
    }
    let mut command = Command::new(ssh_binary());
    command.args([
        "-T",
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=10",
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=3",
    ]);
    match control_path(destination) {
        Some(path) => command
            .args(["-o", "ControlMaster=auto", "-o"])
            .arg(format!("ControlPath={}", path.display()))
            .args(["-o", "ControlPersist=60"]),
        None => command.args(["-o", "ControlMaster=no", "-o", "ControlPath=none"]),
    };
    if strict {
        command.args(["-o", "StrictHostKeyChecking=yes"]);
    }
    let mut child = command
        .args([
            "--",
            destination,
            &format!("{} connect", constants::HOST_COMMAND),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let transport = tokio::io::join(child.stdout.take().unwrap(), child.stdin.take().unwrap());
    Ok((Box::new(transport), Some(child)))
}
