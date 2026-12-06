//! Baude's own groups of chats and how the sidebar's list is grouped (GroupByMenu.menu, GroupName.dialog;
//! sessionsidebar.known_groups, make_group, rename_group, delete_group, grouping; sessionlist.chat_group,
//! date_group). A group is a named list of chats, whatever host they're on, kept in settings.json: `chat_groups`
//! (chat id → its group, "" for none), `group_names` (those made, listed even while empty), `sidebar_groups` (those
//! listed; none picked: all, kept across a restart) and `sidebar_group` (Group by: folder, created or updated).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use crate::copy::say;
use crate::state::Settings;
use crate::wire::types::Session;

/// How the sidebar's list is grouped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GroupBy {
    /// By folder: the window's own first, then by latest activity.
    #[default]
    Folder,
    /// By the day each chat was made.
    Created,
    /// By the day each was last used.
    Updated,
}

impl GroupBy {
    pub const ALL: [Self; 3] = [Self::Folder, Self::Created, Self::Updated];

    /// As settings.json keeps it ("date", from before, is Updated).
    pub fn from_settings(settings: &Settings) -> Self {
        match settings.0.get("sidebar_group").and_then(Value::as_str) {
            Some("created") => Self::Created,
            Some("updated" | "date") => Self::Updated,
            _ => Self::Folder,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Created => "created",
            Self::Updated => "updated",
        }
    }

    pub fn label(self) -> String {
        say(
            match self {
                Self::Folder => "common.folder",
                Self::Created => "sidebar.created",
                Self::Updated => "sidebar.updated",
            },
            &[],
        )
    }

    /// The change to settings.json that keeps it.
    pub fn saved(self) -> Map<String, Value> {
        let mut changes = Map::new();
        changes.insert("sidebar_group".into(), json!(self.key()));
        changes
    }
}

