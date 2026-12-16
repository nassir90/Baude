//! A chat's row's right-click menu, Python's whole (sidebarmenu.SidebarMenu.show_menu, bot_menu, group_submenu), and
//! the chats picked with Ctrl/⌘ or Shift and cut, to be pasted under a Bot (sessionsidebar's chosen and cut, #525).
//!
//! A chat on a host that's there, in sections: New session, Rename…, Promote (or a Bot's own menu) | Move to Group ▸,
//! Access…, Stop (at a turn) | Persist (a Bot's finished child on its archive clock), Archive or Unarchive (greyed at
//! a turn), Move to Trash…. A Bot's, in sections: Paste N Chats Here (chats cut) | New session, Bot Settings, Edit ▸ (Rename…,
//! Change Photo), Turn Back into a Chat | Demote, Rotate (greyed at a turn) | Move to Group ▸, Access…, Stop |
//! Archive, Move to Trash…. A chat whose host isn't there: Move to Group ▸, Delete (taken off the list). Several
//! picked, one of them right-clicked: Archive N Chats, Move N Chats to Trash…, Cut.

use std::{cell::RefCell, path::PathBuf, rc::Rc};

use client_core::{copy::say, state::HostItem, wire::types::BotFields};
use gtk::{gdk, gio, glib};
use gtk4 as gtk;
use libadwaita::{self as adw, prelude::*};

use crate::app::Shell;

thread_local! {
    /// The chats picked (Ctrl/⌘ or Shift and a click), in order; those cut; the last clicked (a Shift-click's run
    /// from it).
    static PICKS: RefCell<(Vec<HostItem>, Vec<HostItem>, Option<HostItem>)> = RefCell::default();
}

/// A row lit if its chat's picked, dimmed if it's cut (and waiting to be pasted): as it's listed again too.
pub fn mark(row: &gtk::ListBoxRow, item: &HostItem) {
    PICKS.with_borrow(|(picked, cut, _)| {
        for (class, on) in [("picked", picked.contains(item)), ("cut", cut.contains(item))] {
            if on {
                row.add_css_class(class);
            } else {
                row.remove_css_class(class);
            }
        }
    });
}

fn row_item(row: &gtk::ListBoxRow) -> Option<HostItem> {
    // SAFETY: "item" is only set by Sidebar::row, always a HostItem.
    unsafe { row.data::<HostItem>("item").map(|i| i.as_ref().clone()) }
}

fn row_depth(row: &gtk::ListBoxRow) -> usize {
    // SAFETY: "depth" is only set by Sidebar::row, always a usize.
    unsafe { row.data::<usize>("depth").map_or(0, |d| *d.as_ref()) }
}

fn chat_rows(list: &gtk::ListBox) -> Vec<gtk::ListBoxRow> {
    let mut out = Vec::new();
    let mut child = list.first_child();
    while let Some(w) = child {
        child = w.next_sibling();
        if let Some(row) = w.downcast_ref::<gtk::ListBoxRow>()
            && row_item(row).is_some()
        {
            out.push(row.clone());
        }
    }
    out
}

fn mark_all(list: &gtk::ListBox) {
    for row in chat_rows(list) {
        if let Some(item) = row_item(&row) {
            mark(&row, &item);
        }
    }
}

