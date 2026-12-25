//! The Inbox (schema/ui/Inbox.page.json): what's waiting on the person from every host,
//! for every head to draw. First the asks tasks and chats' models raised, newest first; those answered and
//! awaiting the asker's reply to what was written; Dismissed, folded, under a heading for each day; then the
//! chats waiting on a permission (Pending requests) and those at a turn (Running), and over them Warnings (the
//! hosts' subscriptions near a limit). The search and the Bots and hosts filters narrow every part alike.

use std::collections::BTreeSet;

use baude_wire::types::{
    InboxAsk, InboxAskStatus, InboxVersion, Session, SessionState, UsageAlert,
};

pub use crate::when::{clock_when, date_group};
use crate::when::clock_ahead;
use crate::{
    copy::say,
    desktop::{self, Dot},
    hosts::Remote,
    models::{ModelChoice, ModelChoices},
    operators,
    state::{AppState, HostItem},
};

/// An ask's title is cut to this many characters where it comes from its body.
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
    /// The asking Bot's name and picture stamp (None: no picture), when a Bot asked.
    pub bot_face: Option<(String, Option<String>)>,
}

impl AskRef {
    pub fn item(&self) -> HostItem {
        HostItem {
            host: self.host.clone(),
            id: self.ask.id.clone(),
        }
    }

    /// One-based, matching the version number used when fetching pictures.
    /// A new revision always takes precedence over an old selection.
    pub fn shown_revision(&self, picked: Option<(usize, usize)>) -> usize {
        let total = self.ask.versions.len();
        match picked {
            Some((n, count)) if count == total && (1..=total).contains(&n) => n,
            _ => total,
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
                &[(
                    "task",
                    self.ask
                        .task_name
                        .clone()
                        .flatten()
                        .unwrap_or_default()
                        .into(),
                )],
            )
        } else {
            self.asker.clone()
        };
        say(
            "senders.on",
            &[
                ("who", who.into()),
                ("where", self.host_label.clone().into()),
            ],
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
                    "inbox.not_answered"
                } else {
                    "inbox.chat_stopped"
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
    if let Some(title) = version
        .title
        .as_ref()
        .and_then(Option::as_deref)
        .filter(|t| !t.is_empty())
    {
        return title.to_owned();
    }
    version
        .body
        .lines()
        .map(|line| line.trim().trim_start_matches('#').trim())
        .find(|line| !line.is_empty() && !line.starts_with("![") && !line.starts_with('|'))
        .map(|line| line.chars().take(TITLE_MAX).collect())
        .unwrap_or_default()
}

/// Its body as a card shows it under its title: a first heading that only says the title again left out.
pub fn under_title(version: &InboxVersion) -> String {
    let body = version.body.as_str();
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
        && ask
            .replied
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|n| n.as_i64())
            != ask
                .versions
                .last()
                .and_then(|v| v.n.as_ref())
                .and_then(|n| n.as_i64())
}

/// A chat whose last turn's end no head has seen: the ended turn is past what was last seen.
fn turn_unseen(chat: &Session) -> bool {
    Dot::of(chat, false) == Dot::Done
}

/// A chat waiting only on its model's questions, which its host has as an ask: listed as that ask, not again
/// under Pending.
fn asked_here(app: &AppState, host: &str, chat: &Session) -> bool {
    let Some(asks) = chat.asks.as_ref().filter(|asks| !asks.is_empty()) else {
        return false;
    };
    asks.iter()
        .all(|ask| ask.tool.as_ref().and_then(Option::as_deref) == Some("AskUserQuestion"))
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
            remote.inbox.iter().filter(|ask| needs_you(ask) && for_me(app, ask)).count()
                + remote
                    .chats
                    .iter()
                    .filter(|chat| listed(chat) && my_chat(app, chat))
                    .filter(|chat| {
                        chat.state == Some(SessionState::Waiting)
                            || chat.asks.as_ref().is_some_and(|a| !a.is_empty())
                            || chat.cut.as_ref().is_some_and(Option::is_some)
                    })
                    .filter(|chat| !asked_here(app, key, chat))
                    .count()
        })
        .sum()
}

