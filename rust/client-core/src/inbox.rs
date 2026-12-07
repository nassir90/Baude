//! The Inbox (inboxview.py's model, schema/ui/Inbox.page.json): what's waiting on the person from every host,
//! for every head to draw. First the asks tasks and chats' models raised, newest first; those answered and
//! awaiting the asker's reply to what was written; Dismissed, folded, under a heading for each day; then the
//! chats waiting on a permission (Pending requests) and those at a turn (Running), and over them Warnings (the
//! hosts' subscriptions near a limit). The search and the Bots and hosts filters narrow every part alike.

use std::collections::BTreeSet;

use baude_wire::types::{InboxAsk, InboxAskStatus, InboxVersion, Session, SessionState, UsageAlert};

use crate::{
    copy::say,
    desktop::{self, Dot},
    hosts::Remote,
    state::{AppState, HostItem},
};

/// An ask's title is cut to this many characters where it comes from its body (baudelib.inbox.TITLE_MAX).
const TITLE_MAX: usize = 120;

/// One ask, with the host it's on.
#[derive(Clone, Debug, PartialEq)]
pub struct AskRef {
    pub host: String,
    pub ask: InboxAsk,
    /// Who it's from as its from line and tab name it (asker).
    pub asker: String,
    /// Its host's name, as "… on <host>" says it.
    pub host_label: String,
    /// Its host is connected now.
    pub alive: bool,
}

impl AskRef {
    pub fn item(&self) -> HostItem {
        HostItem {
            host: self.host.clone(),
            id: self.ask.id.clone(),
        }
    }

    pub fn latest(&self) -> Option<&InboxVersion> {
        self.ask.versions.last()
    }

    pub fn title(&self) -> String {
        self.latest().map(title_of).unwrap_or_default()
    }

    /// Its tab's title: its subject, else who asked, else "Inbox".
    pub fn tab_title(&self) -> String {
        Some(self.title())
            .filter(|t| !t.is_empty())
            .or_else(|| Some(self.asker.clone()).filter(|a| !a.is_empty()))
            .unwrap_or_else(|| say("inbox.title", &[]))
    }

    /// "Task “<task>” on <host>", or a chat's own "<chat> on <host>".
    pub fn from_line(&self) -> String {
        let who = if self.is_task() {
            say(
                "inbox_reply.task",
                &[("task", self.ask.task_name.clone().flatten().unwrap_or_default().into())],
            )
        } else {
            self.asker.clone()
        };
        say(
            "senders.on",
            &[("who", who.into()), ("where", self.host_label.clone().into())],
        )
    }

    pub fn is_task(&self) -> bool {
        self.ask.run.as_ref().is_some_and(Option::is_some)
    }

    pub fn stopped(&self) -> bool {
        self.ask.status == InboxAskStatus::Stopped
    }

    /// Why a stopped ask wasn't answered: its task stopped, or its chat was archived or deleted.
    pub fn stopped_reason(&self) -> Option<String> {
        self.stopped().then(|| {
            say(
                if self.is_task() {
                    "inbox.stopped_task"
                } else {
                    "inbox.stopped_chat"
                },
                &[],
            )
        })
    }

    /// Its box writes to whoever asked: a task's Bot always, a chat while it's there.
    pub fn writes_to(&self) -> bool {
        self.is_task() || !self.stopped()
    }

    /// It waits on the person: waiting, and not written back to since its latest version.
    pub fn needs_you(&self) -> bool {
        needs_you(&self.ask)
    }
}

/// What an ask's called: its title, else its body's first line that says something.
pub fn title_of(version: &InboxVersion) -> String {
    if let Some(title) = version.title.as_ref().and_then(Option::as_deref).filter(|t| !t.is_empty()) {
        return title.to_owned();
    }
    version
        .body
        .as_deref()
        .unwrap_or_default()
        .lines()
        .map(|line| line.trim().trim_start_matches('#').trim())
        .find(|line| !line.is_empty() && !line.starts_with("![") && !line.starts_with('|'))
        .map(|line| line.chars().take(TITLE_MAX).collect())
        .unwrap_or_default()
}

