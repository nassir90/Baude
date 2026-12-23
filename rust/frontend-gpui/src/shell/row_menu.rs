//! A chat's row's right-click menu and the chats picked with Ctrl/⌘ or Shift (client_core::row_menu decides what's in
//! it, for any head): drawn as gpui-kit's popup menu, its sections a rule apart, Move to Group and Edit as submenus;
//! what's picked done here, on the chat's host, a refusal said in the status line.

use client_core::{
    copy::say,
    row_menu::{self, Entry, RowAction, RowFacts},
    state::HostItem,
};
use gpui::{AnyElement, App, Context, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled, Window, div, px};
use gpui_kit::ActiveTheme;
use gpui_kit::menu::{PopupMenu, PopupMenuItem};

use super::{Shell, area::{Overlay, ToastAction}};

/// The menu's entries put into gpui-kit's popup menu: sections a rule apart, submenus as submenus, each item's action
/// done on the row's chat (or the chats picked).
pub(super) fn fill(
    mut menu: PopupMenu,
    sections: Vec<Vec<Entry>>,
    shell: &gpui::WeakEntity<Shell>,
    facts: Option<RowFacts>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    for (n, section) in sections.into_iter().enumerate() {
        if n > 0 {
            menu = menu.separator();
        }
        for entry in section {
            menu = match entry {
                Entry::Item { label, action, enabled } => {
                    let (s, f) = (shell.clone(), facts.clone());
                    menu.item(PopupMenuItem::new(label).disabled(!enabled).on_click(move |_, window, cx| {
                        act(&s, f.clone(), action.clone(), window, cx);
                    }))
                }
                Entry::Group { label, action, ticked } => {
                    let (s, f) = (shell.clone(), facts.clone());
                    menu.item(PopupMenuItem::new(label).checked(ticked).on_click(move |_, window, cx| {
                        act(&s, f.clone(), action.clone(), window, cx);
                    }))
                }
                Entry::Submenu { label, sections } => {
                    let (s, f) = (shell.clone(), facts.clone());
                    menu.submenu(label, window, cx, move |sub, window, cx| {
                        fill(sub, sections.clone(), &s, f.clone(), window, cx)
                    })
                }
            };
        }
    }
    menu
}

/// The menu for the row of item (depth: how far it's nested), as it is now: several picked's, or its own.
pub(super) fn sections(shell: &Shell, item: &HostItem, depth: usize) -> (Vec<Vec<Entry>>, Option<RowFacts>) {
    if shell.picks.several(item) {
        return (row_menu::picked_menu(shell.picks.picked.len()), None);
    }
    let settings = &shell.area.settings;
    let read = shell.network.read(|app| {
        let facts = RowFacts::read(app, item, depth)?;
        Some((row_menu::groups_menu(app, settings, item), facts))
    });
    match read {
        Some((groups, facts)) => (row_menu::menu(&facts, groups, shell.picks.cut.len()), Some(facts)),
        None => (Vec::new(), None),
    }
}

fn act(shell: &gpui::WeakEntity<Shell>, facts: Option<RowFacts>, action: RowAction, window: &mut Window, cx: &mut App) {
    let _ = shell.update(cx, |this, cx| this.row_act(facts, action, window, cx));
}