/// Whether an ask is mine to answer: for me, or for nobody known. Others who may write can answer it in its chat.
pub fn for_me(app: &AppState, ask: &InboxAsk) -> bool {
    operators::mine(app, ask.for_operator.as_ref().and_then(Option::as_deref))
}

/// Whether a chat is mine, as far as anyone's said.
fn my_chat(app: &AppState, chat: &Session) -> bool {
    operators::mine(app, chat.operator.as_ref().and_then(Option::as_deref))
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
    /// Pending: what it asks ("Allow: Bash?"), or that a restart cut it short.
    pub tag: String,
    /// Pending: the permission it waits on, to Allow or Deny (none for a model's questions, which are asks).
    pub permission: Option<baude_wire::types::Ask>,
    /// Running: its model, by its family's icon and name.
    pub model: Option<ModelChoice>,
    /// Running: a Bot's task runs, each a row under it: Task “name”, and whether it's asking.
    pub runs: Vec<(String, bool)>,
    /// How deep it sits under the chat that started it (spawned_by), when that one's in the same group.
    pub depth: usize,
    /// Its host isn't connected now.
    pub dead: bool,
}

/// Each chat under the one that started it when that one's listed too, as the sidebar's forks are under theirs;
/// the rest at the top, in the order given.
fn nested(rows: Vec<ChatRef>) -> Vec<ChatRef> {
    let ids: BTreeSet<(String, String)> = rows
        .iter()
        .map(|r| (r.host.clone(), r.chat.id.clone()))
        .collect();
    let parent = |r: &ChatRef| {
        r.chat
            .spawned_by
            .clone()
            .flatten()
            .filter(|p| ids.contains(&(r.host.clone(), p.clone())))
            .map(|p| (r.host.clone(), p))
    };
    let mut out = Vec::new();
    fn walk(
        rows: &[ChatRef],
        under: Option<(String, String)>,
        depth: usize,
        parent: &dyn Fn(&ChatRef) -> Option<(String, String)>,
        out: &mut Vec<ChatRef>,
    ) {
        for row in rows.iter().filter(|r| parent(r) == under) {
            let mut row = row.clone();
            row.depth = depth;
            let key = (row.host.clone(), row.chat.id.clone());
            out.push(row);
            walk(rows, Some(key), depth + 1, parent, out);
        }
    }
    walk(&rows, None, 0, &parent, &mut out);
    out
}

/// A permission's title as its card names it: the call's own description or title, else its tool's name
pub(crate) fn permission_title(ask: &baude_wire::types::Ask) -> String {
    let tool = ask
        .tool
        .as_ref()
        .and_then(Option::as_deref)
        .unwrap_or_default();
    // Schema Ask.input is an open tool-call JSON input object (`BTreeMap<String, Value>`).
    let input = ask.input.as_ref().and_then(Option::as_ref);
    input
        .and_then(|input| input.get("description").or_else(|| input.get("title")))
        .and_then(serde_json::Value::as_str)
        .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| {
            if tool.is_empty() {
                say("asks.a_tool", &[])
            } else {
                crate::history::tool_label(tool)
            }
        })
}

