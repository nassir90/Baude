//! The link itself: a Unix socket at a path, or on Windows the named pipe that path stands for (pipe_name_for), with
//! the same who-may-connect: this user alone, never another machine.

use std::{io, path::Path, time::Duration};

#[cfg(unix)]
pub type ClientStream = tokio::net::UnixStream;
#[cfg(unix)]
pub type ServerStream = tokio::net::UnixStream;
#[cfg(windows)]
pub type ClientStream = tokio::net::windows::named_pipe::NamedPipeClient;
#[cfg(windows)]
pub type ServerStream = tokio::net::windows::named_pipe::NamedPipeServer;

/// Every instance of the pipe is taken: its listener makes the next in a moment.
#[cfg(windows)]
const ERROR_PIPE_BUSY: i32 = 231;

/// Connected to what listens at path (NotFound, or on Unix ConnectionRefused: nothing does).
#[cfg(unix)]
pub async fn connect(path: &Path) -> io::Result<ClientStream> {
    tokio::net::UnixStream::connect(path).await
}

/// Connected to what listens at path (NotFound: nothing does), a busy pipe waited for.
#[cfg(windows)]
pub async fn connect(path: &Path) -> io::Result<ClientStream> {
    let pipe = crate::pipe_name_for(path);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        match tokio::net::windows::named_pipe::ClientOptions::new().open(&pipe) {
            Ok(client) => {
                // (a pipe another user made under this name first isn't ours: nothing's sent to it)
                if !crate::owned_by_me(&client)? {
                    return Err(not_ours(&pipe));
                }
                return Ok(client);
            }
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) && std::time::Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            Err(e) => return Err(e),
        }
    }
}

#[cfg(windows)]
fn not_ours(pipe: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!("{} belongs to another user: not connected to", pipe.display()),
    )
}

/// Whether anything of this user's listens at path.
pub fn answers(path: &Path) -> bool {
    #[cfg(unix)]
    return std::os::unix::net::UnixStream::connect(path).is_ok();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // (whoever made it may know who asks, not act as them: as tokio's own clients open theirs)
        let opened = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .security_qos_flags(windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION)
            .open(crate::pipe_name_for(path));
        match opened {
            Ok(pipe) => crate::owned_by_me(&pipe).unwrap_or(false),
            Err(e) => e.raw_os_error() == Some(ERROR_PIPE_BUSY),
        }
    }
}

/// line sent to what listens at path, and the line it answers with (empty: it closed without one). Blocks its
/// thread, up to timeout.
#[cfg(unix)]
pub fn ask_line(path: &Path, line: &[u8], timeout: Duration) -> io::Result<Vec<u8>> {
    use std::io::{BufRead, BufReader, Write};
    let mut stream = std::os::unix::net::UnixStream::connect(path)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    stream.write_all(line)?;
    let mut answer = Vec::new();
    BufReader::new(stream).read_until(b'\n', &mut answer)?;
    Ok(answer)
}

/// line sent to what listens at path, and the line it answers with (empty: it closed without one). Blocks its
/// thread, up to timeout.
#[cfg(windows)]
pub fn ask_line(path: &Path, line: &[u8], timeout: Duration) -> io::Result<Vec<u8>> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let ask = async {
        let mut stream = connect(path).await?;
        stream.write_all(line).await?;
        let mut answer = Vec::new();
        BufReader::new(stream).read_until(b'\n', &mut answer).await?;
        Ok(answer)
    };
    // (a pipe's reads have no time limit but Tokio's, and a thread of Tokio's own can't wait on it: one for this)
    std::thread::scope(|threads| {
        let asked = std::thread::Builder::new().name("baude-ask".into()).spawn_scoped(threads, || {
            tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(async {
                tokio::time::timeout(timeout, ask)
                    .await
                    .unwrap_or_else(|_| Err(io::Error::new(io::ErrorKind::TimedOut, "timed out")))
            })
        })?;
        asked.join().unwrap_or_else(|_| Err(io::Error::other("the asking thread stopped")))
    })
}

/// A named pipe listened on: only this user and SYSTEM may open it, and only from this machine.
#[cfg(windows)]
pub struct PipeListener {
    pipe: std::path::PathBuf,
    only_me: crate::OnlyMe,
    /// The instance the next client gets.
    next: ServerStream,
}

