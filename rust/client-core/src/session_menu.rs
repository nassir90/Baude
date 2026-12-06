//! A sidebar row's right-click menu (SessionRowMenu.menu; sidebarmenu.show_menu, bot_menu, group_submenu): its items
//! for a chat on this machine or a host, alive or gone, at work or not, a Bot or a plain chat; several chats picked;
//! each item's own key pressed alone while it's open (widgets.mnemonic_menu: R Rename, A Archive); and the requests
//! its items send. One builder for every frontend.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::copy::say;
use crate::wire::types::{Session, SessionState};

/// What an item does.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    Rename,
    NewSession,
    /// Promote… / Bot Settings… / Change Photo….
    BotSettings,
    Unbot,
    Rotate,
    Demote,
    /// Move to Group → a group ("" No Group).
    MoveToGroup(String),
    /// Move to Group → New Group….
    NewGroup,
    Archive,
    Unarchive,
    Persist,
    Stop,
    Access,
    Trash,
    /// Hidden from the list (a gone host's chat).
    Delete,
    /// Chats cut, put under this Bot.
    Paste,
    ArchiveMany,
    TrashMany,
    Cut,
}

/// One entry of a menu.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Entry {
    Item {
        label: String,
        action: Action,
        enabled: bool,
        /// Ticked (Move to Group: the chat's own group).
        ticked: bool,
    },
    Submenu {
        label: String,
        sections: Vec<Vec<Entry>>,
    },
}

impl Entry {
    fn item(label: String, action: Action) -> Self {
        Self::Item {
            label,
            action,
            enabled: true,
            ticked: false,
        }
    }

    pub fn label(&self) -> &str {
        match self {
            Self::Item { label, .. } | Self::Submenu { label, .. } => label,
        }
    }
}

/// A menu: sections, each a run of entries, separated.
pub type Menu = Vec<Vec<Entry>>;

/// What a row's menu is drawn from.
#[derive(Clone, Debug, Default)]
pub struct RowInfo<'a> {
    pub chat: Option<&'a Session>,
    /// On a host (not a chat of this machine's that the app keeps itself).
    pub remote: bool,
    /// Its host is alive (connected).
    pub host_alive: bool,
    pub host_deactivated: bool,
    /// Its host's gone.
    pub dead: bool,
    /// Ops the host takes (info's ops): bot, rotate, nest.
    pub host_ops: BTreeSet<String>,
    /// A top-level row (not nested under another, not a fork).
    pub top: bool,
    /// The open chat not saved yet, or a ghost row.
    pub unsaved: bool,
    /// Archived here (settings) or on its host.
    pub archived: bool,
    /// At a turn here (the open chat working or waiting) or running in the background.
    pub active: bool,
    /// The chat's group (Move to Group's tick).
    pub group: String,
    /// The groups known (key, label), No group last.
    pub groups: Vec<(String, String)>,
    /// How many chats are cut, waiting to be pasted under a Bot.
    pub cut: usize,
}

fn takes(info: &RowInfo, op: &str) -> bool {
    info.host_ops.contains(op)
}

fn is_bot(chat: &Session) -> bool {
    chat.bot.as_ref().is_some_and(Option::is_some)
}

fn program(model: Option<&str>) -> &'static str {
    let model = model.unwrap_or("").to_lowercase();
    if model.starts_with("gpt")
        || model.contains("codex")
        || model.starts_with('o') && model[1..].starts_with(char::is_numeric)
    {
        "codex"
    } else if model.starts_with("pi:") || model.starts_with("pi/") {
        "pi"
    } else if model.starts_with("gemini") || model.starts_with("antigravity") {
        "antigravity"
    } else if model.contains(':') || model.starts_with("apple") {
        "other"
    } else {
        "claude"
    }
}

/// On Codex's model (its trash alert says Codex keeps its own copy).
pub fn on_codex(chat: &Session) -> bool {
    program(chat.model.as_ref().and_then(Option::as_deref)) == "codex"
}

