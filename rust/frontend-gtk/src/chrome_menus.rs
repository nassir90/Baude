//! A sidebar row's right-click menu (SessionRowMenu.menu), several rows picked (#856), the alerts its items open
//! (Rename, Move to Trash, New and Rename Group, Rotate Anyway: Dialogs.region) and the Groups filter's Group by, New
//! Group…, and a group's Rename/Delete with Undo (sidebar groups, #541). What each says and sends is client-core's
//! (session_menu, dialogs, groups); this draws it in GTK.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    rc::Rc,
};

use client_core::{
    chat_chrome as appwide,
    copy::say,
    dialogs::{self, Alert, GroupAsk, Look, TrashWhat},
    groups::{self, GroupBy},
    session_menu::{self, Action, Entry, Menu, Picks, RowInfo},
    state::HostItem,
};
use gtk::{gdk, gio, glib};
use gtk4 as gtk;
use libadwaita::{self as adw, prelude::*};
use serde_json::Value;

use crate::app::Shell;

/// What the menus keep between redraws.
#[derive(Default)]
pub struct Menus {
    pub picks: RefCell<Picks>,
    /// The menu open now: what its items act on.
    acting: RefCell<Vec<HostItem>>,
    entries: RefCell<Vec<Action>>,
    lit: RefCell<Vec<String>>,
    pub grouped_by: Cell<Option<GroupBy>>,
}