/// A host's subscription near a limit.
/// What a working chat's tools look at now (peek): its browser's page (JPEG bytes), its terminal's last lines.
#[derive(Clone, Debug, Default)]
pub struct Peeked {
    pub browser: Option<Vec<u8>>,
    pub terminal: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Warning {
    pub host: String,
    pub alert: UsageAlert,
}

/// A Warning's line: the window's use of the subscription, when it resets, how many chats run on it
/// (usage_alerts.*, as the warning's row says it).
/// Every reached host's usage alerts (its subscriptions at 95% of a whole window, not dismissed), with their host:
/// the Inbox's Warnings, and the toast each one has once.
pub fn warnings(app: &AppState) -> Vec<Warning> {
    let mut out = Vec::new();
    for (key, remote) in &app.hosts.remotes {
        // (a host's warnings are only known while it's reached)
        if !remote.alive() {
            continue;
        }
        for alert in remote.info.as_ref().and_then(|i| i.usage_alerts.clone()).unwrap_or_default() {
            out.push(Warning { host: key.clone(), alert });
        }
    }
    out
}

/// A warning's line without how many chats are on it: what its toast says.
pub fn warning_toast(alert: &UsageAlert, now: f64) -> String {
    let full = warning_line(alert, now);
    let chats = say("usage_alerts.chats", &[("n", crate::copy::Arg::Number(alert.chats.as_i64().unwrap_or(0) as f64))]);
    full.strip_suffix(&format!(" · {chats}")).unwrap_or(&full).to_owned()
}

pub fn warning_line(alert: &UsageAlert, now: f64) -> String {
    use crate::copy::Arg;
    let window = if alert.window == "five_hour" {
        "usage_alerts.five_hour"
    } else {
        "usage_alerts.seven_day"
    };
    let mut words = vec![say(
        window,
        &[
            ("name", alert.name.clone().into()),
            ("percent", Arg::Number(alert.percent.as_f64().unwrap_or(0.0))),
        ],
    )];
    if let Some(resets) = alert.resets.as_ref().and_then(|r| r.as_f64()) {
        words.push(say("usage_alerts.resets", &[("time", clock_ahead(resets, now).into())]));
    }
    words.push(say(
        "usage_alerts.chats",
        &[("n", Arg::Number(alert.chats.as_i64().unwrap_or(0) as f64))],
    ));
    words.join(" · ")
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

/// A day of the Inbox's Pictures: its key and heading (date_group's), and each picture shown under it with its ask.
pub struct GalleryDay {
    pub key: String,
    pub label: String,
    pub pictures: Vec<(AskRef, crate::inboxask::Preview)>,
}

/// The Inbox's Pictures (BaudeInternal#491): every picture in the latest version of each ask the
/// Inbox shows (waiting, answered and not yet taken, dismissed; its search and filters already applied), newest ask
/// first, under a heading for each day as the sidebar's.
pub fn gallery(inbox: &Inbox, now: f64) -> Vec<GalleryDay> {
    let mut asks: Vec<&AskRef> = inbox.asks.iter().chain(&inbox.replied).chain(inbox.dismissed.iter().flat_map(|d| &d.asks)).collect();
    let at = |a: &AskRef| a.ask.at.as_f64().unwrap_or(0.0);
    asks.sort_by(|a, b| at(b).total_cmp(&at(a)));
    let mut days: Vec<GalleryDay> = Vec::new();
    for a in asks {
        let Some(latest) = a.latest() else { continue };
        let (key, label) = date_group(at(a), now);
        for p in crate::inboxask::gallery_pictures(latest) {
            match days.last_mut().filter(|d| d.key == key) {
                Some(day) => day.pictures.push((a.clone(), p)),
                None => days.push(GalleryDay { key: key.clone(), label: label.clone(), pictures: vec![(a.clone(), p)] }),
            }
        }
    }
    days
}

/// After the ask at `was_at` in the list (`answered`) is answered: the next ask still waiting, as the Inbox is read
/// NOW (asks: inbox's, fresh), never the one just answered nor one answered or stopped
/// meanwhile. The first waiting from its place on, else the nearest before it; None: none's left.
pub fn next_open(asks: &[AskRef], answered: &HostItem, was_at: usize) -> Option<HostItem> {
    let open = |a: &&AskRef| a.ask.status == InboxAskStatus::Waiting && a.item() != *answered;
    asks.iter()
        .skip(was_at)
        .find(open)
        .or_else(|| asks.iter().take(was_at.min(asks.len())).rev().find(open))
        .map(AskRef::item)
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

fn ask_ref(host: &str, remote: &Remote, ask: &InboxAsk) -> AskRef {
    let bot = remote.chats.iter().find(|c| c.id == ask.session).and_then(|c| c.bot.as_ref()?.as_ref());
    AskRef {
        host: host.to_owned(),
        asker: asker(remote, ask),
        host_label: remote.label().unwrap_or(host).to_owned(),
        alive: remote.alive(),
        bot_face: bot.map(|b| (b.name.clone(), b.picture.as_ref().and_then(Option::as_ref).map(ToString::to_string))),
        ask: ask.clone(),
    }
}

/// A tab hidden by a list filter still follows its host, including pending
/// replies. A concluded ask without a pending comment uses the tab's copy.
pub fn open_tab(app: &AppState, item: &HostItem) -> Option<AskRef> {
    let remote = app.hosts.remotes.get(&item.host)?;
    let ask = remote.inbox.iter().find(|a| a.id == item.id)?;
    (matches!(ask.status, InboxAskStatus::Waiting | InboxAskStatus::Stopped)
        || ask.comments.iter().flatten().any(|c| c.pending))
        .then(|| ask_ref(&item.host, remote, ask))
}

/// The Inbox as every host says it now, narrowed by the filters.
pub fn inbox(app: &AppState, filters: &Filters<'_>, now: f64) -> Inbox {
    let mut all: Vec<AskRef> = app.hosts.remotes.iter()
        .flat_map(|(key, remote)| remote.inbox.iter().filter(|ask| for_me(app, ask)).map(move |ask| ask_ref(key, remote, ask)))
        .collect();
    all.sort_by(|a, b| {
        b.ask
            .at
            .as_f64()
            .unwrap_or(0.0)
            .total_cmp(&a.ask.at.as_f64().unwrap_or(0.0))
    });
    let shown = |a: &AskRef| {
        let host = if app.hosts.remotes.get(&a.host).is_some_and(Remote::mine) {
            "local"
        } else {
            a.host.as_str()
        };
        let bot = (a.ask.bot.as_ref().is_some_and(Option::is_some) || a.is_task())
            .then_some(a.asker.as_str());
        let body = a.latest().map(|v| v.body.as_str()).unwrap_or_default();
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
                .is_some_and(|comments| comments.iter().any(|c| c.pending)) =>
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
            None => out.dismissed.push(Day {
                key,
                label,
                asks: vec![a],
            }),
        }
    }
    out.warnings = warnings(app);
    for (key, remote) in &app.hosts.remotes {
        // (a host out of reach keeps its rows, marked so, as the desktop keeps them; its warnings and unseen turns
        // are only known while it's reached)
        let alive = remote.alive();
        let label = remote.label().unwrap_or(key).to_owned();
        let host = if remote.mine() { "local" } else { key.as_str() };
        for chat in remote.chats.iter().filter(|chat| listed(chat) && my_chat(app, chat)) {
            let name = desktop::chat_title(chat);
            let bot = chat
                .bot
                .as_ref()
                .is_some_and(Option::is_some)
                .then_some(name.as_str());
            if !filters.wanted(host, bot, &[&name]) {
                continue;
            }
            let asks = chat.asks.as_ref().filter(|a| !a.is_empty());
            let pending = chat.state == Some(SessionState::Waiting)
                || asks.is_some()
                || chat.cut.as_ref().is_some_and(Option::is_some)
                || (alive && turn_unseen(chat) && chat.state != Some(SessionState::Working));
            let row = |tag: String, model: Option<ModelChoice>| ChatRef {
                host: key.clone(),
                host_label: label.clone(),
                chat: chat.clone(),
                dot: Dot::of(chat, !alive),
                dead: !alive,
                tag,
                permission: None,
                model,
                runs: Vec::new(),
                depth: 0,
            };
            if pending {
                if asked_here(app, key, chat) {
                    continue;
                }
                let first = asks.and_then(|asks| asks.first());
                let tag = match first {
                    Some(ask) => say("asks.allow_tool", &[("tool", permission_title(ask).into())]),
                    None if chat.cut.as_ref().is_some_and(Option::is_some) => {
                        say("cut_short.line", &[])
                    }
                    None => String::new(),
                };
                let mut pending = row(tag, None);
                pending.permission = first
                    .filter(|ask| {
                        ask.tool.as_ref().and_then(Option::as_deref) != Some("AskUserQuestion")
                    })
                    .cloned();
                out.pending.push(pending);
            } else if chat.state == Some(SessionState::Working)
                || chat.task_runs.as_ref().is_some_and(|runs| !runs.is_empty())
            {
                let model = ModelChoices::offered(app, Some(key))
                    .shown(chat.model.clone().flatten().as_deref());
                let mut running = row(String::new(), model);
                running.runs = chat
                    .task_runs
                    .clone()
                    .unwrap_or_default()
                    .iter()
                    .map(|run| {
                        let name = say(
                            "inbox_reply.task",
                            &[("task", run.name.clone().unwrap_or_default().into())],
                        );
                        (name, run.asking == Some(true))
                    })
                    .collect();
                out.running.push(running);
            }
        }
    }
    out.pending = nested(std::mem::take(&mut out.pending));
    out.running = nested(std::mem::take(&mut out.running));
    let nothing = out.asks.is_empty()
        && out.replied.is_empty()
        && out.dismissed.is_empty()
        && out.pending.is_empty()
        && out.running.is_empty()
        && out.warnings.is_empty();
    if nothing {
        out.empty = Some(say(
            if total > 0 && filters.any() {
                "find.no_matches"
            } else {
                "inbox.nothing"
            },
            &[],
        ));
    }
    out
}

/// The Bots the Inbox's Bots filter lists: those asking, and those listed.
pub fn inbox_bots(app: &AppState) -> Vec<String> {
    let mut names = BTreeSet::new();
    for remote in app.hosts.remotes.values() {
        for ask in &remote.inbox {
            if ask.bot.as_ref().is_some_and(Option::is_some)
                || ask.run.as_ref().is_some_and(Option::is_some)
            {
                names.insert(asker(remote, ask));
            }
        }
        for chat in remote
            .chats
            .iter()
            .filter(|c| c.bot.as_ref().is_some_and(Option::is_some))
        {
            if chat.archived != Some(true) {
                names.insert(desktop::chat_title(chat));
            }
        }
    }
    names.into_iter().filter(|n| !n.is_empty()).collect()
}

/// Many asks dismissed at once (Dismiss All, or those selected: BaudeInternal#665), each through its own host's
/// inbox_dismiss, sixteen at a time; quiet: their askers aren't told. Err: how many couldn't be (their host not
/// connected, or it refused), and the first reason why.
pub async fn dismiss_many(network: &crate::network::Network, asks: &[HostItem], quiet: bool) -> Result<(), (usize, String)> {
    // (owned futures, gathered first: a stream over the borrowing map can't be spawned)
    let calls: Vec<_> = asks.iter().map(|item| {
        let client = network.client(&item.host);
        let id = item.id.clone();
        async move {
            match client {
                Some(c) => c.inbox_dismiss(&id, quiet).await.map_err(|e| e.to_string()),
                None => Err(crate::copy::say("sidebar.no_connection", &[])),
            }
        }
    }).collect();
    // (sixteen at a time: hundreds sent at once would wait their turn on a host past their own timeouts, said failed
    // though they went through)
    use futures_util::StreamExt as _;
    let failed: Vec<String> = futures_util::stream::iter(calls)
        .buffer_unordered(16)
        .filter_map(|r| async move { r.err() })
        .collect()
        .await;
    match failed.first() {
        None => Ok(()),
        Some(why) => Err((failed.len(), why.clone())),
    }
}

/// What the Inbox asks of an ask's host, and of a chat waiting on the person.
impl crate::connection::Client {
    /// A button of the ask pressed, with its form's values, on the version it was shown.
    pub async fn inbox_press(
        &self,
        ask: &str,
        button: usize,
        // Schema InboxPress.values holds arbitrary dynamic form field values (string/number/bool).
        values: serde_json::Map<String, serde_json::Value>,
        version: Option<i64>,
    ) -> Result<(), crate::connection::Error> {
        use baude_wire::types::{InboxAnswered, InboxPress, InboxPressOp};
        let _: InboxAnswered = self
            .call(&InboxPress {
                op: InboxPressOp::Value,
                req: None,
                trace: None,
                ask: ask.to_owned(),
                button: (button as i64).into(),
                values: Some(Some(values.into_iter().collect())),
                r#as: None,
                version: version.map(|v| Some(v.into())),
            })
            .await?;
        Ok(())
    }

    /// Closed without answering; quiet: its asker isn't told.
    pub async fn inbox_dismiss(
        &self,
        ask: &str,
        quiet: bool,
    ) -> Result<(), crate::connection::Error> {
        use baude_wire::types::{InboxDismiss, InboxDismissOp, InboxDone};
        let _: InboxDone = self
            .call(&InboxDismiss {
                op: InboxDismissOp::Value,
                req: None,
                trace: None,
                ask: ask.to_owned(),
                quiet: Some(quiet),
            })
            .await?;
        Ok(())
    }

    /// A stopped ask taken out of every Inbox.
    pub async fn inbox_remove(&self, ask: &str) -> Result<(), crate::connection::Error> {
        use baude_wire::types::{InboxDone, InboxRemove, InboxRemoveOp};
        let _: InboxDone = self
            .call(&InboxRemove {
                op: InboxRemoveOp::Value,
                req: None,
                trace: None,
                ask: ask.to_owned(),
            })
            .await?;
        Ok(())
    }

    /// What a working chat's turn's tools look at now (the Inbox's Running's pictures): its browser's page, small, and
    /// its terminal's last lines.
    pub async fn peek(&self, session: &str) -> Result<Peeked, crate::connection::Error> {
        use base64::Engine;
        use baude_wire::types::{Peek, PeekOp, PeekReply};
        let reply: PeekReply = self.call(&Peek { op: PeekOp::Value, req: None, trace: None, session: session.to_owned() }).await?;
        Ok(Peeked {
            browser: reply.browser.and_then(|b| base64::engine::general_purpose::STANDARD.decode(b.jpeg.as_bytes()).ok()),
            terminal: reply.terminal.unwrap_or_default(),
        })
    }

    /// A usage alert dismissed in every app till its window resets.
    pub async fn usage_alert_dismiss(
        &self,
        alert: &UsageAlert,
    ) -> Result<(), crate::connection::Error> {
        use baude_wire::types::{Accepted, UsageAlertDismiss, UsageAlertDismissOp};
        let _: Accepted = self
            .call(&UsageAlertDismiss {
                op: UsageAlertDismissOp::Value,
                req: None,
                trace: None,
                key: alert.key.clone(),
                window: alert.window.clone(),
                resets: Some(alert.resets.clone()),
            })
            .await?;
        Ok(())
    }

    /// A chat's permission answered: allowed, or denied as the desktop denies it.
    pub async fn answer_permission(
        &self,
        session: &str,
        request_id: &str,
        allow: bool,
    ) -> Result<(), crate::connection::Error> {
        let answer = if allow { PermissionAnswer::Allow } else { PermissionAnswer::Deny };
        self.answer_permission_as(session, request_id, answer).await
    }

    /// A tool's ask answered as the person did: allowed, denied, AskUserQuestion's questions
    /// skipped, or answered (the call's input with its answers, sent back as what it runs with).
    pub async fn answer_permission_as(
        &self,
        session: &str,
        request_id: &str,
        answer: PermissionAnswer,
    ) -> Result<(), crate::connection::Error> {
        #[derive(serde::Serialize)]
        struct ControlResponse<'a> {
            #[serde(rename = "type")]
            kind: &'static str,
            response: ControlResponseBody<'a>,
        }
        #[derive(serde::Serialize)]
        struct ControlResponseBody<'a> {
            subtype: &'static str,
            request_id: &'a str,
            response: PermissionOutcome,
        }
        #[derive(serde::Serialize)]
        struct PermissionOutcome {
            behavior: &'static str,
            #[serde(skip_serializing_if = "Option::is_none")]
            message: Option<&'static str>,
            // (the call's own input, its answers added: the agent's tool's data, passed through)
            #[serde(rename = "updatedInput", skip_serializing_if = "Option::is_none")]
            updated_input: Option<serde_json::Value>,
        }
        let response = match answer {
            PermissionAnswer::Allow => PermissionOutcome { behavior: "allow", message: None, updated_input: None },
            PermissionAnswer::Deny => {
                PermissionOutcome { behavior: "deny", message: Some("The user denied this tool use."), updated_input: None }
            }
            PermissionAnswer::Skip => PermissionOutcome {
                behavior: "deny",
                message: Some("The user chose not to answer. Carry on without their answers, or ask in your reply."),
                updated_input: None,
            },
            PermissionAnswer::Answered(input) => {
                PermissionOutcome { behavior: "allow", message: None, updated_input: Some(input) }
            }
        };
        self.send_agent_msg(
            session,
            &ControlResponse {
                kind: "control_response",
                response: ControlResponseBody {
                    subtype: "success",
                    request_id,
                    response,
                },
            },
        )
        .await
    }

