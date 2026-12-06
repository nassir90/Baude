//! Ongoing Feedback (fixview.py, fixes.py, feedback.py's notes): all the feedback and where each stands, for both
//! frontends' page. The issues come from the host's `fixes` op (its gh reads GitHub, as fixes.py does); the notes saved
//! on this machine (feedback/<time>/) are read here, and followed as they change while the page is shown
//! ([`NotesWatch`]). [`FeedbackPage`] is the page's state: what's listed, the one selected, the bar under it.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use etcetera::BaseStrategy;
use notify::{RecommendedWatcher, RecursiveMode};
use notify_debouncer_mini::{DebounceEventResult, Debouncer, new_debouncer};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::{
    connection::{Client, Error},
    copy::say,
    when,
};

/// Read again this often while it's shown, and this often while a round's running.
pub const POLL: Duration = Duration::from_secs(60);
pub const POLL_WORKING: Duration = Duration::from_secs(15);
/// After something's done: read again at once, and this long after (a round's first comment takes a few seconds).
pub const READ_AGAIN: Duration = Duration::from_secs(6);
/// A burst of writes to the notes is one read, this long after the last.
pub const NOTES_SETTLE: Duration = Duration::from_millis(150);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Status {
    Open,
    Working,
    Ready,
    Merged,
    Rejected,
    Closed,
    /// A note saved only here.
    Saved,
    /// A note filed as an issue that can't be read now.
    Filed,
    /// A note with a resolution.
    Resolved,
}

/// The order they're listed in: what's waiting for you first. All adds the rest after.
pub const ONGOING: [Status; 5] = [
    Status::Ready,
    Status::Working,
    Status::Open,
    Status::Filed,
    Status::Saved,
];

impl Status {
    pub fn parse(text: &str) -> Self {
        match text {
            "working" => Self::Working,
            "ready" => Self::Ready,
            "merged" => Self::Merged,
            "rejected" => Self::Rejected,
            "closed" => Self::Closed,
            "saved" => Self::Saved,
            "filed" => Self::Filed,
            "resolved" => Self::Resolved,
            _ => Self::Open,
        }
    }

    /// Its name, as the wire and the pill's CSS class (.fix-status.<name>) say it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Working => "working",
            Self::Ready => "ready",
            Self::Merged => "merged",
            Self::Rejected => "rejected",
            Self::Closed => "closed",
            Self::Saved => "saved",
            Self::Filed => "filed",
            Self::Resolved => "resolved",
        }
    }

    /// What its pill says.
    pub fn label(self) -> String {
        say(
            match self {
                Self::Open => "common.open",
                Self::Working => "fixes.status_working",
                Self::Ready => "fixes.status_ready",
                Self::Merged => "references.pr_merged",
                Self::Rejected => "fixes.status_rejected",
                Self::Closed => "fixes.status_closed",
                Self::Saved => "fixes.status_saved",
                Self::Filed => "fixes.status_filed",
                Self::Resolved => "fixes.status_resolved",
            },
            &[],
        )
    }

    pub fn ongoing(self) -> bool {
        ONGOING.contains(&self)
    }

    fn rank(self) -> usize {
        ONGOING
            .iter()
            .position(|s| *s == self)
            .unwrap_or(ONGOING.len())
    }
}

/// A round's heading (fixview.ROUND_COPY).
pub fn round_heading(state: &str) -> String {
    say(
        match state {
            "working" => "fixes.round_working",
            "ready" => "fixes.status_ready",
            "failed" => "fixes.round_failed",
            "stopped" => "fixes.round_stopped",
            "nochange" => "fixes.round_nochange",
            _ => "fixes.round_discarded",
        },
        &[],
    )
}

// ---- the notes saved here

/// Where Send Feedback keeps its notes (paths.data_dir("baude", "feedback")).
pub fn feedback_dir() -> Option<PathBuf> {
    etcetera::choose_base_strategy()
        .ok()
        .map(|s| s.data_dir().join("baude/feedback"))
}

/// Where the last list read is kept (fixes.list_path).
pub fn fixes_home() -> Option<PathBuf> {
    etcetera::choose_base_strategy()
        .ok()
        .map(|s| s.data_dir().join("baude/fixes"))
}

/// What a note is, of what's in its folder.
pub const NOTE_FILES: [&str; 3] = ["feedback.md", "issue.json", "resolution.md"];

/// A note saved on this machine (feedback.feedback_items).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Note {
    pub folder: String,
    pub when: String,
    pub text: String,
    pub chat: String,
    pub cwd: String,
    pub resolution: Option<String>,
    pub resolved_at: Option<f64>,
    /// Where it was filed ({url, number, repo}: issue.json), if it was.
    pub issue: Option<Value>,
    pub captures: usize,
}

impl Note {
    /// Its captures' files, each the marked one where there is one, in order.
    pub fn capture_files(&self) -> Vec<PathBuf> {
        let folder = Path::new(&self.folder);
        (1..=self.captures)
            .map(|n| {
                let marked = folder.join(format!("capture-{n}-marked.png"));
                if marked.exists() {
                    marked
                } else {
                    folder.join(format!("capture-{n}.png"))
                }
            })
            .collect()
    }
}

