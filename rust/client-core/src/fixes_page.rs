//! ☰ → Ongoing Feedback (fixview.py, the phone's FixesScreen): all the feedback and where each stands. The issues on
//! Baude's repository come from this machine's host (its `fixes` op runs gh: daemon-core fixes.rs), and the notes saved
//! on this machine (feedback/<time>/: feedback_items) that aren't one of those are listed with them: never filed, filed
//! where GitHub can't say more now, or resolved. What can be done goes by where an issue stands: open, Fix here; ready
//! for review, Merge or Discard, or ask for changes; rejected, Reopen; a round running here, Stop.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

use crate::copy::say;

pub const OPEN: &str = "open";
pub const WORKING: &str = "working";
pub const READY: &str = "ready";
pub const MERGED: &str = "merged";
pub const REJECTED: &str = "rejected";
pub const CLOSED: &str = "closed";
/// A note on this machine with no issue read for it: never filed, filed, resolved.
pub const SAVED: &str = "saved";
pub const FILED: &str = "filed";
pub const RESOLVED: &str = "resolved";
/// What's ongoing, in the order it's listed: what's waiting for you first.
pub const ONGOING: [&str; 5] = [READY, WORKING, OPEN, FILED, SAVED];
/// Read again this often while the page is shown, and this often while a round's running.
pub const POLL_S: u64 = 60;
pub const POLL_WORKING_S: u64 = 15;

/// An issue as the host lists it, or a note saved here as one (note_item).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct FixItem {
    /// What it goes by: its issue's number (a note's, its folder), or `repo-N` for one on another repository.
    #[serde(default, deserialize_with = "key")]
    pub key: String,
    #[serde(default)]
    pub number: Option<u64>,
    #[serde(default)]
    pub issue_location: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub created: f64,
    #[serde(default)]
    pub updated: f64,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub thread: Vec<Entry>,
    #[serde(default)]
    pub rounds: u64,
    #[serde(default)]
    pub working: Option<Working>,
    /// A round of it running on this machine.
    #[serde(default)]
    pub here: bool,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub pr: Option<Pull>,
    /// The notes saved here that were filed as it (with_notes); a note's own item, that note.
    #[serde(skip)]
    pub notes: Vec<LocalNote>,
    /// The item as the host gave it, sent back as it is with what's done to it (the op's `item`: the host's own data,
    /// passed through unread).
    #[serde(skip)]
    pub raw: BTreeMap<String, Value>,
}

/// What someone said on it, or a round of its fix (mark).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Entry {
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub at: f64,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub mark: Option<Mark>,
    #[serde(default)]
    pub trusted: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Mark {
    /// working, ready, failed, stopped, nochange, discarded.
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub round: Option<u64>,
    #[serde(default)]
    pub machine: Option<String>,
    #[serde(default)]
    pub shots: Vec<Shot>,
}

/// One thing a round shows, before and after (the host's image paths, read with the op's shot).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Shot {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub before: Option<String>,
    #[serde(default)]
    pub after: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Working {
    #[serde(default)]
    pub machine: Option<String>,
    #[serde(default)]
    pub round: Option<u64>,
    #[serde(default)]
    pub at: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Pull {
    #[serde(default)]
    pub number: u64,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub head: String,
    #[serde(default)]
    pub cross: bool,
}

/// A note saved on this machine (feedback/<time>/: feedback.md, capture-N.png, issue.json, resolution.md).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LocalNote {
    pub folder: PathBuf,
    pub when: String,
    pub text: String,
    pub resolution: Option<String>,
    pub resolved_at: Option<f64>,
    /// Where it was filed (issue.json), if it was.
    pub issue: Option<Filed>,
    pub captures: usize,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Filed {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub number: Option<u64>,
    #[serde(default)]
    pub repo: Option<String>,
}

/// The host's list: where it's read from (None: GitHub isn't connected there), the issues, whether you can merge and
/// fix on them, and the repositories they're on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listed {
    pub repo: Option<String>,
    pub items: Vec<FixItem>,
    pub can_write: bool,
    pub locations: Vec<String>,
}

/// A key's number or words, as words.
fn key<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::String(s) => s,
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    })
}