    /// folder trusted for Claude in config (the session's host's .claude.json: its trust dialog's
    /// hasTrustDialogAccepted), its rules taken from Claude's next start there (trust_folder).
    pub async fn trust_folder(&self, session: &str, folder: &str, config: &str) -> Result<(), crate::connection::Error> {
        let message = crate::wire::types::TrustFolder {
            op: Default::default(),
            req: None,
            trace: None,
            session: session.to_owned(),
            folder: folder.to_owned(),
            config: config.to_owned(),
        };
        match self.call_or_error::<_, crate::wire::types::Trusted>(&message).await? {
            Ok(_) => Ok(()),
            Err(why) => Err(crate::connection::Error::Protocol(why.error.to_string())),
        }
    }

    /// tool allowed whenever the session's agent asks for it from now on, as its host keeps it (asks.always_allow).
    pub async fn always_allow(&self, session: &str, tool: &str) -> Result<(), crate::connection::Error> {
        let message = crate::wire::types::AlwaysAllow {
            op: Default::default(),
            req: None,
            trace: None,
            session: session.to_owned(),
            tools: None,
            add: Some(vec![tool.to_owned()]),
        };
        match self.call_or_error::<_, crate::wire::types::Allowed>(&message).await? {
            Ok(_) => Ok(()),
            Err(why) => Err(crate::connection::Error::Protocol(why.error.to_string())),
        }
    }
}

