//! Where Baude's apps take requests, by the runtime folder: `<runtime>/<app>/<name>.sock` (or in a folder of this user's
//! own in /tmp, where that's too long a path for a socket), and on Windows a pipe (`\\.\pipe\baude-<SID>-<app>-<name>`).

use std::{
    io,
    path::{Path, PathBuf},
};

/// This user's number (Windows has none: 0).
pub fn uid() -> u32 {
    #[cfg(unix)]
    // SAFETY: it takes nothing and can't fail.
    return unsafe { libc::getuid() };
    #[cfg(not(unix))]
    0
}

/// A folder this user's alone (made if it isn't there): one in /tmp another user could have made first.
pub fn own_dir(path: &Path) -> io::Result<()> {
    let mut make = std::fs::DirBuilder::new();
    make.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
    make.create(path)?;
    let meta = std::fs::symlink_metadata(path)?;
    #[cfg(unix)]
    let (mine, open) = {
        use std::os::unix::fs::MetadataExt;
        (meta.uid() == uid(), meta.mode() & 0o077 != 0)
    };
    #[cfg(not(unix))]
    let mine = true;
    if !meta.is_dir() || !mine {
        return Err(io::Error::other(format!("{} isn't a folder of this user's own", path.display())));
    }
    #[cfg(unix)]
    if open {
        std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    }
    Ok(())
}

/// The folder of an app's sockets, and whether it's in the runtime folder; longest: the longest of their names.
#[cfg(unix)]
fn sockets(runtime: &Path, app: &str, longest: &str) -> (PathBuf, bool) {
    let base = runtime.join(app);
    let base = std::path::absolute(&base).unwrap_or(base);
    if base.join(longest).as_os_str().len() > 100 { (format!("/tmp/{app}-{}", uid()).into(), false) } else { (base, true) }
}

/// Where an app takes requests under a name.
fn socket(runtime: &Path, app: &str, name: &str, longest: &str) -> io::Result<PathBuf> {
    #[cfg(windows)]
    {
        let _ = (runtime, longest);
        super::own_name(&format!("{app}-{name}")).map(PathBuf::from)
    }
    #[cfg(unix)]
    {
        let (base, inside) = sockets(runtime, app, longest);
        if inside {
            // (it may be a link to one)
            own_dir(&runtime.canonicalize().unwrap_or_else(|_| runtime.to_owned()))?;
        }
        own_dir(&base)?;
        Ok(base.join(format!("{name}.sock")))
    }
}

/// Every one of an app's there is now, with its name. (One whose program was killed is still among a folder's.)
fn all(runtime: &Path, app: &str, longest: &str) -> io::Result<Vec<(String, PathBuf)>> {
    #[cfg(windows)]
    let mut found: Vec<(String, PathBuf)> = {
        let _ = (runtime, longest);
        let ours = super::own_name(&format!("{app}-"))?;
        std::fs::read_dir(r"\\.\pipe\")?
            .flatten()
            .map(|pipe| format!(r"\\.\pipe\{}", pipe.file_name().to_string_lossy()))
            .filter_map(|pipe| Some((pipe.strip_prefix(&ours)?.to_owned(), PathBuf::from(&pipe))))
            .collect()
    };
    #[cfg(unix)]
    let mut found: Vec<(String, PathBuf)> = {
        let (base, _) = sockets(runtime, app, longest);
        if std::fs::symlink_metadata(&base).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
            return Ok(Vec::new());
        }
        // (another user's could answer as an app of this user's)
        own_dir(&base)?;
        std::fs::read_dir(&base)?
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|x| x == "sock"))
            .filter_map(|path| Some((path.file_stem()?.to_str()?.to_owned(), path)))
            .collect()
    };
    found.sort();
    Ok(found)
}

/// Which of Emission's profiles one is, in its socket's name: data is Emission's own folder.
pub fn profile_key(data: &Path, pid: &str) -> String {
    // (spelled one way: Windows takes both \ and /)
    #[cfg(windows)]
    let data: PathBuf = data.components().collect();
    let mut sha = sha1_smol::Sha1::new();
    sha.update(format!("{}\0{pid}", data.display()).as_bytes());
    sha.digest().to_string()[..20].to_owned()
}

const PROFILE: &str = "0123456789abcdef0123.sock";

/// Where the Emission that has a profile (its profile_key) takes requests.
pub fn profile_socket(runtime: &Path, key: &str) -> io::Result<PathBuf> {
    socket(runtime, "emission", key, PROFILE)
}

/// Every Emission's there is now: its profile_key, and where it takes them.
pub fn profile_sockets(runtime: &Path) -> io::Result<Vec<(String, PathBuf)>> {
    all(runtime, "emission", PROFILE)
}

const TERMINALS: &str = "4194304.sock";

/// Where a process takes requests for its terminals (Multiplex, or Baude with its own open).
pub fn terminals_socket(runtime: &Path, pid: u32) -> io::Result<PathBuf> {
    socket(runtime, "multiplex", &pid.to_string(), TERMINALS)
}

/// Every such process there is now, and where it takes them.
pub fn terminals_sockets(runtime: &Path) -> io::Result<Vec<(u32, PathBuf)>> {
    Ok(all(runtime, "multiplex", TERMINALS)?.into_iter().filter_map(|(pid, path)| Some((pid.parse().ok()?, path))).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[cfg(unix)]
    #[test]
    fn a_folder_that_isnt_this_users_own_has_none_of_its_apps() {
        let dir = tempfile::tempdir().unwrap();
        let (runtime, elsewhere) = (dir.path().join("run"), dir.path().join("elsewhere"));
        assert!(terminals_sockets(&runtime).unwrap().is_empty());
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::create_dir_all(&runtime).unwrap();
        std::fs::write(elsewhere.join("4711.sock"), "").unwrap();
        // (a link stands in for another user's: neither is a folder of this user's own)
        std::os::unix::fs::symlink(&elsewhere, runtime.join("multiplex")).unwrap();
        assert!(terminals_sockets(&runtime).is_err() && terminals_socket(&runtime, 1).is_err());
        // (the runtime folder itself may be one)
        std::os::unix::fs::symlink(&elsewhere, dir.path().join("linked")).unwrap();
        assert!(profile_socket(&dir.path().join("linked"), "0123").is_ok());
    }

    #[tokio::test]
    async fn a_process_with_terminals_is_found_while_its_there() {
        let dir = tempfile::tempdir().unwrap();
        // (on Windows the runtime folder is told by its variable, unset here: this user's own names)
        let runtime = dir.path();
        let me = std::process::id();
        let path = terminals_socket(runtime, me).unwrap();
        let there = || terminals_sockets(runtime).unwrap().contains(&(me, path.clone()));
        assert!(!there());
        #[cfg(unix)]
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        #[cfg(windows)]
        let listener = crate::PipeListener::bind(&path).unwrap();
        assert!(there());
        assert!(profile_sockets(runtime).unwrap().iter().all(|(_, other)| *other != path));
        drop(listener);
        #[cfg(unix)]
        std::fs::remove_file(&path).unwrap();
        for _ in 0..100 {
            if !there() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("it's still there");
    }
}
