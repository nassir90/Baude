//! What the desktop's sessions sidebar lists, and the names it gives chats and
//! folders.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use crate::{
    copy::say,
    size::{self, Bytes},
    state::{AppState, HiddenChat, HostItem, Settings, SidebarGrouping, ViewState},
    when,
    wire::types::{HealthItem, HealthItemKind, Session},
};

/// One group of the sessions sidebar, as `SessionSidebar.groups` lists them: by folder, Bots first with no heading (by
/// date, they're among the chats by their time), Claude
/// Desktop's chats, then each folder (the window's own first, then by when each was last used), a folder on another
/// host with that host's name, and Archived last.
#[derive(Clone, Debug, PartialEq)]
pub struct SidebarGroup {
    pub key: String,
    pub title: String,
    /// What the heading's tooltip says: a folder's whole path.
    pub tooltip: String,
    pub rows: Vec<SidebarRow>,
    pub bots: bool,
    /// The window's own folder: its heading in the accent.
    pub current: bool,
    /// Where its heading's + starts a chat: (host key, folder); None: no folder (Bots, Claude Desktop's, Archived), or
    /// a host out of reach.
    pub start_in: Option<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SidebarRow {
    pub host: String,
    pub chat: Session,
    /// How far it's nested: a chat another started, under it.
    pub depth: usize,
    pub dot: Dot,
    /// Its host isn't connected: its row says so.
    pub dead: bool,
    /// The open chat, begun but not yet a chat its host lists (a draft): "New session", first in its folder.
    pub unsaved: bool,
    /// Its subscription is disabled, so nothing's sent to it: its row shows a muted zzz (BaudeInternal#625).
    pub asleep: bool,
}

impl SidebarRow {
    /// A Bot at the top level: drawn as a Bot's row, its picture beside it (in whichever group it's listed: by date,
    /// Bots are among the chats).
    pub fn bot_row(&self) -> bool {
        self.depth == 0 && self.chat.bot.as_ref().is_some_and(Option::is_some)
    }

    pub fn item(&self) -> HostItem {
        HostItem {
            host: self.host.clone(),
            id: self.chat.id.clone(),
        }
    }
}

/// A working chat's dot pulsing: its opacity eased from 1 to 0.25 and back, each way
/// motion.pulse (0.9 s) long, `secs` into the pulse; 0.6 still while its window isn't the one looked at.
pub fn pulse(secs: f64, looked_at: bool) -> f32 {
    if !looked_at {
        return 0.6;
    }
    static PERIOD: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    let period = *PERIOD.get_or_init(|| {
        crate::prefs::token_duration("motion.pulse").map_or(0.9, |d| d.as_secs_f64()).max(0.001)
    });
    let phase = (secs / period) % 2.;
    let ease = (1. - (std::f64::consts::PI * if phase < 1. { phase } else { 2. - phase }).cos()) / 2.;
    (1. - 0.75 * ease) as f32
}

/// How often a pulsing dot is drawn again, a second (an opacity needs few to look smooth).
pub const PULSE_FPS: u64 = 10;

/// A chat's dot in the sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dot {
    Working,
    Waiting,
    /// Its last turn ended and no head has shown it yet.
    Done,
    Inactive,
}

impl Dot {
    pub fn of(chat: &Session, dead: bool) -> Self {
        use crate::wire::types::SessionState;
        if dead {
            return Self::Inactive;
        }
        // (at work only while its agent's inferring, a turn going: background tasks or commands it left running
        // don't count, the side panel's Processes shows those; owner, 2026-12-17)
        match chat.state {
            Some(SessionState::Working) => Self::Working,
            Some(SessionState::Waiting) => Self::Waiting,
            _ if chat.cut.as_ref().is_some_and(Option::is_some) => Self::Waiting,
            _ if unseen(chat) => Self::Done,
            _ => Self::Inactive,
        }
    }

    pub fn css(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Done => "done",
            Self::Inactive => "inactive",
        }
    }
}

fn unseen(chat: &Session) -> bool {
    chat.ended.as_ref().and_then(Option::as_ref).is_some() && chat.ended != chat.seen
}

/// The open chat's last turn's end to tell its host as seen (wire's Seen): ended and not
/// seen yet, and this head has its transcript up to that end. Some((the end's uuid, upto)): tell it, once per end;
/// the host then tells every head, each taking back its dot and its notification. The head says when it's shown
/// (its window in front, the chat on screen, scrolled to its end).
pub fn seen_to_tell(app: &crate::state::AppState, item: &crate::state::HostItem) -> Option<(String, i64)> {
    let chat = app.session(item)?;
    if !unseen(chat) {
        return None;
    }
    let end = chat.ended.clone().flatten()?;
    let remote = app.hosts.remotes.get(&item.host)?;
    let transcript = remote.transcripts.get(&item.id)?;
    let need = end.size.as_i64().unwrap_or(i64::MAX);
    // (as far as it's fetched; attached, every frame since come as it was said: up to the end)
    let fetched = transcript.chunks.values().map(|c| c.next).max().unwrap_or(0).max(transcript.size) as i64;
    let upto = if remote.attached.contains_key(&item.id) { fetched.max(need) } else { fetched };
    (upto >= need).then_some((end.uuid, upto))
}

/// When a chat was last used: the last thing said in it, else its transcript's time.
pub fn last_used(chat: &Session) -> f64 {
    [&chat.said, &chat.updated, &chat.created]
        .into_iter()
        .find_map(|time| time.as_ref()?.as_ref()?.as_f64())
        .unwrap_or(0.0)
}

/// When a chat was made: its `created` timestamp, falling back to `last_used`.
pub fn made_at(chat: &Session) -> f64 {
    chat.created
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(|n| n.as_f64())
        .unwrap_or_else(|| last_used(chat))
}

fn date_group_rank(key: &str) -> u32 {
    if let Some(rest) = key.strip_prefix("date:") {
        if rest == "older" {
            u32::MAX
        } else {
            rest.parse::<u32>().unwrap_or(u32::MAX - 1)
        }
    } else {
        u32::MAX
    }
}

/// A folder as people say it: under home, with ~.
pub fn pretty_path(path: &str, home: Option<&str>) -> String {
    match home.filter(|home| !home.is_empty()) {
        Some(home) if path == home => "~".into(),
        Some(home) => path
            .strip_prefix(home)
            .filter(|rest| rest.starts_with('/'))
            .map_or_else(|| path.to_owned(), |rest| format!("~{rest}")),
        None => path.to_owned(),
    }
}

/// A folder's last part, as a group's heading shows it.
pub fn folder_name(folder: &str) -> &str {
    Path::new(folder.trim_end_matches('/'))
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(folder)
}

/// Claude Desktop's per-chat scratch folders, a Mac's and Linux's: one "No folder" group.
const SCRATCH_MARKS: [&str; 2] = [
    "/.config/Claude/scratch-workspaces/",
    "/Library/Application Support/Claude/scratch-workspaces/",
];

pub fn is_scratch(path: &str) -> bool {
    SCRATCH_MARKS.iter().any(|mark| path.contains(mark))
}

/// A folder group's key, the name its heading shows and its tooltip:
/// no folder known is "?", Claude Desktop's scratch folders are "scratch".
pub fn folder_group(cwd: Option<&str>, home: Option<&str>) -> (String, String, String) {
    match cwd.filter(|cwd| !cwd.is_empty()) {
        None => {
            let name = say("sidebar.unknown_folder", &[]);
            ("?".into(), name.clone(), name)
        }
        Some(cwd) if is_scratch(cwd) => {
            let name = say("chats.no_folder_desktop", &[]);
            ("scratch".into(), name.clone(), name)
        }
        Some(cwd) => {
            let pretty = pretty_path(cwd, home);
            (cwd.to_owned(), folder_name(&pretty).to_owned(), pretty)
        }
    }
}

/// A chat's name: its Bot's, else its title, else "New session".
pub fn chat_title(chat: &Session) -> String {
    chat.bot
        .as_ref()
        .and_then(Option::as_ref)
        .map(|bot| bot.name.as_str())
        .or(chat.title.as_ref().and_then(Option::as_deref))
        .filter(|title| !title.trim().is_empty())
        .map_or_else(|| say("sidebar.new_session", &[]), str::to_owned)
}