/// What's been saved, newest first.
pub fn notes() -> Vec<Note> {
    feedback_dir().map_or_else(Vec::new, |dir| notes_in(&dir))
}

pub fn notes_in(dir: &Path) -> Vec<Note> {
    let Ok(read) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = read
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort_by(|a, b| b.cmp(a));
    let context = Regex::new(r"(?m)^- (session|folder): (.*)$").unwrap();
    let chat_of = Regex::new(r"\((.*)\)$").unwrap();
    let capture = Regex::new(r"^capture-\d+\.png$").unwrap();
    let mut out = Vec::new();
    for name in names {
        let folder = dir.join(&name);
        let Ok(bytes) = fs::read(folder.join("feedback.md")) else {
            continue;
        };
        let md = String::from_utf8_lossy(&bytes).into_owned();
        let (head, rest) = md.split_once('\n').unwrap_or((&md, ""));
        let mut found: BTreeMap<&str, &str> = BTreeMap::new();
        for c in context.captures_iter(&md) {
            // (the first: a transcript's after)
            found
                .entry(c.get(1).unwrap().as_str())
                .or_insert(c.get(2).unwrap().as_str());
        }
        let chat = found
            .get("session")
            .and_then(|s| chat_of.captures(s))
            .map(|c| c[1].to_owned())
            .unwrap_or_default();
        let issue = fs::read(folder.join("issue.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .filter(|v| v.is_object() && v["url"].as_str().is_some_and(|u| !u.is_empty()));
        let resolution_path = folder.join("resolution.md");
        let (resolution, resolved_at) = match fs::read(&resolution_path) {
            Ok(b) => (
                Some(String::from_utf8_lossy(&b).trim().to_owned()),
                fs::metadata(&resolution_path)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs_f64()),
            ),
            Err(_) => (None, None),
        };
        let captures = fs::read_dir(&folder)
            .map(|r| {
                r.filter_map(|e| e.ok())
                    .filter(|e| capture.is_match(&e.file_name().to_string_lossy()))
                    .count()
            })
            .unwrap_or(0);
        out.push(Note {
            folder: folder.to_string_lossy().into_owned(),
            when: head.trim_start_matches("# Feedback").trim().to_owned(),
            text: rest
                .split("\n## ")
                .next()
                .unwrap_or_default()
                .trim()
                .to_owned(),
            chat,
            cwd: found.get("folder").copied().unwrap_or_default().to_owned(),
            resolution,
            resolved_at,
            issue,
            captures,
        });
    }
    out
}

/// A note's title, as its issue's would be (feedback.issue_title).
pub fn issue_title(text: &str, captures: usize) -> String {
    let first = text
        .lines()
        .map(|l| l.trim().trim_start_matches('#').trim())
        .find(|l| !l.is_empty())
        .unwrap_or("");
    if first.is_empty() {
        return format!(
            "Feedback: {captures} screen capture{}",
            if captures != 1 { "s" } else { "" }
        );
    }
    if first.chars().count() <= 90 {
        first.to_owned()
    } else {
        let cut: String = first.chars().take(89).collect();
        format!("{}…", cut.trim_end())
    }
}

/// The notes on disk followed while the page is shown: the folder of notes, each note's folder and its files (a note
/// added or removed, a file of it written, put in another's place or taken away). Dropping it stops following them.
pub struct NotesWatch {
    _watcher: Debouncer<RecommendedWatcher>,
}

impl NotesWatch {
    /// changed: called (on the watcher's thread) a moment after a burst of changes.
    pub fn start(changed: impl Fn() + Send + 'static) -> io::Result<Self> {
        let dir = feedback_dir().ok_or_else(|| io::Error::other("no data folder"))?;
        Self::start_in(&dir, changed)
    }

    pub fn start_in(dir: &Path, changed: impl Fn() + Send + 'static) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let mut watcher = new_debouncer(NOTES_SETTLE, move |events: DebounceEventResult| {
            if events.is_ok() {
                changed();
            }
        })
        .map_err(io::Error::other)?;
        watcher
            .watcher()
            .watch(dir, RecursiveMode::Recursive)
            .map_err(io::Error::other)?;
        Ok(Self { _watcher: watcher })
    }

    /// A revision that moves on each time the notes change, for a frontend's loop to wait on.
    pub fn start_counting() -> io::Result<(Self, watch::Receiver<u64>)> {
        let (tx, rx) = watch::channel(0u64);
        let tx = Arc::new(tx);
        let watch = Self::start(move || {
            tx.send_modify(|n| *n += 1);
        })?;
        Ok((watch, rx))
    }
}

// ---- the issues

/// One thing a fix shows: before and after (paths of the host's shots), either missing.
#[derive(Clone, Debug, PartialEq)]
pub struct Shot {
    pub label: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

/// A round of the fix, or something someone said.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub author: String,
    pub at: f64,
    pub text: String,
    /// The round's state, if it's a round: working, ready, failed, stopped, nochange, discarded.
    pub state: Option<String>,
    pub machine: String,
    pub shots: Vec<Shot>,
}