/// Its body as a card shows it under its title: a first heading that only says the title again left out.
pub fn under_title(version: &InboxVersion) -> String {
    let body = version.body.as_deref().unwrap_or_default();
    let trimmed = body.trim_start();
    if let Some(rest) = trimmed.strip_prefix('#') {
        let rest = rest.trim_start_matches('#');
        if rest.starts_with([' ', '\t']) {
            let (line, after) = rest.split_once('\n').unwrap_or((rest, ""));
            if line.trim().trim_end_matches('#').trim() == title_of(version).trim() {
                return after.trim_start().to_owned();
            }
        }
    }
    body.to_owned()
}

pub fn needs_you(ask: &InboxAsk) -> bool {
    ask.status == InboxAskStatus::Waiting
        && ask.replied.as_ref().and_then(Option::as_ref).and_then(|n| n.as_i64())
            != ask.versions.last().and_then(|v| v.n.as_i64())
}

/// A chat whose last turn's end no head has seen (client.unseen): the ended turn is past what was last seen.
fn turn_unseen(chat: &Session) -> bool {
    Dot::of(chat, false) == Dot::Done
}

/// A chat waiting only on its model's questions, which its host has as an ask: listed as that ask, not again
/// under Pending (inboxview.asked_here).
fn asked_here(app: &AppState, host: &str, chat: &Session) -> bool {
    let asks = chat.asks.as_ref().and_then(Option::as_ref);
    let Some(asks) = asks.filter(|asks| !asks.is_empty()) else {
        return false;
    };
    asks.iter().all(|ask| ask.tool.as_deref() == Some("AskUserQuestion"))
        && app.hosts.remotes.get(host).is_some_and(|remote| {
            remote.inbox.iter().any(|ask| {
                ask.question.as_ref().is_some_and(Option::is_some)
                    && ask.session == chat.id
                    && ask.status == InboxAskStatus::Waiting
            })
        })
}

/// How many asks and chats wait on the person across every host (the Inbox row's count).
pub fn waiting_count(app: &AppState) -> usize {
    app.hosts
        .remotes
        .iter()
        .map(|(key, remote)| {
            remote.inbox.iter().filter(|ask| needs_you(ask)).count()
                + remote
                    .chats
                    .iter()
                    .filter(|chat| listed(chat))
                    .filter(|chat| {
                        chat.state == Some(SessionState::Waiting)
                            || chat.asks.as_ref().and_then(Option::as_ref).is_some_and(|a| !a.is_empty())
                            || chat.cut.as_ref().is_some_and(Option::is_some)
                    })
                    .filter(|chat| !asked_here(app, key, chat))
                    .count()
        })
        .sum()
}

fn listed(chat: &Session) -> bool {
    chat.archived != Some(true) && chat.draft != Some(true)
}

/// Who an ask's from: a task's, its task's name; a chat's own, the chat's name as its host lists it now, else
/// as it was when it asked.
fn asker(remote: &Remote, ask: &InboxAsk) -> String {
    if ask.run.as_ref().is_some_and(Option::is_some) {
        return ask.task_name.clone().flatten().unwrap_or_default();
    }
    remote
        .chats
        .iter()
        .find(|chat| chat.id == ask.session)
        .map(desktop::chat_title)
        .or_else(|| ask.chat.clone().flatten())
        .or_else(|| ask.bot.clone().flatten())
        .unwrap_or_default()
}

/// A chat in Pending or Running.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatRef {
    pub host: String,
    pub host_label: String,
    pub chat: Session,
    pub dot: Dot,
    /// Pending: what it asks ("Allow Bash?"); Running: its model, with its host in the pill after it.
    pub tag: String,
    pub model: Option<String>,
    /// Running: a Bot's task runs, each a row under it.
    pub runs: Vec<String>,
}

