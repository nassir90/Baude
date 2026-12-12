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
struct Info {
    item: HostItem,
    title: String,
    cwd: Option<String>,
    archived: bool,
    busy: bool,
    /// Its host there and active.
    alive: bool,
    bot: Option<String>,
    bot_of: bool,
    child_clock: bool,
    taken_up: bool,
    top: bool,
    /// Its host takes these ops (a host giving none takes them all).
    ops: Option<Vec<String>>,
}

impl Info {
    fn takes(&self, op: &str) -> bool {
        self.ops.as_ref().is_none_or(|ops| ops.iter().any(|o| o == op))
    }

    fn read(shell: &Shell, item: &HostItem, depth: usize) -> Option<Self> {
        shell.network.read(|app| {
            let remote = app.hosts.remotes.get(&item.host)?;
            let chat = remote.chats.iter().find(|c| c.id == item.id)?;
            Some(Info {
                item: item.clone(),
                title: client_core::desktop::chat_title(chat),
                cwd: chat.cwd.clone().flatten(),
                archived: chat.archived == Some(true),
                busy: matches!(
                    chat.state,
                    Some(client_core::wire::types::SessionState::Working | client_core::wire::types::SessionState::Waiting)
                ),
                alive: remote.alive() && remote.client.is_some(),
                bot: chat.bot.clone().flatten().map(|b| b.name),
                bot_of: chat.bot_of.as_ref().is_some_and(Option::is_some),
                child_clock: chat.bot_child_archive_at.as_ref().is_some_and(Option::is_some),
                taken_up: chat.taken_up != Some(false),
                top: depth == 0,
                ops: remote.info.as_ref().and_then(|i| i.ops.clone()),
            })
        })
    }
}

/// The menu's actions: a name, its label, whether it's enabled, and what it does.
type Act = Box<dyn Fn(&Rc<Shell>)>;

