//! Native ways to a host: this machine's socket, another one, or ssh running the host command there.

use std::{
    env, io,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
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
    io::{AsyncRead, AsyncReadExt, AsyncWrite},
    process::{Child, Command},
};
use tokio_util::codec::{Framed, LinesCodec};

use super::{Diagnostics, Opened};
use crate::{
    connection::{Endpoint, Error, HELLO_TIMEOUT, valid_destination},
    rt,
};

// Transcript replies can carry a 64 MiB JSONL line, plus one final read and base64 expansion.
const MAX_LINE: usize = 128 * 1024 * 1024;

trait Transport: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Transport for T {}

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
    let framed = Framed::new(transport, LinesCodec::new_with_max_length(MAX_LINE));
    let channel = SinkExt::<String>::sink_map_err(framed, |error| Error::Frame(error.to_string()))
        .map_err(|error| Error::Frame(error.to_string()));
    Ok(Opened {
        channel: Box::pin(channel),
        diagnostics,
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

#[cfg(windows)]
fn sanitized_user() -> String {
    let raw = env::var("USERNAME").unwrap_or_default();
    let user: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .take(48)
        .collect();
    if user.is_empty() {
        "user".to_owned()
    } else {
        user
    }
}

#[cfg(windows)]
fn is_pipe_path(path: &Path) -> bool {
    let s = path.to_string_lossy();
    s.starts_with(r"\\.\pipe\") || s.starts_with("//./pipe/")
}

#[cfg(windows)]
fn pipe_hash(bytes: &[u8]) -> String {
    use sha1::{Digest, Sha1};
    let hash = Sha1::digest(bytes);
    let hex: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    hex[..12].to_owned()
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
            etcetera::choose_base_strategy()
                .ok()
                .map(|s| s.data_dir())
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "no Baude local data directory configured",
            )
        })?;
    Ok(base.join("Baude").join("run"))
}

/// The per-user named pipe the native Windows daemon listens on (`\\.\pipe\baude-<user>-host`).
#[cfg(windows)]
pub fn socket_path() -> io::Result<PathBuf> {
    let user = sanitized_user();
    if let Some(dir) = env::var_os("BAUDE_RUNTIME_DIR").filter(|p| !p.is_empty()) {
        let p = PathBuf::from(&dir);
        if is_pipe_path(&p) {
            return Ok(p);
        }
        let h = pipe_hash(dir.as_encoded_bytes());
        return Ok(PathBuf::from(format!(r"\\.\pipe\baude-{user}-{h}-host")));
    }
    Ok(PathBuf::from(format!(r"\\.\pipe\baude-{user}-host")))
}

#[cfg(windows)]
async fn local(path: &Path) -> Result<Box<dyn Transport>, Error> {
    use std::time::Duration;
    use tokio::net::windows::named_pipe::ClientOptions;

    const ERROR_PIPE_BUSY: i32 = 231;
    let pipe = if is_pipe_path(path) {
        path.to_path_buf()
    } else {
        PathBuf::from(format!(
            r"\\.\pipe\baude-path-{}",
            pipe_hash(path.as_os_str().as_encoded_bytes())
        ))
    };
    let client = rt::timeout(HELLO_TIMEOUT, async {
        loop {
            match ClientOptions::new().open(&pipe) {
                Ok(client) => return Ok(client),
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

fn ssh(destination: &str, strict: bool) -> Result<(Box<dyn Transport>, Option<Child>), Error> {
    if !valid_destination(destination) {
        return Err(Error::Protocol("invalid SSH destination".into()));
    }
    let binary = env::var_os("BAUDE_SSH")
        .filter(|path| !path.is_empty())
        .unwrap_or_else(|| "ssh".into());
    let mut command = Command::new(binary);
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