/// A host's subscription near a limit.
#[derive(Clone, Debug, PartialEq)]
pub struct Warning {
    pub host: String,
    pub alert: UsageAlert,
}

/// A day's heading over Dismissed asks, and the asks that came that day.
#[derive(Clone, Debug, PartialEq)]
pub struct Day {
    pub key: String,
    pub label: String,
    pub asks: Vec<AskRef>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Inbox {
    /// Waiting or stopped: the cards at the top.
    pub asks: Vec<AskRef>,
    /// Answered, with something written to the asker that it hasn't replied to yet.
    pub replied: Vec<AskRef>,
    pub dismissed: Vec<Day>,
    pub warnings: Vec<Warning>,
    pub pending: Vec<ChatRef>,
    pub running: Vec<ChatRef>,
    /// Shown when nothing else is: "Nothing is waiting on you", or "No matches" when the filters left nothing.
    pub empty: Option<String>,
}

/// What the Inbox's search and filters ask for (ViewState's inbox_query, inbox_bots, inbox_hosts): none picked is
/// every one.
pub struct Filters<'a> {
    pub query: &'a str,
    pub bots: &'a BTreeSet<String>,
    pub hosts: &'a BTreeSet<String>,
}

impl Filters<'_> {
    fn wanted(&self, host: &str, bot: Option<&str>, texts: &[&str]) -> bool {
        let query = self.query.trim().to_lowercase();
        (self.hosts.is_empty() || self.hosts.contains(host))
            && (self.bots.is_empty() || bot.is_some_and(|bot| self.bots.contains(bot)))
            && (query.is_empty() || texts.iter().any(|t| t.to_lowercase().contains(&query)))
    }

    fn any(&self) -> bool {
        !self.query.trim().is_empty() || !self.bots.is_empty() || !self.hosts.is_empty()
    }
}

/// The day an ask came, as the sidebar's days are: Today, Yesterday, each of the five days before ("Oct 20"), else
/// Older (sessionlist.date_group). Keys say how many days ago.
pub fn date_group(at: f64, now: f64) -> (String, String) {
    use jiff::{Timestamp, tz::TimeZone};
    let tz = TimeZone::system();
    let day = |t: f64| {
        Timestamp::from_second(t as i64)
            .map(|t| t.to_zoned(tz.clone()).date())
            .ok()
    };
    let (Some(then), Some(today)) = (day(at), day(now)) else {
        return ("date:older".into(), say("sidebar.older", &[]));
    };
    let ago = (today - then).get_days();
    match ago {
        ..=0 => ("date:0".into(), say("sidebar.today", &[])),
        1 => ("date:1".into(), say("sidebar.yesterday", &[])),
        2..=6 => (format!("date:{ago}"), then.strftime("%b %-d").to_string()),
        _ => ("date:older".into(), say("sidebar.older", &[])),
    }
}

