//! Messages on their way as their window closed or the app quit, kept on this machine till their hosts have them
//! (BaudeInternal#754): with its host away, a message was lost with the app. Each is a file of its own (its sender's to
//! read alone), let go of as its host answers; what's left is sent again by the app as it next starts, by the ids they
//! have, so one its host had all along is taken once. One cancelled is
//! kept the same way till its host has dropped it.

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::resend::Unanswered;

/// One kept.
pub struct Kept(PathBuf);

impl Kept {
    /// Its host has it.
    pub fn let_go(self) {
        let _ = fs::remove_file(self.0);
    }
}

fn folder() -> Option<PathBuf> {
    use etcetera::BaseStrategy;
    let strategy = etcetera::choose_base_strategy().ok()?;
    Some(strategy.state_dir().unwrap_or_else(|| strategy.data_dir()).join("baude/unsent"))
}

pub fn keep(message: &Unanswered) -> io::Result<Kept> {
    keep_in(&folder().ok_or_else(|| io::Error::other("no state folder"))?, message)
}

/// Those kept, in the order they were, each taken out.
pub fn take() -> Vec<Unanswered> {
    folder().map(|folder| take_in(&folder)).unwrap_or_default()
}

fn keep_in(folder: &Path, message: &Unanswered) -> io::Result<Kept> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let at = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
    // (named for its place in line; two apps quitting at once: each its own)
    let name = format!("{at:015}-{:06}-{}.json", NEXT.fetch_add(1, Ordering::Relaxed), std::process::id());
    let path = folder.join(name);
    crate::record::store::write_whole(&path, &serde_json::to_vec(message)?, Some(0o600))?;
    Ok(Kept(path))
}

fn take_in(folder: &Path) -> Vec<Unanswered> {
    let mut paths: Vec<_> = fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
    paths.sort();
    paths.iter().filter_map(|path| {
        let message = serde_json::from_slice(&fs::read(path).ok()?).ok();
        let _ = fs::remove_file(path);
        message
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{resend::SentTo, state::HostItem};

    fn message(id: &str) -> Unanswered {
        let chat = HostItem { host: "studio".into(), id: "chat".into() };
        Unanswered { id: id.into(), to: SentTo::Chat(chat), text: "buy milk".into(), queued: false, chat: None, files: vec![], named: String::new(), cancelled: false, after: None }
    }

    #[test]
    fn those_not_let_go_of_are_taken_once_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("unsent");
        assert!(take_in(&folder).is_empty());
        let kept: Vec<_> = (0..12).map(|n| keep_in(&folder, &message(&format!("m{n}"))).unwrap()).collect();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&kept[0].0).unwrap().permissions().mode() & 0o777, 0o600);
        }
        kept.into_iter().nth(3).unwrap().let_go();
        let left: Vec<_> = take_in(&folder).into_iter().map(|m| m.id).collect();
        assert_eq!(left, ["m0", "m1", "m2", "m4", "m5", "m6", "m7", "m8", "m9", "m10", "m11"]);
        assert!(take_in(&folder).is_empty());
    }
}