impl Shell {
    /// An item of a row's menu picked.
    fn row_act(&mut self, facts: Option<RowFacts>, action: RowAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            RowAction::ArchivePicked => return self.archive_picked(cx),
            RowAction::TrashPicked => return self.ask_trash_picked(cx),
            RowAction::Cut => {
                self.picks.cut();
                return cx.notify();
            }
            _ => {}
        }
        let Some(f) = facts else { return };
        let item = f.item.clone();
        match action {
            RowAction::NewSession => {
                if let Some(saved) = self.child_drafts.resume(&item).cloned() {
                    let chat = saved.chat.clone();
                    let listed = self.network.read(|app| app.hosts.remotes.get(&chat.host)
                        .and_then(|r| r.chats.iter().find(|c| c.id == chat.id))
                        .map(|c| c.draft == Some(true)));
                    if listed == Some(false) {
                        self.child_drafts.sent(&chat);
                    } else if listed == Some(true) || self.view.selected_chat.as_ref() == Some(&chat) {
                        self.pending_parent = Some(item);
                        self.pending_chat = Some(chat.clone());
                        return self.open_chat(chat, window, cx);
                    } else {
                        return self.replace_child(item, saved, chat.host, cx);
                    }
                }
                // (in its folder on its host; one here only if the folder's still there)
                let mine = self.frame.local.as_deref() == Some(item.host.as_str());
                let folder = f.cwd.clone().filter(|d| !mine || std::path::Path::new(d).is_dir());
                self.new_host = Some(item.host.clone());
                self.new_child = self.network.read(|app| client_core::chat::ChildOf::of(app, &item));
                // (its grey row under item till it's sent: Shell::refresh)
                self.new_parent = Some(item.clone());
                self.start(folder, None, cx);
                self.refresh(cx);
            }
            RowAction::Rename => {
                let now = f.bot.clone().unwrap_or_else(|| f.title.clone());
                let entry = self.rename_entry("", &now, window, cx);
                self.area.overlays.push(Overlay::RowRename { item, bot: f.bot.is_some(), name: entry });
                cx.notify();
            }
            RowAction::BotSettings => self.open_bot_settings(&item.host, &item.id, window, cx),
            RowAction::Unbot => self.host_does(item, "bot", cx, |c, id| async move { c.set_bot(&id, None).await }),
            RowAction::Demote => self.rotate(item, true, false, cx),
            RowAction::Rotate => self.rotate(item, false, false, cx),
            RowAction::MoveToGroup(group) => self.move_to_group(std::slice::from_ref(&item.id), &group),
            RowAction::NewGroup => self.ask_new_group(Some(item.id.clone()), window, cx),
            RowAction::Access => {
                let title = f.bot.clone().unwrap_or_else(|| f.title.clone());
                self.open_chat_access(&item.host, &item.id, &title, window, cx);
            }
            RowAction::Stop => self.host_does(item, "stop", cx, |c, id| async move { c.stop_chat(&id).await }),
            RowAction::Persist => self.host_does(item, "persist", cx, |c, id| async move { c.persist_chat(&id).await }),
            RowAction::Archive => self.host_does(item, "archive", cx, |c, id| async move { c.archive_chat(&id, true).await }),
            RowAction::Unarchive => {
                self.host_does(item, "unarchive", cx, |c, id| async move { c.archive_chat(&id, false).await })
            }
            RowAction::Trash => self.ask_trash(item, &f.title, cx),
            RowAction::Hide => self.hide_chat(&item, cx),
            RowAction::Paste => self.paste_cut(&f, cx),
            RowAction::ArchivePicked | RowAction::TrashPicked | RowAction::Cut => {}
        }
    }

    /// An op on a chat by its host; a refusal said in the status line with Python's words.
    pub(super) fn host_does<F, Fut, T>(&mut self, item: HostItem, op: &'static str, cx: &mut Context<Self>, run: F)
    where
        F: FnOnce(client_core::connection::Client, String) -> Fut,
        Fut: std::future::Future<Output = Result<T, client_core::connection::Error>> + Send + 'static,
        T: Send + 'static,
    {
        let Some(client) = self.network.client(&item.host) else { return };
        let host = self.host_label(&item.host);
        let task = self.runtime.spawn(run(client, item.id.clone()));
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |this, cx| {
                let why = match result {
                    Ok(Ok(_)) => None,
                    Ok(Err(e)) => Some(e.to_string()),
                    Err(e) => Some(e.to_string()),
                };
                if let Some(why) = why {
                    this.failure = Some(say(
                        "trash.host_refused",
                        &[("op", op.into()), ("host", host.as_str().into()), ("why", why.as_str().into())],
                    ));
                }
                this.refresh(cx);
            });
        })
        .detach();
    }

    fn host_label(&self, key: &str) -> String {
        self.network
            .read(|app| app.hosts.remotes.get(key).and_then(|r| r.label().map(str::to_owned)))
            .unwrap_or_else(|| key.to_owned())
    }

    /// Rotate, or Demote: asked of the host; one it refuses as its Bot's still running something in the background,
    /// asked again with Rotate Anyway, saying what.
    pub(super) fn rotate(&mut self, item: HostItem, demote: bool, anyway: bool, cx: &mut Context<Self>) {
        let Some(client) = self.network.client(&item.host) else { return };
        let (id, host) = (item.id.clone(), self.host_label(&item.host));
        let task = self.runtime.spawn(async move { client.rotate_bot(&id, demote, anyway).await });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |this, cx| {
                match result {
                    Ok(Err(e)) if e.code() == Some(&client_core::wire::types::ErrorCode::BackgroundRunning) && !anyway => {
                        let what = e.detail().unwrap_or_default().to_owned();
                        this.area.overlays.push(Overlay::Alert {
                            id: "rotate-anyway",
                            heading: say("sidebar.rotate_anyway_heading", &[]),
                            body: Some(say("sidebar.rotate_anyway_body", &[("what", what.as_str().into())])),
                            choices: vec![
                                super::area::Choice::plain("cancel", say("common.cancel", &[])),
                                super::area::Choice::destructive("go", say("sidebar.rotate_anyway", &[])),
                            ],
                            action: super::area::AlertAction::RotateAnyway { item, demote, asked: Default::default() },
                        });
                    }
                    Ok(Err(e)) => {
                        this.failure = Some(say(
                            "trash.host_refused",
                            &[("op", "rotate".into()), ("host", host.as_str().into()), ("why", e.to_string().as_str().into())],
                        ))
                    }
                    Err(e) => this.failure = Some(e.to_string()),
                    Ok(Ok(())) => {}
                }
                this.refresh(cx);
            });
        })
        .detach();
    }

    /// Chats put in a group ("" for none): settings.json's chat_groups, which every window follows.
    fn move_to_group(&mut self, ids: &[String], group: &str) {
        if let Some(file) = &self.area.file {
            let _ = file.update(|s| {
                let groups = s.chat_groups.get_or_insert_with(Default::default);
                for id in ids {
                    groups.insert(id.clone(), group.to_owned());
                }
            });
        }
    }

    /// A group right-clicked in the Groups filter: its menu, if it's one the settings hold (made, or a chat's; not a
    /// host's own, as Claude Desktop's).
    pub(super) fn group_menu_at(&mut self, group: String, at: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        let s = &self.area.settings;
        let ours = s.group_names.as_ref().is_some_and(|g| g.contains(&group))
            || s.chat_groups.as_ref().is_some_and(|g| g.values().any(|v| *v == group));
        // (Desktop's is Claude Desktop's chats' own: never renamed or deleted)
        if ours && !group.is_empty() && group != say("sidebar.desktop_group", &[]) {
            self.group_menu = Some((group, at));
            cx.notify();
        }
    }

    /// The group menu: Rename Group…, Delete Group (taken on the press: the Groups list round it shuts on it).
    pub(super) fn group_menu_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (group, at) = self.group_menu.clone()?;
        let theme = cx.theme().clone();
        let item = |id: &'static str, label: String| {
            div().id(id).px(px(10.)).py(px(5.)).rounded(px(6.)).cursor_pointer().hover(|s| s.bg(theme.foreground.opacity(0.08))).child(label)
        };
        let (g1, g2) = (group.clone(), group);
        Some(
            gpui::deferred(
                gpui::anchored().position(at).snap_to_window_with_margin(px(8.)).child(
                    div()
                        .min_w(px(180.))
                        .p(px(4.))
                        .rounded(px(8.))
                        .bg(theme.popover)
                        .text_color(theme.popover_foreground)
                        .shadow_md()
                        .occlude()
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                            this.group_menu = None;
                            cx.notify();
                        }))
                        .child(item("group-rename", format!("{}…", say("sidebar.rename_group_ellipsis", &[]))).on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                this.group_menu = None;
                                this.menu = None;
                                let entry = this.rename_entry(&say("new_session.new_group", &[]), &g1, window, cx);
                                this.area.overlays.push(Overlay::RenameGroup { old: g1.clone(), name: entry });
                                cx.notify();
                            }),
                        ))
                        .child(item("group-delete", say("sidebar.delete_group", &[])).text_color(theme.danger).on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.group_menu = None;
                                this.delete_group(&g2, cx);
                            }),
                        )),
                ),
            )
            .with_priority(4)
            .into_any_element(),
        )
    }

    /// Rename Group…'s answer: the group's chats in the new name (blank, or the same, does nothing); the Groups filter
    /// picking it still.
    pub(super) fn rename_group(&mut self, old: &str, typed: &str, cx: &mut Context<Self>) {
        let Some(new) = row_menu::group_name(typed).filter(|n| n != old) else { return };
        if let Some(file) = &self.area.file {
            let _ = file.update(|s| row_menu::rename_group(s, old, &new));
        }
        if self.view.sidebar_groups.remove(old) {
            self.view.sidebar_groups.insert(new);
        }
        self.refresh(cx);
    }

    /// Delete Group: its chats in none, said with Undo (sessionsidebar.delete_group_with_undo).
    pub(super) fn delete_group(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(file) = &self.area.file else { return };
        let mut before = None;
        let _ = file.update(|s| {
            before = Some(row_menu::GroupsBefore::of(s, name));
            row_menu::delete_group(s, name);
        });
        let picked = self.view.sidebar_groups.remove(name);
        if let Some(before) = before {
            self.toast_with(
                say("sidebar.group_deleted", &[("name", name.into())]),
                Some((say("common.undo", &[]), ToastAction::RestoreGroups(before, picked, Default::default()))),
                5,
                cx,
            );
        }
        self.refresh(cx);
    }

    /// New Group…: its name asked for, the chat given (a row's) moved to it once it's made; none (the Groups menu's).
    pub(super) fn ask_new_group(&mut self, chat: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let entry = self.input(&say("new_session.new_group", &[]), "", window, cx);
        entry.update(cx, |s, cx| s.focus(window, cx));
        self.area.overlays.push(Overlay::NewGroup { chat, name: entry });
        cx.notify();
    }

    /// New Group…'s answer: a group made (blank does nothing), the chat put in it if one's given.
    pub(super) fn new_group(&mut self, chat: Option<String>, typed: &str) {
        let Some(name) = row_menu::group_name(typed) else { return };
        if let Some(file) = &self.area.file {
            let _ = file.update(|s| {
                let made = s.group_names.get_or_insert_with(Vec::new);
                if !made.contains(&name) {
                    made.push(name.clone());
                }
            });
        }
        if let Some(id) = chat {
            self.move_to_group(&[id], &name);
        }
    }

    /// Rename…'s answer: a chat's title or a Bot's name (its picture left as it is); blank does nothing.
    pub(super) fn rename_row(&mut self, item: HostItem, bot: bool, typed: &str, cx: &mut Context<Self>) {
        let Some(name) = row_menu::new_name(typed) else { return };
        if bot {
            let fields = client_core::wire::types::BotFields { name, ..Default::default() };
            self.host_does(item, "bot", cx, move |c, id| async move { c.set_bot(&id, Some(fields)).await });
        } else {
            self.host_does(item, "rename", cx, move |c, id| async move { c.rename_chat(&id, &name).await });
        }
    }

    /// Move to Trash…: asked first, saying whose trash.
    pub(super) fn ask_trash(&mut self, item: HostItem, title: &str, cx: &mut Context<Self>) {
        let mine = self.frame.local.as_deref() == Some(item.host.as_str());
        let place = if mine {
            say("trash.yours", &[])
        } else {
            say("trash.on_host", &[("host", self.host_label(&item.host).as_str().into())])
        };
        let title = if title.is_empty() { say("trash.this_session", &[]) } else { title.to_owned() };
        self.area.overlays.push(Overlay::Alert {
            id: "row-trash",
            heading: say("trash.heading", &[("title", title.as_str().into())]),
            body: Some(say("trash.body", &[("where", place.as_str().into())])),
            choices: vec![
                super::area::Choice::plain("cancel", say("common.cancel", &[])),
                super::area::Choice::destructive("trash", say("trash.move", &[])),
            ],
            action: super::area::AlertAction::Trash { items: vec![item] },
        });
        cx.notify();
    }

    /// Delete, on a chat whose host isn't there: taken off the list till its host's back (Python's hide_remote).
    fn hide_chat(&mut self, item: &HostItem, cx: &mut Context<Self>) {
        let updated = self.network.read(|app| {
            app.hosts.remotes.get(&item.host)?.chats.iter().find(|c| c.id == item.id)?.updated.clone().flatten()
        });
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
        let hidden = client_core::state::HiddenChat { updated: updated.and_then(|n| n.as_f64()), dead: Some(true), at: Some(at) };
        if let Some(file) = &self.area.file {
            let _ = file.update(|s| {
                s.hidden_remote.get_or_insert_with(Default::default).insert(item.id.clone(), hidden);
            });
        }
        // (the open chat taken off the list: a new one in its place, as Python's)
        if self.view.selected_chat.as_ref() == Some(item) {
            let cwd = self.cwd.clone();
            self.start(cwd, None, cx);
        }
        cx.notify();
    }

    /// Archive N Chats: every one picked archived, but those at a turn or whose host isn't there (left picked, said).
    fn archive_picked(&mut self, cx: &mut Context<Self>) {
        let picked = std::mem::take(&mut self.picks.picked);
        let mut left = Vec::new();
        for item in picked {
            match self.network.read(|app| RowFacts::read(app, &item, 0)) {
                Some(f) if f.alive && !f.busy => {
                    self.host_does(item, "archive", cx, |c, id| async move { c.archive_chat(&id, true).await })
                }
                // (gone from its host's list since: let go of)
                None => {}
                Some(_) => left.push(item),
            }
        }
        if !left.is_empty() {
            self.failure = Some(say("sidebar.bulk_left", &[("n", (left.len() as i64).into())]));
        }
        self.picks.picked = left;
        cx.notify();
    }

    /// Move N Chats to Trash…: asked once, every one picked whose host is there trashed.
    fn ask_trash_picked(&mut self, cx: &mut Context<Self>) {
        let there: Vec<HostItem> = self
            .picks
            .picked
            .iter()
            .filter(|i| self.network.read(|app| RowFacts::read(app, i, 0)).is_some_and(|f| f.alive))
            .cloned()
            .collect();
        if there.is_empty() {
            return;
        }
        self.area.overlays.push(Overlay::Alert {
            id: "row-trash-picked",
            heading: say("sidebar.trash_n_heading", &[("n", (there.len() as i64).into())]),
            body: Some(say("sidebar.trash_n_body", &[])),
            choices: vec![
                super::area::Choice::plain("cancel", say("common.cancel", &[])),
                super::area::Choice::destructive("trash", say("trash.move", &[])),
            ],
            action: super::area::AlertAction::Trash { items: there },
        });
        cx.notify();
    }

    /// Trash's answer: each chat moved to its host's trash, what was picked let go of.
    pub(super) fn trash(&mut self, items: Vec<HostItem>, cx: &mut Context<Self>) {
        self.picks.clear();
        for item in items {
            self.host_does(item, "delete", cx, |c, id| async move { c.trash_chat(&id).await });
        }
    }

    /// Paste N Chats Here: the chats cut, put under this Bot (its host's nest): those on its host; the rest said, left
    /// cut.
    fn paste_cut(&mut self, bot: &RowFacts, cx: &mut Context<Self>) {
        let cut = std::mem::take(&mut self.picks.cut);
        let (here, away): (Vec<_>, Vec<_>) = cut.into_iter().partition(|i| i.host == bot.item.host);
        for item in here {
            let under = bot.item.id.clone();
            self.host_does(item, "nest", cx, move |c, id| async move { c.nest_chat(&id, &under).await });
        }
        if !away.is_empty() {
            self.failure = Some(say(
                "sidebar.paste_other_host",
                &[
                    ("n", (away.len() as i64).into()),
                    ("bot", bot.bot.clone().unwrap_or_else(|| say("sidebar.bot", &[])).as_str().into()),
                ],
            ));
        }
        self.picks.cut = away;
        cx.notify();
    }

    /// A click on a row with Ctrl/⌘ or Shift: picked (true: taken, the chat not opened); a plain one lets what's picked
    /// go (and opens the chat as ever).
    pub(super) fn pick_click(&mut self, item: &HostItem, toggle: bool, run: bool, cx: &mut Context<Self>) -> bool {
        // A toggle never needs to enumerate or clone the sidebar.
        let mut rows = Vec::new();
        if run && !self.picks.picked.is_empty() {
            let searching = !self.view.sidebar_query.trim().is_empty();
            rows.extend(self.frame.groups.iter()
                .filter(|g| g.bots || searching || !self.view.folded_groups.contains(&g.key))
                .flat_map(|g| &g.rows)
                .filter(|r| !r.unsaved && !r.chat.id.is_empty())
                .map(|r| r.item()));
        }
        let changed = self.picks.click(item, &rows, toggle, run);
        if changed {
            cx.notify();
        }
        toggle || run
    }
}


