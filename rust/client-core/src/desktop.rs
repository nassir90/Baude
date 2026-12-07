//! What the desktop's sessions sidebar lists (sessionsidebar.py, sessionlist.py), and the names it gives chats and
//! folders.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use crate::{
    copy::say,
    state::{AppState, HostItem, Settings, SidebarGroupBy, ViewState},
    when,
    wire::types::Session,
};

/// One group of the sessions sidebar, as `SessionSidebar.groups` lists them: Bots first with no heading, Claude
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
    /// a host out of reach (sessionsidebar.header_row).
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
    /// Top-level Bot row (true even when sorted by date, P306).
    pub is_bot: bool,
    /// Archived chat kept visible where it belongs because it (or a child) is currently open (P698, P422).
    pub archived_open: bool,
}

impl SidebarRow {
    pub fn item(&self) -> HostItem {
        HostItem {
            host: self.host.clone(),
            id: self.chat.id.clone(),
        }
    }
}

/// A chat's dot in the sidebar (sessionsidebar.StatusDot).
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
    let value = |field: &Option<Option<crate::wire::types::TurnEnd>>| {
        field
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|end| serde_json::to_value(end).ok())
    };
    let ended = value(&chat.ended);
    ended.is_some() && ended != value(&chat.seen)
}

/// Where what was typed is in text (any case), as lookup.find_spans: [(start, end)] in characters, in order and merged.
pub fn find_spans(text: &str, words: &[String]) -> Vec<(usize, usize)> {
    let low: Vec<char> = text.chars().flat_map(char::to_lowercase).collect();
    if low.len() != text.chars().count() {
        return Vec::new(); // (a letter whose lower case is longer: no marks rather than wrong ones)
    }
    let mut spans = Vec::new();
    for word in words {
        let w: Vec<char> = word.chars().flat_map(char::to_lowercase).collect();
        if w.is_empty() || w.len() > low.len() {
            continue;
        }
        let mut i = 0;
        while i + w.len() <= low.len() {
            if low[i..i + w.len()] == w[..] {
                spans.push((i, i + w.len()));
                i += w.len();
            } else {
                i += 1;
            }
        }
    }
    spans.sort();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (a, b) in spans {
        match merged.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => merged.push((a, b)),
        }
    }
    merged
}

/// The sidebar search's words (what find_spans marks).
pub fn query_words(query: &str) -> Vec<String> {
    query.split_whitespace().map(str::to_lowercase).collect()
}

/// When a chat was last used: the last thing said in it, else its transcript's time.
pub fn last_used(chat: &Session) -> f64 {
    [&chat.said, &chat.updated, &chat.created]
        .into_iter()
        .find_map(|time| time.as_ref()?.as_ref()?.as_f64())
        .unwrap_or(0.0)
}

/// When a chat was made (sessionlist.made_at).
pub fn made_at(chat: &Session) -> f64 {
    [&chat.created, &chat.updated, &chat.said]
        .into_iter()
        .find_map(|time| time.as_ref()?.as_ref()?.as_f64())
        .unwrap_or(0.0)
}

/// A folder as people say it: under home, with ~ (sessionlist.pretty_path).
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

/// Claude Desktop's per-chat scratch folders, a Mac's and Linux's: one "No folder" group (sessionlist.SCRATCH_MARKS).
const SCRATCH_MARKS: [&str; 2] = [
    "/.config/Claude/scratch-workspaces/",
    "/Library/Application Support/Claude/scratch-workspaces/",
];

pub fn is_scratch(path: &str) -> bool {
    SCRATCH_MARKS.iter().any(|mark| path.contains(mark))
}

/// A folder group's key, the name its heading shows and its tooltip (sessionlist.session_group,
/// short_group_label): no folder known is "?", Claude Desktop's scratch folders are "scratch".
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