/// {chat id: the group it's been put in, "" for none}.
pub fn chat_groups(settings: &Settings) -> BTreeMap<String, String> {
    settings
        .0
        .get("chat_groups")
        .and_then(Value::as_object)
        .map(|found| {
            found
                .iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_default()
}

/// The groups made (New Group…), empty or not.
pub fn made_groups(settings: &Settings) -> Vec<String> {
    settings
        .0
        .get("group_names")
        .and_then(Value::as_array)
        .map(|names| {
            names
                .iter()
                .filter_map(Value::as_str)
                .filter(|n| !n.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// The groups listed (sidebar_groups), or None: all of them (none picked is all, as the Git branch list has it).
pub fn picked(settings: &Settings) -> Option<BTreeSet<String>> {
    settings
        .0
        .get("sidebar_groups")
        .and_then(Value::as_array)
        .filter(|list| !list.is_empty())
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
}

/// The change that keeps the groups picked across a restart (none picked: all).
pub fn picked_saved(picks: &BTreeSet<String>) -> Map<String, Value> {
    let mut changes = Map::new();
    changes.insert(
        "sidebar_groups".into(),
        if picks.is_empty() {
            Value::Null
        } else {
            json!(picks.iter().collect::<Vec<_>>())
        },
    );
    changes
}

/// Claude Desktop's chats' group.
pub fn desktop_group() -> String {
    say("sidebar.desktop_group", &[])
}

/// A chat's group, "" for none: the one it's been put in; else, for a Claude Desktop chat, Desktop; else the one it
/// was started in on its host, unless that's only its host's own (host_group).
pub fn chat_group(
    chat: &Session,
    host_group: Option<&str>,
    assigned: &BTreeMap<String, String>,
) -> String {
    if let Some(put) = assigned.get(&chat.id) {
        return put.clone();
    }
    if chat.desktop == Some(true) {
        return desktop_group();
    }
    match chat.group.as_ref().and_then(Option::as_deref) {
        Some(group) if !group.is_empty() && Some(group) != host_group => group.to_owned(),
        _ => String::new(),
    }
}

/// [(key, label)]: Desktop first while there are Desktop chats, then each group by name (case ignored), then No group
/// (key ""). chats: every chat listed, with its host's own group.
pub fn known_groups<'a>(
    settings: &Settings,
    chats: impl IntoIterator<Item = (&'a Session, Option<&'a str>)>,
) -> Vec<(String, String)> {
    let assigned = chat_groups(settings);
    let mut names: BTreeSet<String> = made_groups(settings).into_iter().collect();
    names.extend(assigned.values().cloned());
    for (chat, host_group) in chats {
        names.insert(chat_group(chat, host_group, &assigned));
    }
    let desktop = desktop_group();
    let mut out = Vec::new();
    if names.contains(&desktop) {
        out.push((desktop.clone(), desktop.clone()));
    }
    let mut rest: Vec<String> = names
        .into_iter()
        .filter(|n| !n.is_empty() && *n != desktop)
        .collect();
    rest.sort_by_key(|n| n.to_lowercase());
    out.extend(rest.into_iter().map(|n| (n.clone(), n)));
    out.push((String::new(), say("sidebar.no_group", &[])));
    out
}

/// What settings.json held of the groups before a change: Undo puts it back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GroupState {
    pub chat_groups: Value,
    pub group_names: Value,
    pub sidebar_groups: Value,
}

impl GroupState {
    pub fn of(settings: &Settings) -> Self {
        let get = |k: &str| settings.0.get(k).cloned().unwrap_or(Value::Null);
        Self {
            chat_groups: get("chat_groups"),
            group_names: get("group_names"),
            sidebar_groups: get("sidebar_groups"),
        }
    }

    /// The change that restores it (Delete Group's Undo).
    pub fn restored(&self) -> Map<String, Value> {
        let mut changes = Map::new();
        changes.insert("chat_groups".into(), self.chat_groups.clone());
        changes.insert("group_names".into(), self.group_names.clone());
        changes.insert("sidebar_groups".into(), self.sidebar_groups.clone());
        changes
    }
}

/// A group's name as it's kept: spaces tidied (runs collapsed, trimmed); None if blank.
pub fn tidy_group(name: &str) -> Option<String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    (!name.is_empty()).then_some(name)
}

fn or_null<T: serde::Serialize>(value: T, empty: bool) -> Value {
    if empty { Value::Null } else { json!(value) }
}

/// New Group…: made, listed in ⋮ → Groups and Move to Group, empty or not.
pub fn make_group(settings: &Settings, name: &str) -> Option<Map<String, Value>> {
    let mut made = made_groups(settings);
    if name.is_empty() || made.iter().any(|n| n == name) {
        return None;
    }
    made.push(name.to_owned());
    let mut changes = Map::new();
    changes.insert("group_names".into(), json!(made));
    Some(changes)
}

/// Move to Group: ids put in group ("" for none).
pub fn move_to_group(settings: &Settings, ids: &[String], group: &str) -> Map<String, Value> {
    let mut assigned = chat_groups(settings);
    for id in ids {
        assigned.insert(id.clone(), group.to_owned());
    }
    let mut changes = Map::new();
    changes.insert("chat_groups".into(), json!(assigned));
    changes
}

/// A group's chats: those put in it, and hosts' sessions started in it and put in none. chats: (chat, its host's own
/// group).
pub fn group_members<'a>(
    group: &str,
    assigned: &BTreeMap<String, String>,
    chats: impl IntoIterator<Item = (&'a Session, Option<&'a str>)>,
) -> Vec<String> {
    let mut ids: Vec<String> = assigned
        .iter()
        .filter(|(_, g)| *g == group)
        .map(|(id, _)| id.clone())
        .collect();
    for (chat, host_group) in chats {
        if !assigned.contains_key(&chat.id) && chat_group(chat, host_group, assigned) == group {
            ids.push(chat.id.clone());
        }
    }
    ids
}

/// Rename Group…: its chats moved to new (made in its place, picked in its place); to one there already, they join it.
pub fn rename_group(
    settings: &Settings,
    old: &str,
    new: &str,
    members: &[String],
) -> Option<Map<String, Value>> {
    if old.is_empty() || new.is_empty() || old == new {
        return None;
    }
    let mut assigned = chat_groups(settings);
    for id in members {
        assigned.insert(id.clone(), new.to_owned());
    }
    let mut made: Vec<String> = Vec::new();
    for name in made_groups(settings) {
        let name = if name == old { new.to_owned() } else { name };
        if !made.contains(&name) {
            made.push(name);
        }
    }
    let mut changes = Map::new();
    changes.insert(
        "chat_groups".into(),
        or_null(&assigned, assigned.is_empty()),
    );
    changes.insert("group_names".into(), or_null(&made, made.is_empty()));
    if let Some(mut picks) = picked(settings).filter(|p| p.contains(old)) {
        picks.remove(old);
        picks.insert(new.to_owned());
        changes.extend(picked_saved(&picks));
    }
    Some(changes)
}

/// Delete Group: its chats in none, it neither made nor picked (Undo: GroupState::restored).
pub fn delete_group(
    settings: &Settings,
    name: &str,
    members: &[String],
) -> Option<Map<String, Value>> {
    if name.is_empty() {
        return None;
    }
    let mut assigned = chat_groups(settings);
    for id in members {
        assigned.insert(id.clone(), String::new());
    }
    let made: Vec<String> = made_groups(settings)
        .into_iter()
        .filter(|n| n != name)
        .collect();
    let mut changes = Map::new();
    changes.insert(
        "chat_groups".into(),
        or_null(&assigned, assigned.is_empty()),
    );
    changes.insert("group_names".into(), or_null(&made, made.is_empty()));
    if let Some(mut picks) = picked(settings).filter(|p| p.contains(name)) {
        picks.remove(name);
        changes.extend(picked_saved(&picks));
    }
    Some(changes)
}

/// The open chat's group is listed (an unsaved open chat is listed only if its group is: #870).
pub fn listed(picks: Option<&BTreeSet<String>>, group: &str) -> bool {
    picks.is_none_or(|p| p.contains(group))
}

/// A new chat's group picked too if it isn't (no group, say), so the chat's listed (SidebarMenu.put_in).
pub fn put_in(picks: &mut BTreeSet<String>, group: &str) -> bool {
    !picks.is_empty() && picks.insert(group.to_owned())
}

/// (key, label) of a day, in local time, as Claude Desktop's sidebar has them: "Today", "Yesterday", each of the 5
/// days before ("Oct 20"), else "Older" (sessionlist.date_group).
pub fn date_group(at: f64, now: f64) -> (String, String) {
    use jiff::{Timestamp, tz::TimeZone};
    let tz = TimeZone::system();
    let day = |t: f64| {
        Timestamp::from_millisecond((t * 1000.0) as i64)
            .unwrap_or(Timestamp::UNIX_EPOCH)
            .to_zoned(tz.clone())
            .date()
    };
    let (then, today) = (day(at), day(now));
    let ago = (today - then).get_days();
    match ago {
        i32::MIN..=0 => ("date:0".into(), say("sidebar.today", &[])),
        1 => ("date:1".into(), say("sidebar.yesterday", &[])),
        2..=6 => (format!("date:{ago}"), then.strftime("%b %-d").to_string()),
        _ => ("date:older".into(), say("sidebar.older", &[])),
    }
}

/// The sidebar's groups regrouped by day (Created: the day the top chat of each tree was made, newest made first;
/// Updated: the day any chat of a tree was last used), Bots kept first and Archived last; Folder leaves them as they are.
pub fn regroup(
    groups: Vec<crate::desktop::SidebarGroup>,
    by: GroupBy,
    now: f64,
) -> Vec<crate::desktop::SidebarGroup> {
    use crate::desktop::{SidebarGroup, last_used};
    if by == GroupBy::Folder {
        return groups;
    }
    let (mut first, mut last, mut trees) = (Vec::new(), Vec::new(), Vec::new());
    for group in groups {
        match group.key.as_str() {
            "bots" => first.push(group),
            "archived" => last.push(group),
            _ => {
                for row in group.rows {
                    if row.depth == 0 || trees.is_empty() {
                        trees.push(Vec::new());
                    }
                    if let Some(tree) = trees.last_mut() {
                        tree.push(row);
                    }
                }
            }
        }
    }
    let when = |tree: &Vec<crate::desktop::SidebarRow>| -> f64 {
        match by {
            GroupBy::Created => {
                let top = &tree[0].chat;
                top.created
                    .as_ref()
                    .and_then(Option::as_ref)
                    .and_then(serde_json::Number::as_f64)
                    .unwrap_or_else(|| last_used(top))
            }
            _ => tree
                .iter()
                .map(|row| last_used(&row.chat))
                .fold(0.0, f64::max),
        }
    };
    let mut timed: Vec<(f64, Vec<crate::desktop::SidebarRow>)> =
        trees.into_iter().map(|t| (when(&t), t)).collect();
    timed.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut days: Vec<SidebarGroup> = Vec::new();
    for (at, tree) in timed {
        let (key, title) = date_group(at, now);
        match days.iter_mut().find(|g| g.key == key) {
            Some(group) => group.rows.extend(tree),
            None => days.push(SidebarGroup {
                key,
                tooltip: title.clone(),
                title,
                rows: tree,
                bots: false,
                current: false,
                start_in: None,
            }),
        }
    }
    first.into_iter().chain(days).chain(last).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(value: Value) -> Settings {
        Settings(value.as_object().cloned().unwrap_or_default())
    }

    fn chat(id: &str, group: Option<&str>, desktop: bool) -> Session {
        serde_json::from_value(json!({"id": id, "group": group, "desktop": desktop})).unwrap()
    }

    #[test]
    fn group_by_is_remembered_folder_by_default() {
        assert_eq!(
            GroupBy::from_settings(&settings(json!({}))),
            GroupBy::Folder
        );
        assert_eq!(
            GroupBy::from_settings(&settings(json!({"sidebar_group": "date"}))),
            GroupBy::Updated
        );
    }

    #[test]
    fn known_groups_desktop_first_no_group_last() {
        let s = settings(json!({"group_names": ["zeta", "Alpha"], "chat_groups": {"a": "mid"}}));
        let chats = [
            chat("a", None, false),
            chat("d", None, true),
            chat("h", Some("Work"), false),
        ];
        let known = known_groups(&s, chats.iter().map(|c| (c, Some("own"))));
        let names: Vec<_> = known.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(names, ["Desktop", "Alpha", "mid", "Work", "zeta", ""]);
        assert_eq!(known.last().unwrap().1, "No group");
        assert_eq!(
            chat_group(
                &chat("x", Some("own"), false),
                Some("own"),
                &BTreeMap::new()
            ),
            ""
        );
    }

    #[test]
    fn rename_and_delete_move_members() {
        let s = settings(
            json!({"group_names": ["old"], "chat_groups": {"a": "old"}, "sidebar_groups": ["old"]}),
        );
        let members = group_members("old", &chat_groups(&s), std::iter::empty());
        let renamed = rename_group(&s, "old", "new", &members).unwrap();
        assert_eq!(renamed["chat_groups"], json!({"a": "new"}));
        assert_eq!(renamed["group_names"], json!(["new"]));
        assert_eq!(renamed["sidebar_groups"], json!(["new"]));
        let deleted = delete_group(&s, "old", &members).unwrap();
        assert_eq!(deleted["chat_groups"], json!({"a": ""}));
        assert_eq!(deleted["group_names"], Value::Null);
        let undo = GroupState::of(&s).restored();
        assert_eq!(undo["group_names"], json!(["old"]));
        assert!(make_group(&s, "old").is_none());
        assert_eq!(tidy_group("  a   b "), Some("a b".into()));
        assert_eq!(tidy_group("   "), None);
    }

    #[test]
    fn days() {
        let now = 1_700_000_000.0;
        assert_eq!(date_group(now, now).1, "Today");
        assert_eq!(date_group(now - 86_400.0, now).1, "Yesterday");
        assert_eq!(date_group(now - 30.0 * 86_400.0, now).1, "Older");
        assert!(date_group(now - 3.0 * 86_400.0, now).0.starts_with("date:"));
    }
}
