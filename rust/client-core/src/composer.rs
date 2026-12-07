//! The composer: the box a message is written in, at the foot of the chat (composerview.Composer, windowproc's keys
//! and sending, windowdrafts' drafts and queue, chatinput's completers and attachments). The frontends draw it; what
//! it does is here, once:
//!
//! - `text`: its markdown shown as typed, and the edits its keys make;
//! - `slash` and `mentions`: the / and @ lists;
//! - `attach`: what's attached;
//! - `draft`: a host's chat's draft kept on its host, the same on every head;
//! - `queue`: messages written while the agent works;
//! - `Drafts`: each chat's draft (text, caret, attachments, queue) kept here while another is open, over a restart;
//! - `route`: what Enter does with what's written.

#[cfg(not(target_arch = "wasm32"))]
pub mod attach;
#[cfg(not(target_arch = "wasm32"))]
pub mod boxed;
#[cfg(not(target_arch = "wasm32"))]
pub mod draft;
#[cfg(not(target_arch = "wasm32"))]
pub mod mentions;
#[cfg(not(target_arch = "wasm32"))]
pub mod queue;
#[cfg(not(target_arch = "wasm32"))]
pub mod slash;
#[cfg(not(target_arch = "wasm32"))]
pub mod text;

#[cfg(not(target_arch = "wasm32"))]
pub use desktop_composer::*;

#[cfg(not(target_arch = "wasm32"))]
mod desktop_composer {
    use std::{collections::VecDeque, path::PathBuf};

    use super::{attach, queue, slash, text};
    use crate::copy::say;
    use attach::Attachment;
    use queue::Queued;

/// Drafts kept at most; the longest left go first (WindowDrafts.MAX_DRAFTS).
pub const MAX_DRAFTS: usize = 200;
/// The box's least height is a button's with this inset above and below (schema/tokens composer.*).
pub const PAD: i32 = 10;
/// Past this the box scrolls (about nine lines).
pub const MOST_HEIGHT: i32 = 220;

/// Whether Enter with these modifiers sends what's written (composerview.sends): Ctrl+Enter, ⌘Enter on a Mac too.
pub fn sends(ctrl: bool, meta: bool) -> bool {
    ctrl || cfg!(target_os = "macos") && meta
}

/// The send button's tooltip when idle: "Send (Ctrl+Enter)", "New line: Enter", "@: a chat, a file, a pull request…".
pub fn send_tip() -> String {
    let key = say(
        if cfg!(target_os = "macos") {
            "composer.send_key_mac"
        } else {
            "composer.send_key"
        },
        &[],
    );
    format!(
        "{}\n@: a chat, a file, a pull request…",
        say("composer.send", &[("key", key.into())])
    )
}

/// What Enter (or Send) does with what's written (WindowProc.send_box).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    /// Nothing to send, or sending's gated.
    Nothing,
    /// The turn stopped (Send while it works with nothing written).
    Interrupt,
    /// Queued under the conversation (written mid-turn, or the chat's subscription is out).
    Queue,
    /// A fresh session on the chat's host (/new, /clear).
    New,
    /// The conversation moved to another folder (/cd).
    Cd(String),
    /// A side question (/btw), even mid-turn.
    Btw(String),
    /// claude auth login, with its options.
    Login(Vec<String>),
    Logout,
    /// Sent to the chat: its markdown.
    Send(String),
}

/// What decides Enter's route.
#[derive(Clone, Copy, Debug, Default)]
pub struct Situation {
    /// A turn is running.
    pub busy: bool,
    /// Something keeps what's written from being sent (the context exhausted, a host gone or its connection dropped).
    pub gated: bool,
    /// The chat's subscription is disabled or exhausted: what's written is queued on its host.
    pub subscription_out: bool,
    /// Something is attached.
    pub attached: bool,
}

