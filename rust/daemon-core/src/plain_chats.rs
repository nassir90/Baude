//! Claude Code's chats on this machine that the host hasn't taken up: those started in a terminal, and Claude
//! Desktop's. Listed to every head in the Desktop group, apart from the
//! rest (hidden till it's shown), as chats listed only (taken_up false): read as they are (attach, transcript,
//! subagents); anything that writes takes one up first (sessions::handle).
//!
//! Looked at off the host's lock with each look, at most every LOOK: only each transcript's first lines are read (its
//! folder, its first prompt for its title), kept by its size and mtime, so a folder of gigabytes costs a directory
//! listing and the stat of each file.

use std::{
    collections::{HashMap, HashSet},
    env, fs,
    io::{Read, Seek, SeekFrom},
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
const TITLE: usize = 80; // (one it was given: as it is, not read as Markdown)
/// Claude Desktop's own list read again this often at most.
const DESKTOP_LOOK: Duration = Duration::from_secs(30);

/// What's kept of a transcript: its size and mtime as read, its start's folder, title and time.
#[derive(Clone, Debug, Default)]
struct Head {
    from_desktop: bool,
    last_prompt: Option<f64>,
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
    /// Earlier copies of a chat's conversation (Desktop's: folded into it, not listed), by its id.
    copies: HashMap<String, Vec<PathBuf>>,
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
    entrypoint: Option<String>,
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
    /// The summary claude wrote as it compacted.
    #[serde(default, rename = "isCompactSummary")]
    compact_summary: Option<bool>,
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

/// What was typed, as a title (none for nothing).
fn titled(text: &str) -> Option<String> {
    Some(baude_plaintext::title(text)).filter(|words| !words.is_empty())
}

/// A prompt's words as a title: the first text it has past any tagged sections, on one line.
// (content: Claude Code's message content, any JSON its transcript has)
fn title_of(content: &serde_json::Value) -> Option<String> {
    // (a message's content: Claude Code's, a string or blocks; only text read)
    match content {
        serde_json::Value::String(s) if baude_wire::is_image_scale_note(s) => None,
        serde_json::Value::String(s) => titled(untagged(s)),
        serde_json::Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str().filter(|t| !baude_wire::is_image_scale_note(t)))
            .find_map(|t| titled(untagged(t))),
        _ => None,
    }
}

/// Check the tail of changed Desktop transcripts for a terminal continuation.
/// A touch or an assistant response alone must not reorder the sidebar.
fn last_prompt(path: &std::path::Path, size: u64) -> Option<f64> {
    let mut file = fs::File::open(path).ok()?;
    file.seek(SeekFrom::Start(size.saturating_sub(HEAD as u64))).ok()?;
    let mut bytes = Vec::new();
    file.take(HEAD as u64).read_to_end(&mut bytes).ok()?;
    bytes.rsplit(|b| *b == b'\n').find_map(|raw| {
        // External Claude Code transcript records use the same prompt rules as session history.
        let record = serde_json::from_slice::<serde_json::Value>(raw).ok()?;
        if !crate::state::is_prompt(&record) {
            return None;
        }
        let time = record["timestamp"].as_str()?.parse::<jiff::Timestamp>().ok()?;
        Some(time.as_millisecond() as f64 / 1000.)
    })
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
            custom = line.custom_title.as_deref().map(|t| baude_plaintext::cut(t, TITLE)).filter(|t| !t.is_empty());
        }
        if summary.is_none() && line.kind.as_deref() == Some("summary") {
            summary = line.summary.clone().map(|t| t.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty());
        }
        if head.cwd.is_none() {
            head.from_desktop = line.entrypoint.as_deref() == Some("claude-desktop");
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
            && line.compact_summary != Some(true)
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
    let mut next = scan(&projects(), taken, group, &desktop.1, &old);
    next.desktop = Some(desktop);
    *SEEN.lock().unwrap() = Some(next);
}

fn scan(
    root: &std::path::Path,
    taken: &HashSet<String>,
    group: &str,
    desktop: &HashMap<String, crate::desktopchats::Entry>,
    old: &HashMap<PathBuf, Head>,
) -> Seen {
    let prior: HashSet<&str> = desktop.values().flat_map(|e| e.prior.iter().map(String::as_str)).collect();
    let mut ids = HashSet::new();
    let mut heads = HashMap::new();
    let mut listed = Vec::new();
    for project in fs::read_dir(root).into_iter().flatten().flatten() {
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
            let mut head = match old.get(&path) {
                // (its start doesn't change as it grows: read once (untitled or not); again only if it's been
                // rewritten smaller, or read before its start was all there)
                Some(kept) if st.len() >= kept.size && (kept.size >= HEAD as u64 || kept.size == st.len()) => {
                    Head { size: st.len(), mtime, ..kept.clone() }
                }
                _ => read_head(&path, st.len(), mtime),
            };
            // (Desktop's own: hidden while it's archived there; its title, when it was last used, what it's under)
            let mine = desktop.get(&sid);
            // A missing Desktop record means deletion only with a nonempty index.
            // Keep a prior transcript until its successor is actually available.
            if mine.is_some_and(|e| e.archived)
                || (mine.is_none() && head.from_desktop && !desktop.is_empty() && !prior.contains(sid.as_str()))
            {
                heads.insert(path, head);
                continue;
            }
            let title = mine.and_then(|e| e.title.clone()).or_else(|| head.title.clone());
            let used = if let Some(at) = mine.and_then(|e| e.used) {
                if old.get(&path).is_none_or(|h| h.mtime != mtime || h.size != st.len() || h.last_prompt.is_none()) {
                    head.last_prompt = Some(last_prompt(&path, st.len()).unwrap_or_default());
                }
                at.max(head.last_prompt.unwrap_or_default())
            } else {
                mtime
            };
            let session = wire::Session {
                id: sid.clone(),
                title: Some(title),
                cwd: Some(mine.and_then(|e| e.cwd.clone()).or_else(|| head.cwd.clone())),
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
                elsewhere: Some(mine.is_some() && crate::desktopchats::active(st.len(), mtime, None, crate::state::now())),
                taken_up: Some(false),
                ..wire::Session::default()
            };
            ids.insert(sid.clone());
            listed.push((session, path.clone()));
            heads.insert(path, head);
        }
    }
    let folded: HashMap<&str, &str> = desktop.iter()
        .filter(|(id, entry)| ids.contains(*id) || taken.contains(*id) || entry.archived)
        .flat_map(|(id, entry)| entry.prior.iter().map(move |prior| (prior.as_str(), id.as_str())))
        .collect();
    let mut copies: HashMap<String, Vec<PathBuf>> = HashMap::new();
    listed.retain(|(s, path)| match folded.get(s.id.as_str()) {
        Some(successor) if !desktop.contains_key(&s.id) => {
            copies.entry((*successor).to_owned()).or_default().push(path.clone());
            false
        }
        _ => true,
    });
    for (s, _) in &mut listed {
        s.copies = copies.get(&s.id).map(|c| (c.len() as i64).into());
    }
    Seen { heads, looked: Some(Instant::now()), listed, copies, desktop: None }
}