pub fn install(shell: &Rc<Shell>) {
    let list = shell.sidebar.list();
    // right-click (and a long press) on a row: its menu
    let right = gtk::GestureClick::builder()
        .button(gdk::BUTTON_SECONDARY)
        .build();
    let weak = Rc::downgrade(shell);
    right.connect_pressed(move |gesture, _, x, y| {
        let Some(shell) = weak.upgrade() else { return };
        let list = shell.sidebar.list();
        if let Some(row) = list.row_at_y(y as i32) {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            show_menu(&shell, &row, Some((x, y)));
        }
    });
    list.add_controller(right);
    let long = gtk::GestureLongPress::new();
    let weak = Rc::downgrade(shell);
    long.connect_pressed(move |_, x, y| {
        let Some(shell) = weak.upgrade() else { return };
        if let Some(row) = shell.sidebar.list().row_at_y(y as i32) {
            show_menu(&shell, &row, Some((x, y)));
        }
    });
    list.add_controller(long);
    // Ctrl/⌘-click and Shift-click pick several (#856); a plain click picks one
    let pick = gtk::GestureClick::builder()
        .button(gdk::BUTTON_PRIMARY)
        .propagation_phase(gtk::PropagationPhase::Capture)
        .build();
    let weak = Rc::downgrade(shell);
    pick.connect_pressed(move |gesture, _, _, y| {
        let Some(shell) = weak.upgrade() else { return };
        let list = shell.sidebar.list();
        let Some(item) = list.row_at_y(y as i32).and_then(|r| row_item(&r)) else {
            return;
        };
        let state = gesture.current_event_state();
        let toggle =
            state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::META_MASK);
        let range = state.contains(gdk::ModifierType::SHIFT_MASK);
        let order = listed_ids(&shell);
        shell
            .chrome
            .menus
            .picks
            .borrow_mut()
            .click(&item.id, toggle, range, &order);
        if toggle || range {
            gesture.set_state(gtk::EventSequenceState::Claimed);
        }
        light_picks(&shell);
    });
    list.add_controller(pick);
    // the menu's own key (Shift+F10, the Menu key) on the focused row
    let keys = gtk::EventControllerKey::new();
    let weak = Rc::downgrade(shell);
    keys.connect_key_pressed(move |_, key, _, state| {
        let Some(shell) = weak.upgrade() else {
            return glib::Propagation::Proceed;
        };
        let menu_key = key == gdk::Key::Menu
            || key == gdk::Key::F10 && state.contains(gdk::ModifierType::SHIFT_MASK);
        if !menu_key {
            return glib::Propagation::Proceed;
        }
        let focus =
            gtk::prelude::GtkWindowExt::focus(&shell.window).and_downcast::<gtk::ListBoxRow>();
        if let Some(row) = focus {
            show_menu(&shell, &row, None);
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    list.add_controller(keys);
    // the groups kept in settings.json: picks (P655), groups chats were moved to, Group by
    let settings = shell.settings().current();
    {
        let mut view = shell.view.borrow_mut();
        view.chat_groups = groups::chat_groups(&settings);
        if let Some(picks) = groups::picked(&settings) {
            view.sidebar_groups = picks;
        }
    }
    let menu = gio::SimpleActionGroup::new();
    let act = gio::SimpleAction::new("act", Some(glib::VariantTy::UINT32));
    let weak = Rc::downgrade(shell);
    act.connect_activate(move |_, value| {
        let (Some(shell), Some(at)) = (weak.upgrade(), value.and_then(|v| v.get::<u32>())) else {
            return;
        };
        let action = shell
            .chrome
            .menus
            .entries
            .borrow()
            .get(at as usize)
            .cloned();
        let items = shell.chrome.menus.acting.borrow().clone();
        if let Some(action) = action {
            act_on(&shell, action, items);
        }
    });
    menu.add_action(&act);
    shell.window.insert_action_group("row", Some(&menu));
}

/// Settings changed (here or by another head): the groups taken from them again.
pub fn refresh(shell: &Rc<Shell>) {
    let settings = shell.settings().current();
    let assigned = groups::chat_groups(&settings);
    let by = GroupBy::from_settings(&settings);
    let changed = {
        let mut view = shell.view.borrow_mut();
        let changed =
            view.chat_groups != assigned || shell.chrome.menus.grouped_by.get() != Some(by);
        view.chat_groups = assigned;
        changed
    };
    shell.chrome.menus.grouped_by.set(Some(by));
    if changed {
        shell.sidebar.refresh(shell);
    }
    light_picks(shell);
}

fn row_item(row: &gtk::ListBoxRow) -> Option<HostItem> {
    unsafe {
        row.data::<HostItem>("item")
            .map(|item| item.as_ref().clone())
    }
}

fn rows(shell: &Shell) -> Vec<gtk::ListBoxRow> {
    let mut out = Vec::new();
    let mut child = shell.sidebar.list().first_child();
    while let Some(c) = child {
        if let Ok(row) = c.clone().downcast::<gtk::ListBoxRow>() {
            out.push(row);
        }
        child = c.next_sibling();
    }
    out
}

fn listed_ids(shell: &Shell) -> Vec<String> {
    rows(shell)
        .iter()
        .filter_map(row_item)
        .map(|i| i.id)
        .collect()
}

/// The rows picked lit; those cut dimmed.
pub fn light_picks(shell: &Rc<Shell>) {
    let picks = shell.chrome.menus.picks.borrow();
    for row in rows(shell) {
        let Some(item) = row_item(&row) else { continue };
        if picks.lit(&item.id) {
            row.add_css_class("chosen");
        } else {
            row.remove_css_class("chosen");
        }
        if picks.is_cut(&item.id) {
            row.add_css_class("cut");
        } else {
            row.remove_css_class("cut");
        }
    }
    *shell.chrome.menus.lit.borrow_mut() = picks.chosen.clone();
}

/// A row's menu, from client-core's builder: its items for the chat (or for every row picked, #856).
fn show_menu(shell: &Rc<Shell>, row: &gtk::ListBoxRow, at: Option<(f64, f64)>) {
    let Some(item) = row_item(row) else { return };
    let many = shell.chrome.menus.picks.borrow().many(&item.id);
    let (menu, acting) = if let Some(n) = many {
        let chosen = shell.chrome.menus.picks.borrow().chosen.clone();
        let items: Vec<HostItem> = chosen
            .into_iter()
            .map(|id| HostItem {
                host: item.host.clone(),
                id,
            })
            .collect();
        (session_menu::many_menu(n), items)
    } else {
        let menu = shell.network.read(|app| {
            let remote = app.hosts.remotes.get(&item.host)?;
            let chat = remote.chats.iter().find(|c| c.id == item.id)?;
            let settings = shell.settings().current();
            let host_group = remote.info.as_ref().and_then(|i| i.group.as_deref());
            let chats = app.hosts.remotes.values().flat_map(|r| {
                let g = r.info.as_ref().and_then(|i| i.group.as_deref());
                r.chats.iter().map(move |c| (c, g))
            });
            let info = RowInfo {
                chat: Some(chat),
                // (listed by its host: every chat this app lists is on one, this machine's own host process's too)
                remote: true,
                host_alive: remote.alive(),
                host_deactivated: remote.deactivated,
                dead: !remote.alive(),
                host_ops: remote
                    .info
                    .as_ref()
                    .map(|i| i.ops.iter().flatten().cloned().collect())
                    .unwrap_or_default(),
                top: chat.spawned_by.as_ref().is_none_or(Option::is_none),
                unsaved: false,
                archived: chat.archived == Some(true),
                active: session_menu::working(chat),
                group: groups::chat_group(chat, host_group, &groups::chat_groups(&settings)),
                groups: groups::known_groups(&settings, chats),
                cut: shell.chrome.menus.picks.borrow().cut.len(),
            };
            Some(session_menu::row_menu(&info))
        });
        let Some(menu) = menu else { return };
        (menu, vec![item.clone()])
    };
    if menu.is_empty() {
        return;
    }
    let mut actions = Vec::new();
    let model = gio_menu(&menu, &mut actions);
    *shell.chrome.menus.entries.borrow_mut() = actions;
    *shell.chrome.menus.acting.borrow_mut() = acting;
    let popover = gtk::PopoverMenu::from_model(Some(&model));
    popover.set_has_arrow(false);
    popover.set_halign(gtk::Align::Start);
    popover.set_parent(row);
    if let Some((x, y)) = at {
        let (rx, ry) = shell
            .sidebar
            .list()
            .compute_point(row, &gtk::graphene::Point::new(x as f32, y as f32))
            .map_or((x, y), |p| (f64::from(p.x()), f64::from(p.y())));
        popover.set_pointing_to(Some(&gdk::Rectangle::new(rx as i32, ry as i32, 1, 1)));
    }
    // (the list not rebuilt under an open menu: #160)
    shell.chrome.menu_open.set(true);
    let weak = Rc::downgrade(shell);
    popover.connect_closed(move |popover| {
        let popover = popover.clone();
        glib::idle_add_local_once(move || popover.unparent());
        if let Some(shell) = weak.upgrade() {
            shell.chrome.menu_open.set(false);
            shell.sidebar.refresh(&shell);
        }
    });
    popover.popup();
}

/// A menu as GIO's: each item's label with its own key underlined (mnemonic_menu), a tick on Move to Group's own.
fn gio_menu(menu: &Menu, actions: &mut Vec<Action>) -> gio::Menu {
    let marks = session_menu::menu_mnemonics(menu);
    let out = gio::Menu::new();
    for (s, section) in menu.iter().enumerate() {
        let part = gio::Menu::new();
        for (e, entry) in section.iter().enumerate() {
            let at = marks.get(s).and_then(|m| m.get(e)).copied().flatten();
            match entry {
                Entry::Item {
                    label,
                    action,
                    enabled,
                    ticked,
                } => {
                    let text = session_menu::marked(label, at);
                    let text = if *ticked { format!("✓ {text}") } else { text };
                    let item = gio::MenuItem::new(Some(&text), None);
                    if *enabled {
                        item.set_action_and_target_value(
                            Some("row.act"),
                            Some(&(actions.len() as u32).to_variant()),
                        );
                    } else {
                        item.set_action_and_target_value(Some("row.none"), None);
                    }
                    actions.push(action.clone());
                    part.append_item(&item);
                }
                Entry::Submenu { label, sections } => {
                    let sub = gio_menu(sections, actions);
                    part.append_submenu(Some(&session_menu::marked(label, at)), &sub);
                }
            }
        }
        out.append_section(None, &part);
    }
    out
}

/// What an item does.
fn act_on(shell: &Rc<Shell>, action: Action, items: Vec<HostItem>) {
    let Some(first) = items.first().cloned() else {
        return;
    };
    match action {
        Action::Rename => rename(shell, &first),
        Action::NewSession => {
            let cwd = shell
                .network
                .read(|app| app.session(&first).and_then(|c| c.cwd.clone().flatten()))
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| shell.cwd.borrow().clone());
            shell.new_chat_on(&first.host, cwd);
        }
        Action::BotSettings | Action::Access => {
            // (Bot Settings and Access are their own pages: the chat opened, where they're reached from)
            shell.open(first);
        }
        Action::Trash => ask_trash(shell, &first),
        Action::TrashMany => {
            let alert = dialogs::trash_many(items.len());
            let weak = Rc::downgrade(shell);
            present(shell, &alert, move |response, _| {
                if response == "trash"
                    && let Some(shell) = weak.upgrade()
                {
                    for item in &items {
                        send(&shell, item, &Action::Trash);
                    }
                    shell.chrome.menus.picks.borrow_mut().chosen.clear();
                }
            });
        }
        Action::ArchiveMany => {
            for item in &items {
                send(shell, item, &Action::Archive);
            }
            shell.chrome.menus.picks.borrow_mut().chosen.clear();
        }
        Action::Cut => {
            let mut picks = shell.chrome.menus.picks.borrow_mut();
            picks.cut = items.iter().map(|i| i.id.clone()).collect();
            picks.chosen.clear();
            drop(picks);
            light_picks(shell);
        }
        Action::Paste => {
            let cut = std::mem::take(&mut shell.chrome.menus.picks.borrow_mut().cut);
            if let Some(client) = shell.network.client(&first.host) {
                let host = shell.host_name(&first.host);
                let weak = Rc::downgrade(shell);
                let requests = session_menu::paste_requests(&first.id, &cut);
                let task = tokio::spawn(async move {
                    let mut said = None;
                    for request in requests {
                        if let Ok(reply) = appwide::ask(&client, request).await {
                            said = said.or_else(|| session_menu::refused(&reply, &host, "nest"));
                        }
                    }
                    said
                });
                glib::spawn_future_local(async move {
                    if let (Ok(Some(said)), Some(shell)) = (task.await, weak.upgrade()) {
                        shell.chrome.toast(&said);
                    }
                });
            }
            light_picks(shell);
        }
        Action::MoveToGroup(group) => {
            let ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
            let changes = groups::move_to_group(&shell.settings().current(), &ids, &group);
            save(shell, changes);
        }
        Action::NewGroup => {
            let ask = GroupAsk::New {
                move_chat: Some(first.id.clone()),
            };
            ask_group(shell, ask);
        }
        Action::Rotate | Action::Demote => rotate(shell, &first, action == Action::Demote, false),
        Action::Archive | Action::Unarchive | Action::Persist | Action::Stop | Action::Unbot => {
            send(shell, &first, &action)
        }
        Action::Delete => {
            // (a gone host's chat: hidden from the list)
            let mut hidden: Vec<Value> = shell
                .settings()
                .current()
                .0
                .get("hidden_sessions")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            hidden.push(Value::String(first.id.clone()));
            let mut changes = serde_json::Map::new();
            changes.insert("hidden_sessions".into(), Value::Array(hidden));
            save(shell, changes);
        }
    }
}

fn save(shell: &Rc<Shell>, changes: serde_json::Map<String, Value>) {
    if let Err(error) = shell.settings().update(changes) {
        shell.chrome.toast(&error.to_string());
    }
    refresh(shell);
}

/// An item's request sent to the chat's host; what it refuses said in a toast.
fn send(shell: &Rc<Shell>, item: &HostItem, action: &Action) {
    let Some(request) = session_menu::request(action, &item.id) else {
        return;
    };
    let op = request["op"].as_str().unwrap_or("").to_owned();
    let Some(client) = shell.network.client(&item.host) else {
        return;
    };
    let host = shell.host_name(&item.host);
    let task = tokio::spawn(async move { appwide::ask(&client, request).await });
    let weak = Rc::downgrade(shell);
    glib::spawn_future_local(async move {
        let Some(shell) = weak.upgrade() else { return };
        match task.await {
            Ok(Ok(reply)) => {
                if let Some(said) = session_menu::refused(&reply, &host, &op) {
                    shell.chrome.toast(&said);
                }
            }
            Ok(Err(error)) => shell.chrome.toast(&error.to_string()),
            Err(_) => {}
        }
    });
}

/// Rotate (or demote) a Bot; refused while it runs something in the background: Rotate Anyway asked.
fn rotate(shell: &Rc<Shell>, item: &HostItem, demote: bool, anyway: bool) {
    let request = if anyway {
        session_menu::rotate_anyway_request(&item.id, demote)
    } else {
        session_menu::request(
            if demote {
                &Action::Demote
            } else {
                &Action::Rotate
            },
            &item.id,
        )
        .unwrap_or_default()
    };
    let Some(client) = shell.network.client(&item.host) else {
        return;
    };
    let host = shell.host_name(&item.host);
    let task = tokio::spawn(async move { appwide::ask(&client, request).await });
    let weak = Rc::downgrade(shell);
    let item = item.clone();
    glib::spawn_future_local(async move {
        let Some(shell) = weak.upgrade() else { return };
        let Ok(Ok(reply)) = task.await else { return };
        if let Some(what) = session_menu::background_running(&reply).filter(|_| !anyway) {
            let alert = dialogs::rotate_anyway(&what);
            let weak = Rc::downgrade(&shell);
            present(&shell, &alert, move |response, _| {
                if response == "go"
                    && let Some(shell) = weak.upgrade()
                {
                    rotate(&shell, &item, demote, true);
                }
            });
        } else if let Some(said) = session_menu::refused(&reply, &host, "rotate") {
            shell.chrome.toast(&said);
        }
    });
}

/// F2 / Rename on the focused (or open) row.
pub fn rename_focused(shell: &Rc<Shell>) {
    let focus = gtk::prelude::GtkWindowExt::focus(&shell.window).and_downcast::<gtk::ListBoxRow>();
    let item = focus
        .and_then(|r| row_item(&r))
        .or_else(|| shell.view.borrow().selected_chat.clone());
    if let Some(item) = item {
        rename(shell, &item);
    }
}

fn rename(shell: &Rc<Shell>, item: &HostItem) {
    let Some((current, bot)) = shell.network.read(|app| {
        app.session(item).map(|chat| {
            let bot = chat.bot.as_ref().and_then(Option::as_ref);
            (
                bot.map(|b| b.name.clone())
                    .unwrap_or_else(|| client_core::desktop::chat_title(chat)),
                bot.is_some(),
            )
        })
    }) else {
        return;
    };
    let alert = dialogs::rename(&current, bot);
    let weak = Rc::downgrade(shell);
    let item = item.clone();
    present(shell, &alert, move |response, typed| {
        let Some(shell) = weak.upgrade() else { return };
        let Some(name) = dialogs::renamed(response, typed, &current) else {
            return;
        };
        let request = session_menu::rename_request(&item.id, &name, bot);
        let op = if bot { "bot" } else { "rename" };
        let Some(client) = shell.network.client(&item.host) else {
            return;
        };
        let host = shell.host_name(&item.host);
        let task = tokio::spawn(async move { appwide::ask(&client, request).await });
        let weak = Rc::downgrade(&shell);
        glib::spawn_future_local(async move {
            if let (Ok(Ok(reply)), Some(shell)) = (task.await, weak.upgrade())
                && let Some(said) = session_menu::refused(&reply, &host, op)
            {
                shell.chrome.toast(&said);
            }
        });
    });
}

fn ask_trash(shell: &Rc<Shell>, item: &HostItem) {
    let what = shell.network.read(|app| {
        let remote = app.hosts.remotes.get(&item.host)?;
        let chat = remote.chats.iter().find(|c| c.id == item.id)?;
        Some(TrashWhat {
            name: chat
                .bot
                .as_ref()
                .and_then(Option::as_ref)
                .map(|b| b.name.clone())
                .or_else(|| chat.title.clone().flatten()),
            host: (!remote.mine()).then(|| remote.label().unwrap_or(&remote.key).to_owned()),
            copies: 0,
            codex: session_menu::on_codex(chat),
        })
    });
    let Some(what) = what else { return };
    let alert = dialogs::trash(&what);
    let weak = Rc::downgrade(shell);
    let item = item.clone();
    present(shell, &alert, move |response, _| {
        if response == "trash"
            && let Some(shell) = weak.upgrade()
        {
            send(&shell, &item, &Action::Trash);
        }
    });
}

/// New Group… / Rename Group…: the name asked, then made (a chat moved into it) or renamed.
pub fn ask_group(shell: &Rc<Shell>, ask: GroupAsk) {
    let alert = dialogs::group_name(&ask);
    let weak = Rc::downgrade(shell);
    present(shell, &alert, move |response, typed| {
        let Some(shell) = weak.upgrade() else { return };
        let Some(name) = dialogs::group_named(&ask, response, typed) else {
            return;
        };
        let settings = shell.settings().current();
        match &ask {
            GroupAsk::New { move_chat } => {
                let mut changes = groups::make_group(&settings, &name).unwrap_or_default();
                if let Some(id) = move_chat {
                    let mut after = settings.clone();
                    after.0.extend(changes.clone());
                    changes.extend(groups::move_to_group(
                        &after,
                        std::slice::from_ref(id),
                        &name,
                    ));
                }
                save(&shell, changes);
            }
            GroupAsk::Rename { old } => {
                let members = members(&shell, old);
                if let Some(changes) = groups::rename_group(&settings, old, &name, &members) {
                    save(&shell, changes);
                }
            }
        }
    });
}

fn members(shell: &Rc<Shell>, group: &str) -> Vec<String> {
    let settings = shell.settings().current();
    shell.network.read(|app| {
        let chats = app.hosts.remotes.values().flat_map(|r| {
            let g = r.info.as_ref().and_then(|i| i.group.as_deref());
            r.chats.iter().map(move |c| (c, g))
        });
        groups::group_members(group, &groups::chat_groups(&settings), chats)
    })
}

/// Delete Group: its chats back to No group, its name forgotten; Undo in the toast puts it back.
pub fn delete_group(shell: &Rc<Shell>, group: &str) {
    let settings = shell.settings().current();
    let before = groups::GroupState::of(&settings);
    let members = members(shell, group);
    let Some(changes) = groups::delete_group(&settings, group, &members) else {
        return;
    };
    save(shell, changes);
    let toast = adw::Toast::builder()
        .title(say("sidebar.group_deleted", &[("name", group.into())]))
        .button_label(say("common.undo", &[]))
        .build();
    let weak = Rc::downgrade(shell);
    toast.connect_button_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            save(&shell, before.restored());
        }
    });
    shell.chrome.toast_with(&toast);
}