impl Entry {
    fn parse(v: &Value) -> Self {
        let mark = v.get("mark").filter(|m| m.is_object());
        Self {
            author: str_of(&v["author"]),
            at: v["at"].as_f64().unwrap_or(0.0),
            text: str_of(&v["text"]),
            state: mark.and_then(|m| m["state"].as_str()).map(str::to_owned),
            machine: mark.map(|m| str_of(&m["machine"])).unwrap_or_default(),
            shots: mark
                .and_then(|m| m["shots"].as_array())
                .map(|shots| {
                    shots
                        .iter()
                        .map(|s| Shot {
                            label: str_of(&s["label"]),
                            before: s["before"].as_str().map(str::to_owned),
                            after: s["after"].as_str().map(str::to_owned),
                        })
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    /// Whether the detail draws it: a round still running is said by the bar, and only while it is.
    pub fn drawn(&self) -> bool {
        self.state.as_deref() != Some("working") && (self.state.is_some() || !self.text.is_empty())
    }

    /// Its heading: the round's state, or who said it.
    pub fn heading(&self) -> String {
        self.state
            .as_deref()
            .map_or_else(|| self.author.clone(), round_heading)
    }

    /// After its time: " · <machine>" if known.
    pub fn place(&self) -> String {
        if self.state.is_some() && !self.machine.is_empty() {
            format!(" · {}", self.machine)
        } else {
            String::new()
        }
    }
}

fn str_of(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}

/// An item of the list: an issue (as the host's list gave it, kept whole to send back) with the notes filed as it, or
/// a note of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub raw: Value,
    pub status: Status,
    pub notes: Vec<Note>,
    pub thread: Vec<Entry>,
}

impl Item {
    pub fn issue(raw: Value) -> Self {
        let status = Status::parse(raw["status"].as_str().unwrap_or("open"));
        let thread = raw["thread"]
            .as_array()
            .map(|t| t.iter().map(Entry::parse).collect())
            .unwrap_or_default();
        Self {
            raw,
            status,
            notes: Vec::new(),
            thread,
        }
    }

    /// A note saved here with no issue read for it (fixview.note_item): never filed, filed (where GitHub can't say
    /// more now) or resolved. Its number is its folder.
    pub fn of_note(note: Note) -> Self {
        let text = if note.text == "(no text)" {
            ""
        } else {
            note.text.as_str()
        };
        let when = jiff::civil::DateTime::strptime("%Y-%m-%d %H:%M", &note.when)
            .ok()
            .and_then(|d| d.to_zoned(jiff::tz::TimeZone::system()).ok())
            .map(|z| z.timestamp().as_second() as f64)
            .or_else(|| {
                fs::metadata(&note.folder)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs_f64())
            })
            .unwrap_or(0.0);
        let status = if note.resolution.is_some() {
            Status::Resolved
        } else if note.issue.is_some() {
            Status::Filed
        } else {
            Status::Saved
        };
        let raw = json!({
            "number": note.folder,
            "title": issue_title(text, note.captures),
            "body": text.split_once('\n').map(|(_, b)| b.trim()).unwrap_or(""),
            "author": "",
            "url": note.issue.as_ref().and_then(|i| i["url"].as_str()).unwrap_or(""),
            "created": when, "updated": when, "pr": null, "thread": [], "rounds": 0, "working": null,
            "here": false, "error": null, "status": status.name(),
        });
        Self {
            raw,
            status,
            notes: vec![note],
            thread: Vec::new(),
        }
    }

    /// What its fix goes by (fixes.fix_key): issues on two repositories share numbers.
    pub fn key(&self) -> String {
        let v = self.raw.get("key").unwrap_or(&self.raw["number"]);
        match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        }
    }

    pub fn title(&self) -> &str {
        self.raw["title"].as_str().unwrap_or_default()
    }

    pub fn body(&self) -> &str {
        self.raw["body"].as_str().unwrap_or_default()
    }

    pub fn author(&self) -> &str {
        self.raw["author"].as_str().unwrap_or_default()
    }

    pub fn url(&self) -> &str {
        self.raw["url"].as_str().unwrap_or_default()
    }

    pub fn created(&self) -> f64 {
        self.raw["created"].as_f64().unwrap_or(0.0)
    }

    pub fn updated(&self) -> f64 {
        self.raw["updated"].as_f64().unwrap_or(0.0)
    }

    pub fn here(&self) -> bool {
        self.raw["here"].as_bool().unwrap_or(false)
    }

    pub fn error(&self) -> Option<&str> {
        self.raw["error"].as_str().filter(|e| !e.is_empty())
    }

    pub fn pr_number(&self) -> Option<i64> {
        self.raw["pr"]["number"].as_i64()
    }

    pub fn pr_url(&self) -> &str {
        self.raw["pr"]["url"].as_str().unwrap_or_default()
    }

    /// The machine a round runs on: Some("") if it runs on one not known.
    pub fn working_on(&self) -> Option<String> {
        let w = &self.raw["working"];
        w.is_object().then(|| str_of(&w["machine"]))
    }

    /// Captures of the notes here.
    pub fn captures(&self) -> usize {
        self.notes.iter().map(|n| n.captures).sum()
    }

    /// Where its issue is on GitHub (fixes.github_location): Baude#12, BaudeInternal#3; "" for a note not filed.
    pub fn location(&self) -> String {
        let (location, number) = if self.raw["number"].is_i64() || self.raw["number"].is_u64() {
            (
                self.raw["issue_location"].as_str().map(str::to_owned),
                self.raw["number"].as_i64(),
            )
        } else {
            let filed = self.notes.iter().find_map(|n| n.issue.as_ref());
            (
                filed.and_then(|f| f["repo"].as_str()).map(str::to_owned),
                filed.and_then(|f| f["number"].as_i64()),
            )
        };
        match (location, number) {
            (Some(l), Some(n)) if !l.is_empty() => {
                format!("{}#{n}", l.rsplit('/').next().unwrap_or(&l))
            }
            _ => String::new(),
        }
    }

    /// Its open PR is this repository's fix/<key>, so a round can go on from it (fixes.ours).
    pub fn ours(&self) -> bool {
        let pr = &self.raw["pr"];
        pr.is_object()
            && pr["state"].as_str() == Some("OPEN")
            && pr["head"].as_str() == Some(&format!("fix/{}", self.key()))
            && !pr["cross"].as_bool().unwrap_or(false)
    }

    /// The row's dimmed line, before its age and after it: "<Repo>#N · " and " · N captures".
    pub fn row_line(&self) -> (String, String) {
        let location = self.location();
        let before = if location.is_empty() {
            String::new()
        } else {
            format!("{location} · ")
        };
        let captures = self.captures();
        let after = if captures > 0 {
            say("fixes.captures", &[("n", captures.into())])
        } else {
            String::new()
        };
        (before, after)
    }

    /// The detail's dimmed line before its time: "<Repo>#N · from <author> · ".
    pub fn detail_line(&self) -> String {
        let mut parts = Vec::new();
        let location = self.location();
        if !location.is_empty() {
            parts.push(location);
        }
        if !self.author().is_empty() {
            parts.push(say("common.from_who", &[("author", self.author().into())]));
        }
        parts.iter().map(|p| format!("{p} · ")).collect()
    }

    fn sort_key(&self) -> (usize, i64) {
        (self.status.rank(), -(self.updated() * 1000.0) as i64)
    }
}

/// What a note shows on its card (fixview.note_card), if anything: a note with no resolution and no captures has none.
pub fn note_has_card(note: &Note) -> bool {
    note.resolution.is_some() || note.captures > 0
}

/// "Resolved <date time>" for a note's card.
pub fn resolved_heading(note: &Note) -> String {
    say(
        "fixes.resolved_at",
        &[(
            "when",
            when::format(note.resolved_at.unwrap_or(0.0), "%Y-%m-%d %H:%M").into(),
        )],
    )
}

/// Images left as links: a web one would be fetched (telling its host who's reading), a file drawn on the word of
/// whoever wrote the issue (fixview.said).
pub fn said(text: &str) -> String {
    Regex::new(r"!(\[[^\]]*\]\()")
        .unwrap()
        .replace_all(text, "$1")
        .into_owned()
}

/// All the feedback in the order it's listed (fixview.with_notes): the issues, each with the notes here filed as it,
/// and the other notes as items of their own.
pub fn with_notes(issues: &[Value], notes: Vec<Note>, repo: Option<&str>) -> Vec<Item> {
    let mut items: Vec<Item> = issues.iter().cloned().map(Item::issue).collect();
    for note in notes {
        let at = note.issue.as_ref().and_then(|filed| {
            let place = filed["repo"].as_str().or(repo);
            let number = filed["number"].as_i64();
            items.iter().position(|i| {
                i.raw["issue_location"].as_str().or(repo) == place
                    && i.raw["number"].as_i64().is_some()
                    && i.raw["number"].as_i64() == number
            })
        });
        match at {
            Some(at) => items[at].notes.push(note),
            None => items.push(Item::of_note(note)),
        }
    }
    items.sort_by_key(Item::sort_key);
    items
}

/// What the feedback was read from, as the foot says it: each repository by name.
pub fn read_from(locations: &[String], repo: Option<&str>) -> String {
    let names: Vec<&str> = if locations.is_empty() {
        repo.into_iter().collect()
    } else {
        locations.iter().map(String::as_str).collect()
    };
    names
        .iter()
        .map(|r| r.rsplit('/').next().unwrap_or(r))
        .collect::<Vec<_>>()
        .join(", ")
}

/// What was read last time (fixes.last_list): {items, can_write, repo, read, locations}.
pub fn last_list() -> Option<Value> {
    let path = fixes_home()?.join("issues.json");
    let v: Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    v["items"].is_array().then_some(v)
}

// ---- the host's fixes op

/// What a list read said.
#[derive(Clone, Debug, Default)]
pub struct Read {
    /// None: GitHub isn't connected there.
    pub repo: Option<String>,
    /// None: couldn't be read (error says why).
    pub items: Option<Vec<Value>>,
    pub can_write: bool,
    pub locations: Vec<String>,
    pub error: Option<String>,
}

/// One request to a host and its one answer, raw, waited for at most this long: Err with the host's error, or why
/// there was no answer.
pub async fn ask(client: &Client, request: Value, wait: Duration) -> Result<Value, String> {
    let answer = tokio::time::timeout(wait, async {
        let mut replies = client.request(request).await.map_err(map_err)?;
        replies.recv().await.map_err(map_err)
    })
    .await
    .map_err(|_| Error::Timeout.to_string())??;
    match answer["op"].as_str() {
        Some("error") => Err(answer["error"].as_str().unwrap_or("unexpected host reply").to_owned()),
        _ => Ok(answer),
    }
}

/// How long a list read can take (gh asks GitHub for each repository), and something done (a merge, a round started).
const LIST_WAIT: Duration = Duration::from_secs(120);
const ACT_WAIT: Duration = Duration::from_secs(600);

/// The feedback read through a host's gh.
pub async fn list(client: &Client) -> Read {
    match ask(client, json!({"op": "fixes", "what": "list"}), LIST_WAIT).await {
        Ok(reply) => {
            let repo = reply["repo"].as_str().map(str::to_owned);
            match reply["error"].as_str() {
                Some(error) => Read {
                    repo,
                    error: Some(error.to_owned()),
                    ..Default::default()
                },
                None => Read {
                    items: Some(reply["items"].as_array().cloned().unwrap_or_default()),
                    can_write: reply["can_write"].as_bool().unwrap_or(false),
                    locations: reply["locations"]
                        .as_array()
                        .map(|l| l.iter().filter_map(|s| s.as_str().map(str::to_owned)).collect())
                        .unwrap_or_default(),
                    repo,
                    error: None,
                },
            }
        }
        Err(error) => Read {
            // (no answer at all: GitHub's not to be read from here, the last read kept)
            repo: None,
            error: Some(error),
            ..Default::default()
        },
    }
}

/// Something done to an issue (merge, discard, reopen, reply, fix, stop), on the host: Err with what went wrong.
pub async fn act(client: &Client, what: &str, item: &Item, text: Option<&str>) -> Result<(), String> {
    let mut asked = json!({"op": "fixes", "what": what, "item": item.raw});
    if let Some(text) = text {
        asked["text"] = Value::String(text.to_owned());
    }
    let reply = ask(client, asked, ACT_WAIT).await?;
    match reply["error"].as_str() {
        Some(error) => Err(error.to_owned()),
        None => Ok(()),
    }
}

/// A fix's image (a round's shot path), as PNG bytes.
pub async fn shot(client: &Client, path: &str) -> Option<Vec<u8>> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let reply = ask(client, json!({"op": "fixes", "what": "shot", "path": path}), LIST_WAIT)
        .await
        .ok()?;
    STANDARD.decode(reply["data"].as_str()?).ok()
}

