//! Where a repository's branches and tags stand, told from its own files without running git: a number that changes
//! whenever they do (a commit, a fetch, a checkout, a branch made or deleted, its settings), so what was read of it
//! before is known to stand still.

use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

/// A checkout's git folder, and the one its repository's checkouts share.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Place {
    pub git: PathBuf,
    pub common: PathBuf,
}

/// The repository folder is in, or None (not in one, or one git's told of some other way: GIT_DIR).
pub(crate) fn find(folder: &Path) -> Option<Place> {
    if std::env::var_os("GIT_DIR").is_some() {
        return None;
    }
    let (top, dot) = folder.ancestors().map(|d| (d, d.join(".git"))).find(|(_, dot)| dot.exists())?;
    let git = if dot.is_dir() {
        dot
    } else {
        // (a worktree's or a submodule's: a file naming its git folder)
        top.join(fs::read_to_string(&dot).ok()?.strip_prefix("gitdir:")?.trim())
    };
    let common = match fs::read_to_string(git.join("commondir")) {
        Ok(at) => git.join(at.trim()),
        Err(_) => git.clone(),
    };
    git.join("HEAD").is_file().then_some(Place { git, common })
}

impl Place {
    /// The number, as its files are now.
    pub fn stamp(&self) -> u64 {
        let mut h = DefaultHasher::new();
        file(&self.git.join("HEAD"), &mut h);
        file(&self.git.join("reftable/tables.list"), &mut h);
        for name in ["HEAD", "packed-refs", "config", "config.worktree", "shallow", "reftable/tables.list"] {
            file(&self.common.join(name), &mut h);
        }
        tree(&self.common.join("refs"), &mut h);
        for checkout in listed(&self.common.join("worktrees")) {
            for name in ["HEAD", "gitdir", "reftable/tables.list"] {
                file(&checkout.join(name), &mut h);
            }
        }
        h.finish()
    }

    /// Its settings' number (its remotes' addresses).
    pub fn config(&self) -> u64 {
        let mut h = DefaultHasher::new();
        file(&self.common.join("config"), &mut h);
        h.finish()
    }
}

fn listed(dir: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    all.sort();
    all
}

fn tree(dir: &Path, h: &mut DefaultHasher) {
    for path in listed(dir) {
        if path.is_dir() { tree(&path, h) } else { file(&path, h) }
    }
}

/// A file as it stands: git writes each anew and renames it over the old, so its inode and time are another's.
fn file(path: &Path, h: &mut DefaultHasher) {
    let Ok(meta) = fs::metadata(path) else { return };
    path.hash(h);
    meta.len().hash(h);
    meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).hash(h);
    #[cfg(unix)]
    std::os::unix::fs::MetadataExt::ino(&meta).hash(h);
}
