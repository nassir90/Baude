//! The Inbox's model, shared by both frontends: what's waiting on the person across every host (inboxview.InboxPage's
//! lists, baudelib/inbox.py's asks), how each is named and said, and what's asked of an ask's host. Drawing is the
//! frontends'; everything they both need to decide is here, once.
//!
//! - [`lists`]: the Inbox's sections as the filters leave them: Warnings, the asks (waiting and stopped), Queued,
//!   Dismissed under its days, Pending (permissions, cut short, finished unseen) and Running (with what each is doing
//!   and its Bot's task runs), each chat under the one that started it.
//! - [`gallery`]: Pictures, every picture of the shown asks' latest versions, by day.
//! - the words: [`from_line`], [`asker`], [`tab_title`], [`clock_when`], [`date_group`], [`usage_alert_line`].
//! - the body as an ask's card shows it: [`under_title`], [`struck_first_heading`], [`previewed`], [`numbered`],
//!   [`without_pictures`].
//! - the requests: [`Request`], each the op its host takes (inbox_press, inbox_say, inbox_dismiss, …).

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

use baude_wire::types::{
    InboxAsk, InboxPicture, InboxAskStatus, InboxProposalStatus, InboxVersion, Session, SessionState, TaskField,
    UsageAlert,
};
use jiff::{Timestamp, tz::TimeZone};
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::{
    copy::{Arg, say},
    hosts::Remote,
    models,
    state::{AppState, HostItem},
    toolnames,
};

/// px of an ask's body shown in the Inbox's list before Show more (inboxview.CUT), and what the cut fades over.
pub const CUT: f32 = 160.;
pub const FADE: f32 = 48.;
/// A picture button, at least, this wide; as many to a row as fit, this many at most (desktop).
pub const PICTURE_BUTTON: f32 = 240.;
pub const PICTURE_ROW: usize = 3;
/// A picture button's picture, at most, this many times as tall as it's wide.
pub const PICTURE_TALL: f32 = 1.25;
/// A cut ask's pictures, a taste of them in a row by its Show more: this tall; that many at most (four if portrait).
pub const PREVIEW_TALL: f32 = 88.;
pub const PREVIEWS: usize = 3;
pub const PREVIEWS_PORTRAIT: usize = 4;
pub const PREVIEW_SHAPES: (f32, f32) = (0.6, 1.6);
/// px a heading's in from the cards' edge (where their text, and Pending's rows', start).
pub const HEAD_INSET: f32 = 18.;
/// Running's peeks: fetched again this often, the browser's page this wide, the terminal this high and wide.
pub const PEEK_S: u64 = 3;
pub const PEEK_W: f32 = 96.;
pub const PEEK_H: f32 = 60.;
pub const PEEK_COLS: usize = 28;
/// The Pictures gallery's tiles: this wide at least, this many to a row at most, cropped to 16:10.
pub const GALLERY_TILE: f32 = 240.;
pub const GALLERY_ROW: usize = 4;
/// The accent palette's colours a button may take (schema/tokens accent.*).
pub const COLOURS: [&str; 9] = [
    "blue", "teal", "green", "yellow", "orange", "red", "pink", "purple", "slate",
];

