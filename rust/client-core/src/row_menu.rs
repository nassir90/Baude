//! A chat's row's right-click menu, whole, for any
//! head: what's in it for the row right-clicked (its sections, each item's action and whether it's offered or greyed),
//! the groups Move to Group lists, and the chats picked with Ctrl/⌘ or Shift and cut, to be pasted under a Bot
//! (#525). The heads draw it and do what's picked.
//!
//! A chat on a host that's there, in sections: New session, Rename…, Promote | Move to Group ▸, Access…, Stop (at a
//! turn) | Persist (a Bot's finished child on its archive clock), Archive or Unarchive (greyed at a turn), Move to
//! Trash…. A Bot's: Paste N Chats Here (chats cut) | New session, Bot Settings, Edit ▸ (Rename…, Change Photo), Turn
//! Back into a Chat | Demote, Rotate (greyed at a turn) | Move to Group ▸, Access…, Stop | Archive, Move to Trash…. A
//! chat whose host isn't there: Move to Group ▸, Delete (taken off the list). Several picked, one of them
//! right-clicked: Archive N Chats, Move N Chats to Trash…, Cut.

use std::collections::BTreeSet;

use crate::{
    access::{self, Level, Shared},
    copy::say,
    state::{AppState, HostItem, Settings},
    wire::types::SessionState,
};

/// Only the identifying details needed for a single-chat trash confirmation.
/// A missing row can still have a name supplied by the calling view.
#[derive(Default)]
pub struct TrashDetails {
    title: Option<String>,
    codex: bool,
    /// Earlier copies of the conversation listed as this one, which go with it.
    copies: i64,
}

impl TrashDetails {
    pub fn from_session(chat: &crate::wire::types::Session) -> Self {
        let title = chat.bot.as_ref().and_then(Option::as_ref).map(|bot| bot.name.clone())
            .or_else(|| chat.title.clone().flatten());
        let codex = chat.model.as_ref().and_then(Option::as_deref)
            .is_some_and(|model| crate::models::program(model) == "codex");
        Self { title: Some(title.unwrap_or_default()), codex, copies: chat.copies.as_ref().and_then(|n| n.as_i64()).unwrap_or(0) }
    }

    pub fn prompt(&self, fallback: &str, host: Option<&str>) -> (String, String) {
        let place = match host {
            None => say("trash.yours", &[]),
            Some(host) => say("trash.on_host", &[("host", host.into())]),
        };
        let title = self.title.as_deref().unwrap_or(fallback);
        let title = if title.trim().is_empty() { say("trash.this_session", &[]) } else { title.to_owned() };
        let mut body = match self.copies {
            0 => say("trash.body", &[("where", place.as_str().into())]),
            n => say("trash.body_copies", &[("n", n.into()), ("where", place.as_str().into())]),
        };
        if self.codex {
            body.push(' ');
            body.push_str(&say("trash.codex_copy", &[]));
        }
        (say("trash.heading", &[("title", title.as_str().into())]), body)
    }
}

/// What the menu needs of a chat, read as it's opened.
#[derive(Clone, Debug, PartialEq)]
pub struct RowFacts {
    pub item: HostItem,
    pub title: String,
    pub cwd: Option<String>,
    pub archived: bool,
    /// At a turn (working, or waiting on the person).
    pub busy: bool,
    /// Its host there and active.
    pub alive: bool,
    /// Its name as a Bot, if it's one.
    pub bot: Option<String>,
    /// It's a Bot's child.
    pub bot_of: bool,
    /// A Bot's finished child, on the clock that archives it.
    pub child_clock: bool,
    /// Taken up by Baude (its access can be set).
    pub taken_up: bool,
    /// Listed at the top level, not under another chat.
    pub top: bool,
    /// What I may do with it; and whether I may share it, archive it and trash it (mine, or its host's mine to run).
    pub can: Shared,
    pub keeps: bool,
    /// Whether I may start chats on its host.
    pub starts: bool,
    /// Why I can't make it a Bot, or change it as one; None: I can.
    pub barred: Option<String>,
    /// Its model can be a Bot: one whose program is told who it is and given a Bot's tools.
    pub model_can_be_bot: bool,
    /// The ops its host takes (a host naming none takes them all).
    pub ops: Option<Vec<String>>,
}