/// The title a chat begun with typed will have from its host: the same words, read the same way ("" none yet).
pub fn pending_title(typed: &str) -> String {
    baude_plaintext::title(typed)
}

/// Meta's own conversations left out of the left bar (they're its page's): the one going (meta, its host and id) and
/// those Settings.meta_chats keeps.
pub fn hide_meta_chats(groups: &mut [SidebarGroup], meta: Option<&HostItem>, kept: &[String]) {
    if meta.is_none() && kept.is_empty() {
        return;
    }
    for group in groups.iter_mut() {
        group.rows.retain(|r| !meta.is_some_and(|m| r.host == m.host && r.chat.id == m.id) && !kept.contains(&r.chat.id));
    }
}

/// A right-click → New session not sent yet (nothing started or billed till it is), shown where the chat will be:
/// a grey row under its parent, after the parent's own children, titled as its host will title it from the first
/// words typed (pending_title), "New session" till then. Its id is empty: a row to see, not to open.
/// Placed only where the parent's listed; false if it isn't (filtered out, folded away).
pub fn place_pending(groups: &mut [SidebarGroup], parent: &HostItem, typed: &str) -> bool {
    let title = pending_title(typed);
    for group in groups.iter_mut() {
        let Some(at) = group.rows.iter().position(|r| r.host == parent.host && r.chat.id == parent.id) else {
            continue;
        };
        let depth = group.rows[at].depth;
        let after = group.rows[at + 1..].iter().position(|r| r.depth <= depth).map_or(group.rows.len(), |n| at + 1 + n);
        let chat = Session {
            title: (!title.is_empty()).then(|| Some(title.clone())),
            draft: Some(true),
            ..Session::default()
        };
        group.rows.insert(
            after,
            SidebarRow { host: parent.host.clone(), chat, depth: depth + 1, dot: Dot::Inactive, dead: false, unsaved: true, asleep: false },
        );
        return true;
    }
    false
}

#[cfg(test)]
mod pending_tests {
    use super::*;

    fn row(id: &str, depth: usize) -> SidebarRow {
        SidebarRow {
            host: "h".into(),
            chat: Session { id: id.into(), ..Session::default() },
            depth,
            dot: Dot::Inactive,
            dead: false,
            unsaved: false,
            asleep: false,
        }
    }

    #[test]
    fn a_pending_child_sits_after_its_parents_children() {
        let mut groups = vec![SidebarGroup {
            key: "g".into(),
            title: String::new(),
            tooltip: String::new(),
            rows: vec![row("a", 0), row("a1", 1), row("a11", 2), row("b", 0)],
            bots: false,
            current: false,
            start_in: None,
        }];
        let parent = HostItem { host: "h".into(), id: "a".into() };
        assert!(place_pending(&mut groups, &parent, "  fix the   build\nplease "));
        let rows = &groups[0].rows;
        assert_eq!(rows[3].chat.id, "");
        assert_eq!(rows[3].depth, 1);
        assert!(rows[3].unsaved);
        assert_eq!(chat_title(&rows[3].chat), "fix the build please");
        assert_eq!(rows[4].chat.id, "b");
        let mut empty = groups.clone();
        empty[0].rows.remove(3);
        place_pending(&mut empty, &parent, "");
        assert_eq!(chat_title(&empty[0].rows[3].chat), say("sidebar.new_session", &[]));
        assert!(!place_pending(&mut groups, &HostItem { host: "h".into(), id: "zz".into() }, "x"));
    }
}

/// One line describing a host's health item, using schema/copy/health.json.
pub fn health_item_label(item: &HealthItem) -> String {
    match item.kind {
        HealthItemKind::Memory => say("health.memory_pressure", &[]),
        HealthItemKind::Disk => say("health.disk_pressure", &[]),
        HealthItemKind::Oom => {
            let time = item
                .at
                .as_ref()
                .and_then(|n| n.as_ref()?.as_f64())
                .map(|at| crate::when::clock_when(at, crate::when::now()))
                .unwrap_or_default();
            say("health.oom", &[("time", time.into())])
        }
    }
}

/// A row of the health light's list: its icon, its title, and what's under it.
#[derive(Clone, Debug, PartialEq)]
pub struct HealthRow {
    pub icon: &'static str,
    pub title: String,
    pub sub: Option<String>,
}

/// The health light's rows for a host's health items: memory pressure; disk pressure and how much is free; an OOM
/// kill and when.
pub fn health_rows(health: &crate::wire::types::Health) -> Vec<HealthRow> {
    health
        .items
        .iter()
        .map(|item| {
            let disk = item.kind == HealthItemKind::Disk;
            let sub = disk.then(|| {
                let free = item.free.clone().flatten().and_then(|n| n.as_i64()).map(|n| n as f64);
                say("health.disk_free", &[("free", size::said(free, Bytes::Memory).into())])
            });
            HealthRow { icon: if disk { "drive-harddisk-symbolic" } else { "dialog-warning-symbolic" }, title: health_item_label(item), sub }
        })
        .collect()
}

/// A scene's health (--scene health-sample): disk pressure with 600 MB free, an OOM kill an hour ago, and the memory
/// the host (180 MB) and its agents (2.4 GB) take of 16 GB.
pub fn health_scene() -> crate::wire::types::Health {
    serde_json::from_value(serde_json::json!({
        "items": [
            {"kind": "disk", "free": 600_000_000},
            {"kind": "oom", "at": crate::when::now() - 3600.0},
        ],
        "memory": {"total": 17_179_869_184_i64, "host": 188_743_680, "agents": 2_576_980_378_i64},
    }))
    .unwrap_or_default()
}

/// The line under them: the memory the host and its agents take, of the machine's; None while that isn't told.
pub fn health_memory_line(health: &crate::wire::types::Health) -> Option<String> {
    let mem = &health.memory;
    let n = |v: &Option<Option<baude_wire::Integer>>| v.clone().flatten().and_then(|i| i.as_i64());
    let total = n(&mem.total)?;
    let b = |n: Option<i64>| size::said(n.map(|n| n as f64), Bytes::Memory);
    Some(say(
        "health.memory_line",
        &[("host", b(n(&mem.host)).into()), ("agents", b(n(&mem.agents)).into()), ("total", b(Some(total)).into())],
    ))
}

/// The Groups filter's groups: Desktop first while there are Claude
/// Desktop's chats (or the terminal's) here or on a host, then each group by name (those made, those chats are put
/// in, those hosts' chats were started in), then No group ("").
pub fn filter_groups(app: &AppState, settings: &crate::state::Settings) -> Vec<String> {
    let mut all: BTreeSet<String> = app.hosts.groups().into_iter().collect();
    all.extend(settings.group_names.clone().unwrap_or_default());
    all.extend(settings.chat_groups.clone().unwrap_or_default().into_values());
    let desktop = say("sidebar.desktop_group", &[]);
    let listed_only = app.hosts.remotes.values().flat_map(|r| &r.chats).any(|c| c.desktop == Some(true) || c.taken_up == Some(false));
    let first = (all.remove(&desktop) || listed_only).then_some(desktop);
    all.remove("");
    let mut rest: Vec<String> = all.into_iter().collect();
    rest.sort_by_key(|g| g.to_lowercase());
    first.into_iter().chain(rest).chain([String::new()]).collect()
}