/// The list's rows given their menu (a secondary click), and picking (Ctrl/⌘ or Shift and a click; a plain click
/// lets them all go, and opens the chat as ever).
pub fn wire(shell: &Rc<Shell>, list: &gtk::ListBox) {
    let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
    let weak = Rc::downgrade(shell);
    click.connect_pressed(move |gesture, _, x, y| {
        let (Some(shell), Some(list)) = (weak.upgrade(), gesture.widget().and_downcast::<gtk::ListBox>()) else { return };
        let Some(row) = list.row_at_y(y as i32) else { return };
        let Some(item) = row_item(&row) else { return };
        gesture.set_state(gtk::EventSequenceState::Claimed);
        let (rx, ry) = list.translate_coordinates(&row, x, y).unwrap_or((x, y));
        show(&shell, &list, &row, item, rx, ry);
    });
    list.add_controller(click);
    let pick = gtk::GestureClick::builder().button(gdk::BUTTON_PRIMARY).build();
    pick.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = Rc::downgrade(shell);
    pick.connect_pressed(move |gesture, _, _, y| {
        let (Some(shell), Some(list)) = (weak.upgrade(), gesture.widget().and_downcast::<gtk::ListBox>()) else { return };
        let item = list.row_at_y(y as i32).and_then(|r| row_item(&r));
        let mods = gesture.current_event_state();
        let toggle = mods.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::META_MASK);
        let run = mods.contains(gdk::ModifierType::SHIFT_MASK);
        let Some(item) = item.filter(|_| toggle || run) else {
            // (a plain click: what's picked let go of; the next Shift-click's run from here)
            let let_go = PICKS.with_borrow_mut(|(picked, _, anchor)| {
                *anchor = list.row_at_y(y as i32).and_then(|r| row_item(&r));
                !std::mem::take(picked).is_empty()
            });
            if let_go {
                mark_all(&list);
            }
            return;
        };
        gesture.set_state(gtk::EventSequenceState::Claimed);
        let open = shell.view.borrow().selected_chat.clone();
        let ids: Vec<HostItem> = chat_rows(&list).iter().filter_map(row_item).collect();
        PICKS.with_borrow_mut(|(picked, _, anchor)| {
            // (the open chat the first of them, as a list's selection is)
            if picked.is_empty()
                && let Some(open) = open.filter(|o| *o != item)
            {
                picked.push(open);
            }
            match (run, anchor.as_ref().and_then(|a| ids.iter().position(|i| i == a)), ids.iter().position(|i| *i == item)) {
                (true, Some(a), Some(b)) => {
                    for i in &ids[a.min(b)..=a.max(b)] {
                        if !picked.contains(i) {
                            picked.push(i.clone());
                        }
                    }
                }
                // (Shift with nothing to run from: nothing)
                (true, _, _) => {}
                _ if picked.contains(&item) => picked.retain(|p| *p != item),
                _ => picked.push(item.clone()),
            }
            *anchor = Some(item);
        });
        mark_all(&list);
    });
    list.add_controller(pick);
}

/// What the menu needs of a chat, read as it's opened.
/// What the menu needs of a chat (client_core::row_menu's, as every head reads it).
type Info = client_core::row_menu::RowFacts;

fn read_info(shell: &Shell, item: &HostItem, depth: usize) -> Option<Info> {
    shell.network.read(|app| Info::read(app, item, depth))
}


fn show(shell: &Rc<Shell>, list: &gtk::ListBox, row: &gtk::ListBoxRow, item: HostItem, x: f64, y: f64) {
    use client_core::row_menu::{self as rm, RowAction};
    let actions = gio::SimpleActionGroup::new();
    let picked: Vec<HostItem> = PICKS.with_borrow(|(p, _, _)| p.clone());
    let cut: Vec<HostItem> = PICKS.with_borrow(|(_, c, _)| c.clone());
    let list_w = list.downgrade();
    // (what's in it is client_core::row_menu's, as every head shows it; what each item does is here)
    let several = picked.contains(&item) && picked.len() > 1;
    let (entries, info) = if several {
        (rm::picked_menu(picked.len()), None)
    } else {
        let Some(info) = read_info(shell, &item, row_depth(row)) else { return };
        let settings = shell.settings.current();
        let groups = shell.network.read(|app| rm::groups_menu(app, &settings, &item));
        (rm::menu(&info, groups, cut.len()), Some(Rc::new(info)))
    };
    let run: Rc<dyn Fn(&Rc<Shell>, RowAction)> = {
        let (info, picked, list_w) = (info.clone(), picked.clone(), list_w.clone());
        Rc::new(move |shell, action| do_action(shell, info.as_ref(), &picked, &list_w, action))
    };
    let menu = build_menu(shell, &entries, &actions, &run, &mut 0);
    popup(list, row, &actions, &menu, x, y);
}