/// Can it be made a Bot (or is one): on a host that's there and takes bot, on a model of Claude's, pi's or Codex's
/// program; a Bot on any model (sessionlist.can_be_bot).
pub fn can_be_bot(info: &RowInfo, chat: &Session) -> bool {
    info.remote
        && !info.dead
        && info.host_alive
        && takes(info, "bot")
        && (is_bot(chat)
            || matches!(
                program(chat.model.as_ref().and_then(Option::as_deref)),
                "claude" | "pi" | "codex"
            ))
}

/// Can a Bot be rotated: on a host that's there and takes rotate.
pub fn can_rotate(info: &RowInfo, chat: &Session) -> bool {
    is_bot(chat) && info.remote && !info.dead && info.host_alive && takes(info, "rotate")
}

/// A host's chat at a turn (working or waiting).
pub fn working(chat: &Session) -> bool {
    matches!(
        chat.state,
        Some(SessionState::Working | SessionState::Waiting)
    )
}

/// The menu for several chats picked (#856): Archive N Chats, Move N Chats to Trash…, Cut.
pub fn many_menu(n: usize) -> Menu {
    vec![vec![
        Entry::item(
            say("sidebar.archive_n", &[("n", n.into())]),
            Action::ArchiveMany,
        ),
        Entry::item(
            say("sidebar.trash_n", &[("n", n.into())]),
            Action::TrashMany,
        ),
        Entry::item(say("sidebar.cut", &[]), Action::Cut),
    ]]
}

/// Move to Group's submenu: each group, the chat's own ticked, then No Group; then New Group….
pub fn group_submenu(info: &RowInfo) -> Entry {
    let groups = info
        .groups
        .iter()
        .map(|(key, label)| Entry::Item {
            label: if key.is_empty() {
                say("sidebar.no_group_item", &[])
            } else {
                label.clone()
            },
            action: Action::MoveToGroup(key.clone()),
            enabled: true,
            ticked: *key == info.group,
        })
        .collect();
    Entry::Submenu {
        label: say("sidebar.move_to_group", &[]),
        sections: vec![
            groups,
            vec![Entry::item(
                say("sidebar.new_group_ellipsis", &[]),
                Action::NewGroup,
            )],
        ],
    }
}

