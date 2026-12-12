//! A chat's row's right-click menu (sidebarmenu.SidebarMenu.show_menu): Rename…, New session (in its folder, on its
//! host), Archive or Unarchive, Stop while it's at a turn, Move to Trash…; each done by its host.

use std::{path::PathBuf, rc::Rc};

use client_core::{copy::say, state::HostItem};
use gtk::{gdk, gio, glib};
use gtk4 as gtk;
use libadwaita::{self as adw, prelude::*};

use crate::app::Shell;

/// The list's rows given their menu, on a secondary click (once, for the whole list).
pub fn wire(shell: &Rc<Shell>, list: &gtk::ListBox) {
    let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
    let weak = Rc::downgrade(shell);
    click.connect_pressed(move |gesture, _, x, y| {
        let (Some(shell), Some(list)) = (weak.upgrade(), gesture.widget().and_downcast::<gtk::ListBox>()) else { return };
        let Some(row) = list.row_at_y(y as i32) else { return };
        // SAFETY: "item" is only set by Sidebar::row, always a HostItem.
        let Some(item) = (unsafe { row.data::<HostItem>("item").map(|i| i.as_ref().clone()) }) else { return };
        gesture.set_state(gtk::EventSequenceState::Claimed);
        let (rx, ry) = list.translate_coordinates(&row, x, y).unwrap_or((x, y));
        show(&shell, &list, &row, item, rx, ry);
    });
    list.add_controller(click);
}

/// The open chat's row's menu, opened (the row-menu scene).
pub fn open_selected(shell: &Rc<Shell>, list: &gtk::ListBox) {
    let Some(selected) = shell.view.borrow().selected_chat.clone() else { return };
    let mut child = list.first_child();
    while let Some(widget) = child {
        if let Some(row) = widget.downcast_ref::<gtk::ListBoxRow>()
            // SAFETY: as in wire.
            && unsafe { row.data::<HostItem>("item").is_some_and(|i| *i.as_ref() == selected) }
        {
            show(shell, list, row, selected, 40.0, 10.0);
            return;
        }
        child = widget.next_sibling();
    }
}

/// The menu, at the row where it was clicked; its actions on the list, which outlives the row (the sidebar puts a new
/// row in a changed chat's place, which may be while the menu's open: the menu's then closed and let go).
fn show(shell: &Rc<Shell>, list: &gtk::ListBox, row: &gtk::ListBoxRow, item: HostItem, x: f64, y: f64) {
    let Some((title, cwd, archived, busy, alive)) = shell.network.read(|app| {
        let chat = app.session(&item)?;
        let alive = app.hosts.remotes.get(&item.host).is_some_and(|r| r.client.is_some());
        Some((
            client_core::desktop::chat_title(chat),
            chat.cwd.clone().flatten(),
            chat.archived == Some(true),
            matches!(chat.state, Some(client_core::wire::types::SessionState::Working | client_core::wire::types::SessionState::Waiting)),
            alive,
        ))
    }) else {
        return;
    };
    let menu = gio::Menu::new();
    let actions = gio::SimpleActionGroup::new();
    let mut add = |label: String, name: &str, run: Box<dyn Fn(&Rc<Shell>)>| {
        menu.append(Some(&label), Some(&format!("row.{name}")));
        let action = gio::SimpleAction::new(name, None);
        let weak = Rc::downgrade(shell);
        action.connect_activate(move |_, _| {
            if let Some(shell) = weak.upgrade() {
                run(&shell);
            }
        });
        actions.add_action(&action);
    };
    if alive {
        let (it, t) = (item.clone(), title.clone());
        add(say("common.rename", &[]), "rename", Box::new(move |shell| rename(shell, &it, &t)));
        // (a folder of this machine's that's gone: the chat's host's home, as the heading's + does)
        let mine = shell.here().as_deref() == Some(item.host.as_str());
        let cwd = cwd.filter(|folder| !mine || std::path::Path::new(folder).is_dir());
        let (host, folder) = (item.host.clone(), cwd.clone());
        add(say("sidebar.new_session", &[]), "new-session", Box::new(move |shell| {
            shell.new_chat_on(&host, folder.clone().map(PathBuf::from).unwrap_or_default());
        }));
        let it = item.clone();
        add(say(if archived { "sidebar.unarchive" } else { "sidebar.archive" }, &[]), "archive", Box::new(move |shell| {
            let it = it.clone();
            host_does(shell, &it, if archived { "unarchive" } else { "archive" }, move |client, id| async move {
                client.archive_chat(&id, !archived).await
            });
        }));
        if busy {
            let it = item.clone();
            add(say("common.stop", &[]), "stop", Box::new(move |shell| {
                host_does(shell, &it, "stop", |client, id| async move { client.stop_chat(&id).await });
            }));
        }
        let (it, t) = (item.clone(), title.clone());
        add(say("trash.move", &[]), "trash", Box::new(move |shell| ask_trash(shell, &it, &t)));
    }
    if menu.n_items() == 0 {
        return;
    }
    list.insert_action_group("row", Some(&actions));
    let popover = gtk::PopoverMenu::from_model(Some(&menu));
    popover.set_parent(row);
    let held = popover.downgrade();
    row.connect_unrealize(move |_| {
        if let Some(popover) = held.upgrade()
            && popover.parent().is_some()
        {
            popover.popdown();
            popover.unparent();
        }
    });
    popover.set_has_arrow(false);
    popover.set_halign(gtk::Align::Start);
    popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    popover.connect_closed(|popover| {
        let popover = popover.clone();
        // (unparented once it's closed and its item's action has run)
        glib::idle_add_local_once(move || {
            if popover.parent().is_some() {
                popover.unparent();
            }
        });
    });
    popover.popup();
}