/// typed: the box's markdown (to_markdown's), trimmed.
pub fn route(typed: &str, s: Situation) -> Route {
    let typed = typed.trim();
    let some = !typed.is_empty() || s.attached;
    let folder_or_new = matches!(typed, "/clear" | "/new" | "/cd") || typed.starts_with("/cd ");
    if s.gated && !s.busy && !slash::always_goes(typed) {
        return Route::Nothing;
    }
    if typed == "/btw" || typed.starts_with("/btw ") {
        let question = typed[4..].trim();
        return if question.is_empty() {
            Route::Nothing
        } else {
            Route::Btw(question.to_owned())
        };
    }
    if typed == "/logout" {
        return Route::Logout;
    }
    if typed == "/login" || typed.starts_with("/login ") {
        return Route::Login(typed[6..].split_whitespace().map(str::to_owned).collect());
    }
    if !s.busy && some && !typed.starts_with('/') && s.subscription_out {
        return Route::Queue;
    }
    if s.busy {
        return if some && !folder_or_new {
            Route::Queue
        } else {
            Route::Interrupt
        };
    }
    if !some {
        return Route::Nothing;
    }
    match typed {
        "/clear" | "/new" => Route::New,
        "/cd" => Route::Cd("~".into()),
        _ if typed.starts_with("/cd ") => Route::Cd(typed[4..].trim().to_owned()),
        _ => Route::Send(typed.to_owned()),
    }
}

/// One chat's draft kept while another is open (WindowDrafts.DRAFTS): what's written, the caret, what's attached,
/// whether its host hadn't taken it (dirty) and from what, and its queue.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Kept {
    pub text: String,
    pub caret: Option<(usize, usize)>,
    pub atts: Vec<Attachment>,
    pub dirty: bool,
    pub epoch: i64,
    pub base: String,
    #[serde(default)]
    pub queue: Vec<Queued>,
    #[serde(default)]
    pub upto: Option<String>,
}

impl Kept {
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.atts.is_empty() && self.queue.is_empty()
    }
}

/// Two drafts for one chat as one (WindowDrafts.join_drafts): first's text, then then's (the same text once: one that
/// has the other's already is the two), what's attached to either, both queues.
pub fn join(first: Kept, then: Kept) -> Kept {
    let (a, b) = (first.text.trim(), then.text.trim());
    let (text, caret) = if a.is_empty() || b.contains(a) {
        (then.text.clone(), then.caret)
    } else if b.is_empty() || a.contains(b) {
        (first.text.clone(), first.caret)
    } else {
        let n = text::chars(&first.text) + 2;
        (
            format!("{}\n\n{}", first.text, then.text),
            Some(then.caret.map_or(
                (n + text::chars(&then.text), n + text::chars(&then.text)),
                |(x, y)| (x + n, y + n),
            )),
        )
    };
    let mut atts = first.atts.clone();
    atts.extend(
        then.atts
            .iter()
            .filter(|a| !first.atts.contains(a))
            .cloned(),
    );
    let mut queue = first.queue;
    queue.extend(then.queue);
    Kept {
        text,
        caret,
        atts,
        dirty: first.dirty || then.dirty,
        epoch: then.epoch,
        base: then.base,
        queue,
        upto: then.upto.or(first.upto),
    }
}

/// Every chat's kept draft, by its key: its session's id, or "" for the one new chat's (every new chat opens with it).
#[derive(Default)]
pub struct Drafts {
    kept: VecDeque<(String, Kept)>,
    path: Option<PathBuf>,
}

impl Drafts {
    /// Where the Rust desktop keeps them over a restart: its state folder's drafts.json.
    pub fn default_path() -> Option<PathBuf> {
        use etcetera::BaseStrategy;
        let base = etcetera::choose_base_strategy().ok()?;
        Some(
            base.state_dir()
                .unwrap_or_else(|| base.data_dir())
                .join("baude/drafts.json"),
        )
    }