fn show(shell: &Rc<Shell>, list: &gtk::ListBox, row: &gtk::ListBoxRow, item: HostItem, x: f64, y: f64) {
    let actions = gio::SimpleActionGroup::new();
    let add = |name: &str, enabled: bool, run: Act| {
        let action = gio::SimpleAction::new(name, None);
        action.set_enabled(enabled);
        let weak = Rc::downgrade(shell);
        action.connect_activate(move |_, _| {
            if let Some(shell) = weak.upgrade() {
                run(&shell);
            }
        });
        actions.add_action(&action);
    };
    let item_of = |label: String, name: &str| gio::MenuItem::new(Some(&label), Some(&format!("row.{name}")));
    let menu = gio::Menu::new();
    let picked: Vec<HostItem> = PICKS.with_borrow(|(p, _, _)| p.clone());
    let list_w = list.downgrade();

    if picked.contains(&item) && picked.len() > 1 {
        // (several picked: the menu's for them all)
        let n = picked.len() as i64;
        let (p, l) = (picked.clone(), list_w.clone());
        add("bulk-archive", true, Box::new(move |shell| archive_picked(shell, &p, &l)));
        let (p, l) = (picked.clone(), list_w.clone());
        add("bulk-trash", true, Box::new(move |shell| ask_trash_picked(shell, &p, &l)));
        let l = list_w.clone();
        add("cut", true, Box::new(move |_| {
            PICKS.with_borrow_mut(|(picked, cut, _)| *cut = std::mem::take(picked));
            if let Some(l) = l.upgrade() {
                mark_all(&l);
            }
        }));
        menu.append_item(&item_of(say("sidebar.archive_n", &[("n", n.into())]), "bulk-archive"));
        menu.append_item(&item_of(say("sidebar.trash_n", &[("n", n.into())]), "bulk-trash"));
        menu.append_item(&item_of(say("sidebar.cut", &[]), "cut"));
        popup(list, row, &actions, &menu, x, y);
        return;
    }

    let Some(info) = Info::read(shell, &item, row_depth(row)) else { return };
    let info = Rc::new(info);
    // (each action, added once; the menus below name them)
    let i = info.clone();
    add("rename", info.alive, Box::new(move |shell| rename(shell, &i)));
    let i = info.clone();
    add("new-session", info.alive, Box::new(move |shell| {
        let mine = shell.here().as_deref() == Some(i.item.host.as_str());
        let folder = i.cwd.clone().filter(|f| !mine || std::path::Path::new(f).is_dir());
        shell.new_chat_on(&i.item.host, folder.map(PathBuf::from).unwrap_or_default());
    }));
    let i = info.clone();
    add("make-bot", info.alive, Box::new(move |shell| crate::dialogs::bot_settings_dialog(shell, &i.item.host, &i.item.id)));
    let i = info.clone();
    add("unbot", info.alive, Box::new(move |shell| {
        host_does(shell, &i.item, "bot", |c, id| async move { c.set_bot(&id, None).await })
    }));
    let i = info.clone();
    add("rotate", info.alive && !info.busy, Box::new(move |shell| rotate(shell, &i.item, false, false)));
    let i = info.clone();
    add("demote", info.alive && !info.busy, Box::new(move |shell| rotate(shell, &i.item, true, false)));
    let i = info.clone();
    add("access", info.alive, Box::new(move |shell| crate::settings::access::chat_dialog(shell, &i.item.host, &i.item.id, &i.bot.clone().unwrap_or_else(|| i.title.clone()))));
    let i = info.clone();
    add("persist", info.alive, Box::new(move |shell| {
        host_does(shell, &i.item, "persist", |c, id| async move { c.persist_chat(&id).await })
    }));
    let i = info.clone();
    add("archive", info.alive && !info.busy, Box::new(move |shell| {
        let archived = i.archived;
        host_does(shell, &i.item, if archived { "unarchive" } else { "archive" }, move |c, id| async move {
            c.archive_chat(&id, !archived).await
        })
    }));
    let i = info.clone();
    add("stop", info.alive, Box::new(move |shell| {
        host_does(shell, &i.item, "stop", |c, id| async move { c.stop_chat(&id).await })
    }));
    let i = info.clone();
    add("trash", info.alive, Box::new(move |shell| ask_trash(shell, &i.item, &i.title)));
    let i = info.clone();
    add("hide", true, Box::new(move |shell| {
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
    }));
    let cut: Vec<HostItem> = PICKS.with_borrow(|(_, c, _)| c.clone());
    let (i, l) = (info.clone(), list_w.clone());
    add("paste", info.alive, Box::new(move |shell| paste_cut(shell, &i, &l)));
    let groups = group_submenu(shell, &info, &actions);

    let can_be_bot = info.alive
        && info.takes("bot")
        && (info.bot.is_some() || {
            // (a model whose program's told who it is and given a Bot's tools: claude's, pi's, codex's; not Apple's or
            // a local MLX model, which Python's program() named apart)
            let model = shell.network.read(|app| {
                app.hosts.remotes.get(&info.item.host).and_then(|r| r.chats.iter().find(|c| c.id == info.item.id)).and_then(|c| c.model.clone().flatten())
            });
            match model.as_deref() {
                None => true,
                Some(m) if m == "apple" || m.starts_with("mlx") => false,
                Some(m) => matches!(client_core::models::program(m), "claude" | "codex"),
            }
        });
    let can_rotate = info.bot.is_some() && info.alive && info.takes("rotate");

    // (a section of related commands, a rule between it and the next; none if it's empty)
    let section = |entries: Vec<gio::MenuItem>| {
        if !entries.is_empty() {
            let part = gio::Menu::new();
            for e in entries {
                part.append_item(&e);
            }
            menu.append_section(None, &part);
        }
    };
    if !info.alive {
        // (its host not there: only not listed here till it's back)
        menu.append_submenu(Some(&say("sidebar.move_to_group", &[])), &groups);
        menu.append_item(&item_of(say("common.delete", &[]), "hide"));
    } else if info.bot.is_some() && can_be_bot {
        // (a Bot's own menu, in sections)
        if !cut.is_empty() && info.takes("nest") {
            section(vec![item_of(say("sidebar.paste_n", &[("n", (cut.len() as i64).into())]), "paste")]);
        }
        let edit = gio::Menu::new();
        edit.append_item(&item_of(say("common.rename", &[]), "rename"));
        edit.append_item(&item_of(say("sidebar.change_photo", &[]), "make-bot"));
        section(vec![
            item_of(say("sidebar.new_session", &[]), "new-session"),
            item_of(say("bot_settings.settings", &[]), "make-bot"),
            gio::MenuItem::new_submenu(Some(&say("bot_memory.edit", &[])), &edit),
            item_of(say("sidebar.unbot", &[]), "unbot"),
        ]);
        if can_rotate {
            section(vec![item_of(say("sidebar.demote", &[]), "demote"), item_of(say("sidebar.rotate", &[]), "rotate")]);
        }
        let mut moves = vec![gio::MenuItem::new_submenu(Some(&say("sidebar.move_to_group", &[])), &groups)];
        if info.taken_up {
            moves.push(item_of(say("access.title", &[]), "access"));
        }
        if info.busy {
            moves.push(item_of(say("common.stop", &[]), "stop"));
        }
        section(moves);
        let mut last = Vec::new();
        last.push(item_of(say(if info.archived { "sidebar.unarchive" } else { "sidebar.archive" }, &[]), "archive"));
        last.push(item_of(say("trash.move", &[]), "trash"));
        section(last);
    } else {
        // (a chat's, in the sections a Bot's has: what it makes | where it lives and who runs it | keeping it or not)
        let mut make = vec![item_of(say("sidebar.new_session", &[]), "new-session"), item_of(say("common.rename", &[]), "rename")];
        if can_be_bot && (info.top || (info.bot_of && !info.archived)) {
            make.push(item_of(say("bot_settings.promote", &[]), "make-bot"));
        }
        section(make);
        let mut moves = vec![gio::MenuItem::new_submenu(Some(&say("sidebar.move_to_group", &[])), &groups)];
        if info.taken_up {
            moves.push(item_of(say("access.title", &[]), "access"));
        }
        if info.busy {
            moves.push(item_of(say("common.stop", &[]), "stop"));
        }
        section(moves);
        let mut keep = Vec::new();
        if info.child_clock {
            keep.push(item_of(say("sidebar.persist", &[]), "persist"));
        }
        keep.push(item_of(say(if info.archived { "sidebar.unarchive" } else { "sidebar.archive" }, &[]), "archive"));
        keep.push(item_of(say("trash.move", &[]), "trash"));
        section(keep);
    }
    popup(list, row, &actions, &menu, x, y);
}