impl RowFacts {
    /// The chat's facts as its host lists it; None if it doesn't. depth: how far it's nested in the sidebar.
    pub fn read(app: &AppState, item: &HostItem, depth: usize) -> Option<Self> {
        let remote = app.hosts.remotes.get(&item.host)?;
        let chat = remote.chats.iter().find(|c| c.id == item.id)?;
        let model = chat.model.clone().flatten();
        Some(Self {
            item: item.clone(),
            title: crate::desktop::chat_title(chat),
            cwd: chat.cwd.clone().flatten(),
            archived: chat.archived == Some(true),
            busy: matches!(chat.state, Some(SessionState::Working | SessionState::Waiting)),
            alive: remote.alive() && remote.client.is_some(),
            bot: chat.bot.clone().flatten().map(|b| b.name),
            bot_of: chat.bot_of.as_ref().is_some_and(Option::is_some),
            child_clock: chat.bot_child_archive_at.as_ref().is_some_and(Option::is_some),
            taken_up: chat.taken_up != Some(false),
            top: depth == 0,
            can: access::can(chat),
            keeps: access::owns(app, item),
            starts: access::has(app, &item.host, Level::BaudeWrite),
            barred: access::refused(app, &item.host, Level::HostWrite),
            // (claude's, codex's: not Apple's or a local MLX model)
            model_can_be_bot: match model.as_deref() {
                None => true,
                Some(m) if m == "apple" || m.starts_with("mlx") => false,
                Some(m) => matches!(crate::models::program(m), "claude" | "codex"),
            },
            ops: remote.info.as_ref().and_then(|i| i.ops.clone()),
        })
    }

    /// Whether its host takes op.
    pub fn takes(&self, op: &str) -> bool {
        self.ops.as_ref().is_none_or(|ops| ops.iter().any(|o| o == op))
    }

    fn can_be_bot(&self) -> bool {
        self.alive && self.takes("bot") && (self.bot.is_some() || self.model_can_be_bot)
    }
}

/// What an item does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowAction {
    NewSession,
    Rename,
    /// Promote (a chat), Bot Settings and Change Photo (a Bot): its Bot settings opened.
    BotSettings,
    Unbot,
    Demote,
    Rotate,
    /// Move to Group ▸ picked: the chat put in that group ("" for none).
    MoveToGroup(String),
    /// New Group…: a group's name asked for, made, the chat put in it.
    NewGroup,
    Access,
    Stop,
    Persist,
    Archive,
    Unarchive,
    Trash,
    /// A chat whose host isn't there taken off the list till it's back.
    Hide,
    /// The chats cut put under this Bot.
    Paste,
    /// Several picked: each archived, asked once each trashed, or cut.
    ArchivePicked,
    TrashPicked,
    Cut,
}

/// An entry of a menu.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Item { label: String, action: RowAction, enabled: bool },
    /// An item that's greyed, and why: what it does would be refused.
    Barred { label: String, why: String },
    /// A submenu: its sections.
    Submenu { label: String, sections: Vec<Vec<Entry>> },
    /// A group of Move to Group's list, ticked if it's the chat's.
    Group { label: String, action: RowAction, ticked: bool },
}

fn item(key: &str, action: RowAction, enabled: bool) -> Entry {
    Entry::Item { label: say(key, &[]), action, enabled }
}

/// An item that makes or changes a Bot.
fn bots(key: &str, action: RowAction, facts: &RowFacts) -> Entry {
    match &facts.barred {
        None => item(key, action, true),
        Some(why) => Entry::Barred { label: say(key, &[]), why: why.clone() },
    }
}

