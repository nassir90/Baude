//! Platform-specific primitives for the host daemon: local IPC (Unix sockets on Unix, per-user named pipes on
//! Windows), child process isolation and termination, file permissions/metadata, and local-time helpers.

#[cfg(windows)]
use std::{env, process::Stdio, time::UNIX_EPOCH};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Command, ExitStatus},
};

#[cfg(unix)]
use std::os::unix::{
    fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    process::{CommandExt, ExitStatusExt},
};

#[cfg(windows)]
use std::os::windows::process::CommandExt as _;

#[cfg(windows)]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
pub(crate) const ERROR_PIPE_BUSY: i32 = 231;

/// Where Windows keeps per-user Baude data (`%LOCALAPPDATA%\Baude`), falling back to `dirs::data_local_dir`.
#[cfg(windows)]
pub(crate) fn windows_baude_dir() -> PathBuf {
    env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(dirs::data_local_dir)
        .unwrap_or_else(crate::state::home)
        .join("Baude")
}

pub(crate) use baude_pipe::is_pipe_path;
#[cfg(windows)]
pub(crate) use baude_pipe::pipe_name_for;

/// The default endpoint path for this machine's daemon: `runtime_dir()/host.sock` on Unix,
/// `\\.\pipe\baude-<user>-host` on Windows (scoped by a hash of `BAUDE_RUNTIME_DIR` if set).
pub fn default_socket() -> PathBuf {
    #[cfg(unix)]
    {
        crate::state::runtime_dir().join("host.sock")
    }
    #[cfg(windows)]
    {
        // (named by the user's SID: unique per user, and what its access is made from)
        baude_pipe::default_pipe()
            .unwrap_or_else(|e| panic!("this user's SID couldn't be read: {e}"))
    }
}

/// Where `mesh-endpoints.json` lives: beside a Unix socket, or inside `runtime_dir()` for a Windows named pipe.
pub(crate) fn endpoints_path(socket: &Path) -> PathBuf {
    if is_pipe_path(socket) {
        return crate::state::runtime_dir().join("mesh-endpoints.json");
    }
    socket
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .join("mesh-endpoints.json")
}

// ----------------------------------------------------------------------------- local IPC (async)

#[cfg(unix)]
pub(crate) type LocalClientStream = tokio::net::UnixStream;
#[cfg(windows)]
pub(crate) type LocalClientStream = tokio::net::windows::named_pipe::NamedPipeClient;

#[cfg(unix)]
pub(crate) type LocalServerStream = tokio::net::UnixStream;
#[cfg(windows)]
pub(crate) type LocalServerStream = tokio::net::windows::named_pipe::NamedPipeServer;

#[cfg(unix)]
pub(crate) type LocalClientRead = tokio::net::unix::OwnedReadHalf;
#[cfg(unix)]
pub(crate) type LocalClientWrite = tokio::net::unix::OwnedWriteHalf;
#[cfg(windows)]
pub(crate) type LocalClientRead = tokio::io::ReadHalf<LocalClientStream>;
#[cfg(windows)]
pub(crate) type LocalClientWrite = tokio::io::WriteHalf<LocalClientStream>;

pub(crate) fn split_client(stream: LocalClientStream) -> (LocalClientRead, LocalClientWrite) {
    #[cfg(unix)]
    {
        stream.into_split()
    }
    #[cfg(windows)]
    {
        tokio::io::split(stream)
    }
}

/// Linux holds 208 KB of what's written to a local socket, macOS 8. A host linked over ssh writes to one, and on a slow
/// link all that's held there is ahead of its next short answer, whichever's turn it is (meshlink.rs): seconds of it.
/// (What ssh and the network hold themselves isn't this. Linux doubles what it's given. Only a wait's at stake: left as
/// it was where it can't be set.)
#[cfg(unix)]
fn hold_little(stream: &tokio::net::UnixStream) {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        let size: libc::c_int = 32 * 1024;
        // SAFETY: stream's descriptor is open for the call, and size is read as the int it is.
        unsafe {
            libc::setsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_SNDBUF,
                std::ptr::from_ref(&size).cast(),
                size_of::<libc::c_int>() as libc::socklen_t,
            );
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = stream;
}