/// This machine's host process, whose gh reads the feedback (as the Python app's fixes.py does here), if connected.
pub fn here(network: &crate::network::Network) -> Option<Client> {
    network.read(|app| app.hosts.here_alive().and_then(|r| r.client.clone()))
}

/// An image read from a file here (a note's capture).
pub fn read_file(path: &Path) -> Option<Vec<u8>> {
    fs::read(path).ok().filter(|b| !b.is_empty())
}

pub fn map_err(error: Error) -> String {
    error.to_string()
}

// ---- the page

/// What a restart keeps of the page: the selection, Ongoing or All, what's typed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    pub selected: Option<String>,
    pub all: bool,
    pub reply: String,
}

impl Kept {
    fn path() -> Option<PathBuf> {
        etcetera::choose_base_strategy()
            .ok()
            .map(|s| s.state_dir().unwrap_or_else(|| s.data_dir()).join("baude/feedback-page.json"))
    }

    pub fn load() -> Self {
        Self::path()
            .and_then(|p| fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        if let Some(path) = Self::path() {
            if let Some(dir) = path.parent() {
                let _ = fs::create_dir_all(dir);
            }
            if let Ok(bytes) = serde_json::to_vec(self) {
                let _ = fs::write(path, bytes);
            }
        }
    }
}

/// The foot under the list.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Foot {
    #[default]
    Nothing,
    /// "<repos> · read " then how long ago (as the last read's, while it reads afresh).
    ReadAgo { prefix: String, at: f64 },
    /// "<repos> · read HH:MM".
    Read(String),
    OnlySavedHere,
    /// "Couldn't read it just now: <first line>", the whole error in its tooltip.
    Failed { text: String, tip: String },
}