/// The menu for a row right-clicked, as sections (a rule between each). groups: Move to Group's submenu (groups_menu);
/// cut: how many chats are cut, waiting to be pasted.
pub fn menu(facts: &RowFacts, groups: Vec<Vec<Entry>>, cut: usize) -> Vec<Vec<Entry>> {
    let alive = facts.alive;
    let move_to = Entry::Submenu { label: say("sidebar.move_to_group", &[]), sections: groups };
    if !alive {
        // (its host not there: only not listed here till it's back)
        return vec![vec![move_to, item("common.delete", RowAction::Hide, true)]];
    }
    if facts.can < Shared::Write {
        // (another's, shared to read or to ask: nothing of it is mine to change)
        let mut out = vec![];
        if facts.starts {
            out.push(vec![item("sidebar.new_session", RowAction::NewSession, true)]);
        }
        if facts.keeps && facts.taken_up {
            out.push(vec![item("file_view.share", RowAction::Access, true)]);
        }
        return out;
    }
    let archive = Entry::Item {
        label: say(if facts.archived { "sidebar.unarchive" } else { "sidebar.archive" }, &[]),
        action: if facts.archived { RowAction::Unarchive } else { RowAction::Archive },
        enabled: !facts.busy,
    };
    let mut moves = vec![move_to];
    if facts.taken_up && facts.keeps {
        moves.push(item("file_view.share", RowAction::Access, true));
    }
    if facts.busy {
        moves.push(item("common.stop", RowAction::Stop, true));
    }
    let mut out = Vec::new();
    if facts.bot.is_some() && facts.can_be_bot() {
        // (a Bot's own menu)
        if cut > 0 && facts.takes("nest") {
            out.push(vec![Entry::Item {
                label: say("sidebar.paste_n", &[("n", (cut as i64).into())]),
                action: RowAction::Paste,
                enabled: true,
            }]);
        }
        out.push(vec![
            item("sidebar.new_session", RowAction::NewSession, true),
            bots("bot_settings.settings", RowAction::BotSettings, facts),
            Entry::Submenu {
                label: say("bot_memory.edit", &[]),
                sections: vec![vec![
                    bots("common.rename", RowAction::Rename, facts),
                    bots("sidebar.change_photo", RowAction::BotSettings, facts),
                ]],
            },
            item("sidebar.unbot", RowAction::Unbot, true),
        ]);
        if facts.takes("rotate") {
            out.push(vec![
                item("sidebar.demote", RowAction::Demote, !facts.busy),
                item("sidebar.rotate", RowAction::Rotate, !facts.busy),
            ]);
        }
        out.push(moves);
        if facts.keeps {
            out.push(vec![archive, item("trash.move", RowAction::Trash, true)]);
        }
    } else {
        // (a chat's, in the sections a Bot's has: what it makes | where it lives and who runs it | keeping it or not)
        let mut make = vec![item("common.rename", RowAction::Rename, true)];
        if facts.starts {
            make.insert(0, item("sidebar.new_session", RowAction::NewSession, true));
        }
        if facts.can_be_bot() && (facts.top || (facts.bot_of && !facts.archived)) {
            make.push(bots("bot_settings.promote", RowAction::BotSettings, facts));
        }
        out.push(make);
        out.push(moves);
        let mut keep = Vec::new();
        if facts.child_clock {
            keep.push(item("sidebar.persist", RowAction::Persist, true));
        }
        if facts.keeps {
            keep.push(archive);
            keep.push(item("trash.move", RowAction::Trash, true));
        }
        if !keep.is_empty() {
            out.push(keep);
        }
    }
    out
}

/// The menu for several chats picked, one of them right-clicked.
pub fn picked_menu(n: usize) -> Vec<Vec<Entry>> {
    let n = n as i64;
    vec![vec![
        Entry::Item { label: say("sidebar.archive_n", &[("n", n.into())]), action: RowAction::ArchivePicked, enabled: true },
        Entry::Item { label: say("sidebar.trash_n", &[("n", n.into())]), action: RowAction::TrashPicked, enabled: true },
        item("sidebar.cut", RowAction::Cut, true),
    ]]
}

/// Move to Group ▸'s sections: each group, the chat's ticked, then No Group; and New Group…. The groups: those chats
/// were started in (not a host's own: that's no group), those made, those chats were put in.
pub fn groups_menu(app: &AppState, settings: &Settings, item: &HostItem) -> Vec<Vec<Entry>> {
    let assigned = settings.chat_groups.as_ref();
    let started = app.hosts.remotes.get(&item.host).and_then(|r| {
        let own = r.info.as_ref().and_then(|i| i.group.clone());
        r.chats.iter().find(|c| c.id == item.id)?.group.clone().flatten().filter(|g| Some(g) != own.as_ref())
    });
    let now = assigned.and_then(|m| m.get(&item.id)).cloned().or(started).unwrap_or_default();
    let groups = move_groups(app, settings);
    let mut known: Vec<Entry> = groups
        .into_iter()
        .map(|g| Entry::Group { ticked: g == now, action: RowAction::MoveToGroup(g.clone()), label: g })
        .collect();
    known.push(Entry::Group {
        label: say("sidebar.no_group_item", &[]),
        action: RowAction::MoveToGroup(String::new()),
        ticked: now.is_empty(),
    });
    vec![known, vec![Entry::Item { label: format!("{}…", say("sidebar.new_group_ellipsis", &[])), action: RowAction::NewGroup, enabled: true }]]
}