/// The menu's sections as a gio menu, each item an action of its own in actions (n: the next action's number); a
/// group's item Move to Group's stateful action, its own ticked.
fn build_menu(
    shell: &Rc<Shell>,
    sections: &[Vec<client_core::row_menu::Entry>],
    actions: &gio::SimpleActionGroup,
    run: &Rc<dyn Fn(&Rc<Shell>, client_core::row_menu::RowAction)>,
    n: &mut usize,
) -> gio::Menu {
    use client_core::row_menu::{Entry, RowAction};
    let menu = gio::Menu::new();
    for section in sections {
        let part = gio::Menu::new();
        for entry in section {
            match entry {
                Entry::Item { label, action, enabled } => {
                    *n += 1;
                    let name = format!("a{n}");
                    let act = gio::SimpleAction::new(&name, None);
                    act.set_enabled(*enabled);
                    let (weak, run, action) = (Rc::downgrade(shell), run.clone(), action.clone());
                    act.connect_activate(move |_, _| {
                        if let Some(shell) = weak.upgrade() {
                            run(&shell, action.clone());
                        }
                    });
                    actions.add_action(&act);
                    part.append_item(&gio::MenuItem::new(Some(label), Some(&format!("row.{name}"))));
                }
                Entry::Submenu { label, sections } => {
                    let sub = build_menu(shell, sections, actions, run, n);
                    part.append_submenu(Some(label), &sub);
                }
                Entry::Group { label, action, ticked } => {
                    let RowAction::MoveToGroup(group) = action else { continue };
                    // (one stateful action for them all, its state the chat's group: ticked)
                    if actions.lookup_action("move-group").is_none() {
                        // (no group's name to start: none ticked till one's the chat's, not No Group's "")
                        let act = gio::SimpleAction::new_stateful("move-group", Some(glib::VariantTy::STRING), &"\u{1}".to_variant());
                        let (weak, run) = (Rc::downgrade(shell), run.clone());
                        act.connect_activate(move |act, target| {
                            let (Some(shell), Some(group)) = (weak.upgrade(), target.and_then(|t| t.get::<String>())) else { return };
                            act.set_state(&group.to_variant());
                            run(&shell, RowAction::MoveToGroup(group));
                        });
                        actions.add_action(&act);
                    }
                    if *ticked && let Some(act) = actions.lookup_action("move-group") {
                        act.change_state(&group.to_variant());
                    }
                    let item = gio::MenuItem::new(Some(&label.replace('_', "__")), None);
                    item.set_action_and_target_value(Some("row.move-group"), Some(&group.to_variant()));
                    part.append_item(&item);
                }
            }
        }
        if part.n_items() > 0 {
            menu.append_section(None, &part);
        }
    }
    menu
}