/// The right side, when there's nothing to show.
#[derive(Clone, Debug, PartialEq)]
pub struct StatusPage {
    pub title: String,
    pub text: String,
}

/// What the bar under the detail shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bar {
    pub shown: bool,
    pub hint: String,
    pub replies: bool,
    pub send_enabled: bool,
    pub fix: bool,
    pub merge: bool,
    pub discard: bool,
    pub reopen: bool,
    pub stop: bool,
    /// Buttons greyed and the spinner turning: something's running.
    pub busy: bool,
    pub merge_tip: String,
    pub fix_tip: String,
}

/// The page's state (fixview.FixesPage), drawn the same by both frontends.
#[derive(Debug, Default)]
pub struct FeedbackPage {
    pub repo: Option<String>,
    pub issues: Vec<Value>,
    pub items: Vec<Item>,
    pub can_write: bool,
    pub selected: Option<String>,
    pub show_all: bool,
    pub reply: String,
    /// A read is on its way.
    pub loading: bool,
    /// Something done is on its way.
    pub busy: bool,
    /// Read at least once since it was made (or what was read last time shown).
    pub read: bool,
    pub read_once: bool,
    pub foot: Foot,
    pub status: Option<StatusPage>,
    /// An issue asked for, not read yet: its key, and its page on GitHub.
    pub wanted: Option<(String, String)>,
}

