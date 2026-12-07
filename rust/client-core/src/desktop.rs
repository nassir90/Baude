//! What the desktop's sessions sidebar lists (sessionsidebar.py, sessionlist.py), and the names it gives chats and
//! folders.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use crate::{
    copy::say,
    state::{AppState, HostItem, ViewState},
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

/// When a chat was last used: the last thing said in it, else its transcript's time.
pub fn last_used(chat: &Session) -> f64 {
    [&chat.said, &chat.updated, &chat.created]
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

/// The sidebar's groups for every host listed. here: the window's folder (its host, the folder as its id), first
/// among folders and its heading in the accent. disk: this machine's chats on disk (disk::list), listed under the
/// local host where it doesn't list them itself.
pub fn sidebar_groups(
    app: &AppState,
    view: &ViewState,
    here: Option<&HostItem>,
    disk: &[Session],
) -> Vec<SidebarGroup> {
    let words: Vec<String> = view
        .sidebar_query
        .split_whitespace()
        .map(str::to_lowercase)
        .collect();
    let mut groups: Vec<SidebarGroup> = Vec::new();
    let mut archived: Vec<SidebarRow> = Vec::new();
    let mut bots: Vec<Vec<SidebarRow>> = Vec::new();
    let mut latest: BTreeMap<String, f64> = BTreeMap::new();
    let assigned = &view.chat_groups;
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
        };
        for chat in chats.iter().copied().filter(|chat| parent(chat).is_none()) {
            // (Baude's own groups: the one it's put in, Desktop, or the one it was started in: groups::chat_group)
            let group = crate::groups::chat_group(chat, host_group, assigned);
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
            let mut stack = vec![(chat.id.clone(), 1)];
            while let Some((id, depth)) = stack.pop() {
                for child in chats
                    .iter()
                    .copied()
                    .filter(|child| parent(child).as_deref() == Some(id.as_str()))
                    .rev()
                {
                    let at = tree
                        .iter()
                        .position(|row| row.chat.id == id)
                        .map_or(tree.len(), |index| index + 1);
                    tree.insert(at, row(child, depth));
                    stack.push((child.id.clone(), depth + 1));
                }
            }
            if chat.archived == Some(true) {
                archived.extend(tree);
                continue;
            }
            if is_bot {
                bots.push(tree);
                continue;
            }
            let (group_key, title, tooltip) = if chat.desktop == Some(true) {
                let name = say("sidebar.desktop_group", &[]);
                ("desktop".to_owned(), name.clone(), name)
            } else if own {
                (folder_key.clone(), title, tooltip)
            } else {
                (format!("remote:{key}:{folder_key}"), title, tooltip)
            };
            let start_in = (chat.desktop != Some(true)
                && folder_key != "scratch"
                && folder_key != "?"
                && (own || remote.alive()))
            .then(|| (key.clone(), folder_key.clone()));
            let current = here.is_some_and(|here| {
                here.host == *key && here.id == folder_key && chat.desktop != Some(true)
            });
            let used = last_used(chat);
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
        trees.sort_by(|a, b| last_used(&b[0].chat).total_cmp(&last_used(&a[0].chat)));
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

/// The synthetic session id used for an unsaved new-chat or Bot-child draft row in the sidebar.
pub const DRAFT_ID: &str = "";

/// An unsaved new chat (or Bot child draft) shown in the sidebar once typed into or attached (B-136, P775).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftRow {
    pub host: String,
    pub cwd: String,
    pub title: String,
    pub spawned_by: Option<String>,
}

/// Insert an unsaved draft into `groups`: under its parent (e.g. a Bot, without bumping it: P775) if `spawned_by`
/// is present and listed, else at the top of its folder's group (B-136).
pub fn insert_draft(
    groups: &mut Vec<SidebarGroup>,
    draft: &DraftRow,
    home: Option<&str>,
    local_host: Option<&str>,
    host_label: Option<&str>,
) {
    let title = draft
        .title
        .lines()
        .find(|l| !l.trim().is_empty())
        .map(|l| l.trim().chars().take(60).collect::<String>())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| say("sidebar.new_session", &[]));
    let session: Session = serde_json::from_value(serde_json::json!({
        "id": "",
        "title": title,
        "cwd": draft.cwd,
        "draft": true,
        "spawned_by": draft.spawned_by,
    }))
    .expect("valid draft session");
    if let Some(parent_id) = &draft.spawned_by {
        for group in groups.iter_mut() {
            if let Some(pos) = group.rows.iter().position(|r| r.chat.id == *parent_id) {
                let depth = group.rows[pos].depth + 1;
                group.rows.insert(
                    pos + 1,
                    SidebarRow {
                        host: draft.host.clone(),
                        chat: session,
                        depth,
                        dot: Dot::Inactive,
                        dead: false,
                    },
                );
                return;
            }
        }
    }
    let own = local_host.is_none_or(|h| h == draft.host);
    let (folder_key, mut group_title, tooltip) = folder_group(Some(&draft.cwd), home);
    let group_key = if own {
        folder_key.clone()
    } else {
        if let Some(label) = host_label
            && folder_key != "scratch"
        {
            group_title = say(
                "sidebar.folder_on_host",
                &[("folder", group_title.into()), ("host", label.into())],
            );
        }
        format!("remote:{}:{folder_key}", draft.host)
    };
    let row = SidebarRow {
        host: draft.host.clone(),
        chat: session,
        depth: 0,
        dot: Dot::Inactive,
        dead: false,
    };
    if let Some(group) = groups.iter_mut().find(|g| g.key == group_key) {
        group.rows.insert(0, row);
    } else {
        let at = groups
            .iter()
            .position(|g| !g.bots && g.key != "desktop")
            .unwrap_or(groups.len());
        groups.insert(
            at,
            SidebarGroup {
                key: group_key,
                title: group_title,
                tooltip,
                rows: vec![row],
                bots: false,
                current: own,
                start_in: (!draft.cwd.is_empty()).then(|| (draft.host.clone(), folder_key)),
            },
        );
    }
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
