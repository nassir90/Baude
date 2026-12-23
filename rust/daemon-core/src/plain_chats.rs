//! Claude Code's chats on this machine that the host hasn't taken up: those started in a terminal, and Claude
//! Desktop's (baudelib/desktopchats.py's DesktopChats, which listed only Desktop's: the terminal's were the old app's
//! own scan of the folder, a head's work that belongs here). Listed to every head in the Desktop group, apart from the
//! rest (hidden till it's shown), as chats listed only (taken_up false): read as they are (attach, transcript,
//! subagents); anything that writes takes one up first (sessions::handle).
//!
//! Looked at off the host's lock with each look, at most every LOOK: only each transcript's first lines are read (its
//! folder, its first prompt for its title), kept by its size and mtime, so a folder of gigabytes costs a directory
//! listing and the stat of each file.

use std::{
    collections::{HashMap, HashSet},
    env, fs,
    io::Read,
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant, UNIX_EPOCH},
};

use baude_wire::types as wire;
use serde::Deserialize;

use crate::state::home;

/// The folder read again this often at most.
const LOOK: Duration = Duration::from_secs(5);
/// How much of a transcript's start is read for its folder and title.
const HEAD: usize = 64 * 1024;
/// A title's length at most, in characters.
const TITLE: usize = 80;
/// Claude Desktop's own list read again this often at most.
const DESKTOP_LOOK: Duration = Duration::from_secs(30);

/// What's kept of a transcript: its size and mtime as read, its start's folder, title and time.
#[derive(Clone, Debug, Default)]
struct Head {
    size: u64,
    mtime: f64,
    cwd: Option<String>,
    title: Option<String>,
    created: Option<f64>,
}

#[derive(Default)]
struct Seen {
    heads: HashMap<PathBuf, Head>,
    looked: Option<Instant>,
    /// What's listed now: each chat's listing, and its transcript.
    listed: Vec<(wire::Session, PathBuf)>,
    /// Desktop's titles of its chats, and when they were read.
    desktop: Option<(Instant, HashMap<String, crate::desktopchats::Entry>)>,
}

static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

/// Claude Code's projects folder here (CLAUDE_CONFIG_DIR's, else ~/.claude's).
fn projects() -> PathBuf {
    env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".claude"))
        .join("projects")
}

/// One line of a transcript's start: the fields read (a transcript's lines are Claude Code's own JSON).
#[derive(Deserialize)]
struct Line {
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default, rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    timestamp: Option<String>,
    #[serde(default)]
    message: Option<LineMessage>,
    #[serde(default, rename = "isSidechain")]
    sidechain: Option<bool>,
    #[serde(default, rename = "isMeta")]
    meta: Option<bool>,
    /// Claude Code's own row beside a turn (an image's scaling note): never its title.
    #[serde(default, rename = "turnCompanion")]
    companion: Option<bool>,
    /// A summary line's (Claude Code's own title for it).
    #[serde(default)]
    summary: Option<String>,
    /// A custom-title line's (the title it was given).
    #[serde(default, rename = "customTitle")]
    custom_title: Option<String>,
}

#[derive(Deserialize)]
struct LineMessage {
    // (Claude Code's message content as its transcript keeps it: text or its own blocks, any JSON)
    #[serde(default)]
    content: Option<serde_json::Value>,
}

/// text with the tagged sections it starts with left out (<system-reminder>…</system-reminder>, <command-name>…, an
/// attachment's note): what's said after them.
fn untagged(text: &str) -> &str {
    let mut rest = text.trim_start();
    while let Some(after) = rest.strip_prefix('<') {
        let name: String = after.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
        if name.is_empty() {
            break;
        }
        let close = format!("</{name}>");
        match rest.find(&close) {
            Some(at) => rest = rest[at + close.len()..].trim_start(),
            None => return "",
        }
    }
    rest
}

/// A title of at most TITLE characters, on one line.
fn one_line(text: &str) -> Option<String> {
    let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        return None;
    }
    Some(if line.chars().count() > TITLE { format!("{}…", line.chars().take(TITLE).collect::<String>()) } else { line })
}

/// A prompt's words as a title: the first text it has past any tagged sections, on one line.
// (content: Claude Code's message content, any JSON its transcript has)
fn title_of(content: &serde_json::Value) -> Option<String> {
    // (a message's content: Claude Code's, a string or blocks; only text read)
    match content {
        serde_json::Value::String(s) if baude_wire::is_image_scale_note(s) => None,
        serde_json::Value::String(s) => one_line(untagged(s)),
        serde_json::Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str().filter(|t| !baude_wire::is_image_scale_note(t)))
            .find_map(|t| one_line(untagged(t))),
        _ => None,
    }
}