pub(crate) async fn connect_local(path: &Path) -> io::Result<LocalClientStream> {
    #[cfg(unix)]
    {
        let stream = tokio::net::UnixStream::connect(path).await?;
        hold_little(&stream);
        Ok(stream)
    }
    #[cfg(windows)]
    {
        use std::time::{Duration, Instant};
        use tokio::net::windows::named_pipe::ClientOptions;

        let pipe = pipe_name_for(path);
        let deadline = Instant::now() + Duration::from_secs(10);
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
                Err(e)
                    if e.raw_os_error() == Some(ERROR_PIPE_BUSY) && Instant::now() < deadline =>
                {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                Err(e) => return Err(e),
            }
        }
    }
}

#[cfg(unix)]
pub(crate) struct LocalListener {
    listener: tokio::net::UnixListener,
    inode: u64,
}

#[cfg(unix)]
impl LocalListener {
    pub(crate) fn bind(path: &Path) -> io::Result<Self> {
        if path.as_os_str().len() > 100 {
            return Err(io::Error::other(format!(
                "{}: too long a path for a socket",
                path.display()
            )));
        }
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        crate::state::own_dir(parent)?;
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let listener = tokio::net::UnixListener::bind(path)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        let inode = fs::metadata(path)?.ino();
        Ok(Self { listener, inode })
    }

    pub(crate) async fn accept(&mut self) -> io::Result<LocalServerStream> {
        let (stream, _) = self.listener.accept().await?;
        hold_little(&stream);
        Ok(stream)
    }

    pub(crate) fn rebind_if_replaced(&mut self, path: &Path) {
        if fs::metadata(path).is_ok_and(|st| st.ino() == self.inode) {
            return;
        }
        match Self::bind(path) {
            Ok(bound) => *self = bound,
            Err(error) => eprintln!("baude-server: couldn't listen there again: {error}"),
        }
    }