/// A chat's row's tooltip: its name, its folder, the host it's on when
/// that's another machine's (deactivated, or not reachable since when), the messages held for it, its group and the
/// worktree it's in.
pub fn row_tip(app: &AppState, view: &ViewState, row: &SidebarRow) -> String {
    let chat = &row.chat;
    let cwd = chat.cwd.as_ref().and_then(Option::as_deref).filter(|c| !c.is_empty());
    let mut tip = vec![chat_title(chat)];
    // (another operator's: whose)
    let theirs = chat.operator.as_ref().and_then(Option::as_deref).filter(|o| !crate::operators::mine(app, Some(o)));
    tip.extend(theirs.map(|o| crate::operators::Roster::read(app).person(o).name));
    tip.extend(cwd.map(str::to_owned));
    let remote = app.hosts.remotes.get(&row.host);
    if let Some(r) = remote.filter(|r| !r.mine() && !r.is_local()) {
        let name = r.label().unwrap_or(&r.key);
        let host = match r.address.dest.as_deref().filter(|d| *d != name) {
            Some(dest) => format!("{name} ({dest})"),
            None => name.to_owned(),
        };
        tip.push(if r.deactivated {
            say("sidebar.tip_on_deactivated", &[("host", host.into())])
        } else if row.dead && r.seen > 0. {
            say("sidebar.tip_on_unreachable", &[("host", host.into()), ("ago", crate::when::time_ago(r.seen).into())])
        } else {
            say("sidebar.tip_on", &[("host", host.into())])
        });
    }
    let held = chat.held.as_ref().map_or(0, Vec::len);
    if held > 0 {
        tip.push(say("sidebar.tip_held", &[("n", (held as i64).into())]));
    }
    let group = group_of(app, view, &row.host, chat);
    if !group.is_empty() {
        tip.push(say("sidebar.tip_group", &[("group", group.into())]));
    }
    if let Some((folder, rest)) = cwd.and_then(|c| c.split_once(WORKTREES)) {
        let home = remote.and_then(|r| r.info.as_ref()).and_then(|i| i.home.as_deref());
        let name = rest.split('/').next().unwrap_or(rest);
        tip.push(say("sidebar.tip_worktree", &[("name", name.into()), ("folder", pretty_path(folder, home).into())]));
    }
    tip.join("\n")
}

/// All the sessions sidebar's lists are made of (sidebar_groups, row_tips): while it's the same, so are they. Working
/// them out for a thousand chats at each word an agent wrote took the window's thread 8 ms (BaudeInternal#582).
#[derive(Clone, Debug, PartialEq)]
pub struct ListedBy {
    listings: u64,
    /// (some are said by how long ago)
    pub(crate) minute: i64,
    here: Option<HostItem>,
    selected: Option<HostItem>,
    groups: BTreeSet<String>,
    chat_groups: BTreeMap<String, String>,
    hidden: BTreeMap<String, HiddenChat>,
    hosts: BTreeSet<String>,
    grouping: SidebarGrouping,
    query: String,
    meta: Option<HostItem>,
    meta_chats: Vec<String>,
}

impl ListedBy {
    /// meta, meta_chats: the chats left out after (hide_meta_chats).
    pub fn of(app: &AppState, view: &ViewState, here: Option<&HostItem>, meta: Option<&HostItem>, meta_chats: &[String]) -> Self {
        Self {
            listings: app.listings,
            minute: (when::now() / 60.) as i64,
            here: here.cloned(),
            selected: view.selected_chat.clone(),
            groups: view.sidebar_groups.clone(),
            chat_groups: view.chat_groups.clone(),
            hidden: view.hidden_remote.clone(),
            hosts: view.sidebar_hosts.clone(),
            grouping: view.sidebar_grouping,
            query: view.sidebar_query.clone(),
            meta: meta.cloned(),
            meta_chats: meta_chats.to_vec(),
        }
    }
}

/// Every row's tooltip (row_tip), by its chat.
pub fn row_tips(app: &AppState, view: &ViewState, groups: &[SidebarGroup]) -> std::collections::HashMap<HostItem, String> {
    groups.iter().flat_map(|g| &g.rows).map(|r| (r.item(), row_tip(app, view, r))).collect()
}

/// Where Claude Code and Claude Desktop make a chat's worktree, in its repository's folder.
const WORKTREES: &str = "/.claude/worktrees/";

/// What's in the way of the host New session's on, as a chat on it says it: None while
/// it's there; deactivated; out of reach, and why; not known yet (forgotten, or a member not listed yet), looked for.
/// name: what it was called when it was picked, for one not known.
pub fn host_state(app: &AppState, key: &str, name: &str) -> Option<String> {
    match app.hosts.known(key) {
        Some(r) => r.in_the_way(r.label().unwrap_or(name)),
        None => Some(say("hosts.looking", &[("host", name.into())])),
    }
}

/// What becomes of the New session open, once another host's picked beside it (draft_move).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftMove {
    /// Nothing to move: it's there already, or something's been sent in it.
    Stay,
    /// Not yet: its own host hasn't listed it, or the host picked isn't reached.
    Wait,
    /// Begun again on the host picked.
    Move,
}

/// Whether the chat open moves to the host picked beside New session: only one with nothing sent in it yet.
pub fn draft_move(app: &AppState, open: &HostItem, host: &str) -> DraftMove {
    if open.host == host {
        return DraftMove::Stay;
    }
    let listed = app.hosts.remotes.get(&open.host).and_then(|r| r.chats.iter().find(|c| c.id == open.id));
    match listed {
        Some(chat) if chat.draft != Some(true) => DraftMove::Stay,
        Some(_) if app.hosts.remotes.get(host).is_some_and(crate::hosts::Remote::alive) => DraftMove::Move,
        _ => DraftMove::Wait,
    }
}

/// A chat's group as the sidebar has it: the one it's been put in, else the one it was started in, else its host's.
fn group_of<'a>(app: &'a AppState, view: &'a ViewState, host: &str, chat: &'a Session) -> &'a str {
    view.chat_groups
        .get(&chat.id)
        .map(String::as_str)
        .or(chat.group.as_ref().and_then(Option::as_deref))
        .or_else(|| app.hosts.remotes.get(host)?.info.as_ref()?.group.as_deref())
        .unwrap_or("")
}

/// The group a new chat's put in: the one group picked in the Groups filter; else, the
/// chats listed all in one group, that one (not counting the open one not written in yet, an archived one, nor one a
/// Bot or another chat started); none picked, no group (""); else the open chat's, if it's one of those picked.
pub fn new_chat_group(app: &AppState, view: &ViewState, listed: &[SidebarGroup]) -> String {
    let picked = &view.sidebar_groups;
    if picked.len() == 1 {
        return picked.iter().next().cloned().unwrap_or_default();
    }
    let groups: BTreeSet<&str> = listed
        .iter()
        .filter(|g| g.key != "archived")
        .flat_map(|g| &g.rows)
        .filter(|r| !r.unsaved && !r.chat.id.is_empty() && r.chat.spawned_by.as_ref().and_then(Option::as_ref).is_none())
        .map(|r| group_of(app, view, &r.host, &r.chat))
        .collect();
    if groups.len() == 1 {
        return groups.into_iter().next().unwrap_or_default().to_owned();
    }
    if picked.is_empty() {
        return String::new();
    }
    let open = view.selected_chat.as_ref().and_then(|item| Some(group_of(app, view, &item.host, app.session(item)?))).unwrap_or("");
    if picked.contains(open) { open.to_owned() } else { String::new() }
}

/// A new chat's group (new_chat_group) picked in the Groups filter too, if it isn't, so the chat's listed
pub fn put_in(view: &mut ViewState, group: &str) {
    if !view.sidebar_groups.is_empty() {
        view.sidebar_groups.insert(group.to_owned());
    }
}

/// A group's name as the Groups filter shows it: No group for "".
pub fn group_label(group: &str) -> String {
    if group.is_empty() { say("sidebar.no_group", &[]) } else { group.to_owned() }
}

/// The sidebar's groups for every host listed. here: the window's folder (its host, the folder as its id), first
/// among folders and its heading in the accent. disk: this machine's chats on disk (disk::list), listed under the
/// local host where it doesn't list them itself.
pub fn sidebar_groups(
    app: &AppState,
    view: &ViewState,
    here: Option<&HostItem>,
    disk: &[Session],
) -> Vec<SidebarGroup> {
    sidebar_groups_at(app, view, here, disk, when::now())
}