/// A transcript's start read: its folder, its first prompt's words, its first line's time.
fn read_head(path: &std::path::Path, size: u64, mtime: f64) -> Head {
    let mut head = Head { size, mtime, ..Head::default() };
    let mut bytes = Vec::with_capacity(HEAD);
    if let Ok(file) = fs::File::open(path) {
        let _ = file.take(HEAD as u64).read_to_end(&mut bytes);
    }
    let (mut summary, mut custom) = (None, None);
    for raw in bytes.split(|b| *b == b'\n') {
        let Ok(line) = serde_json::from_slice::<Line>(raw) else { continue };
        if custom.is_none() && line.kind.as_deref() == Some("custom-title") {
            custom = line.custom_title.as_deref().and_then(one_line);
        }
        if summary.is_none() && line.kind.as_deref() == Some("summary") {
            summary = line.summary.clone().map(|t| t.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty());
        }
        if head.cwd.is_none() {
            head.cwd = line.cwd.clone().filter(|c| !c.is_empty());
        }
        if head.created.is_none() {
            head.created = line.timestamp.as_deref().and_then(|t| t.parse::<jiff::Timestamp>().ok()).map(|t| t.as_millisecond() as f64 / 1000.0);
        }
        if head.title.is_none()
            && line.kind.as_deref() == Some("user")
            && line.sidechain != Some(true)
            && line.meta != Some(true)
            && line.companion != Some(true)
        {
            head.title = line.message.as_ref().and_then(|m| m.content.as_ref()).and_then(title_of);
        }
        if head.cwd.is_some() && (head.title.is_some() || custom.is_some()) && head.created.is_some() {
            break;
        }
    }
    // (the title it was given first; no prompt it could read: Claude Code's summary of it)
    head.title = custom.or(head.title).or(summary);
    head
}

fn number(n: f64) -> serde_json::Number {
    serde_json::Number::from_f64(n).unwrap_or_else(|| 0.into())
}

/// Looked at again (off the host's lock), if it's been LOOK since: every chat here the host hasn't taken up (taken:
/// the host's chats' ids and cli ids), as a head lists it.
pub(crate) fn look(taken: &HashSet<String>, group: &str) {
    {
        let seen = SEEN.lock().unwrap();
        if seen.as_ref().and_then(|s| s.looked).is_some_and(|at| at.elapsed() < LOOK) {
            return;
        }
    }
    // (what was kept, copied: what's listed stays listed while this look reads, and is swapped for its result after)
    let (old, kept_desktop) = {
        let seen = SEEN.lock().unwrap();
        seen.as_ref().map(|s| (s.heads.clone(), s.desktop.clone())).unwrap_or_default()
    };
    // (Desktop's own list: read again every DESKTOP_LOOK, not each look: hundreds of files)
    let desktop = match kept_desktop {
        Some((at, titles)) if at.elapsed() < DESKTOP_LOOK => (at, titles),
        _ => (Instant::now(), crate::desktopchats::entries()),
    };
    // (earlier transcripts of a Desktop chat, copies of it: not listed apart (sessionlist's copies))
    let copies: HashSet<&str> = desktop.1.values().flat_map(|e| e.prior.iter().map(String::as_str)).collect();
    let mut ids = HashSet::new();
    let mut heads = HashMap::new();
    let mut listed = Vec::new();
    for project in fs::read_dir(projects()).into_iter().flatten().flatten() {
        for file in fs::read_dir(project.path()).into_iter().flatten().flatten() {
            let path = file.path();
            let Some(sid) = path.file_stem().and_then(|s| s.to_str()).map(str::to_owned) else { continue };
            // (a chat's own transcript: named by its UUID (an older Claude Code's agent-<hash>.jsonl beside them is a
            // subagent's), once (the same chat in two folders: the first)
            if path.extension().and_then(|e| e.to_str()) != Some("jsonl")
                || sid.len() != 36
                || !crate::state::is_id(&sid)
                || taken.contains(&sid)
                || ids.contains(&sid)
            {
                continue;
            }
            let Ok(st) = file.metadata() else { continue };
            if !st.is_file() || st.len() == 0 {
                continue;
            }
            let mtime = st.modified().ok().and_then(|m| m.duration_since(UNIX_EPOCH).ok()).map_or(0.0, |d| d.as_secs_f64());
            let head = match old.get(&path) {
                // (its start doesn't change as it grows: read once (untitled or not); again only if it's been
                // rewritten smaller, or read before its start was all there)
                Some(kept) if st.len() >= kept.size && (kept.size >= HEAD as u64 || kept.size == st.len()) => {
                    Head { size: st.len(), mtime, ..kept.clone() }
                }
                _ => read_head(&path, st.len(), mtime),
            };
            // (Desktop's own: hidden while it's archived there; its title, when it was last used, what it's under)
            let mine = desktop.1.get(&sid);
            if copies.contains(sid.as_str()) || mine.is_some_and(|e| e.archived) {
                continue;
            }
            let title = mine.and_then(|e| e.title.clone()).or_else(|| head.title.clone());
            let used = mine.and_then(|e| e.used).unwrap_or(mtime);
            let session = wire::Session {
                id: sid.clone(),
                title: Some(title),
                cwd: Some(head.cwd.clone()),
                group: Some(Some(group.to_owned())),
                created: Some(mine.and_then(|e| e.created).or(head.created).map(number)),
                said: Some(Some(number(used))),
                updated: Some(Some(number(used))),
                fork_from: mine.and_then(|e| e.parent.clone()).map(Some),
                size: Some((st.len() as i64).into()),
                state: Some(wire::SessionState::Stopped),
                transcript: Some(Some(path.to_string_lossy().into_owned())),
                archived: Some(false),
                desktop: Some(mine.is_some()),
                taken_up: Some(false),
                ..wire::Session::default()
            };
            ids.insert(sid.clone());
            listed.push((session, path.clone()));
            heads.insert(path, head);
        }
    }
    *SEEN.lock().unwrap() = Some(Seen { heads, looked: Some(Instant::now()), listed, desktop: Some(desktop) });
}