/// A row's menu (SidebarMenu.show_menu).
pub fn row_menu(info: &RowInfo) -> Menu {
    let Some(chat) = info.chat else {
        return Vec::new();
    };
    let label = |key: &str| say(key, &[]);
    let bot = is_bot(chat);
    let mut active = info.active;
    // (None: Move to Group's submenu)
    let mut items: Vec<(String, Option<Action>)> = if info.remote {
        active = !info.dead && working(chat);
        if info.dead || !info.host_alive {
            vec![(label("common.delete"), Some(Action::Delete))]
        } else {
            let mut items = vec![
                (label("common.rename"), Some(Action::Rename)),
                if info.archived {
                    (label("sidebar.unarchive"), Some(Action::Unarchive))
                } else {
                    (label("sidebar.archive"), Some(Action::Archive))
                },
            ];
            if active {
                items.push((label("common.stop"), Some(Action::Stop)));
            }
            items.push((label("trash.move"), Some(Action::Trash)));
            items
        }
    } else {
        vec![
            (label("common.rename"), Some(Action::Rename)),
            if info.archived {
                (label("sidebar.unarchive"), Some(Action::Unarchive))
            } else {
                (label("sidebar.archive"), Some(Action::Archive))
            },
            (label("trash.move"), Some(Action::Trash)),
        ]
    };
    let at = usize::from(items[0].1 == Some(Action::Rename));
    items.insert(at, (label("sidebar.move_to_group"), None));
    let bot_of = chat.bot_of.as_ref().is_some_and(Option::is_some);
    if can_be_bot(info, chat) && (info.top || bot || bot_of && !info.archived) {
        let insert: Vec<(String, Option<Action>)> = if bot {
            vec![
                (label("bot_settings.settings"), Some(Action::BotSettings)),
                (label("sidebar.unbot"), Some(Action::Unbot)),
            ]
        } else {
            vec![(label("bot_settings.promote"), Some(Action::BotSettings))]
        };
        items.splice(1..1, insert);
    }
    if bot && can_rotate(info, chat) {
        let at = items
            .iter()
            .position(|(_, a)| *a == Some(Action::BotSettings))
            .map_or(1, |i| i + 1);
        items.insert(at, (label("sidebar.rotate"), Some(Action::Rotate)));
        items.insert(at + 1, (label("sidebar.demote"), Some(Action::Demote)));
    }
    if !info.dead && !info.unsaved && (!info.remote || info.host_alive && !info.host_deactivated) {
        items.insert(
            1.min(items.len()),
            (label("sidebar.new_session"), Some(Action::NewSession)),
        );
    }
    if info.remote && !info.dead && info.host_alive && chat.taken_up != Some(false) {
        let at = items.len() - 1;
        items.insert(at, (label("access.title"), Some(Action::Access)));
    }
    if chat
        .bot_child_archive_at
        .as_ref()
        .is_some_and(Option::is_some)
        && info.remote
        && !info.dead
        && info.host_alive
    {
        let at = items
            .iter()
            .position(|(_, a)| matches!(a, Some(Action::Archive | Action::Unarchive)))
            .unwrap_or(items.len());
        items.insert(at, (label("sidebar.persist"), Some(Action::Persist)));
    }
    if bot && info.cut > 0 && info.remote && takes(info, "nest") {
        items.insert(
            1,
            (
                say("sidebar.paste_n", &[("n", info.cut.into())]),
                Some(Action::Paste),
            ),
        );
    }
    let entry = |(label, action): (String, Option<Action>)| match action {
        None => group_submenu(info),
        Some(action) => Entry::Item {
            enabled: !(active
                && matches!(action, Action::Archive | Action::Rotate | Action::Demote)),
            label,
            action,
            ticked: false,
        },
    };
    if bot && items.iter().any(|(_, a)| *a == Some(Action::BotSettings)) {
        return bot_menu(items.into_iter().map(entry).collect());
    }
    vec![items.into_iter().map(entry).collect()]
}

/// A Bot's menu in sections (#632): Paste; New session, Bot Settings…, Edit ▸ (Rename…, Change Photo…), Turn Back into
/// a Chat; Demote, Rotate; Move to Group ▸, Access…, Stop; Archive, Move to Trash….
fn bot_menu(entries: Vec<Entry>) -> Menu {
    let find = |action: &Action| {
        entries
            .iter()
            .find(|e| matches!(e, Entry::Item { action: a, .. } if a == action))
            .cloned()
    };
    let pick = |actions: &[Action]| -> Vec<Entry> { actions.iter().filter_map(&find).collect() };
    let mut edit = Vec::new();
    if let Some(rename) = find(&Action::Rename) {
        edit.push(rename);
    }
    if find(&Action::BotSettings).is_some() {
        edit.push(Entry::item(
            say("sidebar.change_photo", &[]),
            Action::BotSettings,
        ));
    }
    let mut second = pick(&[Action::NewSession, Action::BotSettings]);
    if !edit.is_empty() {
        second.push(Entry::Submenu {
            label: say("bot_memory.edit", &[]),
            sections: vec![edit],
        });
    }
    second.extend(pick(&[Action::Unbot]));
    let mut moves: Vec<Entry> = entries
        .iter()
        .filter(|e| matches!(e, Entry::Submenu { .. }))
        .cloned()
        .collect();
    moves.extend(pick(&[Action::Access, Action::Stop]));
    let sections = vec![
        pick(&[Action::Paste]),
        second,
        pick(&[Action::Demote, Action::Rotate]),
        moves,
        pick(&[
            Action::Persist,
            Action::Archive,
            Action::Unarchive,
            Action::Trash,
            Action::Delete,
        ]),
    ];
    sections.into_iter().filter(|s| !s.is_empty()).collect()
}