/// Move to Group ▸: each group, its own ticked, then No Group; and New Group…, which it's moved to.
fn group_submenu(shell: &Rc<Shell>, info: &Rc<Info>, actions: &gio::SimpleActionGroup) -> gio::Menu {
    let settings = shell.settings.current();
    let assigned = settings.chat_groups.clone().unwrap_or_default();
    let started = shell.network.read(|app| {
        let r = app.hosts.remotes.get(&info.item.host)?;
        let own = r.info.as_ref().and_then(|i| i.group.clone());
        r.chats.iter().find(|c| c.id == info.item.id)?.group.clone().flatten().filter(|g| Some(g) != own.as_ref())
    });
    let now = assigned.get(&info.item.id).cloned().or(started).unwrap_or_default();
    // (the groups chats were started in, but not a host's own (that's no group), the groups made, those put in)
    let mut groups: std::collections::BTreeSet<String> = shell.network.read(|app| {
        let owns: std::collections::BTreeSet<String> =
            app.hosts.remotes.values().filter_map(|r| r.info.as_ref().and_then(|i| i.group.clone())).collect();
        app.hosts.remotes.values().flat_map(|r| {
            let own = r.info.as_ref().and_then(|i| i.group.clone());
            r.chats.iter().filter_map(move |c| c.group.clone().flatten().filter(|g| Some(g) != own.as_ref()))
        }).filter(|g| !owns.contains(g)).collect()
    });
    groups.extend(settings.group_names.clone().unwrap_or_default());
    groups.extend(assigned.values().filter(|g| !g.is_empty()).cloned());
    let mut groups: Vec<String> = groups.into_iter().collect();
    groups.sort_by_key(|g| g.to_lowercase());
    let move_group = gio::SimpleAction::new_stateful("move-group", Some(glib::VariantTy::STRING), &now.to_variant());
    let weak = Rc::downgrade(shell);
    let id = info.item.id.clone();
    move_group.connect_activate(move |action, target| {
        let (Some(shell), Some(group)) = (weak.upgrade(), target.and_then(|t| t.get::<String>())) else { return };
        action.set_state(&group.to_variant());
        move_to_group(&shell, &[id.clone()], &group);
    });
    actions.add_action(&move_group);
    let weak = Rc::downgrade(shell);
    let id = info.item.id.clone();
    let new_group = gio::SimpleAction::new("new-group", None);
    new_group.connect_activate(move |_, _| {
        if let Some(shell) = weak.upgrade() {
            ask_new_group(&shell, Some(id.clone()));
        }
    });
    actions.add_action(&new_group);
    let menu = gio::Menu::new();
    let known = gio::Menu::new();
    for group in &groups {
        let item = gio::MenuItem::new(Some(&group.replace('_', "__")), None);
        item.set_action_and_target_value(Some("row.move-group"), Some(&group.to_variant()));
        known.append_item(&item);
    }
    let none = gio::MenuItem::new(Some(&say("sidebar.no_group_item", &[])), None);
    none.set_action_and_target_value(Some("row.move-group"), Some(&"".to_variant()));
    known.append_item(&none);
    let new = gio::Menu::new();
    new.append(Some(&format!("{}…", say("sidebar.new_group_ellipsis", &[]))), Some("row.new-group"));
    menu.append_section(None, &known);
    menu.append_section(None, &new);
    menu
}

fn move_to_group(shell: &Rc<Shell>, ids: &[String], group: &str) {
    let _ = shell.settings.update(|s| {
        let groups = s.chat_groups.get_or_insert_with(Default::default);
        for id in ids {
            groups.insert(id.clone(), group.to_owned());
        }
    });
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
                let dialog = adw::AlertDialog::builder()
                    .heading(say("sidebar.rotate_anyway_heading", &[]))
                    .body(say("sidebar.rotate_anyway_body", &[("what", what.as_str().into())]))
                    .default_response("cancel")
                    .close_response("cancel")
                    .build();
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
    let (weak, item, bot) = (Rc::downgrade(shell), info.item.clone(), info.bot.is_some());
    dialog.connect_response(Some("rename"), move |_, _| {
        let Some(shell) = weak.upgrade() else { return };
        let name: String = entry.text().split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect();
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
}

fn ask_trash(shell: &Rc<Shell>, item: &HostItem, title: &str) {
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
        match Info::read(shell, item, 0) {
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
        picked.iter().filter(|i| Info::read(shell, i, 0).is_some_and(|info| info.alive)).cloned().collect();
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