thread_local! {
    /// Where each chat's row was drawn last (window coordinates), by its chat: where the row-menu scene opens its menu.
    static ROWS: std::cell::RefCell<std::collections::HashMap<HostItem, gpui::Bounds<gpui::Pixels>>> = std::cell::RefCell::default();
}

/// A row's place kept as it's drawn (the row-menu scene opens its menu there).
pub(super) fn place(item: HostItem) -> impl gpui::IntoElement {
    use gpui::Styled;
    gpui::canvas(
        move |bounds, _, _| {
            ROWS.with_borrow_mut(|rows| {
                rows.insert(item.clone(), bounds);
            })
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
}

impl Shell {
    /// The row of item's menu opened at position (where it was right-clicked), as it is now.
    pub(super) fn open_row_menu(
        &mut self,
        item: HostItem,
        depth: usize,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (sections, facts) = sections(self, &item, depth);
        if sections.is_empty() {
            return;
        }
        let weak = cx.entity().downgrade();
        // (the focus given back where it was as the menu goes)
        let before = window.focused(cx);
        // (as wide as GTK's popover menu at its narrowest)
        let menu = PopupMenu::build(window, cx, move |menu, window, cx| {
            let menu = match before {
                Some(f) => menu.action_context(f),
                None => menu,
            };
            fill(menu.min_w(gpui::px(160.)), sections, &weak, facts, window, cx)
        });
        self.show_popup(menu, position, window, cx);
    }

    pub(super) fn show_popup(&mut self, menu: gpui::Entity<PopupMenu>, position: gpui::Point<gpui::Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        gpui::Focusable::focus_handle(menu.read(cx), cx).focus(window, cx);
        let closed = cx.subscribe(&menu, |this, _, _: &gpui::DismissEvent, cx| {
            this.row_menu_open = None;
            cx.notify();
        });
        self.row_menu_open = Some((menu, position, closed));
        cx.notify();
    }

    /// Snapshot a real modifier selection and a drag, without dropping or
    /// writing any group changes. The session fixture has one top-level Bot.
    #[cfg(feature = "snapshot")]
    pub(super) fn sidebar_pick_scene(&mut self, drag: bool, _window: &mut Window, cx: &mut Context<Self>) {

        self.area.settings.group_names = Some(vec!["Review".into()]);
        let rows = self.frame.groups.iter().flat_map(|g| &g.rows);
        let Some(bot) = rows.clone().find(|r| r.bot_row()).map(|r| r.item()) else { return };
        let chosen: Vec<_> = rows.filter(|r| !r.bot_row() && !r.unsaved)
            .map(|r| r.item()).filter(|r| Some(r) != self.view.selected_chat.as_ref()).take(2).collect();
        for row in &chosen {
            self.pick_click(row, true, false, cx);
        }
        let Some(first) = chosen.into_iter().next().filter(|_| drag) else { return };
        SNAPSHOT_DRAG.set(Some((first, bot)));
    }

    /// The row-menu scene: the open chat's row's menu (the nth row's), opened once the row's been drawn.
    pub(super) fn scene_row_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(nth) = self.scene_row_menu else { return };
        let rows: Vec<(HostItem, usize)> =
            self.frame.groups.iter().flat_map(|g| g.rows.iter().map(|r| (r.item(), r.depth))).filter(|(i, _)| !i.id.is_empty()).collect();
        let pick = if nth == usize::MAX {
            self.view.selected_chat.as_ref().and_then(|s| rows.iter().find(|(i, _)| i == s))
        } else {
            rows.get(nth)
        };
        let Some((item, depth)) = pick.cloned() else { return };
        let Some(bounds) = ROWS.with_borrow(|r| r.get(&item).copied()) else { return };
        self.scene_row_menu = None;
        let at = gpui::point(bounds.origin.x + gpui::px(40.), bounds.origin.y + bounds.size.height / 2.);
        self.open_row_menu(item, depth, at, window, cx);
    }

    /// The open row menu, over the window: a click off it closes it.
    pub(super) fn row_menu_view(&self, _cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        use gpui::{InteractiveElement, IntoElement, ParentElement, Styled};
        let (menu, position, _) = self.row_menu_open.as_ref()?;
        Some(
            gpui::deferred(
                gpui::anchored().child(
                    gpui::div()
                        .size_full()
                        .w(gpui::px(100_000.))
                        .h(gpui::px(100_000.))
                        // (a click off the menu: the menu dismisses itself; one on its submenus, greyed items or padding
                        // leaves it open)
                        .occlude()
                        .child(
                            gpui::anchored()
                                .position(*position)
                                .snap_to_window_with_margin(gpui::px(8.))
                                .child(menu.clone()),
                        ),
                ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}

#[derive(Default)]
pub(super) struct FolderChecks {
    checked: std::collections::BTreeMap<String, (bool, std::time::Instant)>,
    pending: bool,
}

impl FolderChecks {
    pub(super) fn exists(&self, path: &str) -> bool {
        self.checked.get(path).is_some_and(|(exists, _)| *exists)
    }
}

#[derive(Clone)]
pub(super) struct ChatDrag {
    pub item: HostItem,
    pub title: String,
    pub picked: std::rc::Rc<Vec<HostItem>>,
}

impl ChatDrag {
    fn items(&self) -> &[HostItem] {
        if self.picked.contains(&self.item) { &self.picked } else { std::slice::from_ref(&self.item) }
    }

    pub(super) fn label(&self) -> String {
        match self.items().len() {
            1 => self.title.clone(),
            n => say("meta_chats.chats", &[("n", (n as i64).into())]),
        }
    }

    pub(super) fn can_nest(&self, target: &HostItem, parents: &[HostItem]) -> bool {
        !target.id.is_empty() && self.items().iter().all(|i| {
            !i.id.is_empty() && i.host == target.host && i != target && !parents.contains(i)
        })
    }
}

// AppKit's Ctrl-left is translated by GPUI to Right with Control cleared.
pub(super) fn control_click(control: bool) -> bool {
    #[cfg(target_os = "macos")]
    {
        use objc2_core_graphics::{CGEventSource, CGEventSourceStateID};
        let down = |key| CGEventSource::key_state(CGEventSourceStateID::HIDSystemState, key);
        control || down(0x3b) || down(0x3e)
    }
    #[cfg(not(target_os = "macos"))]
    { let _ = control; false }
}

pub(super) struct MoveBadge(pub String, pub std::rc::Rc<std::cell::Cell<bool>>, pub gpui::Point<gpui::Pixels>);

impl Drop for MoveBadge {
    fn drop(&mut self) { self.1.set(false); }
}

impl gpui::Render for MoveBadge {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().pl(self.2.x + px(12.)).pt(self.2.y + px(12.)).child(div().max_w(px(220.)).truncate().rounded(px(7.)).px(px(12.)).py(px(6.))
            .bg(cx.theme().primary).text_color(cx.theme().primary_foreground).child(self.0.clone()))
    }
}

impl Shell {
    pub(super) fn check_sidebar_dirs(&mut self, cx: &mut Context<Self>) {
        if self.sidebar_dirs.pending { return; }
        let paths: std::collections::BTreeSet<_> = self.frame.groups.iter()
            .filter_map(|g| g.start_in.as_ref())
            .filter(|(host, _)| self.frame.local.as_ref() == Some(host))
            .map(|(_, path)| path.clone()).collect();
        self.sidebar_dirs.checked.retain(|p, _| paths.contains(p));
        let wanted: Vec<_> = paths.into_iter().filter(|p| {
            self.sidebar_dirs.checked.get(p).is_none_or(|(_, at)| at.elapsed().as_secs() >= 30)
        }).collect();
        if wanted.is_empty() { return; }
        self.sidebar_dirs.pending = true;
        cx.spawn(async move |weak, cx| {
            let found = cx.background_executor().spawn(async move {
                wanted.into_iter().map(|p| {
                    let exists = std::path::Path::new(&p).is_dir();
                    (p, (exists, std::time::Instant::now()))
                }).collect::<Vec<_>>()
            }).await;
            let _ = weak.update(cx, |this, cx| {
                this.sidebar_dirs.pending = false;
                this.sidebar_dirs.checked.extend(found);
                this.check_sidebar_dirs(cx);
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn drop_chats(&mut self, drag: &ChatDrag, parent: &HostItem, name: &str, ancestors: &[HostItem], cx: &mut Context<Self>) {
        let away = drag.items().iter().filter(|i| i.host != parent.host).count();
        if away > 0 {
            self.failure = Some(say("sidebar.paste_other_host", &[("n", (away as i64).into()), ("bot", name.into())]));
            cx.notify();
            return;
        }
        if !drag.can_nest(parent, ancestors) { return; }
        for item in drag.items() {
            let under = parent.id.clone();
            self.host_does(item.clone(), "nest", cx, move |client, id| async move {
                client.nest_chat(&id, &under).await
            });
        }
        self.picks.clear();
        cx.notify();
    }

    pub(super) fn drop_group(&mut self, drag: &ChatDrag, group: &str, cx: &mut Context<Self>) {
        let mut roots = vec![];
        let mut nested = vec![];
        for item in drag.items().iter().filter(|i| !i.id.is_empty()) {
            let child = self.network.read(|app| app.session(item).map(|s| {
                s.spawned_by.as_ref().and_then(Option::as_deref)
                    .or_else(|| s.fork_from.as_ref().and_then(Option::as_deref)).is_some_and(|p| !p.is_empty())
            }));
            if child == Some(false) {
                roots.push(item.id.clone());
                continue;
            }
            let Some(client) = self.network.client(&item.host).filter(|_| child.is_some()) else {
                let name = self.host_label(&item.host);
                self.failure = Some(say("meta_prompt.host_away", &[("host", name.as_str().into())]));
                cx.notify();
                return;
            };
            nested.push((item, client));
        }
        for (item, client) in nested {
            let (id, group) = (item.id.clone(), group.to_owned());
            let task = self.runtime.spawn(async move { client.nest_chat(&id, "").await });
            let id = item.id.clone();
            cx.spawn(async move |weak, cx| {
                let result = task.await;
                let _ = weak.update(cx, |this, cx| {
                    match result {
                        Ok(Ok(_)) => this.move_to_group(&[id], &group),
                        Ok(Err(e)) => this.failure = Some(e.to_string()),
                        Err(e) => this.failure = Some(e.to_string()),
                    }
                    this.refresh(cx);
                });
            }).detach();
        }
        if !roots.is_empty() { self.move_to_group(&roots, group); }
        self.picks.clear();
        cx.notify();
    }
}

#[cfg(test)]
mod drag_tests {
    use super::*;

    #[test]
    fn sidebar_drag_respects_selection_and_rejects_cycles_drafts_and_other_hosts() {
        let row = |id: &str| HostItem { id: id.into(), host: "here".into() };
        let mut drag = ChatDrag { item: row("a"), title: "A".into(), picked: std::rc::Rc::new(vec![row("a"), row("b")]) };
        assert_eq!(drag.items(), [row("a"), row("b")]);
        assert!(!drag.can_nest(&row("b"), &[]));
        assert!(!drag.can_nest(&row("child"), &[row("a")]));
        assert!(!drag.can_nest(&row(""), &[]));
        assert!(!drag.can_nest(&HostItem { host: "away".into(), ..row("c") }, &[]));
        assert!(drag.can_nest(&row("c"), &[]));
        drag.item = row("unpicked");
        assert_eq!(drag.items(), [row("unpicked")]);
        drag.item = row("");
        assert!(!drag.can_nest(&row("c"), &[]));
    }
}

#[cfg(feature = "snapshot")]
thread_local! {
    static SNAPSHOT_DRAG: std::cell::Cell<Option<(HostItem, HostItem)>> = const { std::cell::Cell::new(None) };
}

// Send the gesture once the fixture has settled, even on a covered window
// where on_next_frame may not run before snapshot readback.
#[cfg(feature = "snapshot")]
pub(super) fn snapshot_drag(window: &mut Window, cx: &mut gpui::App) {
    let Some((first, bot)) = SNAPSHOT_DRAG.take() else { return };
    use gpui::{InputEvent as _, MouseButton, MouseDownEvent, MouseMoveEvent};
    let position = |item: &HostItem| ROWS.with_borrow(|r| r.get(item).map(|b| b.center()));
    let (Some(from), Some(to)) = (position(&first), position(&bot)) else { return };
    let button = MouseButton::Left;
    window.dispatch_event(MouseMoveEvent { position: from, ..Default::default() }.to_platform_input(), cx);
    window.dispatch_event(MouseDownEvent { position: from, button, ..Default::default() }.to_platform_input(), cx);
    for position in [from + gpui::point(px(10.), px(0.)), to] {
        window.dispatch_event(MouseMoveEvent { position, pressed_button: Some(button), ..Default::default() }.to_platform_input(), cx);
    }
}