/// Of every host's chats, those an agent on another host started (spawned_by: a chat of another host, none of their
/// own host's), and those such a chat started in turn there (sessionlist.started_elsewhere): each is listed only under
/// the agent that started it. One whose agent is nowhere is its own host's.
fn started_elsewhere(every: &[(&str, &Session, bool)]) -> BTreeSet<(String, String)> {
    let by_host: BTreeMap<(&str, &str), &Session> = every
        .iter()
        .map(|(h, c, _)| ((*h, c.id.as_str()), *c))
        .collect();
    let mut hosts_of: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (h, c, _) in every {
        hosts_of.entry(c.id.as_str()).or_default().insert(h);
    }
    let far = |host: &str, chat: &Session| -> bool {
        let (host_now, mut at, mut seen) = (host, chat, BTreeSet::new());
        loop {
            let Some(by) = at.spawned_by.as_ref().and_then(Option::as_deref) else {
                return false;
            };
            match by_host.get(&(host_now, by)) {
                None => {
                    return hosts_of
                        .get(by)
                        .is_some_and(|hosts| hosts.iter().any(|h| *h != host_now));
                }
                Some(up) if !seen.insert(up.id.as_str()) || up.id == at.id => return false, // (a loop: its host's own)
                Some(up) => at = up, // (a parent on its own host: far if that one is)
            }
        }
    };
    every
        .iter()
        .filter(|(h, c, _)| far(h, c))
        .map(|(h, c, _)| (h.to_string(), c.id.clone()))
        .collect()
}