/// The chats listed now (look's), as a head lists them.
pub(crate) fn listings() -> Vec<wire::Session> {
    SEEN.lock().unwrap().as_ref().map(|s| s.listed.iter().map(|(l, _)| l.clone()).collect()).unwrap_or_default()
}

/// Every chat listed only, with its transcript (search reads them too).
pub(crate) fn listed_all() -> Vec<(wire::Session, PathBuf)> {
    SEEN.lock().unwrap().as_ref().map(|s| s.listed.clone()).unwrap_or_default()
}

/// The transcript and listing of a chat listed only, if sid is one.
pub(crate) fn listed(sid: &str) -> Option<(wire::Session, PathBuf)> {
    SEEN.lock().unwrap().as_ref()?.listed.iter().find(|(l, _)| l.id == sid).cloned()
}

/// Taken up (or gone): no longer listed as one listed only, till the next look.
pub(crate) fn forget(sid: &str) {
    if let Some(seen) = SEEN.lock().unwrap().as_mut() {
        seen.listed.retain(|(l, _)| l.id != sid);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_transcripts_start_gives_its_folder_title_and_time() {
        let dir = std::env::temp_dir().join(format!("plain-chats-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.jsonl");
        fs::write(
            &path,
            concat!(
                r#"{"type":"summary","summary":"x"}"#, "\n",
                r#"{"type":"user","isMeta":true,"cwd":"/w","timestamp":"2026-12-01T10:00:00Z","message":{"content":"<command-name>/clear</command-name>"}}"#, "\n",
                r#"{"type":"user","cwd":"/w","timestamp":"2026-12-01T10:00:01Z","message":{"content":[{"type":"text","text":"Fix   the\nbuild please"}]}}"#, "\n",
            ),
        )
        .unwrap();
        let head = read_head(&path, 10, 1.0);
        assert_eq!(head.cwd.as_deref(), Some("/w"));
        assert_eq!(head.title.as_deref(), Some("Fix the build please"));
        assert_eq!(head.created, Some(1796119200.0));
        let _ = fs::remove_file(&path);
    }

    #[test]
    #[ignore = "reads this machine's ~/.claude/projects"]
    fn looks_at_this_machine() {
        let began = Instant::now();
        look(&HashSet::new(), "Desktop");
        let all = listings();
        eprintln!("{} listed in {:?}; {} Desktop's; {} untitled", all.len(), began.elapsed(), all.iter().filter(|s| s.desktop == Some(true)).count(), all.iter().filter(|s| s.title.clone().flatten().is_none()).count());
        for s in all.iter().take(5) {
            eprintln!("  {:?} | {:?}", s.title.clone().flatten(), s.cwd.clone().flatten());
        }
        let s0 = SEEN.lock().unwrap().take();
        drop(s0);
        let again = Instant::now();
        look(&HashSet::new(), "Desktop");
        eprintln!("cold again {:?}", again.elapsed());
        {
            let mut s = SEEN.lock().unwrap();
            if let Some(s) = s.as_mut() { s.looked = None; }
        }
        let warm = Instant::now();
        look(&HashSet::new(), "Desktop");
        eprintln!("warm {:?}", warm.elapsed());
    }
}
