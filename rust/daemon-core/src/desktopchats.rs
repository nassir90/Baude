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

/// One of Desktop's own chat files (claude-code-sessions/*/*/local_*.json), as far as its listing needs it.
#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct DesktopFile {
    cwd: Option<String>,
    session_id: Option<String>,
    cli_session_id: Option<String>,
    title: Option<String>,
    worktree_name: Option<String>,
    is_archived: Option<bool>,
    prior_cli_session_ids: Option<Vec<String>>,
    forked_from_session_id: Option<String>,
    spawned_from: Option<SpawnedFrom>,
    lineage: Option<Lineage>,
    lineage_detached: Option<bool>,
    last_turn_edge_at: Option<f64>,
    last_activity_at: Option<f64>,
    created_at: Option<f64>,
}

#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct SpawnedFrom {
    side_session: Option<bool>,
    session_id: Option<String>,
}

#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Lineage {
    session_id: Option<String>,
    kind: Option<String>,
    initiator: Option<String>,
}

/// Desktop's archived-sessions.idx: the ids it has archived.
#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct ArchivedIdx {
    archived: Vec<String>,
}

/// A chat of Desktop's, as its own list says it (desktopchats.desktop_index).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Entry {
    pub cwd: Option<String>,
    /// Its title, else its worktree's name.
    pub title: Option<String>,
    /// Archived in Desktop (its own flag, or archived-sessions.idx): not listed.
    pub archived: bool,
    /// The cli session id of the chat Desktop nests it under (desktop_link), once that's known.
    pub parent: Option<String>,
    /// When Desktop last used it (seconds): its sidebar's order.
    pub used: Option<f64>,
    pub created: Option<f64>,
    /// Earlier transcripts that are copies of it: not listed apart.
    pub prior: Vec<String>,
}

impl DesktopFile {
    /// What Desktop nests it under (desktopchats.desktop_link): none once detached; else its lineage; else the chat that
    /// started it as a side session; else the one it was forked from (Desktop's own session ids).
    fn link(&self) -> Option<&str> {
        if self.lineage_detached == Some(true) {
            return None;
        }
        if let Some(l) = &self.lineage
            && let Some(id) = l.session_id.as_deref().filter(|i| !i.is_empty())
            && matches!(l.kind.as_deref(), Some("side_session" | "hand_off" | "suggested_task" | "fork"))
            && matches!(l.initiator.as_deref(), Some("claude" | "user"))
        {
            return Some(id);
        }
        if let Some(s) = &self.spawned_from
            && s.side_session == Some(true)
            && let Some(id) = s.session_id.as_deref()
        {
            return Some(id);
        }
        self.forked_from_session_id.as_deref()
    }

    /// When it was last used (desktopchats.desktop_used): its last turn's edge, else its last activity, else its making.
    fn used(&self) -> Option<f64> {
        [self.last_turn_edge_at, self.last_activity_at, self.created_at].into_iter().flatten().find(|ms| *ms > 0.).map(|ms| ms / 1000.)
    }
}

/// Desktop's chats by their cli session id, from its own folder (empty without Desktop).
pub(crate) fn entries() -> std::collections::HashMap<String, Entry> {
    entries_in(&desktop_dir().join("claude-code-sessions"))
}

fn entries_in(base: &std::path::Path) -> std::collections::HashMap<String, Entry> {
    let mut files: Vec<DesktopFile> = Vec::new();
    let mut archived: std::collections::HashSet<String> = Default::default();
    for acct in fs::read_dir(base).into_iter().flatten().flatten() {
        for org in fs::read_dir(acct.path()).into_iter().flatten().flatten() {
            for file in fs::read_dir(org.path()).into_iter().flatten().flatten() {
                let name = file.file_name().to_string_lossy().into_owned();
                if name != "archived-sessions.idx" && !(name.starts_with("local_") && name.ends_with(".json")) {
                    continue;
                }
                let Ok(bytes) = fs::read(file.path()) else { continue };
                if name == "archived-sessions.idx" {
                    archived.extend(serde_json::from_slice::<ArchivedIdx>(&bytes).unwrap_or_default().archived);
                } else if let Ok(entry) = serde_json::from_slice::<DesktopFile>(&bytes)
                    && entry.cli_session_id.as_deref().is_some_and(|c| !c.is_empty())
                {
                    files.push(entry);
                }
            }
        }
    }
    let local: std::collections::HashMap<&str, &str> = files
        .iter()
        .filter_map(|f| Some((f.session_id.as_deref()?, f.cli_session_id.as_deref()?)))
        .collect();
    files
        .iter()
        .filter_map(|f| {
            let cli = f.cli_session_id.clone()?;
            let entry = Entry {
                cwd: f.cwd.clone().filter(|s| !s.is_empty()),
                title: f.title.clone().filter(|t| !t.is_empty()).or_else(|| f.worktree_name.clone().filter(|t| !t.is_empty())),
                archived: f.is_archived == Some(true) || f.session_id.as_ref().is_some_and(|id| archived.contains(id)),
                parent: f.link().and_then(|id| local.get(id)).map(|c| (*c).to_owned()).filter(|c| *c != cli),
                used: f.used(),
                created: f.created_at.filter(|ms| *ms > 0.).map(|ms| ms / 1000.),
                prior: f.prior_cli_session_ids.clone().unwrap_or_default(),
            };
            Some((cli, entry))
        })
        .collect()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktops_list_hides_archived_nests_and_orders_by_its_use() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        let org = base.join("acct/org");
        fs::create_dir_all(&org).unwrap();
        fs::write(org.join("local_a.json"), r#"{"sessionId":"local_a","cliSessionId":"A","title":"Top","lastActivityAt":5000,"createdAt":1000,"priorCliSessionIds":["A0"]}"#).unwrap();
        fs::write(org.join("local_b.json"), r#"{"sessionId":"local_b","cliSessionId":"B","worktreeName":"brave-fox","spawnedFrom":{"sideSession":true,"sessionId":"local_a"}}"#).unwrap();
        fs::write(org.join("local_c.json"), r#"{"sessionId":"local_c","cliSessionId":"C","title":"Old","isArchived":false}"#).unwrap();
        fs::write(org.join("archived-sessions.idx"), r#"{"archived":["local_c"]}"#).unwrap();
        let got = entries_in(base);
        assert_eq!(got["A"].title.as_deref(), Some("Top"));
        assert_eq!(got["A"].used, Some(5.));
        assert_eq!(got["A"].prior, ["A0"]);
        assert_eq!(got["B"].title.as_deref(), Some("brave-fox"));
        assert_eq!(got["B"].parent.as_deref(), Some("A"));
        assert!(got["C"].archived);

    }
}

/// Desktop and the host use the same transcript. While idle, only growth
/// beyond the host's last completed turn can be another writer's work.
pub(crate) fn active(size: u64, modified: f64, written: Option<u64>, now: f64) -> bool {
    written.is_none_or(|own| size > own) && now - modified < 60.
}

#[test]
fn desktop_writes_expire_without_hiding_our_own_turns() {
    assert!(active(100, 50., None, 109.));
    assert!(!active(100, 50., None, 110.));
    assert!(!active(100, 50., Some(100), 51.));
    assert!(!active(99, 50., Some(100), 51.));
    assert!(active(101, 50., Some(100), 51.));
}