static ANY_IMAGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"!\[([^\]]*)\]\(([^)\s]+)\)").unwrap());
static FIRST_HEADING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^(#{1,6})\s+(.+)$").unwrap());
static UNDER_TITLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*#{1,6}[ \t]+(.+?)[ \t#]*(?:\n|$)\s*").unwrap());

/// An ask with its host, as the Inbox draws it.
#[derive(Clone, Debug)]
pub struct AskItem {
    pub host: String,
    /// What its host's called (Remote.label: its name, else its address).
    pub host_label: String,
    pub alive: bool,
    /// Is its host this machine's?
    pub mine: bool,
    pub ask: InboxAsk,
    /// The asking chat as its host lists it now, if it does.
    pub chat: Option<Session>,
}

impl AskItem {
    pub fn key(&self) -> HostItem {
        HostItem {
            host: self.host.clone(),
            id: self.ask.id.clone(),
        }
    }

    pub fn latest(&self) -> &InboxVersion {
        self.ask.versions.last().expect("an ask has a version")
    }

    pub fn version(&self, n: usize) -> &InboxVersion {
        &self.ask.versions[n.clamp(1, self.ask.versions.len()) - 1]
    }

    pub fn status(&self) -> InboxAskStatus {
        self.ask.status
    }

    /// Its task went away unanswered, or its chat was archived or deleted.
    pub fn stopped(&self) -> bool {
        self.ask.status == InboxAskStatus::Stopped
    }

    /// A task's run's ask (not a chat's own).
    pub fn is_task(&self) -> bool {
        flat(&self.ask.run).is_some()
    }

    /// Raised by a Bot (a task's, or a Bot chat's own): its picture beside it.
    pub fn from_bot(&self) -> bool {
        self.is_task() || flat(&self.ask.bot).is_some()
    }

    /// Can it be answered here now, its version n shown: waiting, the latest shown, its host there.
    pub fn live(&self, shown: usize) -> bool {
        self.ask.status == InboxAskStatus::Waiting && shown == self.ask.versions.len() && self.alive
    }

    /// Does it wait on its person: waiting, and not written back to since its latest version?
    pub fn needs_you(&self) -> bool {
        self.ask.status == InboxAskStatus::Waiting
            && flat(&self.ask.replied).copied() != self.latest().n
    }

    /// Does its box write to whoever asked: a task's Bot always, a chat while it's there?
    pub fn writes_to(&self) -> bool {
        self.is_task() || !self.stopped()
    }

    /// Who an ask's from, as its from line and tab name it: a task's, its task's name; a chat's own, the chat's (its
    /// Bot's name, or its title as its host lists it now, else as it was when it asked).
    pub fn asker(&self) -> String {
        if self.is_task() {
            return flat(&self.ask.task_name).cloned().unwrap_or_default();
        }
        self.chat
            .as_ref()
            .and_then(chat_name)
            .map(str::to_owned)
            .or_else(|| flat(&self.ask.chat).cloned())
            .or_else(|| flat(&self.ask.bot).cloned())
            .unwrap_or_default()
    }

    /// The ask's from line: "Task “<task>” on <host>", or a chat's own "<chat> on <host>" (its face says it's from
    /// them; the host always kept).
    pub fn from_line(&self) -> String {
        let who = if self.is_task() {
            said(
                "inbox_reply.task",
                &[("task", flat(&self.ask.task_name).map_or("", |s| s.as_str()))],
            )
        } else {
            self.asker()
        };
        said("senders.on", &[("who", &who), ("where", &self.host_label)])
    }

    /// What's said at the end of its from line: stopped, or sent to a Bot.
    pub fn state_line(&self) -> Option<String> {
        if self.stopped() {
            Some(say(
                if self.is_task() {
                    "inbox.not_answered"
                } else {
                    "inbox.chat_stopped"
                },
                &[],
            ))
        } else {
            flat(&self.ask.sent_to_name).map(|bot| said("inbox.sent_to", &[("bot", bot)]))
        }
    }

    /// An opened ask's tab's title: its subject, else who asked.
    pub fn tab_title(&self) -> String {
        let title = title_of(self.latest());
        if !title.is_empty() {
            return title;
        }
        let asker = self.asker();
        if asker.is_empty() {
            say("inbox.title", &[])
        } else {
            asker
        }
    }

    /// The Bot the asking chat is (or the task's Bot), for its picture: its chat's id on its host.
    pub fn bot_chat(&self) -> Option<HostItem> {
        self.from_bot().then(|| HostItem {
            host: self.host.clone(),
            id: self.ask.session.clone(),
        })
    }

    /// The name its box's send button says it writes to ("Send to <Bot>").
    pub fn writes_to_name(&self) -> String {
        if self.is_task() {
            flat(&self.ask.bot).cloned().unwrap_or_else(|| self.asker())
        } else {
            self.asker()
        }
    }

    /// Its comments to its latest version (the person's words, the asking chat's replies): the thread under it.
    pub fn comments_since_latest(&self) -> Vec<&baude_wire::types::InboxAskCommentsItem> {
        let since = self.latest().at.as_f64().unwrap_or(0.);
        self.ask
            .comments
            .iter()
            .flatten()
            .filter(|c| c.at.as_f64().unwrap_or(0.) >= since)
            .collect()
    }

    /// Has the person written to it something its model's yet to take (Queued)?
    pub fn queued(&self) -> bool {
        self.ask.comments.iter().flatten().any(|c| c.pending)
    }

    /// The model's answer waiting over the buttons, as the person's to confirm.
    pub fn proposal(&self) -> Option<Proposal> {
        let p = flat(&self.ask.proposal)?;
        let name = if p.name.is_empty() {
            p.model.clone()
        } else {
            p.name.clone()
        };
        Some(match p.status {
            InboxProposalStatus::Answering => {
                Proposal::Answering(said("inbox.model_answering", &[("model", &name)]))
            }
            InboxProposalStatus::Failed => Proposal::Failed(said(
                "inbox.model_failed",
                &[
                    ("model", &name),
                    ("why", flat(&p.text).map_or("", |s| s.as_str())),
                ],
            )),
            _ => {
                let labels: Vec<_> = self
                    .latest()
                    .buttons
                    .iter()
                    .map(|b| b.label.as_str())
                    .collect();
                let button = flat(&p.button).and_then(|i| usize::try_from(*i).ok());
                Proposal::Would {
                    head: said(
                        "inbox.model_would_press",
                        &[
                            ("model", &name),
                            (
                                "button",
                                button.and_then(|i| labels.get(i)).copied().unwrap_or(""),
                            ),
                        ],
                    ),
                    why: flat(&p.text).cloned(),
                    button: button.filter(|i| *i < labels.len()),
                    values: flat(&p.values).cloned().unwrap_or_default(),
                }
            }
        })
    }

    /// Its versions under ⋯ → History, newest first: (n, "v2 · 10:42").
    pub fn history(&self, now: f64, tz: &TimeZone) -> Vec<(usize, String)> {
        (1..=self.ask.versions.len())
            .rev()
            .map(|n| {
                let at = self.ask.versions[n - 1].at.as_f64().unwrap_or(0.);
                (
                    n,
                    said(
                        "inbox.version_at",
                        &[("n", &n.to_string()), ("when", &clock_when(at, now, tz))],
                    ),
                )
            })
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Proposal {
    Answering(String),
    Failed(String),
    Would {
        head: String,
        why: Option<String>,
        button: Option<usize>,
        values: BTreeMap<String, Value>,
    },
}

/// What a chat is called wherever it's named: a Bot, by its name alone; else its title.
pub fn chat_name(chat: &Session) -> Option<&str> {
    flat(&chat.bot)
        .map(|bot| bot.name.as_str())
        .or_else(|| flat(&chat.title).map(String::as_str))
        .filter(|name| !name.is_empty())
}

/// say() with text arguments.
fn said(key: &str, args: &[(&str, &str)]) -> String {
    let args: Vec<(&str, Arg)> = args.iter().map(|(k, v)| (*k, Arg::from(*v))).collect();
    say(key, &args)
}

/// An Option<Option<T>> (a field that may be absent or null) as one Option.
pub fn flat<T>(value: &Option<Option<T>>) -> Option<&T> {
    value.as_ref().and_then(Option::as_ref)
}

/// An ask's title: its own, else its body's first line that says something.
pub fn title_of(version: &InboxVersion) -> String {
    if let Some(title) = flat(&version.title).filter(|t| !t.is_empty()) {
        return title.clone();
    }
    for line in version.body.lines() {
        let line = line.trim().trim_start_matches('#').trim();
        if !line.is_empty() && !line.starts_with("![") && !line.starts_with('|') {
            return line.chars().take(200).collect();
        }
    }
    String::new()
}

/// Its body as shown under its title (a card's): its first heading left out where it says the title again.
pub fn under_title(version: &InboxVersion) -> String {
    let body = &version.body;
    if let Some(m) = UNDER_TITLE.captures(body)
        && m[1].trim() == title_of(version).trim()
    {
        return body[m.get(0).unwrap().end()..].to_owned();
    }
    body.clone()
}

/// A stopped ask's body: its first heading struck through.
pub fn struck_first_heading(text: &str) -> String {
    FIRST_HEADING
        .replace(text, |m: &regex::Captures| {
            format!("{} ~~{}~~", &m[1], m[2].trim())
        })
        .into_owned()
}

/// A version's pictures, as a cut ask previews them: (name, alt) of each in its body, then of its picture buttons', in
/// the order they come, each once, of those it has.
pub fn previewed(version: &InboxVersion) -> Vec<(String, String)> {
    let listed: BTreeSet<_> = version.pictures.iter().map(|p| p.name.as_str()).collect();
    let mut seen = BTreeSet::new();
    ANY_IMAGE
        .captures_iter(&version.body)
        .map(|m| (m[1].to_owned(), m[2].to_owned()))
        .chain(
            version
                .buttons
                .iter()
                .filter_map(|b| flat(&b.picture).map(|p| (b.label.clone(), p.clone()))),
        )
        .filter(|(_, name)| listed.contains(name.as_str()) && seen.insert(name.clone()))
        .map(|(alt, name)| {
            let alt = if alt.is_empty() { name.clone() } else { alt };
            (name, alt)
        })
        .collect()
}

/// {picture: its number} for a version's picture buttons, 1, 2, 3 as they come: what ties a preview to its plain
/// button while the ask's cut.
pub fn numbered(version: &InboxVersion) -> BTreeMap<String, usize> {
    version
        .buttons
        .iter()
        .filter_map(|b| flat(&b.picture))
        .enumerate()
        .map(|(i, p)| (p.clone(), i + 1))
        .collect()
}

/// An ask's Markdown with its pictures taken out (a table's cell of one left empty).
pub fn without_pictures(text: &str, listed: &BTreeSet<&str>) -> String {
    ANY_IMAGE
        .replace_all(text, |m: &regex::Captures| {
            if listed.contains(&m[2]) {
                String::new()
            } else {
                m[0].to_owned()
            }
        })
        .into_owned()
}

/// Is a picture a video (MP4), played muted and looping?
pub fn is_video(mime: &str) -> bool {
    mime.starts_with("video/")
}

/// When something was, by the clock: 09:12 today, Mon 09:12 in the week before, else 3 Nov (widgets.clock_when).
pub fn clock_when(at: f64, now: f64, tz: &TimeZone) -> String {
    let (Ok(at), Ok(now)) = (
        Timestamp::from_second(at as i64),
        Timestamp::from_second(now as i64),
    ) else {
        return String::new();
    };
    let (at, now) = (at.to_zoned(tz.clone()), now.to_zoned(tz.clone()));
    let days = (now.date() - at.date()).get_days();
    if at.date() == now.date() {
        at.strftime("%H:%M").to_string()
    } else if days < 7 && days >= 0 {
        at.strftime("%a %H:%M").to_string()
    } else {
        format!("{} {}", at.day(), at.strftime("%b"))
    }
}

/// (key, label) of a day, as the sidebar's day headings say it: Today, Yesterday, each of the 5 days before
/// ("Oct 20"), else Older (sessionlist.date_group).
pub fn date_group(at: f64, now: f64, tz: &TimeZone) -> (String, String) {
    let (Ok(at), Ok(now)) = (
        Timestamp::from_second(at as i64),
        Timestamp::from_second(now as i64),
    ) else {
        return ("date:older".into(), say("sidebar.older", &[]));
    };
    let day = at.to_zoned(tz.clone()).date();
    let ago = (now.to_zoned(tz.clone()).date() - day).get_days();
    match ago {
        ..=0 => ("date:0".into(), say("sidebar.today", &[])),
        1 => ("date:1".into(), say("sidebar.yesterday", &[])),
        2..=6 => (
            format!("date:{ago}"),
            format!("{} {}", day.strftime("%b"), day.day()),
        ),
        _ => ("date:older".into(), say("sidebar.older", &[])),
    }
}

/// A usage alert in words: "Work is at 96% of its weekly limit · resets Fri 06:00 · 2 chats on it".
pub fn usage_alert_line(alert: &UsageAlert, chats: bool, now: f64, tz: &TimeZone) -> String {
    let percent = alert
        .percent
        .as_f64()
        .map_or(String::new(), |p| format!("{}", p.round() as i64));
    let mut words = vec![said(
        if alert.window == "five_hour" {
            "usage_alerts.five_hour"
        } else {
            "usage_alerts.seven_day"
        },
        &[("name", &alert.name), ("percent", &percent)],
    )];
    if let Some(resets) = alert.resets.as_ref().and_then(|n| n.as_f64())
        && let (Ok(at), Ok(n)) = (
            Timestamp::from_second(resets as i64),
            Timestamp::from_second(now as i64),
        )
    {
        let (at, n) = (at.to_zoned(tz.clone()), n.to_zoned(tz.clone()));
        let time = if at.date() == n.date() {
            at.strftime("%H:%M").to_string()
        } else {
            at.strftime("%a %H:%M").to_string()
        };
        words.push(said("usage_alerts.resets", &[("time", &time)]));
    }
    if chats {
        words.push(say("usage_alerts.chats", &[("n", Arg::from(alert.chats))]));
    }
    words.join(" · ")
}

/// What the Inbox shows: words searched for, the Bots picked, the hosts picked (none picked: all). A host's key in a
/// filter is "local" for this machine's (hostfilter's).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    pub query: String,
    pub bots: BTreeSet<String>,
    pub hosts: BTreeSet<String>,
}

impl Filter {
    pub fn is_all(&self) -> bool {
        self.query.trim().is_empty() && self.bots.is_empty() && self.hosts.is_empty()
    }

    /// Whether something's shown: its host's filter key, its Bot's name (None: not a Bot's), and its words.
    pub fn wanted(&self, host: &str, bot: Option<&str>, texts: &[&str]) -> bool {
        let query = self.query.trim().to_lowercase();
        (self.hosts.is_empty() || self.hosts.contains(host))
            && (self.bots.is_empty() || bot.is_some_and(|b| self.bots.contains(b)))
            && (query.is_empty() || texts.iter().any(|t| t.to_lowercase().contains(&query)))
    }
}

/// A host's key as a hosts filter knows it: "local" for this machine's.
pub fn filter_key(remote: &Remote) -> String {
    if remote.mine() {
        "local".into()
    } else {
        remote.key.clone()
    }
}

/// A usage alert with the host it's from.
#[derive(Clone, Debug)]
pub struct Warning {
    pub host: String,
    pub alert: UsageAlert,
}

/// One of Pending's or Running's chats, drawn as the sidebar's row.
#[derive(Clone, Debug)]
pub struct ChatRow {
    pub host: String,
    pub host_label: String,
    pub alive: bool,
    pub chat: Session,
    /// How deep under the chat that started it (spawned_by), and whether it's its parent's last.
    pub depth: usize,
    pub last: bool,
    pub kind: RowKind,
}

impl ChatRow {
    pub fn key(&self) -> HostItem {
        HostItem {
            host: self.host.clone(),
            id: self.chat.id.clone(),
        }
    }

    pub fn name(&self) -> String {
        chat_name(&self.chat).map_or_else(|| say("common.untitled", &[]), str::to_owned)
    }

    pub fn is_bot(&self) -> bool {
        flat(&self.chat.bot).is_some()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum RowKind {
    /// Waits on a permission: "Allow: Bash?", with Allow and Deny (not for a question, nor a host that's gone).
    Permission {
        tag: String,
        request_id: String,
        answers: bool,
    },
    /// A restart cut its turn short: "Cut short", with Continue while its host is there.
    Cut { answers: bool },
    /// Waiting otherwise (yellow dot).
    Waiting,
    /// Its last turn ended and nobody's seen it yet: the blue dot.
    Finished,
    /// At a turn: its model (value, name) and host, what it's doing (newest last), whether its tools have something
    /// to peek at, and its Bot's task runs under it.
    Running {
        working: bool,
        model: Option<(String, String)>,
        host: String,
        doing: Vec<String>,
        peeks: bool,
        runs: Vec<TaskRun>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct TaskRun {
    pub name: String,
    pub asking: bool,
}

impl TaskRun {
    pub fn title(&self) -> String {
        said("inbox_reply.task", &[("task", &self.name)])
    }
}

/// The Inbox's sections as the filters leave them.
#[derive(Clone, Debug, Default)]
pub struct Lists {
    /// Every ask the hosts list, newest first (the gallery reads these too); `shown` the filters leave.
    pub all: Vec<AskItem>,
    /// Waiting and stopped asks, newest first (no heading over them).
    pub asks: Vec<AskItem>,
    /// Answered, with what the person wrote not yet taken by its model.
    pub queued: Vec<AskItem>,
    /// Answered or withdrawn lately, under a heading for each day: (key, label, asks).
    pub dismissed: Vec<(String, String, Vec<AskItem>)>,
    pub warnings: Vec<Warning>,
    pub pending: Vec<ChatRow>,
    pub running: Vec<ChatRow>,
    /// The Bots its filter offers (those asking, and those listed).
    pub bots: Vec<String>,
}

impl Lists {
    pub fn is_empty(&self) -> bool {
        self.asks.is_empty()
            && self.queued.is_empty()
            && self.dismissed.is_empty()
            && self.warnings.is_empty()
            && self.pending.is_empty()
            && self.running.is_empty()
    }

    /// What an empty Inbox says: nothing waits, or (filtered) nothing matches.
    pub fn empty_text(&self, filter: &Filter) -> String {
        if self.all.is_empty() || filter.is_all() {
            say("inbox.nothing", &[])
        } else {
            say("find.no_matches", &[])
        }
    }
}

/// Every host's asks, as AskItems, newest first.
pub fn asks(app: &AppState) -> Vec<AskItem> {
    let mut out: Vec<AskItem> = app
        .hosts
        .remotes
        .values()
        .flat_map(|remote| {
            remote.inbox.iter().map(move |ask| AskItem {
                host: remote.key.clone(),
                host_label: host_label(remote),
                alive: remote.alive(),
                mine: remote.mine(),
                chat: remote.chats.iter().find(|c| c.id == ask.session).cloned(),
                ask: ask.clone(),
            })
        })
        .filter(|item| !item.ask.versions.is_empty())
        .collect();
    out.sort_by(|a, b| {
        b.ask
            .at
            .as_f64()
            .unwrap_or(0.)
            .total_cmp(&a.ask.at.as_f64().unwrap_or(0.))
    });
    out
}

/// One ask by its host and id, as its host says it now.
pub fn find(app: &AppState, key: &HostItem) -> Option<AskItem> {
    asks(app)
        .into_iter()
        .find(|a| a.host == key.host && a.ask.id == key.id)
}

/// What of the Inbox a restart puts back (baudewindow.inbox_state, put_inbox): whether its page was shown, the asks open
/// in its tabs and the one shown.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Kept {
    pub shown: bool,
    pub asks: Vec<HostItem>,
    pub ask: Option<HostItem>,
}

impl Kept {
    /// A window's, None if its Inbox wasn't opened.
    pub fn of(view: &crate::state::ViewState) -> Option<Self> {
        let shown = view.main == crate::state::MainPage::Inbox;
        (view.inbox_open || shown || !view.inbox_tabs.is_empty()).then(|| Self {
            shown,
            asks: view.inbox_tabs.clone(),
            ask: view.selected_ask.clone().filter(|a| view.inbox_tabs.contains(a)),
        })
    }

    /// Put back in view, once the hosts have said their asks: those still there opened again, the one shown shown,
    /// the page shown if it was.
    pub fn put(&self, view: &mut crate::state::ViewState, app: &AppState) {
        view.inbox_open = true;
        for ask in self.asks.iter().filter(|a| find(app, a).is_some()) {
            view.open_ask(ask.clone());
        }
        view.selected_ask = self.ask.clone().filter(|a| view.inbox_tabs.contains(a));
        if self.shown {
            view.main = crate::state::MainPage::Inbox;
        }
    }
}

/// The calls that ask the person something, whose asks are shown in the chat as the Inbox shows them.
pub const ASKS_PERSON: [&str; 2] = ["mcp__chat__ask_user", "mcp__chat__revise_ask"];

/// The ask an ask_user or revise_ask call made or put anew (its result's ask id: toolcards.ask_made), or None.
pub fn ask_made(output: &str) -> Option<String> {
    let mut got: Value = serde_json::from_str(output).ok()?;
    if let Some(content) = got["content"].as_array() {
        let text: String = content.iter().filter_map(|c| c["text"].as_str()).collect();
        got = serde_json::from_str(&text).ok()?;
    }
    got["ask"].as_str().filter(|a| !a.is_empty()).map(str::to_owned)
}

/// A chat's ask (the chat's host's, by id) while it waits on the person, or stopped (AskInChat.find): None once it's
/// answered or dismissed.
pub fn in_chat(app: &AppState, key: &HostItem) -> Option<AskItem> {
    find(app, key).filter(|a| matches!(a.status(), InboxAskStatus::Waiting | InboxAskStatus::Stopped))
}

/// What a host's called where the Inbox names it.
pub fn host_label(remote: &Remote) -> String {
    remote
        .label()
        .map_or_else(|| remote.key.clone(), str::to_owned)
}

/// How many asks and chats wait on the person across the mesh (the Inbox row's count).
pub fn waiting(app: &AppState) -> usize {
    let asks = asks(app);
    asks.iter().filter(|a| a.needs_you()).count()
        + app
            .hosts
            .remotes
            .values()
            .flat_map(|r| r.chats.iter().map(move |c| (r, c)))
            .filter(|(r, c)| listed(c) && waits(c) && !asked_here(c, &r.key, &asks))
            .count()
}

fn listed(chat: &Session) -> bool {
    !chat.archived.unwrap_or(false) && !chat.draft.unwrap_or(false)
}

fn waits(chat: &Session) -> bool {
    chat.state == Some(SessionState::Waiting)
        || chat.asks.as_ref().is_some_and(|a| !a.is_empty())
        || flat(&chat.cut).is_some()
}

/// Has a chat's last turn's end not been seen yet, on any head of the mesh?
pub fn unseen(chat: &Session) -> bool {
    let Some(ended) = flat(&chat.ended) else {
        return false;
    };
    flat(&chat.seen).map_or(-1, |s| s.size) < ended.size
}

/// A chat waiting only on its model's questions, which its host has as an ask of the Inbox: listed as that ask, not
/// again under Pending.
fn asked_here(chat: &Session, host: &str, asks: &[AskItem]) -> bool {
    let questions = chat.asks.as_deref().unwrap_or_default();
    !questions.is_empty()
        && questions
            .iter()
            .all(|a| flat(&a.tool).map(String::as_str) == Some("AskUserQuestion"))
        && asks.iter().any(|a| {
            flat(&a.ask.question).is_some()
                && a.ask.session == chat.id
                && a.host == host
                && a.ask.status == InboxAskStatus::Waiting
        })
}

/// The Inbox's sections, as the filter leaves them (inboxview.InboxPage.refresh and fill_others).
pub fn lists(app: &AppState, filter: &Filter, now: f64, tz: &TimeZone) -> Lists {
    let all = asks(app);
    let mut out = Lists::default();
    let bot_of = |a: &AskItem| (a.from_bot()).then(|| a.asker());
    let mut dismissed: Vec<AskItem> = vec![];
    for a in &all {
        let filter_host = if a.mine {
            "local".to_owned()
        } else {
            a.host.clone()
        };
        let latest = a.latest();
        let title = title_of(latest);
        let asker = a.asker();
        if !filter.wanted(
            &filter_host,
            bot_of(a).as_deref(),
            &[&title, &latest.body, &asker],
        ) {
            continue;
        }
        match a.ask.status {
            InboxAskStatus::Waiting | InboxAskStatus::Stopped => out.asks.push(a.clone()),
            _ if a.queued() => out.queued.push(a.clone()),
            _ => dismissed.push(a.clone()),
        }
    }
    for a in dismissed {
        let (key, label) = date_group(a.ask.at.as_f64().unwrap_or(0.), now, tz);
        match out.dismissed.last_mut() {
            Some((k, _, list)) if *k == key => list.push(a),
            _ => out.dismissed.push((key, label, vec![a])),
        }
    }
    // (the Bots its filter offers: those asking, and those listed)
    let mut bots: BTreeSet<String> = all
        .iter()
        .filter(|a| a.from_bot())
        .map(AskItem::asker)
        .collect();
    for remote in app.hosts.remotes.values() {
        if !remote.alive() {
            continue;
        }
        for alert in remote
            .info
            .as_ref()
            .and_then(|i| i.usage_alerts.as_ref())
            .into_iter()
            .flatten()
        {
            out.warnings.push(Warning {
                host: remote.key.clone(),
                alert: alert.clone(),
            });
        }
    }
    let mut pending = vec![];
    let mut running = vec![];
    for remote in app.hosts.remotes.values() {
        let filter_host = filter_key(remote);
        let label = host_label(remote);
        let model_names: Vec<Value> = remote
            .info
            .as_ref()
            .and_then(|i| i.models.as_ref())
            .map(|m| {
                m.iter()
                    .map(|m| Value::Object(m.clone().into_iter().collect()))
                    .collect()
            })
            .unwrap_or_default();
        let choices = models::ModelChoices::new(&model_names);
        for chat in remote.chats.iter().filter(|c| listed(c)) {
            if let Some(bot) = flat(&chat.bot) {
                bots.insert(bot.name.clone());
            }
            let name = chat_name(chat).unwrap_or("");
            let bot = flat(&chat.bot).map(|b| b.name.as_str());
            let shown = filter.wanted(&filter_host, bot, &[name]);
            let is_pending = waits(chat)
                || (unseen(chat) && chat.state != Some(SessionState::Working) && remote.alive());
            let row = |kind| ChatRow {
                host: remote.key.clone(),
                host_label: label.clone(),
                alive: remote.alive(),
                chat: chat.clone(),
                depth: 0,
                last: true,
                kind,
            };
            if is_pending {
                if !shown || asked_here(chat, &remote.key, &all) {
                    continue;
                }
                let kind = if let Some(first) = chat.asks.as_deref().and_then(<[_]>::first) {
                    let tool = flat(&first.tool).map_or("", String::as_str);
                    let input = flat(&first.input)
                        .cloned()
                        .map(|m| Value::Object(m.into_iter().collect()));
                    let title = Some(toolnames::permission_title(tool, input.as_ref()))
                        .filter(|t| !t.is_empty())
                        .unwrap_or_else(|| say("asks.a_tool", &[]));
                    RowKind::Permission {
                        tag: said("asks.allow_tool", &[("tool", &title)]),
                        request_id: first.request_id.clone(),
                        answers: tool != "AskUserQuestion" && remote.alive(),
                    }
                } else if flat(&chat.cut).is_some() {
                    RowKind::Cut {
                        answers: remote.alive(),
                    }
                } else if chat.state == Some(SessionState::Waiting) {
                    RowKind::Waiting
                } else {
                    RowKind::Finished
                };
                pending.push(row(kind));
            } else if chat.state == Some(SessionState::Working)
                || chat.task_runs.as_ref().is_some_and(|r| !r.is_empty())
            {
                if !shown {
                    continue;
                }
                let value = flat(&chat.model).cloned().unwrap_or_default();
                let model = (!value.is_empty()).then(|| {
                    let name = choices
                        .find(Some(&value))
                        .map_or_else(|| models::display_name(&value), |c| c.label.clone());
                    (value.clone(), name)
                });
                let host = if remote.mine() {
                    say("senders.local", &[])
                } else {
                    label.clone()
                };
                running.push(row(RowKind::Running {
                    working: chat.state == Some(SessionState::Working),
                    model,
                    host,
                    doing: chat
                        .doing
                        .iter()
                        .flatten()
                        .map(|d| d.text.clone())
                        .collect(),
                    peeks: chat.peeks.as_ref().is_some_and(|p| !p.is_empty()),
                    runs: chat
                        .task_runs
                        .iter()
                        .flatten()
                        .map(|r| TaskRun {
                            name: r.name.clone().unwrap_or_default(),
                            asking: r.asking.unwrap_or(false),
                        })
                        .collect(),
                }));
            }
        }
    }
    out.pending = nested(pending);
    out.running = nested(running);
    out.bots = bots.into_iter().filter(|b| !b.is_empty()).collect();
    out.all = all;
    out
}

/// Each chat under the one that started it (spawned_by) when that one's listed too, as the sidebar's forks are under
/// theirs; the rest at the top, in the order given. Depth and last-sibling set.
pub fn nested(rows: Vec<ChatRow>) -> Vec<ChatRow> {
    let ids: BTreeSet<(String, String)> = rows
        .iter()
        .map(|r| (r.host.clone(), r.chat.id.clone()))
        .collect();
    let parent = |r: &ChatRow| {
        flat(&r.chat.spawned_by)
            .filter(|p| ids.contains(&(r.host.clone(), (*p).clone())))
            .map(|p| (r.host.clone(), p.clone()))
    };
    let mut kids: BTreeMap<Option<(String, String)>, Vec<usize>> = BTreeMap::new();
    for (i, r) in rows.iter().enumerate() {
        kids.entry(parent(r)).or_default().push(i);
    }
    let mut out = Vec::with_capacity(rows.len());
    fn walk(
        under: Option<(String, String)>,
        depth: usize,
        rows: &[ChatRow],
        kids: &BTreeMap<Option<(String, String)>, Vec<usize>>,
        out: &mut Vec<ChatRow>,
    ) {
        let Some(list) = kids.get(&under) else {
            return;
        };
        for (n, &i) in list.iter().enumerate() {
            let mut row = rows[i].clone();
            row.depth = depth;
            row.last = n + 1 == list.len();
            let key = (row.host.clone(), row.chat.id.clone());
            out.push(row);
            if depth < 32 {
                walk(Some(key), depth + 1, rows, kids, out);
            }
        }
    }
    walk(None, 0, &rows, &kids, &mut out);
    out
}

/// One of the Pictures gallery's tiles: an ask's picture, its title, who asked · when.
#[derive(Clone, Debug)]
pub struct Tile {
    pub ask: HostItem,
    /// Its version's number, as its host gives its pictures by (inbox_picture's version).
    pub version: usize,
    pub name: String,
    pub mime: String,
    /// The picture as its host lists it (its size, its type).
    pub meta: InboxPicture,
    pub alt: String,
    pub title: String,
    pub line: String,
}

/// Pictures: every picture of each ask's latest version, of the asks given (those the filters leave), newest first,
/// under a heading for each day: (key, label, tiles).
pub fn gallery(asks: &[AskItem], now: f64, tz: &TimeZone) -> Vec<(String, String, Vec<Tile>)> {
    let mut out: Vec<(String, String, Vec<Tile>)> = vec![];
    for a in asks {
        let v = a.latest();
        let shown = previewed(v);
        let alts: BTreeMap<String, String> = shown.iter().cloned().collect();
        let at = a.ask.at.as_f64().unwrap_or(0.);
        let line = format!("{} · {}", a.asker(), clock_when(at, now, tz));
        // (the ones its body and picture buttons show, in their order, then the rest it lists: gallery_pictures)
        let mut ordered: Vec<&InboxPicture> = shown
            .iter()
            .filter_map(|(name, _)| v.pictures.iter().find(|p| &p.name == name))
            .collect();
        for p in &v.pictures {
            if !ordered.iter().any(|o| o.name == p.name) {
                ordered.push(p);
            }
        }
        let tiles: Vec<Tile> = ordered
            .into_iter()
            .map(|p| Tile {
                ask: a.key(),
                version: a.ask.versions.len(),
                name: p.name.clone(),
                mime: p.mime.clone(),
                meta: p.clone(),
                alt: alts.get(&p.name).cloned().unwrap_or_else(|| p.name.clone()),
                title: title_of(v),
                line: line.clone(),
            })
            .collect();
        if tiles.is_empty() {
            continue;
        }
        let (key, label) = date_group(at, now, tz);
        match out.last_mut() {
            Some((k, _, list)) if *k == key => list.extend(tiles),
            _ => out.push((key, label, tiles)),
        }
    }
    out
}

/// Pictures' words when there are none: "No pictures in the Inbox yet", or no matches when searched (a Bot or host
/// picked alone isn't a search: inboxview's).
pub fn gallery_empty(filter: &Filter) -> String {
    if filter.query.trim().is_empty() {
        say("inbox.no_pictures", &[])
    } else {
        say("find.no_matches", &[])
    }
}

/// A form's field as its row's kind takes it, with what it holds at first (its default, else empty).
pub fn field_default(field: &TaskField) -> Value {
    use baude_wire::types::TaskFieldType::*;
    match (&field.default, field.r#type) {
        (Some(v), _) if !v.is_null() => v.clone(),
        (_, Bool) => Value::Bool(false),
        (_, Number) => Value::Null,
        (_, Choice) => flat(&field.choices)
            .and_then(|c| c.first())
            .map_or(Value::Null, |c| Value::String(c.clone())),
        (_, Text) => Value::String(String::new()),
    }
}

/// A form's field's label (its name when it has none).
pub fn field_label(field: &TaskField) -> String {
    flat(&field.label)
        .cloned()
        .unwrap_or_else(|| field.name.clone())
}

/// Is a number field's text a number (or empty, when it isn't required)?
pub fn number_ok(text: &str, required: bool) -> bool {
    let text = text.trim();
    if text.is_empty() {
        return !required;
    }
    text.parse::<f64>().is_ok_and(f64::is_finite)
}

/// What's asked of an ask's host (or the host of a chat in Pending), as the op it takes.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// A button pressed (its index), with the form's values, on the version shown.
    Press {
        ask: String,
        button: usize,
        values: Map<String, Value>,
        version: Option<i64>,
    },
    /// What's written in its box (and attached), to the asking task's Bot or chat.
    Say {
        ask: String,
        text: String,
        attachments: Vec<Value>,
    },
    /// Closed without answering; quiet: its asker never told.
    Dismiss { ask: String, quiet: bool },
    /// A stopped ask taken out of every Inbox.
    Remove { ask: String },
    /// A model's answer dismissed (inbox_route with nothing).
    DropProposal { ask: String },
    /// Forwarded to a Bot (its chat's id on its host), with a note; a Bot on another host than the ask's: that host's
    /// id and the Bot's name (the ask's host gives back what it's to be told, delivered there: [`Request::Input`]).
    Forward {
        ask: String,
        bot: String,
        elsewhere: Option<(String, String)>,
        note: String,
    },
    /// A message put in a chat as the person's (a forwarded ask delivered to a Bot on another host).
    Input { session: String, text: String },
    /// A queued comment sent to its model now.
    SendNow { ask: String, comment: String },
    /// One of its pictures (by version and name).
    Picture {
        ask: String,
        version: usize,
        name: String,
    },
    /// Its box's draft, kept by its host as a chat's is.
    Draft { ask: String, text: String },
    /// A usage alert dismissed for every app till its window resets.
    DismissAlert(UsageAlert),
    /// A chat's permission answered from Pending.
    Permission {
        session: String,
        request_id: String,
        allow: bool,
    },
    /// A chat a restart cut short, carried on.
    Continue { session: String },
    /// What a running chat's tools look at (its browser's page, its terminal's last lines).
    Peek { session: String },
}

/// What a chat's Continue sends when a restart cut its turn short (toolcards.CUT_CONTINUE).
pub const CUT_CONTINUE: &str = "Continue from where you left off.";

impl Request {
    pub fn to_value(&self) -> Value {
        match self {
            Request::Press {
                ask,
                button,
                values,
                version,
            } => {
                let mut m =
                    json!({"op": "inbox_press", "ask": ask, "button": button, "values": values});
                if let Some(v) = version {
                    m["version"] = json!(v);
                }
                m
            }
            Request::Say {
                ask,
                text,
                attachments,
            } => {
                let mut m = json!({"op": "inbox_say", "ask": ask, "text": text});
                if !attachments.is_empty() {
                    m["attachments"] = json!(attachments);
                }
                m
            }
            Request::Dismiss { ask, quiet } => {
                let mut m = json!({"op": "inbox_dismiss", "ask": ask});
                if *quiet {
                    m["quiet"] = json!(true);
                }
                m
            }
            Request::Remove { ask } => json!({"op": "inbox_remove", "ask": ask}),
            Request::DropProposal { ask } => json!({"op": "inbox_route", "ask": ask}),
            Request::Forward {
                ask,
                bot,
                elsewhere,
                note,
            } => {
                let mut m = json!({"op": "inbox_route", "ask": ask, "bot": bot});
                if let Some((host, name)) = elsewhere {
                    m["bot_host"] = json!(host);
                    m["bot_name"] = json!(name);
                }
                if !note.trim().is_empty() {
                    m["note"] = json!(note.trim());
                }
                m
            }
            Request::SendNow { ask, comment } => {
                json!({"op": "inbox_send_now", "ask": ask, "comment": comment})
            }
            Request::Picture { ask, version, name } => {
                json!({"op": "inbox_picture", "ask": ask, "version": version, "name": name})
            }
            Request::Draft { ask, text } => json!({"op": "draft_save", "ask": ask, "text": text}),
            Request::DismissAlert(a) => json!({"op": "usage_alert_dismiss", "key": a.key,
                "window": a.window, "resets": a.resets}),
            Request::Permission {
                session,
                request_id,
                allow,
            } => {
                let response = if *allow {
                    json!({"behavior": "allow"})
                } else {
                    json!({"behavior": "deny", "message": "The user denied this tool use."})
                };
                json!({"op": "input", "session": session, "msg": {"type": "control_response",
                    "response": {"subtype": "success", "request_id": request_id, "response": response}}})
            }
            Request::Continue { session } => json!({"op": "input", "session": session, "msg": {
                "type": "user", "uuid": uuid::Uuid::new_v4().to_string(),
                "message": {"role": "user", "content": CUT_CONTINUE}}}),
            Request::Peek { session } => json!({"op": "peek", "session": session}),
            Request::Input { session, text } => json!({"op": "input", "session": session, "msg": {
                "type": "user", "uuid": uuid::Uuid::new_v4().to_string(),
                "message": {"role": "user", "content": text}}}),
        }
    }
}

/// A reply as an error to say (a toast), if it's one.
pub fn reply_error(reply: &Value) -> Option<String> {
    (reply["op"] == "error").then(|| reply["error"].as_str().unwrap_or("").to_owned())
}

/// A picture's bytes out of inbox_picture's reply.
pub fn picture_bytes(reply: &Value) -> Option<Vec<u8>> {
    use base64::Engine;
    (reply["op"] == "inbox_picture_data")
        .then(|| {
            base64::engine::general_purpose::STANDARD
                .decode(reply["data"].as_str()?)
                .ok()
        })
        .flatten()
}

/// A Bot Forward… may send an ask to.
#[derive(Clone, Debug, PartialEq)]
pub struct ForwardBot {
    pub chat: HostItem,
    pub name: String,
    pub host_label: String,
    /// Its host's id (Info.id), for a Bot on another host than the ask's.
    pub host_id: String,
}

impl ForwardBot {
    /// The request forwarding ask (on its host) to this Bot, with a note.
    pub fn request(&self, ask: &AskItem, note: &str) -> Request {
        Request::Forward {
            ask: ask.ask.id.clone(),
            bot: self.chat.id.clone(),
            elsewhere: (self.chat.host != ask.host)
                .then(|| (self.host_id.clone(), self.name.clone())),
            note: note.to_owned(),
        }
    }
}

/// Every Bot in the mesh, as Forward…'s list has them (picture, name, host), narrowed by every word typed (matched in
/// its name or host), by name.
pub fn forward_bots(app: &AppState, query: &str) -> Vec<ForwardBot> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut out: Vec<_> = app
        .hosts
        .remotes
        .values()
        .flat_map(|r| {
            r.chats
                .iter()
                .filter(|c| !c.archived.unwrap_or(false))
                .filter_map(move |c| {
                    let bot = flat(&c.bot)?;
                    Some(ForwardBot {
                        chat: HostItem {
                            host: r.key.clone(),
                            id: c.id.clone(),
                        },
                        name: bot.name.clone(),
                        host_label: host_label(r),
                        host_id: r.id().map_or_else(|| r.key.clone(), str::to_owned),
                    })
                })
        })
        .filter(|b| {
            let hay = format!("{} {}", b.name.to_lowercase(), b.host_label.to_lowercase());
            words.iter().all(|w| hay.contains(w))
        })
        .collect();
    out.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a.host_label.cmp(&b.host_label))
    });
    out
}