impl FeedbackPage {
    pub fn new() -> Self {
        let kept = Kept::load();
        Self {
            selected: kept.selected,
            show_all: kept.all,
            reply: kept.reply,
            ..Self::default()
        }
    }

    pub fn kept(&self) -> Kept {
        Kept {
            selected: self.selected.clone(),
            all: self.show_all,
            reply: self.reply.clone(),
        }
    }

    /// The list's placeholder: loading until the first read.
    pub fn placeholder(&self) -> String {
        say(
            if self.read_once {
                "fixes.nothing_ongoing"
            } else {
                "fixes.loading"
            },
            &[],
        )
    }

    /// Opened, nothing read yet: what was read last time and the notes saved here, as it reads again.
    pub fn show_last_read(&mut self) {
        if self.read || !self.items.is_empty() {
            return;
        }
        let last = last_list().unwrap_or(Value::Null);
        self.repo = last["repo"].as_str().map(str::to_owned);
        self.can_write = last["can_write"].as_bool().unwrap_or(false);
        self.issues = last["items"].as_array().cloned().unwrap_or_default();
        for issue in &mut self.issues {
            if issue.get("issue_location").is_none()
                && let (Some(map), Some(repo)) = (issue.as_object_mut(), &self.repo)
            {
                map.insert("issue_location".into(), Value::String(repo.clone()));
            }
        }
        self.items = with_notes(&self.issues, notes(), self.repo.as_deref());
        if let Some(at) = last["read"].as_f64() {
            let locations: Vec<String> = last["locations"]
                .as_array()
                .map(|l| l.iter().filter_map(|s| s.as_str().map(str::to_owned)).collect())
                .unwrap_or_default();
            let place = read_from(&locations, self.repo.as_deref());
            self.foot = Foot::ReadAgo {
                prefix: say("fixes.read_from", &[("where", place.into())]),
                at,
            };
        }
        self.settle_selection();
    }

    /// What was read taken in (fixview.was_read). Returns a page on GitHub to open, if an issue asked for isn't here.
    pub fn was_read(&mut self, read: Read, notes: Vec<Note>) -> Option<String> {
        self.loading = false;
        self.read = true;
        self.read_once = true;
        self.repo = read.repo.clone();
        if let Some(items) = &read.items {
            self.issues = items.clone();
            self.can_write = read.can_write;
        } else if read.repo.is_none() {
            self.issues.clear();
            self.can_write = false;
        }
        self.items = with_notes(&self.issues, notes, self.repo.as_deref());
        let mut web = None;
        if let Some((key, url)) = self.wanted.take() {
            if self.items.iter().any(|i| i.key() == key) {
                self.select(Some(key));
            } else {
                web = Some(url);
            }
        }
        if self.items.is_empty() && read.items.is_none() {
            self.status = Some(if read.repo.is_none() {
                StatusPage {
                    title: say("fixes.not_connected", &[]),
                    text: say("fixes.not_connected_body", &[]),
                }
            } else {
                StatusPage {
                    title: say("fixes.unreadable", &[]),
                    text: read.error.clone().unwrap_or_default(),
                }
            });
            self.foot = Foot::Nothing;
            self.settle_selection();
            return web;
        }
        self.status = None;
        self.foot = if read.repo.is_none() {
            Foot::OnlySavedHere
        } else if let Some(error) = &read.error {
            Foot::Failed {
                text: say(
                    "fixes.read_failed",
                    &[("why", error.lines().next().unwrap_or("").into())],
                ),
                tip: error.clone(),
            }
        } else {
            Foot::Read(say(
                "fixes.read_from_at",
                &[
                    ("where", read_from(&read.locations, self.repo.as_deref()).into()),
                    ("time", when::clock_now().into()),
                ],
            ))
        };
        self.settle_selection();
        web
    }

    /// The notes as they are now, with the issues as last read (nothing asked of GitHub).
    pub fn notes_changed(&mut self, notes: Vec<Note>) {
        self.items = with_notes(&self.issues, notes, self.repo.as_deref());
        if !self.items.is_empty() {
            self.status = None;
        }
        self.settle_selection();
    }

    /// What's listed: what's ongoing (or all), and the one selected even if it's finished since.
    pub fn listed(&self) -> Vec<&Item> {
        self.items
            .iter()
            .filter(|i| {
                self.show_all || i.status.ongoing() || Some(i.key()) == self.selected
            })
            .collect()
    }