pub fn sidebar_groups_at(
    app: &AppState,
    view: &ViewState,
    here: Option<&HostItem>,
    disk: &[Session],
    now: f64,
) -> Vec<SidebarGroup> {
    struct Entry<'a> {
        host: &'a str,
        label: String,
        home: Option<&'a str>,
        own: bool,
        alive: bool,
        dead: bool,
        chat: &'a Session,
    }

    let words: Vec<String> = view
        .sidebar_query
        .split_whitespace()
        .map(str::to_lowercase)
        .collect();
    let grouping = view.sidebar_grouping;
    let mut entries: Vec<Entry<'_>> = Vec::new();
    for (key, remote) in &app.hosts.remotes {
        if !view.sidebar_hosts.is_empty() && !view.sidebar_hosts.contains(key) {
            continue;
        }
        let dead = !remote.alive();
        let home = remote.info.as_ref().and_then(|info| info.home.as_deref());
        let label = remote.label().unwrap_or(key).to_owned();
        let own = remote.mine() || remote.is_local();
        let on_disk = remote
            .is_local()
            .then_some(disk)
            .unwrap_or_default()
            .iter()
            .filter(|chat| !remote.chats.iter().any(|listed| listed.id == chat.id));
        // (a new chat not written in yet: left out, but the open one once it's begun, typed into or sent, as
        // "New session" first in its folder before its host has it as a chat)
        let begun = |chat: &Session| {
            view.selected_chat.as_ref().is_some_and(|s| s.host == *key && s.id == chat.id)
                && (remote
                    .chat_drafts
                    .get(&chat.id)
                    .and_then(Option::as_ref)
                    .is_some_and(|d| !d.text.trim().is_empty())
                    || matches!(
                        chat.state,
                        Some(crate::wire::types::SessionState::Working | crate::wire::types::SessionState::Waiting)
                    ))
        };
        for chat in remote
            .chats
            .iter()
            .chain(on_disk)
            .filter(|chat| chat.draft != Some(true) || begun(chat))
            // (one taken off the list while its host was away: not listed till its host's back, those under it on their own)
            .filter(|chat| !dead || !view.hidden_remote.get(&chat.id).is_some_and(|h| h.still(chat, remote.seen)))
        {
            entries.push(Entry {
                host: key.as_str(),
                label: label.clone(),
                home,
                own,
                alive: remote.alive(),
                dead,
                chat,
            });
        }
    }
    // (a chat's time and its children's, the newest; not a child's that's being written but not sent: P775)
    let tree_used = |tree: &[SidebarRow]| {
        tree.iter().filter(|r| r.depth == 0 || !r.unsaved).map(|r| last_used(&r.chat)).fold(0.0f64, f64::max)
    };
    let sort_key = |chat: &Session| match grouping {
        SidebarGrouping::Created => made_at(chat),
        SidebarGrouping::Folder | SidebarGrouping::Updated => last_used(chat),
    };
    entries.sort_by(|a, b| sort_key(b.chat).total_cmp(&sort_key(a.chat)));

    let listed: BTreeSet<&str> = entries.iter().map(|e| e.chat.id.as_str()).collect();
    // (the open chat, archived, and those up its spawned_by chain that are too: listed where they'd be, greyed, till
    // another chat's opened (BaudeInternal#406))
    let kept: BTreeSet<&str> = {
        let find = |id: &str| entries.iter().find(|e| e.chat.id == id);
        let open = view.selected_chat.as_ref().and_then(|s| entries.iter().find(|e| e.host == s.host && e.chat.id == s.id));
        let mut out = BTreeSet::new();
        if let Some(open) = open.filter(|e| e.chat.archived == Some(true)) {
            let mut at = Some(open);
            while let Some(e) = at.filter(|e| !out.contains(e.chat.id.as_str())) {
                if e.chat.archived == Some(true) {
                    out.insert(e.chat.id.as_str());
                }
                at = e.chat.spawned_by.as_ref().and_then(Option::as_deref).and_then(find);
            }
        }
        out
    };
    let archived_ids: BTreeSet<&str> = entries
        .iter()
        .filter(|e| e.chat.archived == Some(true) && !kept.contains(e.chat.id.as_str()))
        .map(|e| e.chat.id.as_str())
        .collect();
    // (an archived chat under a live one stands on its own, under Archived; forks and spawned children nest under their parent across hosts)
    fn parent_of<'a>(
        chat: &'a Session,
        listed: &BTreeSet<&str>,
        archived_ids: &BTreeSet<&str>,
    ) -> Option<&'a str> {
        if chat.spawned_by.as_ref().and_then(Option::as_deref) == Some("") {
            return None;
        }
        let candidate = chat
            .spawned_by
            .as_ref()
            .and_then(Option::as_deref)
            .filter(|id| *id != chat.id.as_str() && listed.contains(id))
            .or_else(|| {
                chat.fork_from
                    .as_ref()
                    .and_then(Option::as_deref)
                    .filter(|id| *id != chat.id.as_str() && listed.contains(id))
            })?;
        (!archived_ids.contains(chat.id.as_str()) || archived_ids.contains(candidate)).then_some(candidate)
    }
    let mut children: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (idx, entry) in entries.iter().enumerate() {
        if let Some(pid) = parent_of(entry.chat, &listed, &archived_ids) {
            children.entry(pid).or_default().push(idx);
        }
    }
    let row_of = |entry: &Entry<'_>, depth: usize| SidebarRow {
        host: entry.host.to_owned(),
        chat: entry.chat.clone(),
        depth,
        dot: Dot::of(entry.chat, entry.dead),
        dead: entry.dead,
        unsaved: entry.chat.draft == Some(true),
        asleep: !entry.dead && entry.chat.account_disabled == Some(true),
    };

    let mut groups: Vec<SidebarGroup> = Vec::new();
    let mut archived: Vec<SidebarRow> = Vec::new();
    let mut bots: Vec<Vec<SidebarRow>> = Vec::new();
    let mut latest: BTreeMap<String, f64> = BTreeMap::new();

    for entry in &entries {
        if parent_of(entry.chat, &listed, &archived_ids).is_some() {
            continue;
        }
        let chat = entry.chat;
        // (the group it's been put in, else the one it was started in, else its host's)
        let group = group_of(app, view, entry.host, chat);
        // (a chat its host lists only, Claude Code's from a terminal or Claude Desktop: in the Desktop group, hidden
        // till that's picked in the groups filter)
        // (not the chat open, nor one a search finds)
        let listed_only = chat.taken_up == Some(false);
        let open = view.selected_chat.as_ref().is_some_and(|s| s.id == chat.id && s.host == entry.host);
        if view.sidebar_groups.is_empty() && listed_only && !open && words.is_empty() {
            continue;
        }
        if !view.sidebar_groups.is_empty() && !view.sidebar_groups.contains(group) {
            continue;
        }
        let folder = chat.cwd.as_ref().and_then(Option::as_deref);
        let is_bot = chat.bot.as_ref().is_some_and(Option::is_some);
        let (folder_key, mut title, tooltip) = folder_group(folder, entry.home);
        if !entry.own && !is_bot && folder_key != "scratch" {
            title = say(
                "sidebar.folder_on_host",
                &[
                    ("folder", title.into()),
                    ("host", entry.label.as_str().into()),
                ],
            );
        }
        let mut tree = vec![row_of(entry, 0)];
        let mut seen = BTreeSet::from([chat.id.as_str()]);
        let mut stack = vec![(chat.id.as_str(), 1usize)];
        while let Some((id, depth)) = stack.pop() {
            for &child_idx in children.get(id).into_iter().flatten().rev() {
                let child = &entries[child_idx];
                if !seen.insert(child.chat.id.as_str()) {
                    continue;
                }
                let at = tree
                    .iter()
                    .position(|row| row.chat.id == id)
                    .map_or(tree.len(), |index| index + 1);
                tree.insert(at, row_of(child, depth));
                stack.push((child.chat.id.as_str(), depth + 1));
            }
        }
        if !words.is_empty() {
            let matches_any = tree.iter().any(|r| {
                let r_folder = r.chat.cwd.as_ref().and_then(Option::as_deref);
                let haystack = format!(
                    "{} {} {title} {}",
                    chat_title(&r.chat),
                    r_folder.unwrap_or_default(),
                    entry.label
                )
                .to_lowercase();
                words.iter().all(|word| haystack.contains(word))
            });
            if !matches_any {
                continue;
            }
        }
        if archived_ids.contains(chat.id.as_str()) {
            archived.extend(tree);
            continue;
        }
        // (by folder, Bots first; by date, among the chats by their time)
        if is_bot && grouping == SidebarGrouping::Folder {
            bots.push(tree);
            continue;
        }
        let tree_time = match grouping {
            SidebarGrouping::Created => made_at(chat),
            SidebarGrouping::Folder | SidebarGrouping::Updated => tree_used(&tree),
        };
        let (group_key, group_title, group_tooltip, start_in, current) =
            if chat.desktop == Some(true) || listed_only {
                let name = say("sidebar.desktop_group", &[]);
                ("desktop".to_owned(), name.clone(), name, None, false)
            } else {
                match grouping {
                    SidebarGrouping::Folder => {
                        let gkey = if entry.own {
                            folder_key.clone()
                        } else {
                            format!("remote:{}:{folder_key}", entry.host)
                        };
                        let start_in = (folder_key != "scratch"
                            && folder_key != "?"
                            && (entry.own || entry.alive))
                            .then(|| (entry.host.to_owned(), folder_key.clone()));
                        let current = here
                            .is_some_and(|here| here.host == entry.host && here.id == folder_key);
                        (gkey, title, tooltip, start_in, current)
                    }
                    SidebarGrouping::Created | SidebarGrouping::Updated => {
                        let (dkey, dlabel) = when::date_group(tree_time, now);
                        (dkey, dlabel.clone(), dlabel, None, false)
                    }
                }
            };
        let seen_time = latest.entry(group_key.clone()).or_insert(tree_time);
        *seen_time = seen_time.max(tree_time);
        match groups.iter_mut().find(|group| group.key == group_key) {
            Some(group) => {
                group.current |= current;
                group.rows.extend(tree);
            }
            None => groups.push(SidebarGroup {
                current,
                key: group_key,
                title: group_title,
                tooltip: group_tooltip,
                rows: tree,
                bots: false,
                start_in,
            }),
        }
    }
    for group in &mut groups {
        // (each group's top-level chats newest first, whichever host they're on)
        let mut trees: Vec<Vec<SidebarRow>> = Vec::new();
        for row in group.rows.drain(..) {
            if row.depth == 0 || trees.is_empty() {
                trees.push(Vec::new());
            }
            trees.last_mut().unwrap().push(row);
        }
        let tree_rank = |tree: &[SidebarRow]| match grouping {
            _ if tree[0].unsaved => f64::INFINITY,
            SidebarGrouping::Created => made_at(&tree[0].chat),
            SidebarGrouping::Folder | SidebarGrouping::Updated => tree_used(tree),
        };
        trees.sort_by(|a, b| tree_rank(b).total_cmp(&tree_rank(a)));
        group.rows = trees.into_iter().flatten().collect();
    }
    groups.sort_by(|a, b| match grouping {
        SidebarGrouping::Folder => (a.key != "desktop")
            .cmp(&(b.key != "desktop"))
            .then((!a.current).cmp(&!b.current))
            .then(latest[&b.key].total_cmp(&latest[&a.key])),
        SidebarGrouping::Created | SidebarGrouping::Updated => (a.key != "desktop")
            .cmp(&(b.key != "desktop"))
            .then(date_group_rank(&a.key).cmp(&date_group_rank(&b.key)))
            .then(latest[&b.key].total_cmp(&latest[&a.key])),
    });
    if !bots.is_empty() {
        bots.sort_by(|a, b| last_used(&b[0].chat).total_cmp(&last_used(&a[0].chat)));
        groups.insert(
            0,
            SidebarGroup {
                key: "bots".into(),
                title: say("common.bots", &[]),
                tooltip: String::new(),
                rows: bots.into_iter().flatten().collect(),
                bots: true,
                current: false,
                start_in: None,
            },
        );
    }
    if !archived.is_empty() {
        groups.push(SidebarGroup {
            key: "archived".into(),
            title: say("sidebar.archived", &[]),
            tooltip: String::new(),
            rows: archived,
            bots: false,
            current: false,
            start_in: None,
        });
    }
    groups
}