/// An op on a chat by its host, what it says if it refuses said as Python's toast did, the list refreshed after.
fn host_does<F, Fut, T>(shell: &Rc<Shell>, item: &HostItem, op: &'static str, run: F)
where
    F: FnOnce(client_core::connection::Client, String) -> Fut,
    Fut: std::future::Future<Output = Result<T, client_core::connection::Error>> + Send + 'static,
    T: Send + 'static,
{
    let Some(client) = shell.network.client(&item.host) else { return };
    let host = shell
        .network
        .read(|app| app.hosts.remotes.get(&item.host).and_then(|r| r.label().map(str::to_owned)))
        .unwrap_or_else(|| item.host.clone());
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

fn rename(shell: &Rc<Shell>, item: &HostItem, title: &str) {
    let entry = gtk::Entry::builder().text(title).activates_default(true).width_chars(30).build();
    let dialog = adw::AlertDialog::builder()
        .heading(say("sidebar.rename_session", &[]))
        .extra_child(&entry)
        .default_response("rename")
        .close_response("cancel")
        .build();
    dialog.add_response("cancel", &say("common.cancel", &[]));
    dialog.add_response("rename", &say("common.rename", &[]));
    dialog.set_response_appearance("rename", adw::ResponseAppearance::Suggested);
    let (weak, item) = (Rc::downgrade(shell), item.clone());
    dialog.connect_response(Some("rename"), move |_, _| {
        let Some(shell) = weak.upgrade() else { return };
        // (its words one space apart, 80 characters at most, as Python's)
        let name: String = entry.text().split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect();
        if name.is_empty() {
            return;
        }
        host_does(&shell, &item, "rename", move |client, id| async move { client.rename_chat(&id, &name).await });
    });
    dialog.present(Some(&shell.window));
}

fn ask_trash(shell: &Rc<Shell>, item: &HostItem, title: &str) {
    let mine = shell.here().as_deref() == Some(item.host.as_str());
    let host = shell
        .network
        .read(|app| app.hosts.remotes.get(&item.host).and_then(|r| r.label().map(str::to_owned)))
        .unwrap_or_else(|| item.host.clone());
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
            host_does(&shell, &item, "delete", |client, id| async move { client.trash_chat(&id).await });
        }
    });
    dialog.present(Some(&shell.window));
}
