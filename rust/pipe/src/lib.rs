//! Where this machine's daemon listens on Windows, for the daemon and the desktops alike: a named pipe named by
//! the user's SID (`\\.\pipe\baude-<SID>-host`), which only that user and SYSTEM may open, and whose maker a
//! client checks is that user (windows.rs). Unix uses a socket file in the runtime folder instead.

use std::path::{Path, PathBuf};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{OnlyMe, owned_by_me, pid_alive, user_sid};

/// Whether path names a Windows named pipe (`\\.\pipe\…`).
pub fn is_pipe_path(path: &Path) -> bool {
    let s = path.to_string_lossy();
    s.starts_with(r"\\.\pipe\") || s.starts_with("//./pipe/")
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
    PathBuf::from(format!(
        r"\\.\pipe\baude-path-{}",
        hash(path.as_os_str().as_encoded_bytes())
    ))
}

/// The pipe this user's daemon listens on: `\\.\pipe\baude-<SID>-host`, or one of its own for a
/// BAUDE_RUNTIME_DIR (a sandbox), or that variable itself if it names a pipe.
#[cfg(windows)]
pub fn default_pipe() -> std::io::Result<PathBuf> {
    let user = user_sid()?;
    if let Some(dir) = std::env::var_os("BAUDE_RUNTIME_DIR").filter(|p| !p.is_empty()) {
        let p = PathBuf::from(&dir);
        if is_pipe_path(&p) {
            return Ok(p);
        }
        let h = hash(dir.as_encoded_bytes());
        return Ok(PathBuf::from(format!(r"\\.\pipe\baude-{user}-{h}-host")));
    }
    Ok(PathBuf::from(format!(r"\\.\pipe\baude-{user}-host")))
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
}