/// What an item picked does: info, the chat right-clicked (None: several picked); picked, those picked.
fn do_action(
    shell: &Rc<Shell>,
    info: Option<&Rc<Info>>,
    picked: &[HostItem],
    list: &glib::WeakRef<gtk::ListBox>,
    action: client_core::row_menu::RowAction,
) {
    use client_core::row_menu::RowAction as A;
    match action {
        A::ArchivePicked => return archive_picked(shell, picked, list),
        A::TrashPicked => return ask_trash_picked(shell, picked, list),
        A::Cut => {
            PICKS.with_borrow_mut(|(picked, cut, _)| *cut = std::mem::take(picked));
            if let Some(l) = list.upgrade() {
                mark_all(&l);
            }
            return;
        }
        _ => {}
    }
    let Some(i) = info else { return };
    match action {
        A::Rename => rename(shell, i),
        A::NewSession => {
            let mine = shell.here().as_deref() == Some(i.item.host.as_str());
            let folder = i.cwd.clone().filter(|f| !mine || std::path::Path::new(f).is_dir());
            shell.new_child_chat(&i.item, folder.map(PathBuf::from).unwrap_or_default());
        }
        A::BotSettings => crate::dialogs::bot_settings_dialog(shell, &i.item.host, &i.item.id),
        A::Unbot => host_does(shell, &i.item, "bot", |c, id| async move { c.set_bot(&id, None).await }),
        A::Rotate => rotate(shell, &i.item, false, false),
        A::Demote => rotate(shell, &i.item, true, false),
        A::Access => crate::settings::access::chat_dialog(shell, &i.item.host, &i.item.id, &i.bot.clone().unwrap_or_else(|| i.title.clone())),
        A::Persist => host_does(shell, &i.item, "persist", |c, id| async move { c.persist_chat(&id).await }),
        A::Archive | A::Unarchive => {
            let archived = action == A::Unarchive;
            host_does(shell, &i.item, if archived { "unarchive" } else { "archive" }, move |c, id| async move {
                c.archive_chat(&id, !archived).await
            })
        }
        A::Stop => host_does(shell, &i.item, "stop", |c, id| async move { c.stop_chat(&id).await }),
        A::Trash => ask_trash(shell, &i.item, &i.title),
        A::Hide => {
            let id = i.item.id.clone();
            let updated = shell.network.read(|app| {
                app.hosts.remotes.get(&i.item.host)?.chats.iter().find(|c| c.id == id)?.updated.clone().flatten()
            });
            let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
            let hidden = client_core::state::HiddenChat { updated: updated.and_then(|n| n.as_f64()), dead: Some(true), at: Some(at) };
            let _ = shell.settings.update(|s| {
                s.hidden_remote.get_or_insert_with(Default::default).insert(id.clone(), hidden);
            });
            // (the open chat taken off the list: a new one in its place, as Python's)
            if shell.view.borrow().selected_chat.as_ref() == Some(&i.item) {
                let cwd = shell.cwd.borrow().clone();
                shell.new_chat(cwd);
            }
        }
        A::Paste => paste_cut(shell, i, list),
        A::MoveToGroup(group) => move_to_group(shell, &[i.item.id.clone()], &group),
        A::NewGroup => ask_new_group(shell, Some(i.item.id.clone())),
        A::ArchivePicked | A::TrashPicked | A::Cut => {}
    }
}

fn move_to_group(shell: &Rc<Shell>, ids: &[String], group: &str) {
    let _ = shell.settings.update(|s| {
        let groups = s.chat_groups.get_or_insert_with(Default::default);
        for id in ids {
            groups.insert(id.clone(), group.to_owned());
        }
    });
}

/// A group's menu (the Groups filter's right-click, sessionsidebar.group_menu): Rename Group…, Delete Group.
/// Only a group the settings hold (made, or a chat's): not a host's own, as Claude Desktop's.
pub(crate) fn group_menu(shell: &Rc<Shell>, group: &str, row: &gtk::Widget, x: f64, y: f64) {
    let s = shell.settings.current();
    let ours = s.group_names.as_ref().is_some_and(|g| g.iter().any(|g| g == group))
        || s.chat_groups.as_ref().is_some_and(|g| g.values().any(|v| v == group));
    if !ours || group.is_empty() {
        return;
    }
    let actions = gio::SimpleActionGroup::new();
    let rename = gio::SimpleAction::new("rename", None);
    let (weak, name) = (Rc::downgrade(shell), group.to_owned());
    rename.connect_activate(move |_, _| {
        if let Some(shell) = weak.upgrade() {
            ask_rename_group(&shell, &name);
        }
    });
    actions.add_action(&rename);
    let delete = gio::SimpleAction::new("delete", None);
    let (weak, name) = (Rc::downgrade(shell), group.to_owned());
    delete.connect_activate(move |_, _| {
        if let Some(shell) = weak.upgrade() {
            delete_group(&shell, &name);
        }
    });
    actions.add_action(&delete);
    row.insert_action_group("group", Some(&actions));
    let menu = gio::Menu::new();
    menu.append(Some(&format!("{}…", say("sidebar.rename_group_ellipsis", &[]))), Some("group.rename"));
    menu.append(Some(&say("sidebar.delete_group", &[])), Some("group.delete"));
    let popover = gtk::PopoverMenu::from_model(Some(&menu));
    popover.set_has_arrow(false);
    popover.set_parent(row);
    popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    popover.connect_closed(|p| {
        let p = p.clone();
        glib::idle_add_local_once(move || {
            if p.parent().is_some() {
                p.unparent();
            }
        });
    });
    popover.popup();
}