impl FixItem {
    /// An issue as the host's list has it (its fields read, the whole kept to send back).
    pub fn from_listed(raw: BTreeMap<String, Value>) -> Self {
        let value = Value::Object(raw.clone().into_iter().collect());
        let mut item: FixItem = serde_json::from_value(value).unwrap_or_default();
        if item.key.is_empty() {
            item.key = item.number.map(|n| n.to_string()).unwrap_or_default();
        }
        item.raw = raw;
        item
    }

    /// Captures kept here for it.
    pub fn captures(&self) -> usize {
        self.notes.iter().map(|n| n.captures).sum()
    }

    pub fn ongoing(&self) -> bool {
        ONGOING.contains(&self.status.as_str())
    }

    /// Its open PR is from the repository's fix/<key>, so a round can go on from it (one made by hand can be merged or
    /// discarded, no more).
    pub fn ours(&self) -> bool {
        self.pr.as_ref().is_some_and(|pr| pr.state == "OPEN" && pr.head == format!("fix/{}", self.key) && !pr.cross)
    }

    /// Where its issue is on GitHub (Baude#12), "" for a note not filed; a note's, where it was filed.
    pub fn github_location(&self) -> String {
        let (location, number) = match self.number {
            Some(n) => (self.issue_location.clone(), Some(n)),
            None => match self.notes.iter().find_map(|n| n.issue.clone()) {
                Some(filed) => (filed.repo, filed.number),
                None => (None, None),
            },
        };
        match (location, number) {
            (Some(repo), Some(n)) => format!("{}#{n}", repo.rsplit('/').next().unwrap_or(&repo)),
            (None, Some(n)) => format!("#{n}"),
            _ => String::new(),
        }
    }
}

/// Its status, as its pill says it.
pub fn status_word(status: &str) -> String {
    let key = match status {
        OPEN => "common.open",
        WORKING => "fixes.status_working",
        READY => "fixes.status_ready",
        MERGED => "references.pr_merged",
        REJECTED => "fixes.status_rejected",
        CLOSED => "fixes.status_closed",
        SAVED => "fixes.status_saved",
        FILED => "fixes.status_filed",
        RESOLVED => "fixes.status_resolved",
        _ => return status.to_owned(),
    };
    say(key, &[])
}

/// A round's heading, by how it went.
pub fn round_word(state: &str) -> String {
    let key = match state {
        "working" => "fixes.round_working",
        "ready" => "fixes.status_ready",
        "failed" => "fixes.round_failed",
        "stopped" => "fixes.round_stopped",
        "nochange" => "fixes.round_nochange",
        "discarded" => "fixes.round_discarded",
        _ => return state.to_owned(),
    };
    say(key, &[])
}

/// Watch the whole tree so replacing a note atomically and creating a new
/// feedback folder both trigger a read. Dropping the guard stops delivery.
pub struct NotesWatch { _guard: notify_debouncer_mini::Debouncer<notify::RecommendedWatcher> }

impl NotesWatch {
    pub fn start(changed: tokio::sync::mpsc::Sender<()>) -> Option<Self> {
        Self::at(&crate::feedback::feedback_dir()?, changed)
    }

    fn at(root: &Path, changed: tokio::sync::mpsc::Sender<()>) -> Option<Self> {
        use notify_debouncer_mini::{DebounceEventResult, new_debouncer};
        std::fs::create_dir_all(root).ok()?;
        let mut watcher = new_debouncer(std::time::Duration::from_millis(100), move |_: DebounceEventResult| {
            let _ = changed.try_send(());
        }).ok()?;
        watcher.watcher().watch(root, notify::RecursiveMode::Recursive).ok()?;
        Some(Self { _guard: watcher })
    }
}