    /// Those kept at path, as the last run left them.
    pub fn load(path: Option<PathBuf>) -> Self {
        let kept = path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|bytes| serde_json::from_slice::<Vec<(String, Kept)>>(&bytes).ok())
            .unwrap_or_default();
        Self {
            kept: kept.into(),
            path,
        }
    }

    /// Written to its file (as the app quits or restarts).
    pub fn save(&self) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec(&self.kept)?)?;
        std::fs::rename(tmp, path)
    }

    pub fn entries(&self) -> impl Iterator<Item = (&str, &Kept)> {
        self.kept.iter().map(|(k, d)| (k.as_str(), d))
    }

    pub fn get(&self, key: &str) -> Option<&Kept> {
        self.kept.iter().find(|(k, _)| k == key).map(|(_, d)| d)
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut Kept> {
        self.kept.iter_mut().find(|(k, _)| k == key).map(|(_, d)| d)
    }

    /// The box's draft kept as key's (keep_draft), joined with one kept there already; an empty one keeps nothing.
    pub fn keep(&mut self, key: &str, mut draft: Kept, hosts: bool) {
        if draft.is_empty() {
            return;
        }
        if let Some(mut other) = self.take(key) {
            // (another copy of what its host had: older than this box's, which went on from it)
            if hosts && !other.dirty {
                other.text.clear();
            }
            let (epoch, base, dirty) =
                (draft.epoch, draft.base.clone(), draft.dirty || other.dirty);
            draft = join(other, draft);
            draft.epoch = epoch;
            draft.base = base;
            draft.dirty = dirty;
        }
        self.kept.push_back((key.to_owned(), draft));
        while self.kept.len() > MAX_DRAFTS {
            self.kept.pop_front();
        }
    }

    /// The chat just opened: its kept draft, taken.
    pub fn take(&mut self, key: &str) -> Option<Kept> {
        let at = self.kept.iter().position(|(k, _)| k == key)?;
        self.kept.remove(at).map(|(_, d)| d)
    }

    /// A chat deleted or trashed: its draft gone with it.
    pub fn forget(&mut self, key: &str) {
        self.kept.retain(|(k, _)| k != key);
    }

    /// The keys of the chats left with something queued (sent as their turns end: send_left_queues).
    pub fn queued(&self) -> Vec<String> {
        self.kept
            .iter()
            .filter(|(_, d)| !d.queue.is_empty())
            .map(|(k, _)| k.clone())
            .collect()
    }

    /// A left chat's turn over: its queue, up to the one whose ↑ stopped it, taken to send (left_turn_ended).
    pub fn take_queue(&mut self, key: &str) -> Vec<Queued> {
        let Some(d) = self.get_mut(key) else {
            return vec![];
        };
        let n = d
            .upto
            .take()
            .and_then(|u| d.queue.iter().position(|t| t.id == u))
            .map_or(d.queue.len(), |at| at + 1);
        let due: Vec<Queued> = d.queue.drain(..n).collect();
        if d.is_empty() {
            self.forget(key);
        }
        due
    }

    /// One sent from a left chat's queue that its host didn't take: back at its queue's front, by the same id.
    pub fn put_back(&mut self, key: &str, turn: Queued) {
        if self.get(key).is_none() {
            self.kept.push_back((key.to_owned(), Kept::default()));
        }
        self.get_mut(key).unwrap().queue.insert(0, turn);
    }
}