/// Rename Group…: its new name asked for (its old one picked, typed over); its chats moved into it, the Groups filter
/// picking it still. Blank, or the same, does nothing.
fn ask_rename_group(shell: &Rc<Shell>, old: &str) {
    shell.sidebar.groups_menu.popdown();
    let entry = gtk::Entry::builder().text(old).activates_default(true).width_chars(28).build();
    let dialog = adw::AlertDialog::builder()
        .heading(say("new_session.rename_group", &[]))
        .extra_child(&entry)
        .default_response("rename")
        .close_response("cancel")
        .build();
    dialog.add_response("cancel", &say("common.cancel", &[]));
    dialog.add_response("rename", &say("common.rename", &[]));
    dialog.set_response_appearance("rename", adw::ResponseAppearance::Suggested);
    let (weak, old_name, typed) = (Rc::downgrade(shell), old.to_owned(), entry.clone());
    dialog.connect_response(Some("rename"), move |_, _| {
        let Some(shell) = weak.upgrade() else { return };
        let Some(new) = client_core::row_menu::group_name(&typed.text()).filter(|n| *n != old_name) else { return };
        let _ = shell.settings.update(|s| client_core::row_menu::rename_group(s, &old_name, &new));
        {
            let mut view = shell.view.borrow_mut();
            if view.sidebar_groups.remove(&old_name) {
                view.sidebar_groups.insert(new);
            }
        }
        shell.sidebar.refresh(&shell);
    });
    dialog.present(Some(&shell.window));
    crate::widgets::focus_all(&entry);
}

/// Delete Group: its chats in none, said with Undo, which puts back it and its chats as they were
/// (sessionsidebar.delete_group_with_undo).
fn delete_group(shell: &Rc<Shell>, name: &str) {
    shell.sidebar.groups_menu.popdown();
    let mut before = None;
    let _ = shell.settings.update(|s| {
        before = Some(client_core::row_menu::GroupsBefore::of(s, name));
        client_core::row_menu::delete_group(s, name);
    });
    let picked = shell.view.borrow_mut().sidebar_groups.remove(name);
    shell.sidebar.refresh(shell);
    let Some(before) = before else { return };
    let toast = adw::Toast::builder()
        .title(glib::markup_escape_text(&say("sidebar.group_deleted", &[("name", name.into())])).as_str())
        .button_label(say("common.undo", &[]))
        .timeout(5)
        .build();
    let (weak, before) = (Rc::downgrade(shell), RefCell::new(Some(before)));
    toast.connect_button_clicked(move |_| {
        let (Some(shell), Some(before)) = (weak.upgrade(), before.take()) else { return };
        let name = before.name().to_owned();
        let _ = shell.settings.update(|s| before.restore(s));
        if picked {
            shell.view.borrow_mut().sidebar_groups.insert(name);
        }
        shell.sidebar.refresh(&shell);
    });
    crate::dialogs::window_toast(toast);
}

/// New Group…: a group's name asked for (blank does nothing), made, and the chat moved to it, if one's given.
fn ask_new_group(shell: &Rc<Shell>, chat: Option<String>) {
    let entry = gtk::Entry::builder().activates_default(true).width_chars(28).build();
    let dialog = adw::AlertDialog::builder()
        .heading(say("new_session.new_group", &[]))
        .extra_child(&entry)
        .default_response("ok")
        .close_response("cancel")
        .build();
    dialog.add_response("cancel", &say("common.cancel", &[]));
    dialog.add_response("ok", &say("common.create", &[]));
    dialog.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    let weak = Rc::downgrade(shell);
    dialog.connect_response(Some("ok"), move |_, _| {
        let Some(shell) = weak.upgrade() else { return };
        let name = entry.text().split_whitespace().collect::<Vec<_>>().join(" ");
        if name.is_empty() {
            return;
        }
        let _ = shell.settings.update(|s| {
            let made = s.group_names.get_or_insert_with(Vec::new);
            if !made.contains(&name) {
                made.push(name.clone());
            }
        });
        if let Some(id) = &chat {
            move_to_group(&shell, std::slice::from_ref(id), &name);
        }
    });
    dialog.present(Some(&shell.window));
}