    pub(crate) fn cleanup(&self, path: &Path) {
        if fs::metadata(path).is_ok_and(|st| st.ino() == self.inode) {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(windows)]
pub(crate) struct LocalListener {
    rx: tokio::sync::mpsc::Receiver<io::Result<LocalServerStream>>,
    task: tokio::task::JoinHandle<()>,
}

#[cfg(windows)]
impl LocalListener {
    pub(crate) fn bind(path: &Path) -> io::Result<Self> {
        use tokio::net::windows::named_pipe::ServerOptions;

        let pipe = pipe_name_for(path);
        // Ensure the runtime directory exists for mesh-endpoints.json and helper files.
        let _ = crate::state::mkdir(&crate::state::runtime_dir());
        // (only this user and SYSTEM may open it: the default DACL lets everyone read)
        let only_me = baude_pipe::OnlyMe::new()?;
        let create =
            move |first: bool| -> io::Result<tokio::net::windows::named_pipe::NamedPipeServer> {
                let mut options = ServerOptions::new();
                options
                    .first_pipe_instance(first)
                    .reject_remote_clients(true);
                // SAFETY: only_me's attributes and descriptor live as long as this closure, which outlives each call.
                unsafe { options.create_with_security_attributes_raw(&pipe, only_me.as_ptr()) }
            };
        let first = create(true)?;
        let (tx, rx) = tokio::sync::mpsc::channel(32);
        let task = tokio::spawn(async move {
            let mut server = first;
            loop {
                match server.connect().await {
                    Ok(()) => {
                        // (the next instance made before this one's handed on; if it can't be, tried again)
                        let next = loop {
                            match create(false) {
                                Ok(next) => break next,
                                Err(err) => {
                                    eprintln!(
                                        "baude-server: couldn't make the pipe's next instance: {err}"
                                    );
                                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                                }
                            }
                        };
                        let connected = std::mem::replace(&mut server, next);
                        if tx.send(Ok(connected)).await.is_err() {
                            return;
                        }
                    }
                    Err(err) => {
                        if tx.send(Err(err)).await.is_err() {
                            return;
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    }
                }
            }
        });
        Ok(Self { rx, task })
    }

    pub(crate) async fn accept(&mut self) -> io::Result<LocalServerStream> {
        self.rx.recv().await.unwrap_or_else(|| {
            Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "pipe listener closed",
            ))
        })
    }

    pub(crate) fn rebind_if_replaced(&mut self, _path: &Path) {}

    pub(crate) fn cleanup(&self, _path: &Path) {
        self.task.abort();
    }
}

#[cfg(windows)]
impl Drop for LocalListener {
    fn drop(&mut self) {
        self.task.abort();
    }
}

// ----------------------------------------------------------------------------- process helpers

/// Is this process in a session at the Mac's screen (not one ssh started): CoreGraphics' CGSessionCopyCurrentDictionary,
/// found at run time.
#[cfg(target_os = "macos")]
pub(crate) fn at_the_screen() -> bool {
    use std::ffi::CString;
    unsafe {
        let cg =
            CString::new("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics").unwrap();
        let lib = libc::dlopen(cg.as_ptr(), libc::RTLD_LAZY);
        if lib.is_null() {
            return false;
        }
        let sym = CString::new("CGSessionCopyCurrentDictionary").unwrap();
        let f = libc::dlsym(lib, sym.as_ptr());
        if f.is_null() {
            return false;
        }
        let copy: extern "C" fn() -> *const libc::c_void = std::mem::transmute(f);
        let session = copy();
        if session.is_null() {
            return false;
        }
        let cf = CString::new("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation")
            .unwrap();
        let cflib = libc::dlopen(cf.as_ptr(), libc::RTLD_LAZY);
        let release = CString::new("CFRelease").unwrap();
        let r = if cflib.is_null() {
            std::ptr::null_mut()
        } else {
            libc::dlsym(cflib, release.as_ptr())
        };
        if !r.is_null() {
            let release: extern "C" fn(*const libc::c_void) = std::mem::transmute(r);
            release(session);
        }
        true
    }
}

/// Isolate a child process in its own process group (and without a console window on Windows).
pub(crate) fn detach_std(cmd: &mut Command) -> &mut Command {
    #[cfg(unix)]
    {
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }
    cmd
}

/// Isolate a Tokio child process in its own process group (and without a console window on Windows).
pub(crate) fn detach_tokio(cmd: &mut tokio::process::Command) -> &mut tokio::process::Command {
    #[cfg(unix)]
    {
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }
    cmd
}

/// Start a child in a new session (Unix `setsid`) or detached process group (Windows).
pub(crate) fn detach_session_tokio(
    cmd: &mut tokio::process::Command,
) -> &mut tokio::process::Command {
    #[cfg(unix)]
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    #[cfg(windows)]
    {
        detach_tokio(cmd);
    }
    cmd
}

/// Exit code (`-signal` on Unix when killed by a signal).
pub(crate) fn exit_code(status: ExitStatus) -> Option<i32> {
    #[cfg(unix)]
    {
        status.code().or_else(|| status.signal().map(|n| -n))
    }
    #[cfg(not(unix))]
    {
        status.code()
    }
}

/// Signal that terminated `status` on Unix, `None` elsewhere.
pub(crate) fn exit_signal(status: ExitStatus) -> Option<i32> {
    #[cfg(unix)]
    {
        status.signal()
    }
    #[cfg(not(unix))]
    {
        let _ = status;
        None
    }
}

/// Ask a process group (or process tree on Windows) to terminate cleanly.
pub(crate) fn terminate_group(pid: u32) {
    if pid == 0 {
        return;
    }
    #[cfg(unix)]
    unsafe {
        libc::kill(-(pid as i32), libc::SIGTERM);
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

/// Force-kill a process group (or process tree on Windows).
pub(crate) fn kill_group(pid: u32) {
    if pid == 0 {
        return;
    }
    #[cfg(unix)]
    unsafe {
        libc::kill(-(pid as i32), libc::SIGKILL);
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

/// Ask a single child process to terminate cleanly.
pub(crate) fn terminate_pid(pid: u32) {
    if pid == 0 {
        return;
    }
    #[cfg(unix)]
    unsafe {
        libc::kill(pid as i32, libc::SIGTERM);
    }
    #[cfg(windows)]
    {
        kill_group(pid);
    }
}

/// Force-kill a single child process.
pub(crate) fn kill_pid(pid: u32) {
    if pid == 0 {
        return;
    }
    #[cfg(unix)]
    unsafe {
        libc::kill(pid as i32, libc::SIGKILL);
    }
    #[cfg(windows)]
    {
        kill_group(pid);
    }
}

/// Check whether a process group (or pid) is still running.
pub(crate) fn group_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        unsafe { libc::killpg(pid as i32, 0) == 0 }
    }
    #[cfg(windows)]
    {
        pid_alive(pid)
    }
}

/// Check whether a process is still running.
pub(crate) fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        let there = unsafe { libc::kill(pid as i32, 0) } == 0;
        there || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(windows)]
    {
        baude_pipe::pid_alive(pid)
    }
}

/// Replace the current process with `exe` (Unix `exec`), or spawn it and exit (Windows).
pub fn exec_replace<I, S>(exe: &Path, args: I) -> io::Error
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    #[cfg(unix)]
    {
        Command::new(exe).args(args).exec()
    }
    #[cfg(not(unix))]
    {
        match Command::new(exe).args(args).spawn() {
            Ok(_) => std::process::exit(0),
            Err(error) => error,
        }
    }
}