/// A button's style as a CSS class / colour name: "primary", "secondary", or an accent colour.
pub fn style_name(style: Option<baude_wire::types::InboxButtonStyle>) -> &'static str {
    use baude_wire::types::InboxButtonStyle::*;
    match style.unwrap_or(Secondary) {
        Primary => "primary",
        Secondary => "secondary",
        Blue => "blue",
        Teal => "teal",
        Green => "green",
        Yellow => "yellow",
        Orange => "orange",
        Red => "red",
        Pink => "pink",
        Purple => "purple",
        Slate => "slate",
    }
}

/// The text a picture button's label is drawn in on its colour (yellow takes dark text).
pub fn on_colour_dark(style: &str) -> bool {
    style == "yellow"
}

/// A line of what one version changed from the one before (botmemory.review's way): kept, put in, or taken out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineChange {
    Same,
    Added,
    Removed,
}

/// What one version changed from the one before, line by line: a longest common subsequence of lines, the rest put
/// in or taken out.
pub fn line_changes(before: &str, after: &str) -> Vec<(LineChange, String)> {
    let old: Vec<&str> = before.lines().collect();
    let new: Vec<&str> = after.lines().collect();
    let (n, m) = (old.len(), new.len());
    let mut lcs = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if old[i] == new[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, vec![]);
    while i < n || j < m {
        if i < n && j < m && old[i] == new[j] {
            out.push((LineChange::Same, old[i].to_owned()));
            i += 1;
            j += 1;
        } else if j < m && (i == n || lcs[i][j + 1] >= lcs[i + 1][j]) {
            out.push((LineChange::Added, new[j].to_owned()));
            j += 1;
        } else {
            out.push((LineChange::Removed, old[i].to_owned()));
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(title: Option<&str>, body: &str) -> InboxVersion {
        serde_json::from_value(json!({"n": 1, "at": 0, "title": title, "body": body,
            "pictures": [{"name": "a.png", "mime": "image/png", "size": 1}],
            "buttons": [{"label": "A", "picture": "a.png"}, {"label": "B"}], "form": []}))
        .unwrap()
    }

    #[test]
    fn kept_inbox() {
        let mut view = crate::state::ViewState::default();
        assert_eq!(Kept::of(&view), None);
        let a = HostItem { host: "h".into(), id: "a".into() };
        view.main = crate::state::MainPage::Inbox;
        view.open_ask(a.clone());
        view.selected_ask = Some(a.clone());
        let kept = Kept::of(&view).unwrap();
        assert_eq!(kept, Kept { shown: true, asks: vec![a.clone()], ask: Some(a) });
        // (an ask no longer there isn't opened again)
        let mut fresh = crate::state::ViewState::default();
        kept.put(&mut fresh, &AppState::default());
        assert!(fresh.inbox_tabs.is_empty() && fresh.selected_ask.is_none());
        assert_eq!(fresh.main, crate::state::MainPage::Inbox);
    }

    #[test]
    fn asks_made() {
        assert_eq!(ask_made(r#"{"ask": "a1", "status": "waiting"}"#).as_deref(), Some("a1"));
        assert_eq!(ask_made(r#"{"content": [{"type": "text", "text": "{\"ask\": \"a2\"}"}]}"#).as_deref(), Some("a2"));
        assert_eq!(ask_made("not json"), None);
    }

    #[test]
    fn changed_lines() {
        use LineChange::*;
        let got = line_changes("a\nb\nc", "a\nB\nc\nd");
        assert_eq!(
            got,
            vec![
                (Same, "a".into()),
                (Added, "B".into()),
                (Removed, "b".into()),
                (Same, "c".into()),
                (Added, "d".into())
            ]
        );
    }

    #[test]
    fn titles_and_bodies() {
        let v = version(
            Some("Which logo?"),
            "### Which logo?\n\nPick one.\n\n![A](a.png)\n",
        );
        assert_eq!(under_title(&v), "Pick one.\n\n![A](a.png)\n");
        assert_eq!(title_of(&version(None, "\n### Deploy?\nbody")), "Deploy?");
        assert_eq!(
            struck_first_heading("x\n### Head\nmore"),
            "x\n### ~~Head~~\nmore"
        );
        assert_eq!(previewed(&v), vec![("a.png".into(), "A".into())]);
        assert_eq!(numbered(&v)["a.png"], 1);
        let listed = BTreeSet::from(["a.png"]);
        assert_eq!(without_pictures("| ![A](a.png) | x |", &listed), "|  | x |");
    }

    #[test]
    fn clock_rule() {
        let tz = TimeZone::UTC;
        let now = 1_764_000_000.; // (a Monday, 16:00 UTC)
        assert_eq!(clock_when(now - 3600., now, &tz), "15:00");
        assert!(clock_when(now - 2. * 86400., now, &tz).contains(':'));
        assert!(!clock_when(now - 30. * 86400., now, &tz).contains(':'));
        assert_eq!(date_group(now, now, &tz).0, "date:0");
        assert_eq!(date_group(now - 86400., now, &tz).0, "date:1");
        assert_eq!(date_group(now - 3. * 86400., now, &tz).0, "date:3");
        assert_eq!(date_group(now - 30. * 86400., now, &tz).0, "date:older");
    }

    #[test]
    fn filters() {
        let mut f = Filter::default();
        assert!(f.wanted("local", None, &["anything"]));
        f.query = "LOGO".into();
        assert!(f.wanted("local", None, &["Kestrel logo"]));
        assert!(!f.wanted("local", None, &["deploy"]));
        f.query.clear();
        f.bots.insert("Fern".into());
        assert!(!f.wanted("local", None, &[]));
        assert!(f.wanted("local", Some("Fern"), &[]));
    }

    #[test]
    fn requests() {
        let r = Request::Dismiss {
            ask: "a".into(),
            quiet: true,
        }
        .to_value();
        assert_eq!(r["op"], "inbox_dismiss");
        assert_eq!(r["quiet"], true);
        let r = Request::Press {
            ask: "a".into(),
            button: 2,
            values: Map::new(),
            version: Some(3),
        }
        .to_value();
        assert_eq!(
            (r["button"].as_u64(), r["version"].as_i64()),
            (Some(2), Some(3))
        );
    }
}