fn popup(list: &gtk::ListBox, row: &gtk::ListBoxRow, actions: &gio::SimpleActionGroup, menu: &gio::Menu, x: f64, y: f64) {
    list.insert_action_group("row", Some(actions));
    let popover = gtk::PopoverMenu::from_model(Some(menu));
    popover.set_parent(row);
    popover.set_has_arrow(false);
    popover.set_halign(gtk::Align::Start);
    popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    let held = popover.downgrade();
    row.connect_unrealize(move |_| {
        if let Some(p) = held.upgrade()
            && p.parent().is_some()
        {
            p.popdown();
            p.unparent();
        }
    });
    popover.connect_closed(|p| {
        let p = p.clone();
        glib::idle_add_local_once(move || {
            if p.parent().is_some() {
                p.unparent();
            }
        });
    });
    popover.popup();
}

/// An op on a chat by its host; a refusal said with Python's words, the list refreshed after.
fn host_does<F, Fut, T>(shell: &Rc<Shell>, item: &HostItem, op: &'static str, run: F)
where
    F: FnOnce(client_core::connection::Client, String) -> Fut,
    Fut: std::future::Future<Output = Result<T, client_core::connection::Error>> + Send + 'static,
    T: Send + 'static,
{
    let Some(client) = shell.network.client(&item.host) else { return };
    let host = host_name(shell, &item.host);
    let fut = run(client, item.id.clone());
    let task = tokio::spawn(async move {
        Ok::<_, client_core::connection::Error>(fut.await.map(|_| ()).map_err(|e| {
            say("trash.host_refused", &[("op", op.into()), ("host", host.as_str().into()), ("why", e.to_string().as_str().into())])
        }))
    });
    shell.finish(task, |shell, done| {
        if let Err(said) = done {
            shell.noted(said);
        }
        shell.refresh();
    });
}

fn host_name(shell: &Shell, key: &str) -> String {
    shell
        .network
        .read(|app| app.hosts.remotes.get(key).and_then(|r| r.label().map(str::to_owned)))
        .unwrap_or_else(|| key.to_owned())
}

/// Rotate, or Demote: asked of the host; one it refuses as its Bot's still running something in the background,
/// asked again with Rotate Anyway, saying what.
fn rotate(shell: &Rc<Shell>, item: &HostItem, demote: bool, anyway: bool) {
    let Some(client) = shell.network.client(&item.host) else { return };
    let (id, host) = (item.id.clone(), host_name(shell, &item.host));
    let task = tokio::spawn(async move { Ok::<_, client_core::connection::Error>(client.rotate_bot(&id, demote, anyway).await) });
    let item = item.clone();
    shell.finish(task, move |shell, done| {
        match done {
            Err(e) if e.code() == Some(&client_core::wire::types::ErrorCode::BackgroundRunning) && !anyway => {
                let what = e.detail().unwrap_or_default().to_owned();
                // (what's running, as its host lists it (its session's commands in the background), drawn as the
                // Processes page's rows, each with its Stop where the host takes control (BaudeInternal#616); the
                // host's own words where its listing has none)
                let (running, control) = shell.network.read(|app| {
                    let running: Vec<_> = app
                        .session(&item)
                        .and_then(|s| s.commands.clone())
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|c| c.background == Some(true))
                        .collect();
                    let control = app
                        .hosts
                        .remotes
                        .get(&item.host)
                        .and_then(|r| r.info.as_ref()?.ops.clone())
                        .is_none_or(|ops| ops.iter().any(|o| o == "control"));
                    (running, control)
                });
                let body = if running.is_empty() {
                    say("sidebar.rotate_anyway_body", &[("what", what.as_str().into())])
                } else {
                    say("sidebar.rotate_anyway_stops", &[])
                };
                let dialog = adw::AlertDialog::builder()
                    .heading(say("sidebar.rotate_anyway_heading", &[]))
                    .body(body)
                    .default_response("cancel")
                    .close_response("cancel")
                    .build();
                if !running.is_empty() {
                    let client = control.then(|| shell.network.client(&item.host)).flatten();
                    dialog.set_extra_child(Some(&crate::side_panel::processes::running_rows(&running, &item.id, client)));
                }
                dialog.add_response("cancel", &say("common.cancel", &[]));
                dialog.add_response("go", &say("sidebar.rotate_anyway", &[]));
                dialog.set_response_appearance("go", adw::ResponseAppearance::Destructive);
                let weak = Rc::downgrade(shell);
                dialog.connect_response(Some("go"), move |_, _| {
                    if let Some(shell) = weak.upgrade() {
                        rotate(&shell, &item, demote, true);
                    }
                });
                dialog.present(Some(&shell.window));
            }
            Err(e) => shell.noted(say(
                "trash.host_refused",
                &[("op", "rotate".into()), ("host", host.as_str().into()), ("why", e.to_string().as_str().into())],
            )),
            Ok(()) => {}
        }
        shell.refresh();
    });
}