// ----------------------------------------------------------------------------- filesystem & metadata helpers

pub(crate) fn mkdir_mode(path: &Path, recursive: bool, mode: u32) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(recursive);
    #[cfg(unix)]
    builder.mode(mode);
    #[cfg(not(unix))]
    let _ = mode;
    builder.create(path)
}

pub(crate) fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    #[cfg(unix)]
    {
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
    }
    Ok(())
}

pub(crate) fn open_mode(opts: &mut fs::OpenOptions, mode: u32) -> &mut fs::OpenOptions {
    #[cfg(unix)]
    opts.mode(mode);
    #[cfg(not(unix))]
    let _ = mode;
    opts
}

pub(crate) fn mtime(st: &fs::Metadata) -> f64 {
    #[cfg(unix)]
    {
        st.mtime() as f64 + st.mtime_nsec() as f64 / 1e9
    }
    #[cfg(not(unix))]
    {
        st.modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0.0, |d| d.as_secs_f64())
    }
}

pub(crate) fn mtime_ns(st: &fs::Metadata) -> i128 {
    #[cfg(unix)]
    {
        i128::from(st.mtime()) * 1_000_000_000 + i128::from(st.mtime_nsec())
    }
    #[cfg(not(unix))]
    {
        st.modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos() as i128)
    }
}

pub(crate) fn file_dev_ino(st: &fs::Metadata) -> (u64, u64) {
    #[cfg(unix)]
    {
        (st.dev(), st.ino())
    }
    #[cfg(not(unix))]
    {
        let _ = st;
        (0, 0)
    }
}

pub(crate) fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        fs::metadata(path).is_ok_and(|m| m.is_file())
    }
}

pub(crate) fn hostname() -> String {
    #[cfg(unix)]
    {
        let mut buf = [0u8; 256];
        // SAFETY: gethostname writes at most buf.len() bytes into buf.
        if unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } != 0 {
            return "localhost".to_owned();
        }
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        String::from_utf8_lossy(&buf[..end]).into_owned()
    }
    #[cfg(windows)]
    {
        env::var("COMPUTERNAME")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "localhost".to_owned())
    }
}

// ----------------------------------------------------------------------------- local time (via jiff)

pub(crate) fn local_zoned(ts: i64) -> jiff::Zoned {
    jiff::Timestamp::from_second(ts)
        .unwrap_or(jiff::Timestamp::UNIX_EPOCH)
        .to_zoned(jiff::tz::TimeZone::system())
}

pub(crate) fn local_zone_and_offset(ts: i64) -> (String, i64) {
    let z = local_zoned(ts);
    let zone = z.strftime("%Z").to_string();
    let offset = i64::from(z.offset().seconds());
    (zone, offset)
}

/// Keep a Claude token pipe FD alive across spawn on Unix; no-op on Windows (passed via env).
#[cfg(unix)]
pub(crate) type TokenGuard = std::os::fd::OwnedFd;
#[cfg(not(unix))]
pub(crate) type TokenGuard = ();