/// What the Groups filter has under its list: Group by (Folder, Created, Updated) and New Group….
pub fn groups_extra(shell: &Rc<Shell>, popover: &gtk::Popover) -> gtk::Widget {
    let foot = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(2)
        .margin_top(4)
        .build();
    foot.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    foot.append(
        &gtk::Label::builder()
            .label(say("sidebar.group_by", &[]))
            .xalign(0.0)
            .margin_start(6)
            .margin_top(4)
            .css_classes(["dim-label", "group-by-heading"])
            .build(),
    );
    let by = GroupBy::from_settings(&shell.settings().current());
    let mut first: Option<gtk::CheckButton> = None;
    for choice in [GroupBy::Folder, GroupBy::Created, GroupBy::Updated] {
        let radio = gtk::CheckButton::builder()
            .label(choice.label())
            .active(choice == by)
            .margin_start(4)
            .build();
        if let Some(first) = &first {
            radio.set_group(Some(first));
        } else {
            first = Some(radio.clone());
        }
        let weak = Rc::downgrade(shell);
        radio.connect_toggled(move |radio| {
            if radio.is_active()
                && let Some(shell) = weak.upgrade()
            {
                save(&shell, choice.saved());
            }
        });
        foot.append(&radio);
    }
    foot.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    let new = gtk::Button::builder()
        .label(say("sidebar.new_group_ellipsis", &[]))
        .css_classes(["flat"])
        .halign(gtk::Align::Fill)
        .build();
    if let Some(label) = new.child().and_downcast::<gtk::Label>() {
        label.set_xalign(0.0);
    }
    let weak = Rc::downgrade(shell);
    let pop = popover.downgrade();
    new.connect_clicked(move |_| {
        if let Some(pop) = pop.upgrade() {
            pop.popdown();
        }
        if let Some(shell) = weak.upgrade() {
            ask_group(&shell, GroupAsk::New { move_chat: None });
        }
    });
    foot.append(&new);
    foot.upcast()
}