/// Writable chat groups shared by the move menu and drag targets.
pub fn move_groups(app: &AppState, settings: &Settings) -> Vec<String> {
    let assigned = settings.chat_groups.as_ref();
    let owns: BTreeSet<String> = app.hosts.remotes.values().filter_map(|r| r.info.as_ref().and_then(|i| i.group.clone())).collect();
    let mut groups: BTreeSet<String> = app
        .hosts
        .remotes
        .values()
        .flat_map(|r| {
            let own = r.info.as_ref().and_then(|i| i.group.clone());
            r.chats.iter().filter_map(move |c| c.group.clone().flatten().filter(|g| Some(g) != own.as_ref()))
        })
        .filter(|g| !owns.contains(g))
        .collect();
    groups.extend(settings.group_names.clone().unwrap_or_default());
    groups.extend(assigned.into_iter().flat_map(|m| m.values()).filter(|g| !g.is_empty()).cloned());
    let mut groups: Vec<String> = groups.into_iter().collect();
    groups.sort_by_key(|g| g.to_lowercase());
    groups
}

/// A group's name as it's kept: its words one space apart; None if it's blank.
pub fn group_name(typed: &str) -> Option<String> {
    Some(typed.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|n| !n.is_empty())
}

/// A group as it was before it was deleted (its chats, whether it was made): put back by Undo, and only it
/// (a chat moved meanwhile, another group made, left as they are).
#[derive(Clone, Debug, PartialEq)]
pub struct GroupsBefore {
    name: String,
    members: Vec<String>,
    made: bool,
    picked: bool,
}

impl GroupsBefore {
    pub fn of(s: &crate::state::Settings, name: &str) -> Self {
        let members = s
            .chat_groups
            .iter()
            .flatten()
            .filter(|(_, g)| *g == name)
            .map(|(id, _)| id.clone())
            .collect();
        let made = s.group_names.as_ref().is_some_and(|g| g.iter().any(|g| g == name));
        let picked = s.sidebar_groups.as_ref().is_some_and(|groups| groups.contains(name));
        Self { name: name.to_owned(), members, made, picked }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn restore(self, s: &mut crate::state::Settings) {
        let groups = s.chat_groups.get_or_insert_with(Default::default);
        for id in self.members {
            let current = groups.entry(id).or_default();
            if current.is_empty() {
                current.clone_from(&self.name);
            }
        }
        if self.picked {
            s.sidebar_groups.get_or_insert_with(Default::default).insert(self.name.clone());
        }
        if self.made {
            let made = s.group_names.get_or_insert_with(Vec::new);
            if !made.contains(&self.name) {
                made.push(self.name);
            }
        }
    }
}

/// A group renamed (Rename Group…, Meta's rename_group): its chats in the new one, the new one made in the old one's
/// place.
pub fn rename_group(s: &mut crate::state::Settings, old: &str, new: &str) {
    if let Some(picked) = &mut s.sidebar_groups {
        if picked.remove(old) {
            picked.insert(new.to_owned());
        }
    }
    for g in s.chat_groups.get_or_insert_with(Default::default).values_mut() {
        if g == old {
            *g = new.to_owned();
        }
    }
    let made = s.group_names.get_or_insert_with(Vec::new);
    made.retain(|g| g != old);
    if !made.iter().any(|g| g == new) {
        made.push(new.to_owned());
    }
}

/// A group deleted (Delete Group, Meta's delete_group): its chats in none, it no longer made.
pub fn delete_group(s: &mut crate::state::Settings, name: &str) {
    if let Some(picked) = &mut s.sidebar_groups {
        if picked.remove(name) && picked.is_empty() {
            s.sidebar_groups = None;
        }
    }
    for g in s.chat_groups.get_or_insert_with(Default::default).values_mut() {
        if g == name {
            g.clear();
        }
    }
    s.group_names.get_or_insert_with(Vec::new).retain(|g| g != name);
}

/// A chat's new title or a Bot's new name as it's kept: its words one space apart, 80 characters at most; None if
/// it's blank.
pub fn new_name(typed: &str) -> Option<String> {
    Some(typed.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect::<String>()).filter(|n| !n.is_empty())
}

/// Compare before truncating so accepting a long prefilled title cannot shorten it.
pub fn changed_name(original: &str, typed: &str) -> Option<String> {
    if original.split_whitespace().eq(typed.split_whitespace()) {
        return None;
    }
    new_name(typed).filter(|name| name != original)
}

/// Only a row still in the listing can open its menu. An attached chat
/// alone may survive a refresh after its row has gone.
pub fn listed(app: &AppState, item: &HostItem) -> bool {
    app.hosts.remotes.get(&item.host).is_some_and(|r| r.chats.iter().any(|c| c.id == item.id))
}

/// Save the new group and the optional move in the same settings update.
pub fn create_group(settings: &mut Settings, name: String, chat: Option<String>) {
    let made = settings.group_names.get_or_insert_with(Vec::new);
    if !made.contains(&name) {
        made.push(name.clone());
    }
    if let Some(id) = chat {
        settings.chat_groups.get_or_insert_with(Default::default).insert(id, name);
    }
}

/// The chats picked (Ctrl/⌘ or Shift and a click), in order; those cut; the last clicked (a Shift-click's run from it).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Picks {
    pub picked: Vec<HostItem>,
    pub cut: Vec<HostItem>,
    pub anchor: Option<HostItem>,
}