/// The composer's calls to a chat's host. Each gives the host's one reply as it came, a refusal too (its error's code
/// is what a draft's save and a queue's add read).
impl crate::connection::Client {
    /// A request's one reply, whatever it is.
    pub async fn reply(
        &self,
        message: serde_json::Value,
    ) -> Result<serde_json::Value, crate::connection::Error> {
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            self.request(message).await?.recv().await
        })
        .await
        .map_err(|_| crate::connection::Error::Timeout)?
    }

    /// What's written sent to a chat as a user message by its uuid (said: a queued message's own, so its host takes it
    /// once), its attachments as content blocks.
    pub async fn send_message(
        &self,
        session: &str,
        text: &str,
        atts: &[Attachment],
        said: &str,
    ) -> Result<serde_json::Value, crate::connection::Error> {
        self.reply(
            serde_json::json!({"op": "input", "session": session, "msg": {
            "type": "user", "uuid": said,
            "message": {"role": "user", "content": attach::user_content(text, atts)}}}),
        )
        .await
    }

    /// A chat's queue changed on its host (queue op: add, drop, upto).
    pub async fn queue_op(
        &self,
        session: &str,
        op: serde_json::Value,
    ) -> Result<serde_json::Value, crate::connection::Error> {
        let mut message = serde_json::json!({"op": "queue", "session": session});
        if let Some(fields) = op.as_object() {
            for (k, v) in fields {
                message[k] = v.clone();
            }
        }
        self.reply(message).await
    }

    /// The @ list's items for a folder on the host (catalogue): files, pull requests, chats' refs; busy while it's
    /// still finding them.
    pub async fn catalogue(
        &self,
        cwd: &str,
        wait: bool,
    ) -> Result<serde_json::Value, crate::connection::Error> {
        self.reply(serde_json::json!({"op": "catalogue", "cwd": cwd, "wait": wait}))
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(busy: bool) -> Situation {
        Situation {
            busy,
            ..Situation::default()
        }
    }

    #[test]
    fn enter_routes() {
        assert_eq!(route("hi", s(false)), Route::Send("hi".into()));
        assert_eq!(route("hi", s(true)), Route::Queue);
        assert_eq!(route("", s(true)), Route::Interrupt);
        assert_eq!(route("/new", s(true)), Route::Interrupt);
        assert_eq!(route("/clear", s(false)), Route::New);
        assert_eq!(route("/cd ~/x", s(false)), Route::Cd("~/x".into()));
        assert_eq!(route("/btw why?", s(true)), Route::Btw("why?".into()));
        assert_eq!(
            route("/login --sso", s(false)),
            Route::Login(vec!["--sso".into()])
        );
        let gated = Situation {
            gated: true,
            ..Situation::default()
        };
        assert_eq!(route("hi", gated), Route::Nothing);
        assert_eq!(route("/clear", gated), Route::New);
        let out = Situation {
            subscription_out: true,
            ..Situation::default()
        };
        assert_eq!(route("hi", out), Route::Queue);
        assert_eq!(route("", s(false)), Route::Nothing);
        assert!(send_tip().contains("New line: Enter"));
    }

    #[test]
    fn drafts_kept_by_chat_joined_and_capped() {
        let mut drafts = Drafts::default();
        let kept = |t: &str| Kept {
            text: t.into(),
            ..Kept::default()
        };
        drafts.keep("a", kept("one"), false);
        drafts.keep("a", kept("two"), false);
        assert_eq!(drafts.get("a").unwrap().text, "one\n\ntwo");
        drafts.keep("a", kept("one\n\ntwo more"), false);
        assert_eq!(drafts.get("a").unwrap().text, "one\n\ntwo more");
        drafts.keep("b", kept(""), false);
        assert!(drafts.get("b").is_none());
        for n in 0..250 {
            drafts.keep(&n.to_string(), kept("x"), false);
        }
        assert_eq!(drafts.kept.len(), MAX_DRAFTS);
        assert!(drafts.get("a").is_none());
        assert_eq!(drafts.take("249").unwrap().text, "x");
    }

    #[test]
    fn a_left_chats_queue_goes_once() {
        let mut drafts = Drafts::default();
        let mut q = queue::Queue::default();
        q.add("later", vec![], false);
        drafts.keep(
            "c",
            Kept {
                queue: q.turns.clone(),
                ..Kept::default()
            },
            false,
        );
        assert_eq!(drafts.queued(), ["c"]);
        let due = drafts.take_queue("c");
        assert_eq!(due.len(), 1);
        assert!(drafts.get("c").is_none());
        drafts.put_back("c", due[0].clone());
        assert_eq!(drafts.queued(), ["c"]);
    }
}

/// /logout on this machine (windowremote.sign_out): claude auth logout run, what it said as the chat's note.
pub async fn sign_out() -> String {
    let claude = std::env::var("BAUDE_CLAUDE").unwrap_or_else(|_| "claude".into());
    let run = tokio::time::timeout(
        std::time::Duration::from_secs(60),
        tokio::process::Command::new(claude)
            .args(["auth", "logout"])
            .stdin(std::process::Stdio::null())
            .output(),
    )
    .await;
    match run {
        Ok(Ok(out)) if out.status.success() => say("chat_notes.signed_out", &[]),
        Ok(Ok(out)) => {
            let said = String::from_utf8_lossy(&out.stderr).to_string()
                + &String::from_utf8_lossy(&out.stdout);
            let why = said
                .lines()
                .rfind(|l| !l.trim().is_empty())
                .map_or_else(|| out.status.code().unwrap_or(1).to_string(), str::to_owned);
            say("chat_notes.sign_out_failed", &[("why", why.into())])
        }
        Ok(Err(e)) => say(
            "chat_notes.sign_out_failed",
            &[("why", e.to_string().into())],
        ),
        Err(_) => say("chat_notes.sign_out_failed", &[("why", "timed out".into())]),
    }
}

/// The composer's scenes for the shots, the same in every frontend and the Python app's (tests/rust_shots_composer.py).
pub mod scenes {
    pub const TYPED: &str = "# Plan\n**Bold** and *italic* with `code`\n- first\n- second\n> a quote\n```\nfn main() {}\n```\nlast line";
    pub const QUEUED: &str = "Then run the tests and tell me what failed.";
    /// Attached from the chat's folder.
    pub const FILES: [&str; 2] = ["notes.txt", "shot.png"];
}