/// How a tool's ask was answered (answer_permission_as).
pub enum PermissionAnswer {
    Allow,
    Deny,
    /// AskUserQuestion's questions not answered.
    Skip,
    /// AskUserQuestion's questions answered: the call's input with its answers ({question: label(s)}) added.
    Answered(serde_json::Value),
}

#[cfg(test)]
mod next_tests {
    use super::*;

    fn ask(id: &str, status: &str) -> AskRef {
        let ask: InboxAsk = serde_json::from_value(serde_json::json!({
            "id": id, "session": "s", "at": 1.0, "status": status, "versions": [], "comments": [],
        }))
        .unwrap();
        AskRef { host: "h".into(), ask, asker: String::new(), host_label: String::new(), alive: true, bot_face: None }
    }

    #[test]
    fn pending_includes_permissions_and_interrupted_chats_but_not_running_rows() {
        let mut app = AppState::default();
        let mut host = crate::hosts::Remote::new(0, "test".into(), crate::wire::types::Where::default(), crate::hosts::FoundBy::Local);
        host.chats = serde_json::from_str(r#"[
            {"id":"waiting","state":"waiting"},
            {"id":"cut","state":"stopped","cut":10},
            {"id":"permission","state":"waiting","asks":[{"request_id":"r","tool":"Bash","input":{"description":"Build preview"}}]},
            {"id":"running","state":"working","model":"claude-opus-4-6"},
            {"id":"old","state":"waiting","archived":true}
        ]"#).unwrap();
        app.hosts.remotes.insert("test".into(), host);
        let all = BTreeSet::new();
        let view = inbox(&app, &Filters { query: "", hosts: &all, bots: &all }, 11.);
        assert_eq!(waiting_count(&app), 3);
        assert_eq!(view.pending.len(), 3);
        assert!(view.pending.iter().any(|row| row.chat.id == "waiting" && row.permission.is_none()));
        let permission = view.pending.iter().find(|row| row.chat.id == "permission").unwrap();
        assert_eq!(permission.permission.as_ref().unwrap().request_id, "r");
        assert!(permission.tag.contains("Build preview"));
        assert!(view.pending.iter().any(|row| row.chat.id == "cut" && row.permission.is_none()));
        assert_eq!(view.running.len(), 1);
        assert_eq!(view.running[0].chat.id, "running");
    }