#[cfg(windows)]
impl PipeListener {
    /// The pipe path stands for, if nothing has it.
    pub fn bind(path: &Path) -> io::Result<Self> {
        let pipe = crate::pipe_name_for(path);
        let only_me = crate::OnlyMe::new()?;
        let next = instance(&pipe, &only_me, true)?;
        Ok(Self { pipe, only_me, next })
    }

    /// The pipe path stands for, also while this user's last listener there is going: a pipe has its name as long as
    /// its listener still has its end of a connection. This is for who holds the place already (a lock).
    pub fn bind_beside(path: &Path) -> io::Result<Self> {
        match Self::bind(path) {
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {}
            bound => return bound,
        }
        let pipe = crate::pipe_name_for(path);
        let only_me = crate::OnlyMe::new()?;
        let next = instance(&pipe, &only_me, false)?;
        // (its instances all belong to who made the first)
        if !crate::owned_by_me(&next)? {
            return Err(not_ours(&pipe));
        }
        Ok(Self { pipe, only_me, next })
    }

    /// The next client. Dropped before it's done, no client's lost; an error (no more instances to be had, say) is to
    /// be tried again in a moment.
    pub async fn accept(&mut self) -> io::Result<ServerStream> {
        if let Err(e) = self.next.connect().await {
            // (this instance can't be: the next try is on another)
            self.next = instance(&self.pipe, &self.only_me, false)?;
            return Err(e);
        }
        // (the next instance made before this one's handed on, or the pipe's gone in between)
        let next = instance(&self.pipe, &self.only_me, false)?;
        Ok(std::mem::replace(&mut self.next, next))
    }
}

#[cfg(windows)]
fn instance(pipe: &Path, only_me: &crate::OnlyMe, first: bool) -> io::Result<ServerStream> {
    let mut options = tokio::net::windows::named_pipe::ServerOptions::new();
    options.first_pipe_instance(first).reject_remote_clients(true);
    // SAFETY: only_me's attributes and descriptor live through the call, which copies them.
    unsafe { options.create_with_security_attributes_raw(pipe, only_me.as_ptr()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn run<T>(what: impl Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(what)
    }

    #[cfg(unix)]
    #[test]
    fn a_socket_answers_while_its_listened_on() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.sock");
        assert!(!answers(&path));
        run(async {
            let listener = tokio::net::UnixListener::bind(&path).unwrap();
            assert!(answers(&path));
            let (mut client, _) = (connect(&path).await.unwrap(), listener.accept().await.unwrap());
            client.write_all(b"x").await.unwrap();
        });
        assert!(!answers(&path));
        assert_eq!(run(connect(&path)).unwrap_err().kind(), io::ErrorKind::ConnectionRefused);
    }

    /// Clients one after another and at once; its name taken till it and its ends of them are gone; what's written just
    /// before an end is let go of still read by the other.
    #[cfg(windows)]
    #[test]
    fn a_pipe_takes_each_client_and_gives_up_its_name() {
        let path = std::path::PathBuf::from(format!("pipe-test-{}", std::process::id()));
        assert!(!answers(&path));
        assert_eq!(run(connect(&path)).unwrap_err().kind(), io::ErrorKind::NotFound);
        run(async {
            let mut listener = PipeListener::bind(&path).unwrap();
            assert!(PipeListener::bind(&path).is_err(), "it's taken");
            let mut held = Vec::new();
            for n in 0..5u8 {
                let (client, server) = tokio::join!(connect(&path), listener.accept());
                let (mut client, mut server) = (client.unwrap(), server.unwrap());
                server.write_all(&[n; 200_000]).await.unwrap();
                drop(server);
                let mut got = Vec::new();
                client.read_to_end(&mut got).await.unwrap();
                assert_eq!(got, vec![n; 200_000]);
                held.push(client);
            }
            // (one it's still talking to)
            let (_client, _server) = tokio::join!(connect(&path), listener.accept());
            drop(listener);
            assert!(PipeListener::bind(&path).is_err(), "its name's held by its end of that");
            let mut beside = PipeListener::bind_beside(&path).unwrap();
            let (client, server) = tokio::join!(connect(&path), beside.accept());
            assert!(crate::owned_by_me(&client.unwrap()).unwrap() && server.is_ok());
            drop((_client, _server, server, beside));
            // (what's dropped is closed as the runtime next turns)
            let end = std::time::Instant::now() + Duration::from_secs(5);
            while answers(&path) {
                assert!(std::time::Instant::now() < end, "no one's let in any more");
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert!(PipeListener::bind(&path).is_ok(), "clients that haven't closed theirs don't hold it");
        });
        assert!(!answers(&path));
    }
}