/// The earlier copies of a chat's conversation as last looked, by its agent's id for it.
pub(crate) fn copies(id: &str) -> Vec<PathBuf> {
    SEEN.lock().unwrap().as_ref().and_then(|s| s.copies.get(id).cloned()).unwrap_or_default()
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
    fn desktop_listing_preserves_terminal_chats_and_folds_only_available_successors() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        fs::create_dir(&project).unwrap();
        let id = |n: u32| format!("00000000-0000-4000-8000-{n:012}");
        for n in 1..=6 {
            let origin = if n == 5 { "cli" } else { "claude-desktop" };
            fs::write(project.join(format!("{}.jsonl", id(n))),
                format!(r#"{{"entrypoint":"{origin}","cwd":"/sample"}}"#)).unwrap();
        }
        use crate::desktopchats::Entry;
        let mut index = HashMap::new();
        let list = |index: &HashMap<String, Entry>| scan(root.path(), &HashSet::new(), "Desktop", index, &HashMap::new()).listed;
        assert_eq!(list(&index).len(), 6);
        index.insert(id(1), Entry { cwd: Some("/moved".into()), used: Some(5.), title: Some("Top".into()), prior: vec![id(2)], ..Default::default() });
        index.insert(id(3), Entry { archived: true, ..Default::default() });
        index.insert(id(6), Entry { parent: Some(id(1)), used: Some(42.), ..Default::default() });
        fs::write(project.join(format!("{}.jsonl", id(1))),
            r#"{"type":"user","cwd":"/original","timestamp":"1970-01-01T00:01:00Z","message":{"content":"continue"}}
{"type":"assistant","timestamp":"1970-01-01T00:02:00Z"}"#).unwrap();
        let rows = list(&index);
        assert_eq!(rows.len(), 3);
        // (its earlier copy isn't listed, but known: it goes to the trash with it)
        let seen = scan(root.path(), &HashSet::new(), "Desktop", &index, &HashMap::new());
        assert_eq!(seen.copies[&id(1)], [project.join(format!("{}.jsonl", id(2)))]);
        let taken = scan(root.path(), &HashSet::from([id(1)]), "Desktop", &index, &HashMap::new());
        assert_eq!(taken.copies, seen.copies, "taken up too");
        let row = |n| &rows.iter().find(|(s, _)| s.id == id(n)).unwrap().0;
        assert_eq!(row(1).title, Some(Some("Top".into())));
        assert_eq!(row(1).cwd, Some(Some("/moved".into())));
        assert_eq!(row(1).said, Some(Some(number(60.))));
        assert_eq!((row(1).copies.clone(), row(5).copies.clone()), (Some(1.into()), None));
        assert_eq!(row(5).desktop, Some(false));
        assert_eq!(row(5).elsewhere, Some(false));
        assert_eq!(row(1).elsewhere, Some(true));
        assert_eq!(row(6).fork_from, Some(Some(id(1))));
        assert_eq!(row(6).said, Some(Some(number(42.))));
        fs::remove_file(project.join(format!("{}.jsonl", id(1)))).unwrap();
        assert!(list(&index).iter().any(|(s, _)| s.id == id(2)));
    }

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