/// The Inbox as every host says it now, narrowed by the filters.
pub fn inbox(app: &AppState, filters: &Filters<'_>, now: f64) -> Inbox {
    let mut all: Vec<AskRef> = app
        .hosts
        .remotes
        .iter()
        .flat_map(|(key, remote)| {
            let label = remote.label().unwrap_or(key).to_owned();
            remote.inbox.iter().map(move |ask| AskRef {
                host: key.clone(),
                asker: asker(remote, ask),
                host_label: label.clone(),
                alive: remote.alive(),
                ask: ask.clone(),
            })
        })
        .collect();
    all.sort_by(|a, b| b.ask.at.as_f64().unwrap_or(0.0).total_cmp(&a.ask.at.as_f64().unwrap_or(0.0)));
    let shown = |a: &AskRef| {
        let host = if app.hosts.remotes.get(&a.host).is_some_and(Remote::mine) {
            "local"
        } else {
            a.host.as_str()
        };
        let bot = (a.ask.bot.as_ref().is_some_and(Option::is_some) || a.is_task()).then_some(a.asker.as_str());
        let body = a.latest().and_then(|v| v.body.as_deref()).unwrap_or_default();
        filters.wanted(host, bot, &[&a.title(), body, &a.asker])
    };
    let mut out = Inbox::default();
    let mut gone = Vec::new();
    let total = all.len();
    for a in all.into_iter().filter(|a| shown(a)) {
        match a.ask.status {
            InboxAskStatus::Waiting | InboxAskStatus::Stopped => out.asks.push(a),
            _ if a
                .ask
                .comments
                .as_ref()
                .is_some_and(|comments| comments.iter().any(|c| c.pending == Some(true))) =>
            {
                out.replied.push(a)
            }
            _ => gone.push(a),
        }
    }
    for a in gone {
        let (key, label) = date_group(a.ask.at.as_f64().unwrap_or(0.0), now);
        match out.dismissed.last_mut().filter(|day| day.key == key) {
            Some(day) => day.asks.push(a),
            None => out.dismissed.push(Day { key, label, asks: vec![a] }),
        }
    }
    for (key, remote) in &app.hosts.remotes {
        if !remote.alive() {
            continue;
        }
        let label = remote.label().unwrap_or(key).to_owned();
        for alert in remote.info.as_ref().and_then(|i| i.usage_alerts.clone()).unwrap_or_default() {
            out.warnings.push(Warning { host: key.clone(), alert });
        }
        let host = if remote.mine() { "local" } else { key.as_str() };
        for chat in remote.chats.iter().filter(|chat| listed(chat)) {
            let name = desktop::chat_title(chat);
            let bot = chat.bot.as_ref().is_some_and(Option::is_some).then_some(name.as_str());
            if !filters.wanted(host, bot, &[&name]) {
                continue;
            }
            let asks = chat.asks.as_ref().and_then(Option::as_ref).filter(|a| !a.is_empty());
            let pending = chat.state == Some(SessionState::Waiting)
                || asks.is_some()
                || chat.cut.as_ref().is_some_and(Option::is_some)
                || (turn_unseen(chat) && chat.state != Some(SessionState::Working));
            let row = |tag: String, model: Option<String>| ChatRef {
                host: key.clone(),
                host_label: label.clone(),
                chat: chat.clone(),
                dot: Dot::of(chat, false),
                tag,
                model,
                runs: Vec::new(),
            };
            if pending {
                if asked_here(app, key, chat) {
                    continue;
                }
                let tag = asks
                    .and_then(|asks| asks.first())
                    .and_then(|ask| ask.tool.as_deref())
                    .map(|tool| say("inbox.allow_tool", &[("tool", crate::history::tool_label(tool).into())]))
                    .unwrap_or_default();
                out.pending.push(row(tag, None));
            } else if chat.state == Some(SessionState::Working)
                || chat.task_runs.as_ref().and_then(Option::as_ref).is_some_and(|runs| !runs.is_empty())
            {
                let model = chat.model.clone().flatten();
                let mut running = row(String::new(), model);
                running.runs = chat
                    .task_runs
                    .clone()
                    .flatten()
                    .unwrap_or_default()
                    .iter()
                    .map(|run| say("inbox_reply.task", &[("task", run.name.clone().unwrap_or_default().into())]))
                    .collect();
                out.running.push(running);
            }
        }
    }
    let nothing = out.asks.is_empty()
        && out.replied.is_empty()
        && out.dismissed.is_empty()
        && out.pending.is_empty()
        && out.running.is_empty()
        && out.warnings.is_empty();
    if nothing {
        out.empty = Some(say(
            if total > 0 && filters.any() { "find.no_matches" } else { "inbox.nothing" },
            &[],
        ));
    }
    out
}