/// Rename…: a chat's title, or a Bot's name, asked for (its words one space apart, 80 characters at most).
fn rename(shell: &Rc<Shell>, info: &Info) {
    let entry = gtk::Entry::builder()
        .text(info.bot.clone().unwrap_or_else(|| info.title.clone()))
        .activates_default(true)
        .width_chars(30)
        .build();
    let dialog = adw::AlertDialog::builder()
        .heading(say(if info.bot.is_some() { "sidebar.rename_bot" } else { "sidebar.rename_session" }, &[]))
        .extra_child(&entry)
        .default_response("rename")
        .close_response("cancel")
        .build();
    dialog.add_response("cancel", &say("common.cancel", &[]));
    dialog.add_response("rename", &say("common.rename", &[]));
    dialog.set_response_appearance("rename", adw::ResponseAppearance::Suggested);
    let (weak, item, bot, typed) = (Rc::downgrade(shell), info.item.clone(), info.bot.is_some(), entry.clone());
    dialog.connect_response(Some("rename"), move |_, _| {
        let Some(shell) = weak.upgrade() else { return };
        let name: String = typed.text().split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect();
        if name.is_empty() {
            return;
        }
        if bot {
            // (a Bot's name, its picture left as it is)
            let fields = BotFields { name, ..Default::default() };
            host_does(&shell, &item, "bot", move |c, id| async move { c.set_bot(&id, Some(fields)).await });
        } else {
            host_does(&shell, &item, "rename", move |c, id| async move { c.rename_chat(&id, &name).await });
        }
    });
    dialog.present(Some(&shell.window));
    crate::widgets::focus_all(&entry);
}

pub(crate) fn ask_trash(shell: &Rc<Shell>, item: &HostItem, title: &str) {
    let mine = shell.here().as_deref() == Some(item.host.as_str());
    let host = host_name(shell, &item.host);
    let place = if mine { say("trash.yours", &[]) } else { say("trash.on_host", &[("host", host.as_str().into())]) };
    let title = if title.is_empty() { say("trash.this_session", &[]) } else { title.to_owned() };
    let dialog = adw::AlertDialog::builder()
        .heading(say("trash.heading", &[("title", title.as_str().into())]))
        .body(say("trash.body", &[("where", place.as_str().into())]))
        .default_response("cancel")
        .close_response("cancel")
        .build();
    dialog.add_response("cancel", &say("common.cancel", &[]));
    dialog.add_response("trash", &say("trash.move", &[]));
    dialog.set_response_appearance("trash", adw::ResponseAppearance::Destructive);
    let (weak, item) = (Rc::downgrade(shell), item.clone());
    dialog.connect_response(Some("trash"), move |_, _| {
        if let Some(shell) = weak.upgrade() {
            host_does(&shell, &item, "delete", |c, id| async move { c.trash_chat(&id).await });
        }
    });
    dialog.present(Some(&shell.window));
}

