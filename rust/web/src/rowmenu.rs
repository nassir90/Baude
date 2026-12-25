//! A chat's row's menu (client_core::row_menu decides what's in it, for any head), and the chats picked with Ctrl/⌘ or
//! Shift: drawn as the page's one menu, what's picked done by the bar.

use client_core::{
    copy::say,
    desktop,
    row_menu::{self, Entry, RowAction, RowFacts},
    state::HostItem,
};
use leptos::prelude::*;

use crate::{
    bar::{Bar, Opened},
    overlay::{Item, Section},
};

/// The menu for the row of item (depth: how far it's nested), as it is now: several picked's, or its own; and what it's
/// called. None once its host doesn't list it.
pub fn of(bar: &Bar, item: &HostItem, depth: usize) -> Option<(String, Vec<Section>)> {
    if bar.picks.with_untracked(|p| p.several(item)) {
        if !bar.shell.network.read(|app| row_menu::listed(app, item)) {
            return None;
        }
        let n = bar.picks.with_untracked(|p| p.picked.len());
        return Some((say("meta_chats.chats", &[("n", (n as i64).into())]), drawn(bar, row_menu::picked_menu(n), None)));
    }
    let (groups, facts) = bar.saved.with_untracked(|settings| {
        bar.shell.network.read(|app| Some((row_menu::groups_menu(app, settings, item), RowFacts::read(app, item, depth)?)))
    })?;
    let cut = bar.picks.with_untracked(|p| p.cut.len());
    Some((facts.bot.clone().unwrap_or_else(|| facts.title.clone()), drawn(bar, row_menu::menu(&facts, groups, cut), Some(&facts))))
}

fn drawn(bar: &Bar, sections: Vec<Vec<Entry>>, facts: Option<&RowFacts>) -> Vec<Section> {
    let item = |entry: Entry| match entry {
        Entry::Item { label, action, enabled } => does(bar, label, action, facts).enabled(enabled),
        Entry::Group { label, action, ticked } => does(bar, label, action, facts).ticked(ticked),
        Entry::Submenu { label, sections } => Item::submenu(label, drawn(bar, sections, facts)),
    };
    sections.into_iter().map(|s| Section::of(s.into_iter().map(item))).collect()
}

fn does(bar: &Bar, label: String, action: RowAction, facts: Option<&RowFacts>) -> Item {
    let (bar, facts) = (bar.clone(), facts.cloned());
    Item::new(label, move || act(&bar, &action, facts.as_ref()))
}

fn act(bar: &Bar, action: &RowAction, facts: Option<&RowFacts>) {
    match action {
        RowAction::ArchivePicked => return bar.archive_picked(),
        RowAction::TrashPicked => return bar.ask_trash_picked(),
        RowAction::Cut => return bar.picks.update(|p| p.cut()),
        _ => {}
    }
    let Some(f) = facts else { return };
    let item = &f.item;
    match action {
        RowAction::NewSession => bar.new_session_for(f),
        RowAction::Rename => bar.rename(f),
        RowAction::BotSettings => bar.opened.set(Some(Opened::Bot(item.clone()))),
        RowAction::Unbot => bar.unbot(item),
        RowAction::Demote => bar.rotate(item, true, false),
        RowAction::Rotate => bar.rotate(item, false, false),
        RowAction::MoveToGroup(group) => bar.move_to_group(vec![item.id.clone()], group),
        RowAction::NewGroup => bar.new_group(Some(item.id.clone())),
        RowAction::Access => {
            let title = f.bot.clone().unwrap_or_else(|| f.title.clone());
            bar.opened.set(Some(Opened::Access(item.clone(), title)));
        }
        RowAction::Stop => bar.stop(item),
        RowAction::Persist => bar.persist(item),
        RowAction::Archive => bar.archive(item, true),
        RowAction::Unarchive => bar.archive(item, false),
        RowAction::Trash => bar.ask_trash(f),
        RowAction::Hide => bar.hide(item),
        RowAction::Paste => bar.paste(f),
        RowAction::ArchivePicked | RowAction::TrashPicked | RowAction::Cut => {}
    }
}

/// A click on a row with Ctrl/⌘ or Shift picks it (true: taken, the chat not opened); a plain one lets what's picked
/// go.
pub fn click(bar: &Bar, item: &HostItem, toggle: bool, run: bool) -> bool {
    let rows: Vec<HostItem> = if run && bar.picks.with_untracked(|p| !p.picked.is_empty()) {
        bar.shell.view.with_untracked(|v| {
            let searching = !v.sidebar_query.trim().is_empty();
            bar.groups.with_untracked(|groups| {
                groups
                    .iter()
                    .filter(|g| g.bots || searching || !v.folded_groups.contains(&g.key))
                    .flat_map(|g| &g.rows)
                    .filter(|r| !r.unsaved && !r.chat.id.is_empty())
                    .map(|r| r.item())
                    .collect()
            })
        })
    } else {
        vec![]
    };
    let mut picks = bar.picks.get_untracked();
    if picks.click(item, &rows, toggle, run) {
        bar.picks.set(picks);
    }
    toggle || run
}

/// F2 on a row: its Rename….
pub fn rename(bar: &Bar, item: &HostItem) {
    let facts = bar.shell.network.read(|app| RowFacts::read(app, item, 0));
    if let Some(facts) = facts.filter(|f| f.alive) {
        bar.rename(&facts);
    }
}

/// A group's menu in the Groups filter: Rename Group…, Delete Group; nothing for one that isn't the settings' own.
pub fn of_group(bar: &Bar, group: &str) -> Vec<Section> {
    if !bar.own_group(group) {
        return vec![];
    }
    let (rename, delete) = (bar.clone(), bar.clone());
    let (g1, g2) = (group.to_owned(), group.to_owned());
    vec![Section::of([
        Item::new(format!("{}…", say("sidebar.rename_group_ellipsis", &[])), move || rename.rename_group(g1.clone())),
        Item::new(say("sidebar.delete_group", &[]), move || delete.delete_group(&g2)),
    ])]
}

/// The groups a drag's let go of over, at the bar's foot: those there are, then none.
pub fn drop_groups(bar: &Bar) -> Vec<(String, String)> {
    let mut groups = bar.saved.with(|s| bar.shell.network.read(|app| row_menu::move_groups(app, s)));
    groups.push(String::new());
    groups.into_iter().map(|g| (desktop::group_label(&g), g)).collect()
}