impl Picks {
    pub fn clear(&mut self) -> bool {
        self.anchor = None;
        !std::mem::take(&mut self.picked).is_empty()
    }

    /// The open chat and a multi-selection are independent. Only a
    /// modifier click can establish an anchor for a later range.
    pub fn click(&mut self, item: &HostItem, rows: &[HostItem], toggle: bool, run: bool) -> bool {
        if !toggle && !run {
            return self.clear();
        }
        if item.id.is_empty() {
            return false;
        }
        if run {
            let at = |x: &HostItem| rows.iter().position(|r| r == x);
            if !self.picked.is_empty()
                && let Some(a) = self.anchor.as_ref().and_then(at)
                && let Some(b) = at(item)
            {
                for r in &rows[a.min(b)..=a.max(b)] {
                    if !r.id.is_empty() && !self.picked.contains(r) {
                        self.picked.push(r.clone());
                    }
                }
            } else {
                self.picked = vec![item.clone()];
            }
        } else if self.picked.contains(item) {
            self.picked.retain(|p| p != item);
        } else {
            self.picked.push(item.clone());
        }
        self.anchor = Some(item.clone());
        true
    }

    /// Cut: what's picked waits to be pasted under a Bot.
    pub fn cut(&mut self) {
        self.cut = std::mem::take(&mut self.picked);
        self.anchor = None;
    }