#[test]
fn notes_follow_new_folders_and_replacements() {
    let dir = tempfile::tempdir().unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let watch = NotesWatch::at(dir.path(), tx).unwrap();
    let folder = dir.path().join("note");
    std::fs::create_dir(&folder).unwrap();
    let path = folder.join("feedback.md");
    for title in ["first", "second"] {
        let temp = folder.join("new");
        std::fs::write(&temp, format!("# Note\n{title}")).unwrap();
        std::fs::rename(temp, &path).unwrap();
        let start = std::time::Instant::now();
        while rx.try_recv().is_err() {
            assert!(start.elapsed().as_secs() < 5, "no change delivered");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(local_notes_in(dir.path())[0].text, title);
    }
    drop(watch);
    let start = std::time::Instant::now();
    while !rx.is_closed() {
        assert!(start.elapsed().as_secs() < 5, "watcher still active");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// The notes saved on this machine, newest first (feedback.feedback_items).
pub fn local_notes() -> Vec<LocalNote> {
    let Some(root) = crate::feedback::feedback_dir() else { return Vec::new() };
    local_notes_in(&root)
}

fn modified_secs(path: &Path) -> Option<f64> {
    let at = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(at.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs_f64())
}

pub fn local_notes_in(root: &Path) -> Vec<LocalNote> {
    let Ok(read) = std::fs::read_dir(root) else { return Vec::new() };
    let mut folders: Vec<PathBuf> = read.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    folders.sort();
    folders.reverse();
    folders
        .into_iter()
        .filter_map(|folder| {
            let md = std::fs::read_to_string(folder.join("feedback.md")).ok()?;
            let (head, rest) = md.split_once('\n').unwrap_or((md.as_str(), ""));
            let text = rest.split("\n## ").next().unwrap_or_default().trim().to_owned();
            let issue = std::fs::read(folder.join("issue.json"))
                .ok()
                .and_then(|b| serde_json::from_slice::<Filed>(&b).ok())
                .filter(|f| !f.url.is_empty());
            let resolution_path = folder.join("resolution.md");
            let resolution = std::fs::read_to_string(&resolution_path).ok().map(|r| r.trim().to_owned());
            let resolved_at = resolution.as_ref().and_then(|_| modified_secs(&resolution_path));
            let is_capture = |name: &str| {
                name.strip_prefix("capture-")
                    .and_then(|n| n.strip_suffix(".png"))
                    .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
            };
            let captures = std::fs::read_dir(&folder)
                .map(|r| r.flatten().filter(|e| is_capture(&e.file_name().to_string_lossy())).count())
                .unwrap_or(0);
            Some(LocalNote {
                when: head.trim_start_matches("# Feedback").trim().to_owned(),
                text,
                resolution,
                resolved_at,
                issue,
                captures,
                folder,
            })
        })
        .collect()
}

/// A note with no issue read for it, as an item of the list (fixview.note_item); its key its folder.
pub fn note_item(note: &LocalNote) -> FixItem {
    let text = if note.text == "(no text)" { "" } else { note.text.as_str() };
    let when = jiff::civil::DateTime::strptime("%Y-%m-%d %H:%M", &note.when)
        .ok()
        .and_then(|d| d.to_zoned(jiff::tz::TimeZone::system()).ok())
        .map(|z| z.timestamp().as_second() as f64)
        .or_else(|| modified_secs(&note.folder))
        .unwrap_or_default();
    let status = if note.resolution.is_some() {
        RESOLVED
    } else if note.issue.is_some() {
        FILED
    } else {
        SAVED
    };
    FixItem {
        key: note.folder.to_string_lossy().into_owned(),
        title: crate::feedback::issue_title(text, note.captures),
        body: text.split_once('\n').map(|(_, b)| b.trim().to_owned()).unwrap_or_default(),
        url: note.issue.as_ref().map(|i| i.url.clone()).unwrap_or_default(),
        created: when,
        updated: when,
        status: status.to_owned(),
        notes: vec![note.clone()],
        ..FixItem::default()
    }
}

/// All the feedback, in the order it's listed (fixview.with_notes): the issues, each with the notes here filed as it,
/// and the other notes as items of their own.
pub fn with_notes(issues: &[FixItem], notes: &[LocalNote], repo: Option<&str>) -> Vec<FixItem> {
    let mut items: Vec<FixItem> = issues
        .iter()
        .cloned()
        .map(|mut i| {
            i.notes.clear();
            i
        })
        .collect();
    for note in notes {
        let filed_as = note.issue.as_ref().and_then(|filed| {
            let place = filed.repo.as_deref().or(repo);
            items.iter().position(|i| {
                i.number.is_some() && i.number == filed.number && i.issue_location.as_deref().or(repo) == place
            })
        });
        match filed_as {
            Some(at) => items[at].notes.push(note.clone()),
            None => items.push(note_item(note)),
        }
    }
    items.sort_by(|a, b| sort_key(a).partial_cmp(&sort_key(b)).unwrap_or(std::cmp::Ordering::Equal));
    items
}

/// Where it's listed: what's ongoing first, in ONGOING's order, newest first within each.
fn sort_key(item: &FixItem) -> (usize, f64) {
    (ONGOING.iter().position(|s| *s == item.status).unwrap_or(ONGOING.len()), -item.updated)
}

/// What's ongoing (or all of it), and the one selected even if it's finished since: it stays shown, so nothing typed or
/// pressed lands on another.
pub fn listed<'a>(items: &'a [FixItem], show_all: bool, selected: Option<&str>) -> Vec<&'a FixItem> {
    items.iter().filter(|i| show_all || i.ongoing() || Some(i.key.as_str()) == selected).collect()
}

/// What the bar says of it (fixview.hint_for): filed where it can't be read, a round running where, writing not allowed,
/// a round that failed.
pub fn hint_for(item: &FixItem, can_write: bool, repo: Option<&str>) -> String {
    let status = item.status.as_str();
    if status == FILED {
        return say("fixes.filed_unreadable", &[]);
    }
    if status == WORKING {
        return match &item.working {
            Some(w) => match &w.machine {
                Some(machine) => say(
                    "fixes.running_on",
                    &[("issue", item.github_location().into()), ("machine", machine.as_str().into())],
                ),
                None => say("fixes.running_elsewhere", &[("issue", item.github_location().into())]),
            },
            None => say("fixes.draft", &[("number", (item.pr.as_ref().map_or(0, |p| p.number) as i64).into())]),
        };
    }
    if !can_write {
        return if matches!(status, OPEN | READY) {
            say("fixes.write_access", &[("repo", repo.unwrap_or_default().into())])
        } else {
            String::new()
        };
    }
    match &item.error {
        Some(why) if matches!(status, OPEN | READY) && !why.is_empty() => {
            say("fixes.fix_failed", &[("why", why.as_str().into())])
        }
        _ => String::new(),
    }
}

/// What the feedback's read from, as the foot says it: each repository by name.
pub fn read_from(locations: &[String], repo: Option<&str>) -> String {
    let names: Vec<&str> =
        if locations.is_empty() { repo.into_iter().collect() } else { locations.iter().map(String::as_str).collect() };
    names.iter().map(|r| r.rsplit('/').next().unwrap_or(r)).collect::<Vec<_>>().join(", ")
}

/// What someone wrote with its images made links (`![a](b)` as `[a](b)`): an issue's writer doesn't get a picture
/// fetched (telling its host who's reading) or a file of this machine's drawn on their word.
pub fn unpictured(text: &str) -> String {
    regex_lite::Regex::new(r"!(\[[^\]]*\]\()").map_or_else(|_| text.to_owned(), |re| re.replace_all(text, "$1").into_owned())
}

/// The clock now, as the foot says when it was read (14:05).
pub fn clock_now() -> String {
    jiff::Zoned::now().strftime("%H:%M").to_string()
}

/// A time (seconds) as a resolution says it was written (2026-12-13 09:30).
pub fn day_and_time(at: f64) -> String {
    jiff::Timestamp::from_second(at as i64)
        .map(|t| t.to_zoned(jiff::tz::TimeZone::system()).strftime("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

/// What's waiting for you (ready for review): what its tab says.
pub fn waiting(items: &[FixItem]) -> usize {
    items.iter().filter(|i| i.status == READY).count()
}

impl crate::connection::Client {
    /// The host's list (fixes list).
    pub async fn fixes_list(&self) -> Result<Listed, String> {
        let reply = self.fixes_call("list", None, None, None).await?;
        Ok(Listed {
            repo: reply.repo.flatten(),
            items: reply.items.unwrap_or_default().into_iter().map(FixItem::from_listed).collect(),
            can_write: reply.can_write.unwrap_or(false),
            locations: reply.locations.unwrap_or_default(),
        })
    }

    /// Something done to an issue (merge, discard, reopen, reply with text, fix, stop), on the host.
    pub async fn fixes_do(&self, what: &str, item: &FixItem, text: Option<&str>) -> Result<(), String> {
        self.fixes_call(what, Some(item.raw.clone()), text, None).await.map(|_| ())
    }

    /// A round's image (its path as its shot names it): its PNG.
    pub async fn fixes_shot(&self, path: &str) -> Result<Vec<u8>, String> {
        use base64::Engine;
        let reply = self.fixes_call("shot", None, None, Some(path)).await?;
        base64::engine::general_purpose::STANDARD.decode(reply.data.unwrap_or_default()).map_err(|e| e.to_string())
    }

    async fn fixes_call(
        &self,
        what: &str,
        item: Option<BTreeMap<String, Value>>,
        text: Option<&str>,
        path: Option<&str>,
    ) -> Result<crate::wire::types::FixesReply, String> {
        let mut message = serde_json::json!({"op": "fixes", "what": what, "item": item, "text": text, "path": path});
        if let Some(map) = message.as_object_mut() {
            map.retain(|_, v| !v.is_null());
        }
        let request: crate::wire::types::Fixes = serde_json::from_value(message).map_err(|e| e.to_string())?;
        match self.call_or_error::<_, crate::wire::types::FixesReply>(&request).await {
            Ok(Ok(reply)) => match reply.error.clone().filter(|e| !e.is_empty()) {
                Some(error) => Err(error),
                None => Ok(reply),
            },
            Ok(Err(why)) => Err(why.error.to_string()),
            Err(error) => Err(error.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issue(number: u64, status: &str, updated: f64) -> FixItem {
        let raw: BTreeMap<String, Value> = serde_json::from_value(serde_json::json!({
            "number": number, "key": number, "title": format!("Issue {number}"), "status": status, "updated": updated,
            "thread": [], "pr": null, "working": null,
        }))
        .unwrap();
        FixItem::from_listed(raw)
    }

    #[test]
    fn ongoing_first_newest_first_and_notes_folded_in() {
        let dir = tempfile::tempdir().unwrap();
        let filed = dir.path().join("2026-12-12 10-00");
        std::fs::create_dir_all(&filed).unwrap();
        std::fs::write(filed.join("feedback.md"), "# Feedback 2026-12-12 10:00\nThe sidebar is slow\n## Context\n").unwrap();
        std::fs::write(filed.join("issue.json"), r#"{"url":"https://github.com/o/Baude/issues/7","number":7,"repo":"o/Baude"}"#)
            .unwrap();
        std::fs::write(filed.join("capture-1.png"), b"png").unwrap();
        let saved = dir.path().join("2026-12-12 11-00");
        std::fs::create_dir_all(&saved).unwrap();
        std::fs::write(saved.join("feedback.md"), "# Feedback 2026-12-12 11:00\nNever filed\n").unwrap();
        let notes = local_notes_in(dir.path());
        assert_eq!(notes.len(), 2);
        let mut seven = issue(7, OPEN, 10.);
        seven.issue_location = Some("o/Baude".into());
        let items = with_notes(&[issue(3, MERGED, 30.), seven, issue(5, READY, 5.)], &notes, Some("o/Baude"));
        let order: Vec<&str> = items.iter().map(|i| i.status.as_str()).collect();
        assert_eq!(order, [READY, OPEN, SAVED, MERGED]);
        assert_eq!(items[1].captures(), 1, "the filed note's captures go with its issue");
        assert_eq!(items[1].github_location(), "Baude#7");
        assert_eq!(listed(&items, false, None).len(), 3);
        assert_eq!(listed(&items, false, Some("3")).len(), 4, "the selected one stays listed");
    }

    #[test]
    fn hints_and_ours() {
        let mut item = issue(4, WORKING, 1.);
        item.working = Some(Working { machine: Some("cache".into()), round: Some(1), at: None });
        assert!(hint_for(&item, true, Some("o/Baude")).contains("cache"));
        item.status = READY.into();
        item.working = None;
        item.pr = Some(Pull { number: 9, url: String::new(), state: "OPEN".into(), head: "fix/4".into(), cross: false });
        assert!(item.ours());
        assert!(hint_for(&item, false, Some("o/Baude")).contains("o/Baude"));
    }
}