/// Each entry's key pressed alone while the menu's open (widgets.mnemonic_menu): the first letter of a word of its
/// label no entry above took, else any free letter of it; the position (in chars) of the letter, by entry, section by
/// section (a submenu's own entries keyed of their own).
pub fn mnemonics(labels: &[&str]) -> Vec<Option<usize>> {
    let mut taken: BTreeSet<char> = BTreeSet::new();
    labels
        .iter()
        .map(|label| {
            let chars: Vec<char> = label.chars().collect();
            let words = (0..chars.len()).filter(|&i| {
                chars[i].is_alphanumeric() && (i == 0 || !chars[i - 1].is_alphanumeric())
            });
            let at = words.chain(0..chars.len()).find(|&i| {
                chars[i].is_alphanumeric()
                    && !taken.contains(&chars[i].to_lowercase().next().unwrap_or(chars[i]))
            });
            if let Some(i) = at {
                taken.insert(chars[i].to_lowercase().next().unwrap_or(chars[i]));
            }
            at
        })
        .collect()
}

/// A menu's mnemonics: (section, entry) → the key's char position, every section of it sharing the keys.
pub fn menu_mnemonics(menu: &[Vec<Entry>]) -> Vec<Vec<Option<usize>>> {
    let labels: Vec<&str> = menu.iter().flatten().map(Entry::label).collect();
    let mut keys = mnemonics(&labels).into_iter();
    menu.iter()
        .map(|section| section.iter().map(|_| keys.next().flatten()).collect())
        .collect()
}

/// The label with its key marked as GTK marks one (_R), underscores of its own doubled.
pub fn marked(label: &str, at: Option<usize>) -> String {
    let mut out = String::new();
    for (i, c) in label.chars().enumerate() {
        if c == '_' {
            out.push('_');
        }
        if Some(i) == at {
            out.push('_');
        }
        out.push(c);
    }
    out
}

/// The entry a key pressed alone picks, if any (the menu's keys).
pub fn by_key(menu: &[Vec<Entry>], key: char) -> Option<(usize, usize)> {
    let keys = menu_mnemonics(menu);
    let key = key.to_lowercase().next()?;
    for (s, section) in menu.iter().enumerate() {
        for (e, entry) in section.iter().enumerate() {
            if let Some(at) = keys[s][e]
                && entry
                    .label()
                    .chars()
                    .nth(at)
                    .and_then(|c| c.to_lowercase().next())
                    == Some(key)
            {
                return Some((s, e));
            }
        }
    }
    None
}

/// The request an item sends to the chat's host, if it's one that does (the rest open dialogs or work here).
pub fn request(action: &Action, session: &str) -> Option<Value> {
    Some(match action {
        Action::Unbot => json!({"op": "bot", "session": session, "bot": null}),
        Action::Rotate => json!({"op": "rotate", "session": session}),
        Action::Demote => json!({"op": "rotate", "session": session, "demote": true}),
        Action::Archive => json!({"op": "archive", "session": session}),
        Action::Unarchive => json!({"op": "unarchive", "session": session}),
        Action::Persist => json!({"op": "persist", "session": session}),
        Action::Stop => json!({"op": "stop", "session": session}),
        Action::Trash => json!({"op": "delete", "session": session}),
        _ => return None,
    })
}

/// A rename sent to the chat's host: a Bot's is its name (its picture kept), a chat's its title.
pub fn rename_request(session: &str, name: &str, bot: bool) -> Value {
    if bot {
        json!({"op": "bot", "session": session, "bot": {"name": name, "picture": null}})
    } else {
        json!({"op": "rename", "session": session, "title": name})
    }
}

/// Rotate Anyway: the rotate again, what's listed running let go of.
pub fn rotate_anyway_request(session: &str, demote: bool) -> Value {
    let mut request = json!({"op": "rotate", "session": session, "anyway": true});
    if demote {
        request["demote"] = json!(true);
    }
    request
}