/// A new id for a sent or queued message (a uuid, v4).
pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}
}

/// The edits a message box makes as it's typed in (composerview.py's ComposerMarkdown), as plain text, for every
/// head's box (a chat's, an Inbox ask's, a reply's): Tab and Shift+Tab move list items in or out a level (a bullet
/// two spaces, a number its marker's width) and a code block's lines four spaces; Enter on a list item starts the
/// next one, or ends the list on an empty one. Positions are in characters.
mod plain_edits {
    use std::sync::LazyLock;

    use regex_lite::Regex;

    /// A list item's start: its indent, its marker (a bullet, or a number with . or )), then a space.
    static LIST_ITEM: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(\s*)([-*+•◦]|\d+[.)])\s").expect("a regex"));
    /// A list item, its indent, marker and text (markdownview._ITEM).
    static ITEM: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(\s*)([-*+•◦]|\d+[.)])\s+(.*)$").expect("a regex"));
    static FENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*```").expect("a regex"));

    /// Each line, whether it's inside a code block, and whether it's a fence.
    fn lines(text: &str) -> Vec<(&str, bool, bool)> {
        let mut open = false;
        text.split('\n')
            .map(|line| {
                if FENCE.is_match(line) {
                    open = !open;
                    (line, false, true)
                } else {
                    (line, open, false)
                }
            })
            .collect()
    }

    /// The line a character position is on.
    pub fn line_of(text: &str, at: usize) -> usize {
        text.chars().take(at).filter(|c| *c == '\n').count()
    }

    /// Tab (step 1) or Shift+Tab (-1) on the lines first..=last: each list item in or out a level, each line inside a
    /// code block four spaces; fences and prose left as they are. The new text, or None where no such line was there
    /// (Tab is then left to move the focus).
    pub fn indent(text: &str, first: usize, last: usize, step: i32) -> Option<String> {
        let mut changed = false;
        let mut out = Vec::new();
        for (n, (line, code, fence)) in lines(text).into_iter().enumerate() {
            let item = (!code).then(|| LIST_ITEM.captures(line)).flatten();
            if !(first..=last).contains(&n) || fence || !(code || item.is_some()) {
                out.push(line.to_owned());
                continue;
            }
            let lead = line.len() - line.trim_start_matches([' ', '\t']).len();
            let unit = match &item {
                None => 4,
                Some(c) if "-*+•◦".contains(&c[2]) => 2,
                Some(c) => c[2].chars().count() + 1,
            };
            let width: usize = line[..lead]
                .chars()
                .map(|c| if c == '\t' { 4 } else { 1 })
                .sum();
            let new = if step > 0 {
                width + unit
            } else {
                width.saturating_sub(unit)
            };
            changed |= new != width;
            out.push(format!("{}{}", " ".repeat(new), &line[lead..]));
        }
        changed.then(|| out.join("\n"))
    }

    /// Enter at the caret: on a list item, the next item (its number the next), or, on an empty item, its marker taken
    /// away. The new text and caret, or None where the caret isn't on a list item (a plain new line then).
    pub fn continue_list(text: &str, caret: usize) -> Option<(String, usize)> {
        let byte = text
            .char_indices()
            .nth(caret)
            .map_or(text.len(), |(b, _)| b);
        let line_start = text[..byte].rfind('\n').map_or(0, |i| i + 1);
        let before = &text[line_start..byte];
        if lines(&text[..byte])
            .last()
            .is_some_and(|(_, code, _)| *code)
        {
            return None;
        }
        let item = ITEM.captures(before)?;
        if item[3].trim().is_empty() {
            let kept = format!("{}{}", &text[..line_start], &text[byte..]);
            return Some((kept, text[..line_start].chars().count()));
        }
        let marker = &item[2];
        let next = match marker.chars().next() {
            Some(c) if c.is_ascii_digit() => {
                let (number, end) = marker.split_at(marker.len() - 1);
                format!("{}{end}", number.parse::<u64>().unwrap_or(0) + 1)
            }
            _ => marker.to_owned(),
        };
        let put = format!("\n{}{next} ", &item[1]);
        let caret = caret + put.chars().count();
        Some((format!("{}{put}{}", &text[..byte], &text[byte..]), caret))
    }
}

pub use plain_edits::{continue_list, indent, line_of};