    /// With nothing selected (or what was selected gone), the first.
    pub fn settle_selection(&mut self) {
        let listed = self.listed();
        let keep = self
            .selected
            .as_ref()
            .filter(|s| listed.iter().any(|i| &i.key() == *s))
            .cloned();
        let first = listed.first().map(|i| i.key());
        let next = keep.or(first);
        if next != self.selected {
            self.select(next);
        }
    }

    pub fn current(&self) -> Option<&Item> {
        let selected = self.selected.as_ref()?;
        self.items.iter().find(|i| &i.key() == selected)
    }

    /// One selected: what was typed was about the other one.
    pub fn select(&mut self, key: Option<String>) {
        if key != self.selected {
            self.reply.clear();
        }
        self.selected = key;
    }

    pub fn set_show_all(&mut self, on: bool) {
        self.show_all = on;
        if !on && self.current().is_some_and(|i| !i.status.ongoing()) {
            self.selected = None;
        }
        self.settle_selection();
    }

    /// An issue named elsewhere selected as soon as it's read; Some(true) if it's here now, else it waits for the
    /// read (wanted), its page opened if it isn't there.
    pub fn show_issue(&mut self, key: String, url: String) -> bool {
        if self.items.iter().any(|i| i.key() == key) {
            self.select(Some(key));
            self.settle_selection();
            return true;
        }
        self.wanted = Some((key, url));
        false
    }

    /// The tab's count: fixes waiting for your review.
    pub fn waiting(&self) -> usize {
        self.items.iter().filter(|i| i.status == Status::Ready).count()
    }

    /// The title, "Feedback" or "Feedback (N)".
    pub fn title(&self) -> String {
        let n = self.waiting();
        if n > 0 {
            say("fixes.tab_waiting", &[("n", n.into())])
        } else {
            say("feedback.title", &[])
        }
    }

    pub fn any_working(&self) -> bool {
        self.items.iter().any(|i| i.status == Status::Working)
    }

    /// The bar under the detail, as it is now.
    pub fn bar(&self) -> Bar {
        let item = self.current();
        let status = item.map(|i| i.status);
        let replies = status == Some(Status::Ready) && self.can_write && item.is_some_and(Item::ours);
        let mut bar = Bar {
            busy: self.busy,
            replies,
            send_enabled: self.can_write && !self.busy && !self.reply.trim().is_empty(),
            fix: self.can_write && status == Some(Status::Open),
            merge: self.can_write && status == Some(Status::Ready),
            discard: self.can_write && status == Some(Status::Ready),
            reopen: self.can_write && status == Some(Status::Rejected),
            stop: self.can_write && status == Some(Status::Working) && item.is_some_and(Item::here),
            hint: item.map(|i| self.hint_for(i)).unwrap_or_default(),
            ..Bar::default()
        };
        if let Some(item) = item {
            if let Some(n) = item.pr_number() {
                bar.merge_tip = say("fixes.merge_tip", &[("number", n.into())]);
            }
            bar.fix_tip = say("fixes.fix_tip", &[("key", item.key().into())]);
        }
        bar.shown = !bar.hint.is_empty()
            || bar.busy
            || bar.replies
            || bar.fix
            || bar.merge
            || bar.discard
            || bar.reopen
            || bar.stop;
        bar
    }

    fn hint_for(&self, item: &Item) -> String {
        match item.status {
            Status::Filed => return say("fixes.filed_unreadable", &[]),
            Status::Working => {
                return match item.working_on() {
                    Some(machine) if !machine.is_empty() => say(
                        "fixes.running_on",
                        &[("issue", item.location().into()), ("machine", machine.into())],
                    ),
                    Some(_) => say("fixes.running_elsewhere", &[("issue", item.location().into())]),
                    None => say(
                        "fixes.draft",
                        &[("number", item.pr_number().unwrap_or(0).into())],
                    ),
                };
            }
            _ => {}
        }
        let open_or_ready = matches!(item.status, Status::Open | Status::Ready);
        if !self.can_write {
            return if open_or_ready {
                say(
                    "fixes.write_access",
                    &[("repo", self.repo.clone().unwrap_or_default().into())],
                )
            } else {
                String::new()
            };
        }
        match item.error() {
            Some(why) if open_or_ready => say("fixes.fix_failed", &[("why", why.into())]),
            _ => String::new(),
        }
    }

    /// The confirmation Merge asks: heading, body.
    pub fn merge_question(&self) -> Option<(String, String)> {
        let item = self.current()?;
        Some((
            say("fixes.merge_heading", &[("issue", item.location().into())]),
            say("fixes.merge_body", &[("number", item.pr_number()?.into())]),
        ))
    }

    pub fn discard_question(&self) -> Option<(String, String)> {
        let item = self.current()?;
        Some((
            say("fixes.discard_heading", &[("issue", item.location().into())]),
            say("fixes.discard_body", &[("number", item.pr_number()?.into())]),
        ))
    }

    /// Whether what's typed can be sent now.
    pub fn can_reply(&self) -> bool {
        !self.reply.trim().is_empty()
            && self.can_write
            && !self.busy
            && self
                .current()
                .is_some_and(|i| i.status == Status::Ready && i.ours())
    }
}