/// What a host's reply to an item says went wrong, for its toast ("<host> didn't archive it: <why>"); None if it
/// went through. op: the wire op.
pub fn refused(reply: &Value, host: &str, op: &str) -> Option<String> {
    let ok = match op {
        "rotate" => reply["op"] == "rotated",
        "rename" => reply["op"] == "renamed",
        _ => reply["op"] != "error",
    };
    if ok {
        return None;
    }
    let why = reply["detail"]
        .as_str()
        .or(reply["error"].as_str())
        .or(reply["message"].as_str())
        .unwrap_or("?")
        .to_owned();
    Some(match op {
        "rename" => say(
            "sidebar.host_didnt_rename",
            &[("host", host.into()), ("why", why.into())],
        ),
        "bot" => say("bot_settings.failed", &[("why", why.into())]),
        "start" => say(
            "new_session.host_refused",
            &[("host", host.into()), ("why", why.into())],
        ),
        _ => say(
            "trash.host_refused",
            &[
                ("host", host.into()),
                ("op", op.into()),
                ("why", why.into()),
            ],
        ),
    })
}

/// A rotate refused as the Bot's listed running something in the background: what it says it runs.
pub fn background_running(reply: &Value) -> Option<String> {
    (reply["code"] == "background_running")
        .then(|| reply["detail"].as_str().unwrap_or("").to_owned())
}

/// The picks of several rows (#856): Ctrl/⌘-click adds or takes one out, Shift-click the run from the last picked,
/// a plain click picks one; kept across redraws, by id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Picks {
    pub chosen: Vec<String>,
    pub anchor: Option<String>,
    /// Chats cut, shown cut till pasted under a Bot.
    pub cut: Vec<String>,
}

impl Picks {
    /// A click on id; order: the rows' ids in list order.
    pub fn click(&mut self, id: &str, toggle: bool, range: bool, order: &[String]) {
        if range && let Some(anchor) = self.anchor.as_deref() {
            let (a, b) = (
                order.iter().position(|x| x == anchor),
                order.iter().position(|x| x == id),
            );
            if let (Some(a), Some(b)) = (a, b) {
                let (lo, hi) = (a.min(b), a.max(b));
                for x in &order[lo..=hi] {
                    if !self.chosen.contains(x) {
                        self.chosen.push(x.clone());
                    }
                }
                return;
            }
        }
        if toggle {
            if let Some(at) = self.chosen.iter().position(|x| x == id) {
                self.chosen.remove(at);
            } else {
                self.chosen.push(id.to_owned());
            }
        } else {
            self.chosen = vec![id.to_owned()];
        }
        self.anchor = Some(id.to_owned());
    }

    /// The menu's for them all: right-click on one of several picked.
    pub fn many(&self, id: &str) -> Option<usize> {
        (self.chosen.len() > 1 && self.chosen.iter().any(|x| x == id)).then_some(self.chosen.len())
    }

    pub fn lit(&self, id: &str) -> bool {
        self.chosen.len() > 1 && self.chosen.iter().any(|x| x == id)
    }

    pub fn is_cut(&self, id: &str) -> bool {
        self.cut.iter().any(|x| x == id)
    }

    /// Rows gone from the list dropped from the picks.
    pub fn keep(&mut self, listed: &BTreeSet<&str>) {
        self.chosen.retain(|x| listed.contains(x.as_str()));
    }
}