/// A group's row in the Groups filter: right-click for Rename Group… / Delete Group (not Desktop or No group).
pub fn group_row_menu(
    shell: &Rc<Shell>,
    row: &gtk::ListBoxRow,
    group: &str,
    popover: &gtk::Popover,
) {
    if group.is_empty() || group == groups::desktop_group() {
        return;
    }
    let right = gtk::GestureClick::builder()
        .button(gdk::BUTTON_SECONDARY)
        .build();
    let weak = Rc::downgrade(shell);
    let (group, pop) = (group.to_owned(), popover.downgrade());
    right.connect_pressed(move |gesture, _, x, y| {
        gesture.set_state(gtk::EventSequenceState::Claimed);
        let Some(shell) = weak.upgrade() else { return };
        let Some(row) = gesture.widget() else { return };
        let menu = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .build();
        let inner = gtk::Popover::builder()
            .child(&menu)
            .has_arrow(false)
            .build();
        inner.set_parent(&row);
        inner.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        for (label, delete) in [
            (say("sidebar.rename_group_ellipsis", &[]), false),
            (say("sidebar.delete_group", &[]), true),
        ] {
            let button = gtk::Button::builder()
                .label(label)
                .css_classes(["flat"])
                .build();
            if let Some(l) = button.child().and_downcast::<gtk::Label>() {
                l.set_xalign(0.0);
            }
            let (weak, group, pop, inner_ref) = (
                Rc::downgrade(&shell),
                group.clone(),
                pop.clone(),
                inner.downgrade(),
            );
            button.connect_clicked(move |_| {
                if let Some(inner) = inner_ref.upgrade() {
                    inner.popdown();
                }
                if let Some(pop) = pop.upgrade() {
                    pop.popdown();
                }
                let Some(shell) = weak.upgrade() else { return };
                if delete {
                    delete_group(&shell, &group);
                } else {
                    ask_group(&shell, GroupAsk::Rename { old: group.clone() });
                }
            });
            menu.append(&button);
        }
        inner.connect_closed(|inner| {
            let inner = inner.clone();
            glib::idle_add_local_once(move || inner.unparent());
        });
        inner.popup();
    });
    row.add_controller(right);
}