    #[test]
    fn restart_preserves_tab_order_and_selection_across_hosts() {
        use crate::restart::{InboxState, WindowState};
        let item = |host: &str| HostItem { host: host.into(), id: "ask".into() };
        let inbox = InboxState { shown: true, asks: vec![item("two"), item("one")], ask: Some(item("one")) };
        let window = WindowState { inbox: Some(inbox.clone()), ..Default::default() };
        let restored: WindowState = serde_json::from_slice(&serde_json::to_vec(&window).unwrap()).unwrap();
        assert_eq!(restored.inbox, Some(inbox));
    }

    #[test]
    fn repeated_heading_is_removed_only_from_the_card() {
        let ask = ask("a", "waiting");
        let mut version: InboxVersion = serde_json::from_str(r###"{
            "at":1.0,"title":"Nightly build","body":"## Nightly build\n\nChoose settings",
            "pictures":[],"buttons":[],"form":[]
        }"###).unwrap();
        assert_eq!(crate::inboxask::body(&ask, &version, true), "Choose settings");
        assert_eq!(crate::inboxask::body(&ask, &version, false), version.body);
        version.body = "# Something else".to_owned();
        assert_eq!(crate::inboxask::body(&ask, &version, true), version.body);
    }

    #[test]
    fn history_returns_to_latest_on_revision() {
        let mut a = ask("a", "waiting");
        let v: InboxVersion = serde_json::from_str(r#"{"at":1,"body":"First","pictures":[],"buttons":[],"form":[]}"#).unwrap();
        a.ask.versions = vec![v.clone(), v.clone()];
        assert_eq!(a.shown_revision(None), 2);
        assert_eq!(a.shown_revision(Some((1, 2))), 1);
        a.ask.versions.push(v);
        assert_eq!(a.shown_revision(Some((1, 2))), 3);
    }

    #[test]
    fn filters_do_not_conclude_open_tabs() {
        let mut app = AppState::default();
        let mut host = Remote::new(0, "h".into(), crate::wire::types::Where::default(), crate::hosts::FoundBy::Local);
        let waiting = ask("a", "waiting");
        let item = waiting.item();
        host.inbox = vec![waiting.ask];
        app.hosts.remotes.insert("h".into(), host);
        let all = BTreeSet::new();
        let filtered = inbox(&app, &Filters { query: "unmatched", bots: &all, hosts: &all }, 0.);
        assert!(filtered.asks.is_empty());
        assert_eq!(open_tab(&app, &item).unwrap().ask.status, InboxAskStatus::Waiting);
        app.hosts.remotes.get_mut("h").unwrap().inbox[0].status = InboxAskStatus::Answered;
        assert!(open_tab(&app, &item).is_none());
    }

    #[test]
    fn the_next_open_one_never_a_stale_one() {
        let item = |id: &str| HostItem { host: "h".into(), id: id.into() };
        // (b answered, the list read again: c, its next, answered meanwhile on another head; d's next)
        let fresh = [ask("a", "waiting"), ask("b", "answered"), ask("c", "answered"), ask("d", "waiting")];
        assert_eq!(next_open(&fresh, &item("b"), 1), Some(item("d")));
        // (the last answered: the nearest before it)
        let fresh = [ask("a", "waiting"), ask("b", "waiting"), ask("c", "waiting")];
        assert_eq!(next_open(&fresh, &item("c"), 2), Some(item("b")));
        // (the answered one still listed as waiting, its host not told yet: never it)
        assert_eq!(next_open(&[ask("a", "waiting")], &item("a"), 0), None);
    }

    #[test]
    fn gallery_newest_ask_first_body_pictures_then_the_rest_by_day() {
        let pictured = |id: &str, at: f64, body: &str, names: &[&str]| {
            let pictures: Vec<_> = names.iter().map(|n| serde_json::json!({"name": n, "mime": "image/png", "size": 1})).collect();
            let ask: InboxAsk = serde_json::from_value(serde_json::json!({
                "id": id, "session": "s", "at": at, "status": "waiting", "comments": [],
                "versions": [{"at": at, "body": body, "pictures": pictures, "buttons": [], "form": []}],
            }))
            .unwrap();
            AskRef { host: "h".into(), ask, asker: String::new(), host_label: String::new(), alive: true, bot_face: None }
        };
        let now = 1_000_000_000.0;
        let inbox = Inbox {
            asks: vec![
                pictured("old", now - 3. * 86_400., "", &["o.png"]),
                pictured("new", now - 60., "see ![the second](b.png)", &["a.png", "b.png"]),
            ],
            ..Default::default()
        };
        let days = gallery(&inbox, now);
        let shown: Vec<(&str, &str)> = days.iter().flat_map(|d| d.pictures.iter().map(|(a, p)| (a.ask.id.as_str(), p.name.as_str()))).collect();
        // (the newer ask first; its body's picture before the rest it lists)
        assert_eq!(shown, [("new", "b.png"), ("new", "a.png"), ("old", "o.png")]);
        assert_eq!(days.len(), 2);
        assert_eq!(days[0].label, crate::copy::say("sidebar.today", &[]));
    }
}