/// Paste: each chat cut put under a Bot (nest, one request a chat), those on another host left out (said).
pub fn paste_requests(bot: &str, cut: &[String]) -> Vec<Value> {
    cut.iter()
        .map(|id| json!({"op": "nest", "session": id, "under": bot}))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(value: Value) -> Session {
        serde_json::from_value(value).unwrap()
    }

    fn labels(menu: &Menu) -> Vec<Vec<String>> {
        menu.iter()
            .map(|s| s.iter().map(|e| e.label().to_owned()).collect())
            .collect()
    }

    fn host_info(c: &Session) -> RowInfo<'_> {
        RowInfo {
            chat: Some(c),
            remote: true,
            host_alive: true,
            host_ops: ["bot", "rotate", "nest"].map(String::from).into(),
            top: true,
            groups: vec![
                ("Work".into(), "Work".into()),
                (String::new(), "No group".into()),
            ],
            ..Default::default()
        }
    }

    #[test]
    fn local_plain_chat() {
        let c = chat(json!({"id": "a"}));
        let menu = row_menu(&RowInfo {
            chat: Some(&c),
            ..Default::default()
        });
        assert_eq!(
            labels(&menu),
            [[
                "Rename",
                "New session",
                "Move to Group",
                "Archive",
                "Move to Trash"
            ]]
        );
    }

    #[test]
    fn host_plain_chat_idle_and_working() {
        let c = chat(json!({"id": "a", "model": "claude-opus-4-7"}));
        assert_eq!(
            labels(&row_menu(&host_info(&c))),
            [[
                "Rename",
                "New session",
                "Promote",
                "Move to Group",
                "Archive",
                "Access",
                "Move to Trash"
            ]]
        );
        let busy = chat(json!({"id": "a", "state": "working", "model": "claude-opus-4-7"}));
        let menu = row_menu(&host_info(&busy));
        let archive = menu[0].iter().find(|e| e.label() == "Archive").unwrap();
        assert!(matches!(archive, Entry::Item { enabled: false, .. }));
        assert!(menu[0].iter().any(|e| e.label() == "Stop"));
    }

    #[test]
    fn bot_menu_in_sections() {
        let c = chat(json!({"id": "a", "bot": {"name": "Neon"}, "bot_child_archive_at": null}));
        let menu = row_menu(&host_info(&c));
        assert_eq!(
            labels(&menu),
            [
                vec![
                    "New session",
                    "Bot Settings",
                    "Edit",
                    "Turn Back into a Chat"
                ],
                vec!["Demote", "Rotate"],
                vec!["Move to Group", "Access"],
                vec!["Archive", "Move to Trash"],
            ]
        );
    }

    #[test]
    fn gone_host_offers_delete() {
        let c = chat(json!({"id": "a"}));
        let mut info = host_info(&c);
        info.dead = true;
        assert_eq!(labels(&row_menu(&info)), [["Move to Group", "Delete"]]);
    }

    #[test]
    fn persist_before_archive() {
        let c = chat(json!({"id": "a", "bot_child_archive_at": 5, "model": "claude-x"}));
        let mut info = host_info(&c);
        info.top = false;
        let l = &labels(&row_menu(&info))[0];
        let p = l.iter().position(|x| x == "Persist").unwrap();
        assert_eq!(l[p + 1], "Archive");
    }

    #[test]
    fn keys_pressed_alone() {
        let keys = mnemonics(&["Rename", "Move to Group", "Archive", "Move to Trash"]);
        assert_eq!(keys, [Some(0), Some(0), Some(0), Some(5)]);
        assert_eq!(marked("Move to Trash", Some(5)), "Move _to Trash");
        let c = chat(json!({"id": "a"}));
        let menu = row_menu(&RowInfo {
            chat: Some(&c),
            ..Default::default()
        });
        assert_eq!(by_key(&menu, 'a'), Some((0, 3)));
    }

    #[test]
    fn several_picked() {
        let order: Vec<String> = ["a", "b", "c", "d"].map(String::from).into();
        let mut picks = Picks::default();
        picks.click("b", false, false, &order);
        picks.click("d", false, true, &order);
        assert_eq!(picks.chosen, ["b", "c", "d"]);
        picks.click("c", true, false, &order);
        assert_eq!(picks.many("b"), Some(2));
        assert_eq!(labels(&many_menu(2))[0][0], "Archive 2 Chats");
    }

    #[test]
    fn refusals_are_said() {
        let reply = json!({"op": "error", "detail": "busy"});
        assert_eq!(
            refused(&reply, "box", "archive").unwrap(),
            "box didn't archive it: busy"
        );
        assert!(refused(&json!({"op": "rotated"}), "box", "rotate").is_none());
        assert_eq!(
            background_running(&json!({"code": "background_running", "detail": "npm"})).unwrap(),
            "npm"
        );
    }
}