/// The open chat (if archived) and any archived ancestors up its spawned_by chain (sessionsidebar.open_archived, P698).
fn open_archived(every: &[(&str, &Session, bool)], selected: Option<&HostItem>) -> BTreeSet<String> {
    let Some(selected) = selected else {
        return BTreeSet::new();
    };
    let by_id: BTreeMap<&str, &Session> = every.iter().map(|(_, c, _)| (c.id.as_str(), *c)).collect();
    let mut out = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut at = Some(selected.id.as_str());
    while let Some(id) = at {
        if !seen.insert(id) {
            break;
        }
        let Some(chat) = by_id.get(id) else {
            break;
        };
        if chat.archived == Some(true) {
            out.insert(id.to_owned());
        }
        at = chat.spawned_by.as_ref().and_then(Option::as_deref);
    }
    if out.contains(&selected.id) {
        out
    } else {
        BTreeSet::new()
    }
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

/// `sidebar_groups` at a given timestamp `now` (deterministic for date-group tests).
pub fn sidebar_groups_at(
    app: &AppState,
    view: &ViewState,
    here: Option<&HostItem>,
    disk: &[Session],
    now: f64,
) -> Vec<SidebarGroup> {
    let words = query_words(&view.sidebar_query);
    let mut groups: Vec<SidebarGroup> = Vec::new();
    let mut archived: Vec<SidebarRow> = Vec::new();
    let mut bots: Vec<Vec<SidebarRow>> = Vec::new();
    let mut latest: BTreeMap<String, f64> = BTreeMap::new();
    // every host's chats (this machine's on disk too), for chats an agent on another host started (started_elsewhere)
    let every: Vec<(&str, &Session, bool)> = app
        .hosts
        .remotes
        .iter()
        .flat_map(|(key, remote)| {
            let on_disk = remote.is_local().then_some(disk).unwrap_or_default().iter();
            let listed = remote.chats.iter();
            let dead = !remote.alive();
            listed
                .chain(on_disk.filter(move |c| !remote.chats.iter().any(|l| l.id == c.id)))
                .filter(|c| c.draft != Some(true))
                .map(move |c| (key.as_str(), c, dead))
        })
        .collect();
    let elsewhere = started_elsewhere(&every);
    let kept_archived = open_archived(&every, view.selected_chat.as_ref());
    let by_date = view.sidebar_group_by != SidebarGroupBy::Folder;
    for (key, remote) in &app.hosts.remotes {
        if !view.sidebar_hosts.is_empty() && !view.sidebar_hosts.contains(key) {
            continue;
        }
        let dead = !remote.alive();
        let home = remote.info.as_ref().and_then(|info| info.home.as_deref());
        let host_group = remote.info.as_ref().and_then(|info| info.group.as_deref());
        let label = remote.label().unwrap_or(key).to_owned();
        let own = remote.mine() || remote.is_local();
        let on_disk = remote
            .is_local()
            .then_some(disk)
            .unwrap_or_default()
            .iter()
            .filter(|chat| !remote.chats.iter().any(|listed| listed.id == chat.id));
        let mut chats: Vec<&Session> = remote
            .chats
            .iter()
            .chain(on_disk)
            .filter(|chat| chat.draft != Some(true))
            .collect();
        chats.sort_by(|a, b| last_used(b).total_cmp(&last_used(a)));
        let listed: BTreeSet<&str> = chats.iter().map(|chat| chat.id.as_str()).collect();
        let parent = |chat: &Session| -> Option<String> {
            chat.spawned_by
                .as_ref()
                .and_then(Option::as_deref)
                .filter(|id| listed.contains(id))
                .map(str::to_owned)
        };
        let row = |chat: &Session, depth| SidebarRow {
            host: key.clone(),
            chat: chat.clone(),
            depth,
            dot: Dot::of(chat, dead),
            dead,
            is_bot: depth == 0 && chat.bot.as_ref().is_some_and(Option::is_some),
            archived_open: kept_archived.contains(&chat.id),
        };
        // (one an agent on another host started is listed under that agent, never among its host's own)
        for chat in chats.iter().copied().filter(|chat| {
            parent(chat).is_none() && !elsewhere.contains(&(key.clone(), chat.id.clone()))
        }) {
            let group = chat_group(chat, host_group);
            if !view.sidebar_groups.is_empty() && !view.sidebar_groups.contains(&group) {
                continue;
            }
            let folder = chat.cwd.as_ref().and_then(Option::as_deref);
            let is_bot = chat.bot.as_ref().is_some_and(Option::is_some);
            let (folder_key, mut title, tooltip) = folder_group(folder, home);
            if !own && !is_bot && folder_key != "scratch" {
                title = say(
                    "sidebar.folder_on_host",
                    &[("folder", title.into()), ("host", label.as_str().into())],
                );
            }
            let haystack = format!(
                "{} {} {title} {label}",
                chat_title(chat),
                folder.unwrap_or_default()
            )
            .to_lowercase();
            if !words.iter().all(|word| haystack.contains(word)) {
                continue;
            }
            let mut tree = vec![row(chat, 0)];
            let mut stack = vec![(key.clone(), chat.id.clone(), 1)];
            while let Some((host, id, depth)) = stack.pop() {
                // (what it started: on its own host, and on others where an agent of its started them)
                let kids: Vec<SidebarRow> = if host == *key {
                    chats
                        .iter()
                        .copied()
                        .filter(|child| parent(child).as_deref() == Some(id.as_str()))
                        .map(|child| row(child, depth))
                        .collect()
                } else {
                    Vec::new()
                }
                .into_iter()
                .chain(
                    every
                        .iter()
                        .filter(|(h, c, _)| {
                            let started = c.spawned_by.as_ref().and_then(Option::as_deref)
                                == Some(id.as_str());
                            started
                                && if *h == host {
                                    host != *key // (on the far host: its own children there)
                                } else {
                                    elsewhere.contains(&(h.to_string(), c.id.clone()))
                                }
                        })
                        .map(|(h, c, dead)| SidebarRow {
                            host: h.to_string(),
                            chat: (*c).clone(),
                            depth,
                            dot: Dot::of(c, *dead),
                            dead: *dead,
                            is_bot: false,
                            archived_open: kept_archived.contains(&c.id),
                        }),
                )
                .collect();
                for kid in kids.into_iter().rev() {
                    let at = tree
                        .iter()
                        .position(|row| row.chat.id == id && row.host == host)
                        .map_or(tree.len(), |index| index + 1);
                    stack.push((kid.host.clone(), kid.chat.id.clone(), depth + 1));
                    tree.insert(at, kid);
                }
            }
            if chat.archived == Some(true) && !kept_archived.contains(&chat.id) {
                archived.extend(tree);
                continue;
            }
            if is_bot && !by_date {
                bots.push(tree);
                continue;
            }
            let (group_key, title, tooltip) = if chat.desktop == Some(true) {
                let name = say("sidebar.desktop_group", &[]);
                ("desktop".to_owned(), name.clone(), name)
            } else if by_date {
                let ts = match view.sidebar_group_by {
                    SidebarGroupBy::Created => made_at(chat),
                    _ => tree.iter().map(|r| last_used(&r.chat)).fold(0.0_f64, f64::max),
                };
                let (k, l) = when::date_group(ts, now);
                (k, l.clone(), l)
            } else if own {
                (folder_key.clone(), title, tooltip)
            } else {
                (format!("remote:{key}:{folder_key}"), title, tooltip)
            };
            let start_in = (!by_date
                && chat.desktop != Some(true)
                && folder_key != "scratch"
                && folder_key != "?"
                && (own || remote.alive()))
            .then(|| (key.clone(), folder_key.clone()));
            let current = !by_date
                && here.is_some_and(|here| {
                    here.host == *key && here.id == folder_key && chat.desktop != Some(true)
                });
            let used = match view.sidebar_group_by {
                SidebarGroupBy::Created => made_at(chat),
                SidebarGroupBy::Updated => tree.iter().map(|r| last_used(&r.chat)).fold(0.0_f64, f64::max),
                SidebarGroupBy::Folder => last_used(chat),
            };
            let seen = latest.entry(group_key.clone()).or_insert(used);
            *seen = seen.max(used);
            match groups.iter_mut().find(|group| group.key == group_key) {
                Some(group) => {
                    group.current |= current;
                    group.rows.extend(tree);
                }
                None => groups.push(SidebarGroup {
                    current,
                    key: group_key,
                    title,
                    tooltip,
                    rows: tree,
                    bots: false,
                    start_in,
                }),
            }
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
        let tree_ts = |tree: &[SidebarRow]| -> f64 {
            match view.sidebar_group_by {
                SidebarGroupBy::Created => made_at(&tree[0].chat),
                SidebarGroupBy::Updated => tree.iter().map(|r| last_used(&r.chat)).fold(0.0_f64, f64::max),
                SidebarGroupBy::Folder => last_used(&tree[0].chat),
            }
        };
        trees.sort_by(|a, b| tree_ts(b).total_cmp(&tree_ts(a)));
        group.rows = trees.into_iter().flatten().collect();
    }
    groups.sort_by(|a, b| {
        (a.key != "desktop")
            .cmp(&(b.key != "desktop"))
            .then((!a.current).cmp(&!b.current))
            .then(latest[&b.key].total_cmp(&latest[&a.key]))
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

/// How the sidebar groups chats, as settings.json keeps it (sessionsidebar.grouping: "sidebar_group", "date" from
/// before being "updated").
pub fn group_by(settings: &Settings) -> SidebarGroupBy {
    match settings.0.get("sidebar_group").and_then(serde_json::Value::as_str) {
        Some("created") => SidebarGroupBy::Created,
        Some("updated" | "date") => SidebarGroupBy::Updated,
        _ => SidebarGroupBy::Folder,
    }
}

/// The settings.json value for a grouping (Group by's choices).
pub fn group_by_value(by: SidebarGroupBy) -> serde_json::Value {
    serde_json::to_value(by).unwrap_or_default()
}

/// The groups made with New Group…, empty or not (settings.json's group_names: sessionlist.made_groups).
pub fn made_groups(settings: &Settings) -> Vec<String> {
    settings
        .0
        .get("group_names")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

/// A chat's group, "" for none (sessionlist.chat_group): Claude Desktop's are in Desktop; a host's session is in
/// the one it was started in, unless that's only its host's own (host_group).
pub fn chat_group(chat: &Session, host_group: Option<&str>) -> String {
    if chat.desktop == Some(true) {
        return say("sidebar.desktop_group", &[]);
    }
    chat.group
        .as_ref()
        .and_then(Option::as_deref)
        .filter(|group| Some(*group) != host_group)
        .unwrap_or_default()
        .to_owned()
}

/// The Groups filter's groups, (key, name) (SessionSidebar.known_groups): Desktop first while there are Claude Desktop
/// chats (P442), then each group by name (those made, and those chats are in), then No group ("").
pub fn group_names(app: &AppState, settings: &Settings) -> Vec<(String, String)> {
    let mut names: BTreeSet<String> = made_groups(settings).into_iter().collect();
    for remote in app.hosts.remotes.values() {
        let host_group = remote.info.as_ref().and_then(|info| info.group.as_deref());
        names.extend(remote.chats.iter().map(|chat| chat_group(chat, host_group)));
    }
    let desktop = say("sidebar.desktop_group", &[]);
    let mut out: Vec<(String, String)> = names
        .iter()
        .filter(|name| **name == desktop)
        .map(|name| (name.clone(), name.clone()))
        .collect();
    let mut rest: Vec<&String> = names.iter().filter(|name| !name.is_empty() && **name != desktop).collect();
    rest.sort_by_key(|name| name.to_lowercase());
    out.extend(rest.into_iter().map(|name| (name.clone(), name.clone())));
    out.push((String::new(), say("sidebar.no_group", &[])));
    out
}

/// New Group…'s name as typed, its spaces tidied; None when blank or already made (SessionSidebar.make_group). The
/// value is settings.json's new group_names.
pub fn make_group(settings: &Settings, typed: &str) -> Option<(String, serde_json::Value)> {
    let name = typed.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut made = made_groups(settings);
    if name.is_empty() || made.contains(&name) {
        return None;
    }
    made.push(name.clone());
    Some((name, serde_json::Value::from(made)))
}

/// Open folder…: whether the open chat carries on in the folder picked, as /cd does (windowdrafts.pick_folder): it's
/// had a message (not a draft), its host is this machine's, it isn't archived or kept read-only. Else a new chat
/// starts there (P785).
pub fn carries_on_in_folder(app: &AppState, open: Option<&HostItem>, settings: &Settings) -> bool {
    let Some(open) = open else { return false };
    let Some(remote) = app.hosts.remotes.get(&open.host) else {
        return false;
    };
    let Some(chat) = app.session(open) else {
        return false;
    };
    remote.mine()
        && chat.draft != Some(true)
        && chat.archived != Some(true)
        && !crate::main_menu::read_only(settings, &open.id)
}

/// The host asked to carry a chat on in another folder (op set_cwd), from its next message on.
pub fn set_cwd_msg(session: &str, cwd: &str) -> serde_json::Value {
    serde_json::json!({"op": "set_cwd", "session": session, "cwd": cwd})
}

/// set_cwd's answer: the folder the chat now works in, or why it didn't move (chat_notes.folder_not_changed).
pub fn cwd_set(reply: &serde_json::Value) -> Result<String, String> {
    match reply["op"].as_str() {
        Some("cwd_set") => Ok(reply["cwd"].as_str().unwrap_or_default().to_owned()),
        _ => Err(say(
            "chat_notes.folder_not_changed",
            &[(
                "why",
                reply["error"]
                    .as_str()
                    .or(reply["message"].as_str())
                    .unwrap_or("?")
                    .to_owned()
                    .into(),
            )],
        )),
    }
}

/// A Bot row's picture to ask its host for: (session id, the picture's version), None while it has none. The version
/// changes when the picture does, so a cache keyed by it is asked again then (sessionlist.bot_picture).
pub fn bot_picture_key(chat: &Session) -> Option<(String, String)> {
    let version = chat.bot.as_ref()?.as_ref()?.picture.clone().flatten()?;
    Some((chat.id.clone(), version.to_string()))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_merge_any_case() {
        assert_eq!(
            find_spans("Fix the Login login", &query_words("log in")),
            vec![(8, 13), (14, 19)]
        );
        assert_eq!(find_spans("abcabc", &query_words("bca abc")), vec![(0, 6)]);
        assert!(find_spans("x", &[]).is_empty());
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
    fn a_chat_an_agent_elsewhere_started_is_listed_under_it() {
        let chat = |id: &str, by: Option<&str>| -> Session {
            serde_json::from_value(serde_json::json!({"id": id, "spawned_by": by})).unwrap()
        };
        let (bot, far, farkid, local, orphan) = (
            chat("bot", None),
            chat("far", Some("bot")),
            chat("farkid", Some("far")),
            chat("local", Some("bot")),
            chat("o", Some("gone")),
        );
        let every = vec![
            ("a", &bot, false),
            ("b", &far, false),
            ("b", &farkid, false),
            ("a", &local, false),
            ("b", &orphan, false),
        ];
        let elsewhere = started_elsewhere(&every);
        let ids: Vec<(&str, &str)> = elsewhere
            .iter()
            .map(|(h, i)| (h.as_str(), i.as_str()))
            .collect();
        assert_eq!(ids, [("b", "far"), ("b", "farkid")]);
    }

    #[test]
    fn grouping_and_made_groups_read_from_settings() {
        let settings = Settings(
            serde_json::json!({"sidebar_group": "date", "group_names": ["Work", "", 3]})
                .as_object()
                .unwrap()
                .clone(),
        );
        assert_eq!(group_by(&settings), SidebarGroupBy::Updated);
        assert_eq!(group_by(&Settings::default()), SidebarGroupBy::Folder);
        assert_eq!(group_by_value(SidebarGroupBy::Created), "created");
        assert_eq!(made_groups(&settings), ["Work"]);
        assert_eq!(make_group(&settings, "  Work "), None);
        assert_eq!(make_group(&settings, "   "), None);
        let (name, value) = make_group(&settings, " Side   bets ").unwrap();
        assert_eq!(name, "Side bets");
        assert_eq!(value, serde_json::json!(["Work", "Side bets"]));
        let names = group_names(&AppState::default(), &settings);
        assert_eq!(
            names,
            [
                ("Work".to_owned(), "Work".to_owned()),
                (String::new(), say("sidebar.no_group", &[]))
            ]
        );
    }

    #[test]
    fn date_grouping_places_bots_by_time_and_keeps_open_archived_once() {
        let mut app = AppState::default();
        let now = 1_765_000_000.0;
        let chats: Vec<Session> = serde_json::from_value(serde_json::json!([
            {"id": "bot1", "cwd": "/repo", "bot": {"name": "Juniper"}, "updated": now - 100.0, "created": now - 200.0},
            {"id": "c1", "cwd": "/repo", "title": "Recent chat", "updated": now - 50.0, "created": now - 100.0},
            {"id": "arch1", "cwd": "/repo", "title": "Old archived", "archived": true, "updated": now - 10.0, "created": now - 10.0},
            {"id": "arch2", "cwd": "/repo", "title": "Other archived", "archived": true, "updated": now - 300.0, "created": now - 300.0},
        ]))
        .unwrap();
        let mut remote = crate::hosts::Remote::new(
            1,
            "local".into(),
            baude_wire::types::Where {
                url: None,
                via: baude_wire::types::WhereVia::Local,
                dest: None,
                host: None,
                path: None,
                strict: None,
            },
            crate::hosts::FoundBy::Local,
        );
        remote.state.chats = chats;
        remote.state.link = crate::state::LinkState::Connected;
        app.hosts.remotes.insert("local".into(), remote);

        // Folder mode: Bots first (bots=true), arch1 open stays in folder once, arch2 in Archived.
        let mut view = ViewState::default();
        view.selected_chat = Some(HostItem {
            host: "local".into(),
            id: "arch1".into(),
        });
        let groups = sidebar_groups_at(&app, &view, None, &[], now);
        assert!(groups[0].bots);
        assert_eq!(groups[0].rows[0].chat.id, "bot1");
        let all_ids: Vec<&str> = groups
            .iter()
            .flat_map(|g| g.rows.iter().map(|r| r.chat.id.as_str()))
            .collect();
        assert_eq!(all_ids.iter().filter(|id| **id == "arch1").count(), 1);
        let arch1_row = groups
            .iter()
            .flat_map(|g| g.rows.iter())
            .find(|r| r.chat.id == "arch1")
            .unwrap();
        assert!(arch1_row.archived_open);

        // Updated mode: Bots sit among chats by time (no separate bots group), arch1 listed once.
        view.sidebar_group_by = SidebarGroupBy::Updated;
        let groups = sidebar_groups_at(&app, &view, None, &[], now);
        assert!(groups.iter().all(|g| !g.bots));
        let today = groups.iter().find(|g| g.key == "date:0").unwrap();
        let today_ids: Vec<&str> = today.rows.iter().map(|r| r.chat.id.as_str()).collect();
        assert_eq!(today_ids, ["arch1", "c1", "bot1"]);
        assert!(today.rows[2].is_bot);
        assert_eq!(
            groups
                .iter()
                .flat_map(|g| g.rows.iter())
                .filter(|r| r.chat.id == "arch1")
                .count(),
            1
        );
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
            .call::<_, baude_wire::types::BotPictureReply>(&serde_json::from_value::<
                baude_wire::types::BotPicture,
            >(
                serde_json::json!({"op": "bot_picture", "session": session}),
            )?)
            .await?;
        Ok(reply
            .picture
            .flatten()
            .and_then(|data| base64::engine::general_purpose::STANDARD.decode(data).ok()))
    }
}
