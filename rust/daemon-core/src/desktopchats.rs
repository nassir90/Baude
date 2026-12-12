//! Claude Desktop's chats on this machine, as far as the host's folder checks need them (baudelib/desktopchats.py's
//! desktop_index and DesktopChats.look): each chat of Desktop's own list with a transcript here that the host hasn't
//! taken up, and its folder. A member may read the folder of one as of any chat here (serverrun.managed_folder).
//! Listing them to heads is the Desktop chats' port's.

use std::{
    fs,
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};

use serde_json::Value;

use crate::state::{find_transcript, home, xdg};

/// Desktop's list read again this often at most (desktopchats.LOOK_S).
const LOOK: Duration = Duration::from_secs(5);

/// The Claude desktop app's own folder: $XDG_CONFIG_HOME/Claude when that's set, else Electron's on a Mac.
fn desktop_dir() -> PathBuf {
    if cfg!(target_os = "macos") && std::env::var_os("XDG_CONFIG_HOME").is_none_or(|v| v.is_empty())
    {
        return home().join("Library/Application Support/Claude");
    }
    xdg("XDG_CONFIG_HOME", ".config").join("Claude")
}

/// {cli session id: its folder} of Desktop's own list (claude-code-sessions/*/*/local_*.json).
fn index() -> Vec<(String, Option<String>)> {
    let base = desktop_dir().join("claude-code-sessions");
    let mut out: Vec<(String, Option<String>)> = Vec::new();
    for acct in fs::read_dir(base).into_iter().flatten().flatten() {
        for org in fs::read_dir(acct.path()).into_iter().flatten().flatten() {
            for file in fs::read_dir(org.path()).into_iter().flatten().flatten() {
                let name = file.file_name().to_string_lossy().into_owned();
                if !(name.starts_with("local_") && name.ends_with(".json")) {
                    continue;
                }
                let Some(entry) = fs::read(file.path())
                    .ok()
                    .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                else {
                    continue;
                };
                if let Some(cli) = entry["cliSessionId"].as_str().filter(|c| !c.is_empty()) {
                    let cwd = entry["cwd"].as_str().map(str::to_owned);
                    match out.iter_mut().find(|(c, _)| c == cli) {
                        Some(kept) => kept.1 = cwd,
                        None => out.push((cli.to_owned(), cwd)),
                    }
                }
            }
        }
    }
    out
}

/// Desktop's chats as its own list says them: {cli session id: its title} (the listing of chats the host hasn't taken up
/// marks these as Desktop's, by Desktop's title).
pub(crate) fn titles() -> std::collections::HashMap<String, Option<String>> {
    let base = desktop_dir().join("claude-code-sessions");
    let mut out = std::collections::HashMap::new();
    for acct in fs::read_dir(base).into_iter().flatten().flatten() {
        for org in fs::read_dir(acct.path()).into_iter().flatten().flatten() {
            for file in fs::read_dir(org.path()).into_iter().flatten().flatten() {
                let name = file.file_name().to_string_lossy().into_owned();
                if !(name.starts_with("local_") && name.ends_with(".json")) {
                    continue;
                }
                // (Desktop's own entry: free form JSON, these fields read)
                let Some(entry) = fs::read(file.path()).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else {
                    continue;
                };
                if let Some(cli) = entry["cliSessionId"].as_str().filter(|c| !c.is_empty()) {
                    out.insert(cli.to_owned(), entry["title"].as_str().filter(|t| !t.is_empty()).map(str::to_owned));
                }
            }
        }
    }
    out
}

/// The folders of Desktop's chats the host lists only (a transcript here, not taken up: none of sessions).
pub(crate) fn folders(taken: impl Fn(&str) -> bool) -> Vec<String> {
    static KEPT: Mutex<Option<(Instant, Vec<(String, Option<String>)>)>> = Mutex::new(None);
    let listed = {
        let mut kept = KEPT.lock().unwrap();
        match kept.as_ref() {
            Some((at, listed)) if at.elapsed() < LOOK => listed.clone(),
            _ => {
                let listed: Vec<_> = index()
                    .into_iter()
                    .filter(|(cli, _)| find_transcript(cli).is_some())
                    .collect();
                *kept = Some((Instant::now(), listed.clone()));
                listed
            }
        }
    };
    listed
        .into_iter()
        .filter(|(cli, _)| !taken(cli))
        .filter_map(|(_, cwd)| cwd)
        .collect()
}