/// Archive N Chats: every one picked archived, but those at a turn or whose host isn't there (left picked, said).
fn archive_picked(shell: &Rc<Shell>, picked: &[HostItem], list: &glib::WeakRef<gtk::ListBox>) {
    let mut left = Vec::new();
    for item in picked {
        match read_info(shell, item, 0) {
            Some(info) if info.alive && !info.busy => {
                host_does(shell, item, "archive", |c, id| async move { c.archive_chat(&id, true).await });
            }
            // (gone from its host's list since: let go of)
            None => {}
            Some(_) => left.push(item.clone()),
        }
    }
    let n = left.len();
    PICKS.with_borrow_mut(|(p, _, _)| *p = left);
    if let Some(l) = list.upgrade() {
        mark_all(&l);
    }
    if n > 0 {
        shell.noted(say("sidebar.bulk_left", &[("n", (n as i64).into())]));
    }
}

/// Move N Chats to Trash…: asked once, every one picked whose host is there trashed.
fn ask_trash_picked(shell: &Rc<Shell>, picked: &[HostItem], list: &glib::WeakRef<gtk::ListBox>) {
    let there: Vec<HostItem> =
        picked.iter().filter(|i| read_info(shell, i, 0).is_some_and(|info| info.alive)).cloned().collect();
    if there.is_empty() {
        return;
    }
    let dialog = adw::AlertDialog::builder()
        .heading(say("sidebar.trash_n_heading", &[("n", (there.len() as i64).into())]))
        .body(say("sidebar.trash_n_body", &[]))
        .default_response("cancel")
        .close_response("cancel")
        .build();
    dialog.add_response("cancel", &say("common.cancel", &[]));
    dialog.add_response("trash", &say("trash.move", &[]));
    dialog.set_response_appearance("trash", adw::ResponseAppearance::Destructive);
    let (weak, list) = (Rc::downgrade(shell), list.clone());
    dialog.connect_response(Some("trash"), move |_, _| {
        let Some(shell) = weak.upgrade() else { return };
        for item in &there {
            host_does(&shell, item, "delete", |c, id| async move { c.trash_chat(&id).await });
        }
        PICKS.with_borrow_mut(|(p, _, _)| p.clear());
        if let Some(l) = list.upgrade() {
            mark_all(&l);
        }
    });
    dialog.present(Some(&shell.window));
}

/// Paste N Chats Here: the chats cut, put under this Bot (its host's nest): those on its host; the rest said, left
/// cut.
fn paste_cut(shell: &Rc<Shell>, bot: &Info, list: &glib::WeakRef<gtk::ListBox>) {
    let cut: Vec<HostItem> = PICKS.with_borrow(|(_, c, _)| c.clone());
    let (here, away): (Vec<_>, Vec<_>) = cut.into_iter().partition(|i| i.host == bot.item.host);
    for item in &here {
        let under = bot.item.id.clone();
        host_does(shell, item, "nest", move |c, id| async move { c.nest_chat(&id, &under).await });
    }
    let n = away.len();
    PICKS.with_borrow_mut(|(_, c, _)| *c = away);
    if let Some(l) = list.upgrade() {
        mark_all(&l);
    }
    if n > 0 {
        shell.noted(say(
            "sidebar.paste_other_host",
            &[("n", (n as i64).into()), ("bot", bot.bot.clone().unwrap_or_else(|| say("sidebar.bot", &[])).as_str().into())],
        ));
    }
}

/// The open chat's row's menu, opened, or the nth row's (the row-menu and row-menu:N scenes).
pub fn open_selected(shell: &Rc<Shell>, list: &gtk::ListBox, nth: Option<usize>) {
    let selected = shell.view.borrow().selected_chat.clone();
    for (at, row) in chat_rows(list).into_iter().enumerate() {
        let item = row_item(&row);
        if let Some(item) = item.filter(|i| nth.map_or(selected.as_ref() == Some(i), |n| n == at)) {
            show(shell, list, &row, item, 40.0, 10.0);
            return;
        }
    }
}