/// An action's error as its toast says it: the first line, 160 characters at most.
pub fn toast_text(error: &str) -> String {
    error.lines().next().unwrap_or("").chars().take(160).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issue(number: i64, status: &str, updated: f64) -> Value {
        json!({"number": number, "issue_location": "nassir90/Baude", "title": format!("Issue {number}"),
               "body": "", "author": "nassir90", "url": "u", "created": 0.0, "updated": updated,
               "status": status, "thread": [], "working": null, "here": false, "error": null, "pr": null})
    }

    fn note(folder: &str, issue: Option<Value>) -> Note {
        Note {
            folder: folder.into(),
            when: "2026-10-20 14:20".into(),
            text: "The sessions sidebar jumps\n\nIt scrolls.".into(),
            chat: String::new(),
            cwd: String::new(),
            resolution: None,
            resolved_at: None,
            issue,
            captures: 1,
        }
    }

    #[test]
    fn lists_ongoing_in_order_and_notes_with_their_issue() {
        let issues = vec![
            issue(9, "open", 10.0),
            issue(12, "ready", 5.0),
            issue(8, "merged", 50.0),
            issue(10, "open", 20.0),
        ];
        let notes = vec![
            note("/n/a", None),
            note("/n/b", Some(json!({"url": "x", "number": 12, "repo": "nassir90/Baude"}))),
        ];
        let items = with_notes(&issues, notes, Some("nassir90/Baude"));
        let keys: Vec<String> = items.iter().map(Item::key).collect();
        assert_eq!(keys, ["12", "10", "9", "/n/a", "8"]);
        assert_eq!(items[0].notes.len(), 1);
        assert_eq!(items[0].row_line(), ("Baude#12 · ".into(), " · 1 capture".into()));
        assert_eq!(items[3].status, Status::Saved);
        assert_eq!(items[3].location(), "");
        assert_eq!(items[3].title(), "The sessions sidebar jumps");
    }

    #[test]
    fn keeps_a_finished_selection_listed_until_ongoing_is_asked_for() {
        let mut page = FeedbackPage::default();
        page.issues = vec![issue(12, "ready", 5.0), issue(8, "merged", 50.0)];
        page.notes_changed(Vec::new());
        assert_eq!(page.selected.as_deref(), Some("12"));
        page.set_show_all(true);
        page.select(Some("8".into()));
        page.show_all = false;
        assert_eq!(page.listed().len(), 2);
        page.set_show_all(false);
        assert_eq!(page.selected.as_deref(), Some("12"));
    }

    #[test]
    fn the_bar_follows_the_status_and_write_access() {
        let mut page = FeedbackPage::default();
        let mut ready = issue(12, "ready", 5.0);
        ready["pr"] = json!({"number": 41, "url": "p", "state": "OPEN", "head": "fix/12", "sha": "s", "cross": false});
        page.issues = vec![ready, issue(10, "open", 1.0)];
        page.repo = Some("nassir90/Baude".into());
        page.can_write = true;
        page.notes_changed(Vec::new());
        let bar = page.bar();
        assert!(bar.replies && bar.merge && bar.discard && !bar.fix && bar.shown);
        assert_eq!(bar.merge_tip, "Merge PR #41: every running Baude and Record updates to it");
        page.can_write = false;
        let bar = page.bar();
        assert!(!bar.merge && !bar.replies);
        assert_eq!(bar.hint, "Only people with write access to nassir90/Baude can fix or merge.");
    }

    #[test]
    fn says_why_nothing_is_listed() {
        let mut page = FeedbackPage::default();
        page.was_read(Read::default(), Vec::new());
        assert_eq!(page.status.as_ref().unwrap().title, "GitHub isn't connected");
        page.was_read(
            Read {
                repo: None,
                items: None,
                ..Default::default()
            },
            vec![note("/n/a", None)],
        );
        assert!(page.status.is_none());
        assert_eq!(page.foot, Foot::OnlySavedHere);
    }

    #[test]
    fn reads_notes_from_disk() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("20261020-142000");
        fs::create_dir_all(&folder).unwrap();
        fs::write(
            folder.join("feedback.md"),
            "# Feedback 2026-10-20 14:20\n\nThe sidebar jumps\n\nIt scrolls.\n\n## Context\n\n- session: s1 (Runner)\n- folder: /tmp\n",
        )
        .unwrap();
        fs::write(folder.join("capture-1.png"), b"x").unwrap();
        let notes = notes_in(dir.path());
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].when, "2026-10-20 14:20");
        assert_eq!(notes[0].text, "The sidebar jumps\n\nIt scrolls.");
        assert_eq!(notes[0].chat, "Runner");
        assert_eq!(notes[0].captures, 1);
    }

    #[test]
    fn follows_the_notes_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let _watch = NotesWatch::start_in(dir.path(), move || {
            let _ = tx.send(());
        })
        .unwrap();
        std::thread::sleep(Duration::from_millis(100));
        fs::create_dir_all(dir.path().join("n1")).unwrap();
        fs::write(dir.path().join("n1/feedback.md"), "# Feedback\n\nhi").unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(3)).is_ok());
    }
}