impl AppState {
    pub fn session(&self, item: &HostItem) -> Option<&Session> {
        let host = self.hosts.remotes.get(&item.host)?;
        host.chats
            .iter()
            .find(|chat| chat.id == item.id)
            .or_else(|| host.attached.get(&item.id)?.session.as_ref())
    }
}

/// A plain click selects one row, clicking the sole selection clears it, and
/// an additive click toggles just that row.
pub fn pick_filter(picks: &mut BTreeSet<String>, key: &str, additive: bool) {
    if additive {
        if !picks.remove(key) {
            picks.insert(key.into());
        }
    } else {
        let was_only_pick = picks.len() == 1 && picks.contains(key);
        picks.clear();
        if !was_only_pick {
            picks.insert(key.into());
        }
    }
}

impl HiddenChat {
    /// Whether chat, its host away, stays off the list: not once its host has been heard from since (seen), nor once
    /// it's been updated since.
    pub fn still(&self, chat: &Session, seen: f64) -> bool {
        let updated = chat.updated.as_ref().and_then(Option::as_ref).and_then(|n| n.as_f64());
        self.at.is_none_or(|at| seen <= at) && updated.is_none_or(|now| self.updated.is_none_or(|was| now <= was))
    }
}

impl ViewState {
    /// What the settings say of the left bar's list, taken as the window reads them (at first, and as they change
    /// here or in another window): which group each chat's in, the groups picked, how it's grouped, the chats taken
    /// off it. True if any of it's another than it was: the list is to be made again.
    pub fn take_settings(&mut self, settings: &Settings) -> bool {
        fn put<T: PartialEq>(slot: &mut T, now: T) -> bool {
            let another = *slot != now;
            *slot = now;
            another
        }
        [
            put(&mut self.chat_groups, settings.chat_groups.clone().unwrap_or_default()),
            put(&mut self.hidden_remote, settings.hidden_remote.clone().unwrap_or_default()),
            put(&mut self.sidebar_groups, settings.sidebar_groups.clone().unwrap_or_default()),
            put(&mut self.sidebar_grouping, SidebarGrouping::from_setting(settings)),
        ]
        .contains(&true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_follows_the_groups_and_deleted_chats_the_settings_hold() {
        use crate::{hosts::{FoundBy, Remote}, state::LinkState, wire::types::Where};
        let mut app = AppState::default();
        let mut remote = Remote::new(0, "away".into(), Where::default(), FoundBy::Mesh);
        remote.state.chats = ["a", "b"].map(|id| Session { id: id.into(), cwd: Some(Some("/p".into())), ..Default::default() }).into();
        remote.state.link = LinkState::Connected;
        remote.seen = 100.;
        app.hosts.remotes.insert("away".into(), remote);
        let ids = |app: &AppState, view: &ViewState| -> Vec<String> {
            sidebar_groups_at(app, view, None, &[], 1000.).iter().flat_map(|g| &g.rows).map(|r| r.chat.id.clone()).collect()
        };
        let mut view = ViewState::default();
        // (a chat moved to a group, that group picked: only it's listed)
        let mut settings = Settings {
            chat_groups: Some([("a".to_owned(), "Review".to_owned())].into()),
            sidebar_groups: Some(["Review".to_owned()].into()),
            ..Default::default()
        };
        assert!(view.take_settings(&settings));
        assert!(!view.take_settings(&settings));
        assert_eq!(ids(&app, &view), ["a"]);
        // (one deleted while its host's away: off the list till the host's heard from again)
        settings.sidebar_groups = None;
        settings.hidden_remote = Some([("a".to_owned(), HiddenChat { updated: None, dead: Some(true), at: Some(200.) })].into());
        assert!(view.take_settings(&settings));
        assert_eq!(ids(&app, &view).len(), 2);
        app.hosts.remotes.get_mut("away").unwrap().state.link = LinkState::Disconnected("gone".into());
        assert_eq!(ids(&app, &view), ["b"]);
        // (one under another too; and one under a chat deleted stays, on its own)
        app.hosts.remotes.get_mut("away").unwrap().state.chats[0].spawned_by = Some(Some("b".into()));
        assert_eq!(ids(&app, &view), ["b"]);
        app.hosts.remotes.get_mut("away").unwrap().state.chats[0].spawned_by = None;
        app.hosts.remotes.get_mut("away").unwrap().state.chats[1].spawned_by = Some(Some("a".into()));
        assert_eq!(ids(&app, &view), ["b"]);
        app.hosts.remotes.get_mut("away").unwrap().seen = 300.;
        assert_eq!(ids(&app, &view).len(), 2);
    }

    #[test]
    fn an_unsent_new_session_follows_the_host_picked_beside_it() {
        use crate::{hosts::{FoundBy, Remote}, state::LinkState, wire::types::Where};
        let mut app = AppState::default();
        for (slot, key) in [(0, "here"), (1, "there")] {
            app.hosts.remotes.insert(key.into(), Remote::new(slot, key.into(), Where::default(), FoundBy::Mesh));
        }
        let open = HostItem { host: "here".into(), id: "new".into() };
        app.hosts.remotes.get_mut("there").unwrap().link = LinkState::Connected;
        assert_eq!(draft_move(&app, &open, "there"), DraftMove::Wait, "not listed yet");
        app.hosts.remotes.get_mut("here").unwrap().chats = vec![Session { id: "new".into(), draft: Some(true), ..Default::default() }];
        assert_eq!(draft_move(&app, &open, "there"), DraftMove::Move);
        assert_eq!(draft_move(&app, &open, "here"), DraftMove::Stay, "it's there");
        app.hosts.remotes.get_mut("there").unwrap().link = LinkState::Connecting;
        assert_eq!(draft_move(&app, &open, "there"), DraftMove::Wait, "not reached yet");
        app.hosts.remotes.get_mut("here").unwrap().chats[0].draft = None;
        assert_eq!(draft_move(&app, &open, "there"), DraftMove::Stay, "something's been sent in it");
    }

    #[test]
    fn the_groups_filter_has_the_groups_made_too() {
        let app = AppState::default();
        let mut settings = crate::state::Settings::default();
        settings.group_names = Some(vec!["Made".into(), "Both".into()]);
        settings.chat_groups = Some([("a".to_owned(), "Both".to_owned()), ("b".to_owned(), String::new()), ("c".to_owned(), "Moved".to_owned())].into());
        assert_eq!(filter_groups(&app, &settings), vec!["Both".to_owned(), "Made".into(), "Moved".into(), String::new()]);
    }

    #[test]
    fn the_groups_filter_lists_desktop_first_and_no_group_last() {
        let mut app = AppState::default();
        let mut remote = crate::hosts::Remote::new(0, "local".into(), crate::wire::types::Where::default(), crate::hosts::FoundBy::Local);
        remote.chats = vec![
            Session { id: "d".into(), group: Some(Some("Desktop".into())), taken_up: Some(false), ..Default::default() },
            Session { id: "z".into(), group: Some(Some("zeta".into())), ..Default::default() },
        ];
        app.hosts.remotes.insert("local".into(), remote);
        let mut settings = crate::state::Settings::default();
        settings.group_names = Some(vec!["Alpha".into(), "beta".into()]);
        assert_eq!(filter_groups(&app, &settings), vec!["Desktop".to_owned(), "Alpha".into(), "beta".into(), "zeta".into(), String::new()]);
        assert_eq!(group_label(""), "No group");
    }

    #[test]
    fn a_new_chat_goes_into_the_one_group_picked_or_listed() {
        let mut app = AppState::default();
        let mut remote = crate::hosts::Remote::new(0, "local".into(), crate::wire::types::Where::default(), crate::hosts::FoundBy::Local);
        let chat = |id: &str, group: &str| Session { id: id.into(), cwd: Some(Some("/p".into())), group: Some(Some(group.into())), ..Default::default() };
        remote.chats = vec![chat("a", "Work"), chat("b", "Work"), chat("c", "Home")];
        app.hosts.remotes.insert("local".into(), remote);
        let mut view = ViewState::default();
        let listed = sidebar_groups_at(&app, &view, None, &[], 1.0);
        assert_eq!(new_chat_group(&app, &view, &listed), "", "none picked, several listed: no group");
        view.sidebar_groups.insert("Work".into());
        let listed = sidebar_groups_at(&app, &view, None, &[], 1.0);
        assert_eq!(new_chat_group(&app, &view, &listed), "Work", "the one picked");
        view.sidebar_groups.insert("Home".into());
        view.selected_chat = Some(HostItem { host: "local".into(), id: "c".into() });
        let listed = sidebar_groups_at(&app, &view, None, &[], 1.0);
        assert_eq!(new_chat_group(&app, &view, &listed), "Home", "several picked: the open chat's");
        view.sidebar_groups = ["Home".to_owned(), "Gone".to_owned()].into();
        view.selected_chat = None;
        let listed = sidebar_groups_at(&app, &view, None, &[], 1.0);
        assert_eq!(new_chat_group(&app, &view, &listed), "Home", "the one group listed");
        let mut view = ViewState::default();
        put_in(&mut view, "Home");
        assert!(view.sidebar_groups.is_empty(), "none picked: all are listed already");
    }

    #[test]
    fn unsaved_open_chat_follows_an_explicit_move_then_its_original_group() {
        let mut app = AppState::default();
        let mut remote = crate::hosts::Remote::new(
            0, "local".into(), crate::wire::types::Where::default(), crate::hosts::FoundBy::Local,
        );
        remote.chats.push(Session {
            id: "draft".into(),
            group: Some(Some("Work".into())),
            cwd: Some(Some("/p".into())),
            draft: Some(true),
            state: Some(crate::wire::types::SessionState::Working),
            ..Default::default()
        });
        app.hosts.remotes.insert("local".into(), remote);
        let mut view = ViewState {
            selected_chat: Some(HostItem { host: "local".into(), id: "draft".into() }),
            sidebar_groups: ["Work".to_owned(), "Other".to_owned()].into(),
            ..Default::default()
        };
        let check = |view: &ViewState, expected: &str| {
            let listed = sidebar_groups_at(&app, view, None, &[], 1.0);
            let visible = listed.iter().flat_map(|g| &g.rows).any(|r| r.unsaved && r.chat.id == "draft");
            assert_eq!(visible, !expected.is_empty());
            assert_eq!(new_chat_group(&app, view, &listed), expected);
        };
        check(&view, "Work");
        view.chat_groups.insert("draft".into(), "Home".into());
        check(&view, "");
        view.sidebar_groups.insert("Home".into());
        check(&view, "Home");
        view.chat_groups.remove("draft");
        check(&view, "Work");
    }

    #[test]
    fn a_rows_tooltip_says_its_host_group_and_worktree() {
        let mut app = AppState::default();
        let address = crate::wire::types::Where { via: crate::wire::types::WhereVia::Ssh, dest: Some("studio.lan".into()), ..Default::default() };
        let mut remote = crate::hosts::Remote::new(0, "far".into(), address, crate::hosts::FoundBy::Hand);
        remote.alias = Some("Studio".into());
        remote.deactivated = true;
        app.hosts.remotes.insert("far".into(), remote);
        let chat = Session {
            id: "a".into(),
            title: Some(Some("Fix login".into())),
            cwd: Some(Some("/src/app/.claude/worktrees/brave-fox".into())),
            group: Some(Some("Work".into())),
            ..Default::default()
        };
        let row = SidebarRow { host: "far".into(), chat, depth: 0, dot: Dot::Inactive, dead: false, unsaved: false, asleep: false };
        let tip = row_tip(&app, &ViewState::default(), &row);
        assert_eq!(tip, "Fix login\n/src/app/.claude/worktrees/brave-fox\nOn Studio (studio.lan), deactivated\nGroup Work\nWorktree brave-fox of /src/app");
    }

    #[test]
    fn the_open_archived_chat_stays_where_it_was_with_its_archived_parents() {
        let mut app = AppState::default();
        let mut remote = crate::hosts::Remote::new(0, "local".into(), crate::wire::types::Where::default(), crate::hosts::FoundBy::Local);
        let num = |v: f64| Some(Some(serde_json::Number::from_f64(v).unwrap()));
        let chat = |id: &str, parent: Option<&str>, archived: bool| Session {
            id: id.into(),
            cwd: Some(Some("/p".into())),
            said: num(100.),
            spawned_by: parent.map(|p| Some(p.to_owned())),
            archived: Some(archived),
            ..Default::default()
        };
        remote.chats = vec![chat("bot", None, true), chat("child", Some("bot"), true), chat("other", None, true), chat("live", None, false)];
        app.hosts.remotes.insert("local".into(), remote);
        let mut view = ViewState::default();
        let where_is = |groups: &[SidebarGroup], id: &str| -> Vec<String> {
            groups.iter().filter(|g| g.rows.iter().any(|r| r.chat.id == id)).map(|g| g.key.clone()).collect()
        };
        let shut = sidebar_groups_at(&app, &view, None, &[], 200.);
        assert_eq!(where_is(&shut, "child"), ["archived"]);
        view.selected_chat = Some(HostItem { host: "local".into(), id: "child".into() });
        let open = sidebar_groups_at(&app, &view, None, &[], 200.);
        assert_eq!(where_is(&open, "child"), ["/p"], "listed once, where it was");
        assert_eq!(where_is(&open, "bot"), ["/p"], "its archived parent with it");
        assert_eq!(where_is(&open, "other"), ["archived"]);
    }

    #[test]
    fn background_jobs_alone_dont_make_a_chat_working() {
        use crate::wire::types::SessionState;
        let mut chat: Session = serde_json::from_value(serde_json::json!({"id": "c"})).unwrap();
        chat.commands = Some(serde_json::from_value(serde_json::json!([{"id": "b1", "what": "sleep 100", "background": true}])).unwrap());
        assert_eq!(Dot::of(&chat, false), Dot::Inactive, "an idle chat with a command running in the background");
        chat.state = Some(SessionState::Working);
        assert_eq!(Dot::of(&chat, false), Dot::Working, "a turn going");
    }

    #[test]
    fn a_working_dot_pulses_between_bright_and_faint() {
        assert!((pulse(0., true) - 1.).abs() < 1e-3);
        assert!((pulse(0.9, true) - 0.25).abs() < 1e-3);
        assert!((pulse(1.8, true) - 1.).abs() < 1e-3);
        assert!((pulse(0.45, true) - 0.625).abs() < 1e-3);
        assert_eq!(pulse(0.3, false), 0.6);
    }

    #[test]
    fn folders_are_named_as_the_python_sidebar_names_them() {
        let home = Some("/home/me");
        let (key, name, tip) = folder_group(Some("/home/me/code/app"), home);
        assert_eq!(
            (key.as_str(), name.as_str(), tip.as_str()),
            ("/home/me/code/app", "app", "~/code/app")
        );
        assert_eq!(folder_group(Some("/home/me"), home).1, "~");
        let scratch = folder_group(Some("/home/me/.config/Claude/scratch-workspaces/a/b"), home);
        assert_eq!(
            (scratch.0.as_str(), scratch.1.as_str()),
            ("scratch", "No folder (Claude Desktop)")
        );
        assert_eq!(folder_group(None, home).1, "Unknown folder");
        assert_eq!(pretty_path("/home/meow/x", home), "/home/meow/x");
    }

    #[test]
    fn a_click_picks_one_and_an_additive_click_toggles() {
        let mut picks = BTreeSet::new();
        pick_filter(&mut picks, "a", false);
        pick_filter(&mut picks, "b", true);
        assert_eq!(picks.len(), 2);
        pick_filter(&mut picks, "b", false);
        assert_eq!(picks.iter().collect::<Vec<_>>(), ["b"]);
        pick_filter(&mut picks, "b", false);
        assert!(picks.is_empty());
    }

    #[test]
    fn groups_by_created_and_updated_and_nests_forks() {
        let mut app = AppState::default();
        let now = 1_700_000_000.0;
        let day = 86_400.0;
        let num = |v: f64| Some(Some(serde_json::Number::from_f64(v).unwrap()));
        let parent = Session {
            id: "parent".into(),
            title: Some(Some("Parent".into())),
            cwd: Some(Some("/proj/a".into())),
            created: num(now - 3.0 * day),
            said: num(now - 3.0 * day),
            ..Default::default()
        };
        let child = Session {
            id: "child".into(),
            title: Some(Some("Fork".into())),
            cwd: Some(Some("/proj/a".into())),
            fork_from: Some(Some("parent".into())),
            created: num(now - 100.0),
            said: num(now - 100.0),
            ..Default::default()
        };
        let older = Session {
            id: "older".into(),
            title: Some(Some("Older".into())),
            cwd: Some(Some("/proj/b".into())),
            created: num(now - 2.0 * day),
            said: num(now - 2.0 * day),
            ..Default::default()
        };
        let mut remote = crate::hosts::Remote::new(
            0,
            "local".into(),
            crate::wire::types::Where::default(),
            crate::hosts::FoundBy::Local,
        );
        remote.chats = vec![parent, child, older];
        app.hosts.remotes.insert("local".into(), remote);

        // Updated: child used today pulls parent+child tree into Today (date:0), ahead of older.
        let mut view = ViewState {
            sidebar_grouping: SidebarGrouping::Updated,
            ..Default::default()
        };
        let updated = sidebar_groups_at(&app, &view, None, &[], now);
        assert_eq!(updated.len(), 2);
        assert_eq!(updated[0].key, "date:0");
        assert_eq!(updated[0].rows.len(), 2);
        assert_eq!(updated[0].rows[0].chat.id, "parent");
        assert_eq!(updated[0].rows[0].depth, 0);
        assert_eq!(updated[0].rows[1].chat.id, "child");
        assert_eq!(updated[0].rows[1].depth, 1);
        assert_eq!(updated[1].rows[0].chat.id, "older");

        // Created: parent was created 3 days ago, so older (2 days ago) comes before parent+child.
        view.sidebar_grouping = SidebarGrouping::Created;
        let created = sidebar_groups_at(&app, &view, None, &[], now);
        assert_eq!(created.len(), 2);
        assert_eq!(created[0].rows[0].chat.id, "older");
        assert_eq!(created[1].rows[0].chat.id, "parent");
        assert_eq!(created[1].rows[1].chat.id, "child");
    }

    #[test]
    fn a_child_being_written_leaves_its_parent_where_it_is_till_its_sent() {
        let now = 1_700_000_000.0;
        let day = 86400.0;
        let num = |v: f64| Some(Some(serde_json::Number::from_f64(v).unwrap()));
        let chat = |id: &str, said: f64| Session { id: id.into(), cwd: Some(Some("/proj/a".into())), said: num(said), ..Default::default() };
        let order = |draft: bool, grouping| {
            let mut app = AppState::default();
            let mut remote = crate::hosts::Remote::new(0, "local".into(), crate::wire::types::Where::default(), crate::hosts::FoundBy::Local);
            let child = Session { spawned_by: Some(Some("parent".into())), draft: draft.then_some(true), ..chat("child", now) };
            remote.chats = vec![chat("parent", now - 3. * day), chat("newer", now - day), child];
            if draft {
                remote.chat_drafts.insert("child".into(), Some(crate::wire::types::ChatDraft { text: "Check the rain gauges".into(), ..Default::default() }));
            }
            app.hosts.remotes.insert("local".into(), remote);
            let view = ViewState {
                sidebar_grouping: grouping,
                selected_chat: Some(HostItem { host: "local".into(), id: "child".into() }),
                ..Default::default()
            };
            sidebar_groups_at(&app, &view, None, &[], now)
                .iter()
                .flat_map(|g| g.rows.iter().map(|r| format!("{} {}", g.key.starts_with("date:0"), r.chat.id)))
                .collect::<Vec<_>>()
        };
        for grouping in [SidebarGrouping::Updated, SidebarGrouping::Folder] {
            let ids = |rows: &[String]| rows.iter().map(|r| r.split(' ').nth(1).unwrap().to_owned()).collect::<Vec<_>>();
            assert_eq!(ids(&order(true, grouping)), ["newer", "parent", "child"], "written, not sent");
            assert_eq!(ids(&order(false, grouping)), ["parent", "child", "newer"], "sent");
        }
        assert!(order(true, SidebarGrouping::Updated).iter().all(|r| r.starts_with("false")), "none of them today's");
    }

    #[test]
    fn bots_lead_by_folder_and_are_among_the_chats_by_date() {
        let mut app = AppState::default();
        let now = 1_700_000_000.0;
        let num = |v: f64| Some(Some(serde_json::Number::from_f64(v).unwrap()));
        let bot = crate::wire::types::BotListing { name: "Juniper".into(), since: None, picture: None };
        let newer = Session { id: "newer".into(), cwd: Some(Some("/proj/a".into())), said: num(now - 60.), ..Default::default() };
        let bot_chat = Session { id: "bot".into(), title: Some(Some("Old thread title".into())), cwd: Some(Some("/proj/b".into())), said: num(now - 600.), bot: Some(Some(bot)), ..Default::default() };
        let older = Session { id: "older".into(), cwd: Some(Some("/proj/a".into())), said: num(now - 3600.), ..Default::default() };
        let mut remote = crate::hosts::Remote::new(0, "local".into(), crate::wire::types::Where::default(), crate::hosts::FoundBy::Local);
        remote.chats = vec![newer, bot_chat, older];
        app.hosts.remotes.insert("local".into(), remote);
        let mut view = ViewState { sidebar_grouping: SidebarGrouping::Updated, ..Default::default() };
        let by_date = sidebar_groups_at(&app, &view, None, &[], now);
        assert!(by_date.iter().all(|g| !g.bots), "no Bots group by date");
        let ids: Vec<&str> = by_date.iter().flat_map(|g| g.rows.iter().map(|r| r.chat.id.as_str())).collect();
        assert_eq!(ids, ["newer", "bot", "older"], "by their time");
        view.sidebar_grouping = SidebarGrouping::Folder;
        let by_folder = sidebar_groups_at(&app, &view, None, &[], now);
        assert!(by_folder[0].bots && by_folder[0].rows[0].chat.id == "bot", "by folder, Bots first");
        let row = &by_folder[0].rows[0];
        assert_eq!(chat_title(&row.chat), "Juniper");
        let tip = row_tip(&app, &view, row);
        assert_eq!(tip.lines().next(), Some("Juniper"));
        assert!(!tip.contains("Old thread title"));
    }

    #[test]
    fn waiting_for_prefers_a_bots_name_without_renaming_its_task() {
        let blockers: Vec<baude_wire::types::RestartBlocker> = serde_json::from_value(serde_json::json!([
            {"kind":"chat","session":"bot","name":"Old thread title"},
            {"kind":"task","session":"bot","name":"Morning report"},
            {"kind":"chat","session":"ordinary","name":"A chat"}
        ])).unwrap();
        let rows = crate::restart_status::blockers(&blockers, |id| {
            (id == "bot").then(|| crate::restart_status::BlockerBot {
                chat: HostItem { host: "local".into(), id: id.into() },
                name: "Juniper".into(),
                picture: None,
            })
        });
        assert_eq!(rows[0].title, "Juniper");
        assert_eq!(rows[1].title, "Morning report");
        assert_eq!(rows[2].title, "A chat");
        assert_eq!(rows[0].bot.as_ref().map(|b| b.chat.id.as_str()), Some("bot"));
        assert_eq!(rows[0].bot, rows[1].bot);
        assert!(rows[2].bot.is_none());
    }

    #[test]
    fn chats_listed_only_are_in_the_desktop_group_hidden_till_its_picked() {
        let mut app = AppState::default();
        let now = 1_700_000_000.0;
        let num = |v: f64| Some(Some(serde_json::Number::from_f64(v).unwrap()));
        let own = Session { id: "own".into(), cwd: Some(Some("/proj/a".into())), said: num(now), ..Default::default() };
        let terminal = Session {
            id: "terminal".into(),
            cwd: Some(Some("/proj/b".into())),
            group: Some(Some("Desktop".into())),
            taken_up: Some(false),
            said: num(now),
            ..Default::default()
        };
        let mut remote = crate::hosts::Remote::new(0, "local".into(), crate::wire::types::Where::default(), crate::hosts::FoundBy::Local);
        remote.chats = vec![own, terminal];
        app.hosts.remotes.insert("local".into(), remote);
        let mut view = ViewState::default();
        let shown = sidebar_groups_at(&app, &view, None, &[], now);
        assert!(shown.iter().flat_map(|g| &g.rows).all(|r| r.chat.id != "terminal"), "hidden by default");
        view.sidebar_groups.insert("Desktop".into());
        let picked = sidebar_groups_at(&app, &view, None, &[], now);
        let group = picked.iter().find(|g| g.rows.iter().any(|r| r.chat.id == "terminal")).expect("shown once picked");
        assert_eq!(group.key, "desktop");
    }

    #[test]
    fn the_open_new_chat_is_listed_first_once_its_begun() {
        let mut app = AppState::default();
        let now = 1_700_000_000.0;
        let num = |v: f64| Some(Some(serde_json::Number::from_f64(v).unwrap()));
        let old = Session {
            id: "old".into(),
            title: Some(Some("Old".into())),
            cwd: Some(Some("/proj/a".into())),
            said: num(now - 100.0),
            ..Default::default()
        };
        let draft = Session {
            id: "draft".into(),
            cwd: Some(Some("/proj/a".into())),
            draft: Some(true),
            created: num(now - 5000.0),
            ..Default::default()
        };
        let mut remote = crate::hosts::Remote::new(
            0,
            "local".into(),
            crate::wire::types::Where::default(),
            crate::hosts::FoundBy::Local,
        );
        remote.chats = vec![old, draft];
        app.hosts.remotes.insert("local".into(), remote);
        let mut view = ViewState {
            selected_chat: Some(HostItem { host: "local".into(), id: "draft".into() }),
            ..Default::default()
        };
        let ids = |view: &ViewState, app: &AppState| -> Vec<String> {
            sidebar_groups_at(app, view, None, &[], now)
                .iter()
                .flat_map(|g| g.rows.iter().map(|r| r.chat.id.clone()))
                .collect()
        };
        // (blank: not listed)
        assert_eq!(ids(&view, &app), ["old"]);
        // (typed into: listed, first in its folder, as New session)
        let typed: crate::wire::types::ChatDraft =
            serde_json::from_value(serde_json::json!({"text": "fix the", "rev": 1})).unwrap();
        app.hosts.remotes.get_mut("local").unwrap().chat_drafts.insert("draft".into(), Some(typed));
        assert_eq!(ids(&view, &app), ["draft", "old"]);
        let groups = sidebar_groups_at(&app, &view, None, &[], now);
        assert!(groups[0].rows[0].unsaved);
        assert_eq!(chat_title(&groups[0].rows[0].chat), say("sidebar.new_session", &[]));
        // (another chat open: the draft's left out again)
        view.selected_chat = Some(HostItem { host: "local".into(), id: "old".into() });
        assert_eq!(ids(&view, &app), ["old"]);
    }
}

/// Which of the 14 avatar colours (schema/tokens avatar.1 … avatar.14) a name is drawn in, as Adw.Avatar picks
/// it: GLib's string hash of the name, modulo 14, plus one.
pub fn avatar_colour(name: &str) -> usize {
    // (g_str_hash: djb2 over the bytes, each as a signed char)
    let hash = name.bytes().fold(5381u32, |h, b| {
        h.wrapping_mul(33).wrapping_add(b as i8 as i32 as u32)
    });
    (hash % 14) as usize + 1
}

/// A name's initials as Adw.Avatar shows them: the first letter of its first word, and of its last when it has
/// more than one, upper case.
pub fn initials(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    let first = |w: &str| {
        w.chars()
            .next()
            .map(|c| c.to_uppercase().collect::<String>())
            .unwrap_or_default()
    };
    match words.as_slice() {
        [] => String::new(),
        [one] => first(one),
        [one, .., last] => first(one) + &first(last),
    }
}

impl crate::connection::Client {
    /// A Bot's picture as its host keeps it (a PNG), or None when it has none.
    pub async fn bot_picture(
        &self,
        session: &str,
    ) -> Result<Option<Vec<u8>>, crate::connection::Error> {
        use base64::Engine;
        let reply = self
            .call::<_, baude_wire::types::BotPictureReply>(&baude_wire::types::BotPicture {
                op: baude_wire::types::BotPictureOp::Value,
                req: None,
                trace: None,
                session: session.to_owned(),
            })
            .await?;
        Ok(reply
            .picture
            .flatten()
            .and_then(|data| base64::engine::general_purpose::STANDARD.decode(data).ok()))
    }
}
