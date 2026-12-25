//! How Baude's programs reach each other on one machine, for the daemon and the desktops alike: a Unix socket in the
//! runtime folder, or on Windows a named pipe named by the user's SID (`\\.\pipe\baude-<SID>-host`), which only that
//! user and SYSTEM may open, and whose maker a client checks is that user (windows.rs). local.rs is the link itself.

use std::path::{Path, PathBuf};

#[cfg(any(unix, windows))]
mod local;
#[cfg(any(unix, windows))]
pub use local::*;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{OnlyMe, owned_by_me, pid_alive, user_sid};

/// Whether path names a Windows named pipe (`\\.\pipe\…`).
pub fn is_pipe_path(path: &Path) -> bool {
    let s = path.to_string_lossy();
    s.starts_with(r"\\.\pipe\") || s.starts_with("//./pipe/")
}

/// The file at path (made if there's none), locked for as long as it's open; None: another has it (or a program that
/// one was starting right then, till that's started: worth asking again).
pub fn lock(path: &Path) -> std::io::Result<Option<std::fs::File>> {
    let file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path)?;
    match file.try_lock() {
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        // (or a disk with no locks)
        _ => Ok(Some(file)),
    }
}

/// record.sock, where the Record running here takes requests, in its folder.
pub fn record_socket(folder: &Path) -> PathBuf {
    folder.join("record.sock")
}

/// The place of the one Record there may be on a folder, or of the host as it writes there with none running: the lock
/// beside record.sock. None: another has it.
pub fn record_place(folder: &Path) -> std::io::Result<Option<std::fs::File>> {
    std::fs::create_dir_all(folder)?;
    lock(&folder.join("record.lock"))
}

fn hash(bytes: &[u8]) -> String {
    let mut sha = sha1_smol::Sha1::new();
    sha.update(bytes);
    sha.digest().to_string()[..12].to_owned()
}

/// The pipe a filesystem path stands for (a --socket given as a path), or the path itself if it's a pipe already.
pub fn pipe_name_for(path: &Path) -> PathBuf {
    if is_pipe_path(path) {
        return path.to_path_buf();
    }
    // (spelled one way: Windows takes both \ and /)
    #[cfg(windows)]
    let path: &Path = &path.components().collect::<PathBuf>();
    PathBuf::from(format!(
        r"\\.\pipe\baude-path-{}",
        hash(path.as_os_str().as_encoded_bytes())
    ))
}

/// The pipe this user's daemon listens on: `\\.\pipe\baude-<SID>-host`, or one of its own for a
/// BAUDE_RUNTIME_DIR (a sandbox), or that variable itself if it names a pipe.
#[cfg(windows)]
pub fn default_pipe() -> std::io::Result<PathBuf> {
    match runtime_dir().filter(|dir| is_pipe_path(dir)) {
        Some(pipe) => Ok(pipe),
        None => Ok(PathBuf::from(own_name("host")?)),
    }
}

#[cfg(windows)]
fn runtime_dir() -> Option<PathBuf> {
    std::env::var_os("BAUDE_RUNTIME_DIR").filter(|p| !p.is_empty()).map(PathBuf::from)
}

/// The name of this user's pipe for what, a BAUDE_RUNTIME_DIR's its own.
#[cfg(windows)]
fn own_name(what: &str) -> std::io::Result<String> {
    let user = user_sid()?;
    Ok(match runtime_dir() {
        Some(dir) => format!(r"\\.\pipe\baude-{user}-{}-{what}", hash(dir.as_os_str().as_encoded_bytes())),
        None => format!(r"\\.\pipe\baude-{user}-{what}"),
    })
}

/// Which of Emission's profiles one is, in its socket's name (and its pipe's): data is Emission's own folder.
pub fn profile_key(data: &Path, pid: &str) -> String {
    // (spelled one way: Windows takes both \ and /)
    #[cfg(windows)]
    let data: PathBuf = data.components().collect();
    let mut sha = sha1_smol::Sha1::new();
    sha.update(format!("{}\0{pid}", data.display()).as_bytes());
    sha.digest().to_string()[..20].to_owned()
}

/// The pipe the Emission that has a profile (its profile_key) listens on.
#[cfg(windows)]
pub fn profile_pipe(key: &str) -> std::io::Result<PathBuf> {
    own_name(&format!("emission-{key}")).map(PathBuf::from)
}

/// Every Emission's pipe there is now, of this user's.
#[cfg(windows)]
pub fn profile_pipes() -> std::io::Result<Vec<PathBuf>> {
    let ours = own_name("emission-")?;
    Ok(std::fs::read_dir(r"\\.\pipe\")?
        .flatten()
        .map(|pipe| format!(r"\\.\pipe\{}", pipe.file_name().to_string_lossy()))
        .filter(|pipe| pipe.starts_with(&ours))
        .map(PathBuf::from)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_become_pipes_and_pipes_stay() {
        assert!(is_pipe_path(Path::new(r"\\.\pipe\baude-x-host")));
        assert!(!is_pipe_path(Path::new("/tmp/host.sock")));
        let p = pipe_name_for(Path::new("/tmp/host.sock"));
        assert!(p.to_string_lossy().starts_with(r"\\.\pipe\baude-path-"));
        assert_eq!(pipe_name_for(&p), p);
    }

    #[test]
    fn a_profile_is_named_alike_by_the_daemon_and_emission() {
        let data = Path::new("/home/a/.local/share");
        let key = profile_key(&data.join("baude/emission"), "home");
        assert_eq!(key, profile_key(&data.join("baude").join("emission"), "home"));
        assert_ne!(key, profile_key(&data.join("baude/emission"), "other"));
        // (what older versions' sockets are called)
        #[cfg(unix)]
        assert_eq!(key, "e11bf76d49e0f454d10d");
    }
}