/// The Groups filter's picks kept in settings (P655).
pub fn groups_picked(shell: &Rc<Shell>) {
    let picks: BTreeSet<String> = shell.view.borrow().sidebar_groups.clone();
    save(shell, groups::picked_saved(&picks));
}

/// An alert drawn from client-core's: its text selectable, its field focused (Enter its default), then answered.
pub fn present(shell: &Rc<Shell>, alert: &Alert, answered: impl Fn(&str, &str) + 'static) {
    let dialog = adw::AlertDialog::builder()
        .heading(alert.heading.as_str())
        .default_response(alert.default)
        .close_response(alert.close)
        .build();
    if let Some(body) = &alert.body {
        dialog.set_body(body);
    }
    for response in &alert.responses {
        dialog.add_response(response.id, &response.label);
        dialog.set_response_appearance(
            response.id,
            match response.look {
                Look::Plain => adw::ResponseAppearance::Default,
                Look::Suggested => adw::ResponseAppearance::Suggested,
                Look::Destructive => adw::ResponseAppearance::Destructive,
            },
        );
    }
    let entry = alert.entry.as_ref().map(|text| {
        let entry = gtk::Entry::builder()
            .text(text.as_str())
            .activates_default(true)
            .build();
        entry.set_max_length(dialogs::NAME_MAX as i32);
        dialog.set_extra_child(Some(&entry));
        entry
    });
    crate::chat_chrome::selectable_text(dialog.upcast_ref());
    let typed = entry.clone();
    dialog.connect_response(None, move |_, response| {
        let text = typed
            .as_ref()
            .map(|e| e.text().to_string())
            .unwrap_or_default();
        answered(response, &text);
    });
    dialog.present(Some(&shell.window));
    if let Some(entry) = entry {
        entry.grab_focus();
        entry.select_region(0, -1);
    }
}

/// A scene's (tests/rust_shots_chrome.py): the first chat row's menu, Rename or Move to Trash.
pub fn scene(shell: &Rc<Shell>, name: &str) {
    let Some(row) = rows(shell)
        .into_iter()
        .find(|r| row_item(r).is_some() && !r.has_css_class("bot-row"))
    else {
        return;
    };
    let Some(item) = row_item(&row) else { return };
    match name {
        "menu" => {
            // (where the Python scene points it: 60 px in, half down the row)
            let at = row
                .compute_point(
                    shell.sidebar.list(),
                    &gtk::graphene::Point::new(60.0, row.height() as f32 / 2.0),
                )
                .map(|p| (f64::from(p.x()), f64::from(p.y())));
            show_menu(shell, &row, at);
        }
        "rename" => rename(shell, &item),
        _ => ask_trash(shell, &item),
    }
}