    /// Whether the right-clicked row's menu is the one for several picked.
    pub fn several(&self, item: &HostItem) -> bool {
        self.picked.len() > 1 && self.picked.contains(item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trash_prompt_distinguishes_codex_and_names_the_destination() {
        let mut chat = crate::wire::types::Session {
            title: Some(Some("Release planning".into())),
            model: Some(Some("codex/gpt-5".into())),
            ..Default::default()
        };
        let (heading, body) = TrashDetails::from_session(&chat).prompt("", Some("Studio"));
        assert!(heading.contains("Release planning"));
        assert!(body.contains("Studio"));
        assert!(body.ends_with(&say("trash.codex_copy", &[])));
        chat.bot = Some(Some(crate::wire::types::BotListing {
            name: "Juniper".into(), since: None, picture: None,
        }));
        let (heading, _) = TrashDetails::from_session(&chat).prompt("", None);
        assert!(heading.contains("Juniper") && !heading.contains("Release planning"));
        chat.bot = None;
        chat.model = Some(Some("opus".into()));
        chat.title = None;
        let (heading, body) = TrashDetails::from_session(&chat).prompt("New session", None);
        assert!(heading.contains(&say("trash.this_session", &[])));
        assert!(body.contains(&say("trash.yours", &[])));
        assert!(!body.contains(&say("trash.codex_copy", &[])));
        chat.copies = Some(2.into());
        let (_, body) = TrashDetails::from_session(&chat).prompt("", None);
        assert_eq!(body, say("trash.body_copies", &[("n", 2.into()), ("where", say("trash.yours", &[]).into())]));
        assert!(TrashDetails::default().prompt("Named chat", None).0.contains("Named chat"));
    }

    fn facts() -> RowFacts {
        RowFacts {
            item: HostItem { host: "h".into(), id: "c".into() },
            title: "Chat".into(),
            cwd: None,
            archived: false,
            busy: false,
            alive: true,
            bot: None,
            bot_of: false,
            child_clock: false,
            taken_up: true,
            top: true,
            can: Shared::Write,
            keeps: true,
            starts: true,
            barred: None,
            model_can_be_bot: true,
            ops: None,
        }
    }

    fn actions(sections: &[Vec<Entry>]) -> Vec<Vec<RowAction>> {
        sections
            .iter()
            .map(|s| {
                s.iter()
                    .filter_map(|e| match e {
                        Entry::Item { action, .. } => Some(action.clone()),
                        Entry::Submenu { .. } => Some(RowAction::MoveToGroup("▸".into())),
                        Entry::Group { .. } | Entry::Barred { .. } => None,
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn a_chats_menu_is_pythons_sections() {
        use RowAction::*;
        let sub = || MoveToGroup("▸".into());
        assert_eq!(
            actions(&menu(&facts(), vec![], 0)),
            vec![vec![NewSession, Rename, BotSettings], vec![sub(), Access], vec![Archive, Trash]]
        );
        let busy = RowFacts { busy: true, ..facts() };
        let m = menu(&busy, vec![], 0);
        assert_eq!(actions(&m)[1], vec![sub(), Access, Stop]);
        assert!(m[2].iter().any(|e| matches!(e, Entry::Item { action: Archive, enabled: false, .. })));
        let bot = RowFacts { bot: Some("B".into()), ..facts() };
        assert_eq!(
            actions(&menu(&bot, vec![], 2)),
            vec![vec![Paste], vec![NewSession, BotSettings, sub(), Unbot], vec![Demote, Rotate], vec![sub(), Access], vec![Archive, Trash]]
        );
        let away = RowFacts { alive: false, ..facts() };
        assert_eq!(actions(&menu(&away, vec![], 0)), vec![vec![sub(), Hide]]);
    }

    #[test]
    fn what_a_chat_or_its_host_cant_do_isnt_offered() {
        use RowAction::*;
        let sub = || MoveToGroup("▸".into());
        // (a model that can't be a Bot: no Promote; a nested chat that isn't a Bot's: none either)
        let local = RowFacts { model_can_be_bot: false, ..facts() };
        assert_eq!(actions(&menu(&local, vec![], 0))[0], vec![NewSession, Rename]);
        let nested = RowFacts { top: false, ..facts() };
        assert_eq!(actions(&menu(&nested, vec![], 0))[0], vec![NewSession, Rename]);
        // (a Bot's finished child: Persist; archived: Unarchive)
        let child = RowFacts { child_clock: true, archived: true, ..facts() };
        assert_eq!(actions(&menu(&child, vec![], 0))[2], vec![Persist, Unarchive, Trash]);
        // (a host that doesn't take rotate or nest: no Demote, Rotate or Paste)
        let bot = RowFacts { bot: Some("B".into()), ops: Some(vec!["bot".into()]), ..facts() };
        assert_eq!(
            actions(&menu(&bot, vec![], 3)),
            vec![vec![NewSession, BotSettings, sub(), Unbot], vec![sub(), Access], vec![Archive, Trash]]
        );
        // (a Bot on a host that doesn't take bot: a chat's menu, without Promote)
        let no_bots = RowFacts { bot: Some("B".into()), ops: Some(vec![]), ..facts() };
        assert_eq!(actions(&menu(&no_bots, vec![], 0))[0], vec![NewSession, Rename]);
    }

    #[test]
    fn given_somebody_elses_chat_when_its_menu_opens_then_only_what_i_may_do_is_there() {
        use RowAction::*;
        let sub = || MoveToGroup("▸".into());
        // (shared with me to read, on a host I may start nothing on: nothing)
        let read = RowFacts { can: Shared::Read, keeps: false, starts: false, barred: Some("Host Write is needed on Desk".into()), ..facts() };
        assert!(menu(&read, vec![], 0).is_empty());
        let ask = RowFacts { can: Shared::Ask, starts: true, ..read.clone() };
        assert_eq!(actions(&menu(&ask, vec![], 0)), vec![vec![NewSession]]);
        // (to write: named and stopped, but not shared on, archived or trashed; and to make a Bot of it, why not)
        let write = RowFacts { can: Shared::Write, busy: true, ..ask };
        let why = |entry: &Entry| if let Entry::Barred { label, why } = entry { Some((label.clone(), why.clone())) } else { None };
        let needs = "Host Write is needed on Desk".to_owned();
        assert_eq!(why(&menu(&write, vec![], 0)[0][2]), Some((say("bot_settings.promote", &[]), needs.clone())));
        // (a Bot: talked to, not changed)
        let bot = menu(&RowFacts { bot: Some("Fern".into()), ..write.clone() }, vec![], 0);
        let Entry::Submenu { sections, .. } = &bot[0][2] else { panic!("no Edit") };
        assert_eq!([why(&bot[0][1]), why(&sections[0][0]), why(&sections[0][1])].into_iter().flatten().map(|(_, why)| why).collect::<Vec<_>>(), [needs.as_str(); 3]);
        assert_eq!(actions(&menu(&write, vec![], 0)), vec![vec![NewSession, Rename], vec![sub(), Stop]]);
    }

    #[test]
    fn rename_only_sends_a_changed_nonempty_name() {
        assert_eq!(changed_name("Project", "   "), None);
        assert_eq!(changed_name("A B", " A   B "), None);
        let long = "界".repeat(90);
        assert_eq!(changed_name(&long, &long), None);
        assert_eq!(changed_name(&long, &format!("  {long}  ")), None);
        assert_eq!(changed_name("old", &long), Some("界".repeat(80)));
        assert_eq!(changed_name("old", " New   name "), Some("New name".into()));
    }

    #[test]
    fn removing_the_pressed_row_cancels_both_kinds_of_menu() {
        use RowAction::*;
        let mut app = AppState::default();
        let item = facts().item;
        let other = HostItem { host: item.host.clone(), id: "other".into() };
        let mut remote = crate::hosts::Remote::new(
            0, item.host.clone(), crate::wire::types::Where::default(), crate::hosts::FoundBy::Local,
        );
        remote.chats = [&item, &other].map(|i| crate::wire::types::Session {
            id: i.id.clone(), ..Default::default()
        }).to_vec();
        app.hosts.remotes.insert(item.host.clone(), remote);
        let picks = Picks { picked: vec![item.clone(), other], ..Default::default() };
        assert!(picks.several(&item));
        assert!(listed(&app, &item));
        assert_eq!(actions(&picked_menu(picks.picked.len())), vec![vec![ArchivePicked, TrashPicked, Cut]]);
        app.hosts.remotes.get_mut(&item.host).unwrap().chats.remove(0);
        assert!(!listed(&app, &item));
        assert!(RowFacts::read(&app, &item, 0).is_none());
    }

    #[test]
    fn sidebar_picks_survive_relaunch_and_group_edits_before_hosts_connect() {
        let mut settings: Settings = serde_json::from_str(
            r#"{"sidebar_groups":["","Away","Work","Work"]}"#,
        ).unwrap();
        create_group(&mut settings, "Work".into(), Some("a".into()));
        create_group(&mut settings, "Work".into(), Some("b".into()));
        rename_group(&mut settings, "Work", "Review");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        settings.save(&path).unwrap();
        let mut loaded = Settings::load(&path).unwrap();
        assert_eq!(loaded.sidebar_groups.as_ref().unwrap(), &["".into(), "Away".into(), "Review".into()].into());
        let before = GroupsBefore::of(&loaded, "Review");
        delete_group(&mut loaded, "Review");
        assert_eq!(loaded.sidebar_groups.as_ref().unwrap().len(), 2);
        create_group(&mut loaded, "Other".into(), Some("b".into()));
        before.restore(&mut loaded);
        assert_eq!(loaded.sidebar_groups, settings.sidebar_groups);
        assert_eq!(loaded.chat_groups.as_ref().unwrap()["a"], "Review");
        assert_eq!(loaded.chat_groups.as_ref().unwrap()["b"], "Other");
        loaded.sidebar_groups = Some(["Review".into()].into());
        delete_group(&mut loaded, "Review");
        assert!(loaded.sidebar_groups.is_none());
    }

    #[test]
    fn new_group_joins_existing_names_and_moves_only_the_requested_chat() {
        let mut settings = Settings::default();
        assert_eq!(group_name("  "), None);
        let name = group_name("  Release   team ").unwrap();
        create_group(&mut settings, name.clone(), None);
        create_group(&mut settings, "Other".into(), Some("old".into()));
        create_group(&mut settings, name.clone(), Some("new".into()));
        assert_eq!(settings.group_names.as_ref().unwrap(), &["Release team", "Other"]);
        assert_eq!(settings.chat_groups.as_ref().unwrap()["new"], "Release team");
        assert_eq!(settings.chat_groups.as_ref().unwrap()["old"], "Other");
        rename_group(&mut settings, &name, "Other");
        assert_eq!(settings.group_names.unwrap(), ["Other"]);
        assert_eq!(settings.chat_groups.unwrap()["new"], "Other");
    }

    #[test]
    fn busy_bot_keeps_sections_and_disables_rotation_and_archive() {
        use RowAction::*;
        let bot = RowFacts { busy: true, bot: Some("Build".into()), ..facts() };
        let rows = menu(&bot, vec![], 0);
        let Entry::Submenu { sections, .. } = &rows[0][2] else { panic!("missing Edit") };
        assert_eq!(actions(sections), vec![vec![Rename, BotSettings]]);
        assert_eq!(actions(&rows)[2], vec![MoveToGroup("▸".into()), Access, Stop]);
        for wanted in [Demote, Rotate, Archive] {
            assert!(rows.iter().flatten().any(|e| matches!(e, Entry::Item {
                action, enabled: false, ..
            } if action == &wanted)));
        }
        let child = RowFacts { bot_of: true, top: false, child_clock: true, ..facts() };
        let rows = menu(&child, vec![], 0);
        assert_eq!(actions(&rows)[2], vec![Persist, Archive, Trash]);
        assert!(matches!(&rows[0][2], Entry::Item { action: BotSettings, label, .. }
            if label == &say("bot_settings.promote", &[])));
    }

    #[test]
    fn picking_toggles_runs_and_lets_go() {
        let r = |id: &str| HostItem { host: "h".into(), id: id.into() };
        let rows = [r("a"), r("b"), r("c"), r("d")];
        let mut p = Picks::default();
        assert!(!p.click(&r("a"), &rows, false, false));
        assert_eq!(p.anchor, None);
        p.click(&r("b"), &rows, false, true);
        assert_eq!(p.picked, [r("b")]);
        p.click(&r("d"), &rows, false, true);
        assert_eq!(p.picked, [r("b"), r("c"), r("d")]);
        p.click(&r("c"), &rows, true, false);
        assert_eq!(p.picked, [r("b"), r("d")]);
        assert!(p.clear());
        assert_eq!(p.anchor, None);
        p.click(&r("b"), &[], true, false);
        assert_eq!(p.picked, [r("b")]);
        p.click(&r("b"), &[], true, false);
        p.click(&r("d"), &rows, false, true);
        assert_eq!(p.picked, [r("d")]);
        assert!(p.click(&r("a"), &[], false, false));
        assert!(p.picked.is_empty() && p.anchor.is_none());
        p.click(&r("b"), &[], true, false);
        p.click(&r("d"), &[], true, false);
        assert!(p.several(&r("d")));
        p.cut();
        assert_eq!((p.picked.len(), p.cut.len()), (0, 2));
        assert_eq!(new_name("  a   b "), Some("a b".into()));
        assert_eq!(group_name("   "), None);
    }
}
