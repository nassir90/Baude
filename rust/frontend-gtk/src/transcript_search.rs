//! ⌘⇧F / Ctrl+Shift+F: every chat's words on every host searched as it's typed (client_core::transcript_search, each
//! host's daemon searching its own index, fuzzily), the hits the best first, their matches shaded as every find in
//! the app is (found.match); one picked opens its chat with the words found in it (its find bar, Find).

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use adw::prelude::*;
use client_core::{copy::say, transcript_search::Found};
use gtk::glib;
use gtk4 as gtk;
use libadwaita as adw;

use crate::app::Shell;

thread_local!(static ENTRY: RefCell<Option<glib::WeakRef<gtk::SearchEntry>>> = const { RefCell::new(None) });

/// query typed in the search open (a scene's).
pub(crate) fn type_query(_shell: &Rc<Shell>, query: &str) {
    if let Some(entry) = ENTRY.with(|e| e.borrow().as_ref().and_then(glib::WeakRef::upgrade)) {
        entry.set_text(query);
    }
}

/// How many hits are shown at most.
const LIMIT: usize = 60;

/// Its dialog opened over shell's window (one at a time in each).
pub(crate) fn open(shell: &Rc<Shell>) {
    thread_local!(static OPEN: RefCell<Vec<glib::WeakRef<adw::Dialog>>> = RefCell::default());
    let here = shell.window.upcast_ref::<gtk::Window>().clone();
    if OPEN.with(|o| o.borrow().iter().filter_map(glib::WeakRef::upgrade).any(|d| d.root().and_downcast::<gtk::Window>().as_ref() == Some(&here))) {
        return;
    }
    let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).margin_start(6).margin_end(6).margin_top(8).margin_bottom(6).build();
    let entry = gtk::SearchEntry::builder().placeholder_text(say("transcript_search.placeholder", &[])).hexpand(true).build();
    column.append(&entry);
    // (the pills under it (BaudeInternal#629): which hosts, how far back, Bots only; each change searched again)
    let filters: Rc<RefCell<client_core::transcript_search::Filters>> = Rc::default();
    // (how far back the picked period reaches: its start worked out as each search goes)
    let back: Rc<Cell<Option<f64>>> = Rc::default();
    let pills = gtk::Box::builder().spacing(6).build();
    let hosts_menu = gtk::MenuButton::builder().label(say("subscriptions.all_hosts", &[])).css_classes(["flat", "caption"]).build();
    pills.append(&hosts_menu);
    let periods = gtk::Box::builder().css_classes(["linked"]).build();
    let mut first: Option<gtk::ToggleButton> = None;
    let mut period_buttons = Vec::new();
    for (key, _) in client_core::transcript_search::PERIODS {
        let b = gtk::ToggleButton::builder().label(say(key, &[])).css_classes(["caption"]).active(first.is_none()).build();
        if let Some(f) = &first {
            b.set_group(Some(f));
        } else {
            first = Some(b.clone());
        }
        periods.append(&b);
        period_buttons.push(b);
    }
    pills.append(&periods);
    let bots = gtk::ToggleButton::builder().label(say("transcript_search.bots", &[])).css_classes(["caption"]).build();
    pills.append(&bots);
    column.append(&pills);
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::Browse).css_classes(["ref-list", "navigation-sidebar"]).build();
    let scroll = gtk::ScrolledWindow::builder().child(&list).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build();
    column.append(&scroll);
    let count = gtk::Label::builder().xalign(1.0).hexpand(true).css_classes(["dim-label", "caption"]).build();
    column.append(&count);
    let dialog = adw::Dialog::builder().content_width(820).content_height(560).child(&column).build();
    dialog.upcast_ref::<gtk::Widget>().update_property(&[gtk::accessible::Property::Label(&say("transcript_search.title", &[]))]);
    let shown: Rc<RefCell<Vec<Found>>> = Rc::default();
    // (each search numbered: an older one's answer, come after a newer one began, dropped)
    let asked = Rc::new(Cell::new(0u64));
    let waiting = Rc::new(RefCell::new(None::<glib::SourceId>));
    // (Enter pressed before what's typed has been searched: the first of its hits opened once they come)
    let pick_first = Rc::new(Cell::new(false));
    let answered = Rc::new(Cell::new(0u64));
    let pick_slot: Rc<RefCell<Option<Rc<dyn Fn(usize)>>>> = Rc::default();
    let run = {
        let (filters, back) = (Rc::clone(&filters), Rc::clone(&back));
        let (shell, list, count, shown, asked) = (Rc::clone(shell), list.downgrade(), count.downgrade(), Rc::clone(&shown), Rc::clone(&asked));
        let (answered, pick_first, pick_slot) = (Rc::clone(&answered), Rc::clone(&pick_first), Rc::clone(&pick_slot));
        Rc::new(move |query: String| {
            let n = asked.get() + 1;
            asked.set(n);
            let (Some(list), Some(count)) = (list.upgrade(), count.upgrade()) else { return };
            if query.trim().is_empty() {
                answered.set(n);
                while let Some(child) = list.first_child() {
                    list.remove(&child);
                }
                count.set_label("");
                shown.borrow_mut().clear();
                return;
            }
            count.set_label(&say("transcript_search.searching", &[]));
            // (BaudeInternal#670: first the chats in use (written these two days), shown at once; then every chat,
            // in their place once it's in. The whole search's answer always wins: the quick one's dropped if it's
            // later)
            let whole_in = Rc::new(Cell::new(false));
            let mut picked = filters.borrow().clone();
            picked.since = back.get().map(|b| client_core::rt::now() - b);
            let quick = {
                let network = shell.network.clone();
                let query = query.clone();
                // (the quick pass the last two days of what's picked: never further back than its own period)
                let recent = client_core::rt::now() - client_core::transcript_search::RECENT_S;
                let quick = client_core::transcript_search::Filters { since: Some(picked.since.map_or(recent, |s| s.max(recent))), ..picked.clone() };
                tokio::spawn(async move { Ok(client_core::transcript_search::search_filtered(&network, &query, LIMIT, &quick).await) })
            };
            let network = shell.network.clone();
            let task = tokio::spawn(async move { Ok(client_core::transcript_search::search_filtered(&network, &query, LIMIT, &picked).await) });
            {
                let (list, count, shown, asked, whole_in) = (list.downgrade(), count.downgrade(), Rc::clone(&shown), Rc::clone(&asked), Rc::clone(&whole_in));
                let weak = Rc::downgrade(&shell);
                shell.finish(quick, move |_, found| {
                    let (Some(list), Some(count), Some(shell)) = (list.upgrade(), count.upgrade(), weak.upgrade()) else { return };
                    if asked.get() != n || whole_in.get() || found.is_empty() {
                        return;
                    }
                    while let Some(child) = list.first_child() {
                        list.remove(&child);
                    }
                    for hit in &found {
                        list.append(&row(&shell, hit));
                    }
                    if let Some(first) = list.row_at_index(0) {
                        list.select_row(Some(&first));
                    }
                    count.set_label(&say("transcript_search.searching", &[]));
                    *shown.borrow_mut() = found;
                });
            }
            let (list, count, shown, asked) = (list.downgrade(), count.downgrade(), Rc::clone(&shown), Rc::clone(&asked));
            let (answered, pick_first, pick_slot) = (Rc::clone(&answered), Rc::clone(&pick_first), Rc::clone(&pick_slot));
            let weak = Rc::downgrade(&shell);
            shell.finish(task, move |_, found| {
                let (Some(list), Some(count), Some(shell)) = (list.upgrade(), count.upgrade(), weak.upgrade()) else { return };
                if asked.get() != n {
                    return;
                }
                whole_in.set(true);
                answered.set(n);
                // (the row picked in the quick pass kept picked, where it's still found)
                let was = list.selected_row().map(|r| r.index().max(0) as usize).and_then(|i| shown.borrow().get(i).map(|h| (h.chat.clone(), h.offset)));
                while let Some(child) = list.first_child() {
                    list.remove(&child);
                }
                for hit in &found {
                    list.append(&row(&shell, hit));
                }
                let at = was.and_then(|(chat, offset)| found.iter().position(|h| h.chat == chat && h.offset == offset)).unwrap_or(0);
                if let Some(first) = list.row_at_index(at as i32) {
                    list.select_row(Some(&first));
                }
                count.set_label(&if found.is_empty() {
                    say("meta.nothing_found", &[])
                } else {
                    say("meta.found", &[("n", (found.len() as i64).into())])
                });
                *shown.borrow_mut() = found;
                // (Enter pressed over the quick hits: the row picked then, found again here, opened)
                if pick_first.replace(false)
                    && let Some(pick) = pick_slot.borrow().clone()
                {
                    pick(at);
                }
            });
        })
    };
    // (a pill changed: what's typed searched again with it)
    let again: Rc<dyn Fn()> = {
        let (run, entry) = (Rc::clone(&run), entry.downgrade());
        Rc::new(move || {
            if let Some(e) = entry.upgrade() {
                run(e.text().to_string());
            }
        })
    };
    for (b, (_, reach)) in period_buttons.iter().zip(client_core::transcript_search::PERIODS) {
        let (period, again) = (Rc::clone(&back), Rc::clone(&again));
        b.connect_toggled(move |b| {
            if b.is_active() {
                period.set(reach);
                again();
            }
        });
    }
    {
        let (filters, again) = (Rc::clone(&filters), Rc::clone(&again));
        bots.connect_toggled(move |b| {
            filters.borrow_mut().bots = b.is_active();
            again();
        });
    }
    // (the hosts: the one host list, as the left bar's filter: a click picks one, Shift/⌘-click adds, none is all;
    // made as it opens, so a host come since is in it, and never replaced while it's open)
    let host_label: Rc<dyn Fn()> = {
        let (shell, filters, menu) = (Rc::clone(shell), Rc::clone(&filters), hosts_menu.downgrade());
        Rc::new(move || {
            let Some(menu) = menu.upgrade() else { return };
            let hosts = shell.network.read(|app| client_core::transcript_search::hosts(app));
            let picked = filters.borrow().hosts.clone();
            menu.set_label(&if picked.is_empty() {
                say("subscriptions.all_hosts", &[])
            } else {
                picked.iter().map(|k| hosts.iter().find(|(h, _)| h == k).map_or_else(|| k.clone(), |(_, n)| n.clone())).collect::<Vec<_>>().join(", ")
            });
        })
    };
    let pop = gtk::Popover::new();
    {
        let (shell, filters, again, label, menu) = (Rc::clone(shell), Rc::clone(&filters), Rc::clone(&again), Rc::clone(&host_label), hosts_menu.downgrade());
        pop.connect_show(move |pop| {
            let hosts = shell.network.read(|app| client_core::transcript_search::hosts(app));
            let picked = filters.borrow().hosts.clone();
            let items = hosts.into_iter().map(|(key, name)| crate::host_list::Item { key, name, icon: "network-server-symbolic".into() }).collect();
            let (filters, again, label, menu) = (Rc::clone(&filters), Rc::clone(&again), Rc::clone(&label), menu.clone());
            let on_pick: Rc<dyn Fn(String, bool)> = Rc::new(move |key, additive| {
                {
                    let mut f = filters.borrow_mut();
                    let mut set: std::collections::BTreeSet<String> = f.hosts.iter().cloned().collect();
                    client_core::desktop::pick_filter(&mut set, &key, additive);
                    f.hosts = set.into_iter().collect();
                }
                label();
                if !additive && let Some(m) = menu.upgrade() {
                    m.popdown();
                }
                again();
            });
            pop.set_child(Some(&crate::host_list::list(items, &picked, &say("subscriptions.search_hosts", &[]), true, on_pick)));
        });
    }
    hosts_menu.set_popover(Some(&pop));
    host_label();
    // (searched once typing pauses, not at each letter)
    {
        let (run, waiting) = (Rc::clone(&run), Rc::clone(&waiting));
        entry.connect_search_changed(move |e| {
            if let Some(id) = waiting.borrow_mut().take() {
                id.remove();
            }
            let (run, query, w) = (Rc::clone(&run), e.text().to_string(), Rc::clone(&waiting));
            *waiting.borrow_mut() = Some(glib::timeout_add_local_once(Duration::from_millis(90), move || {
                w.borrow_mut().take();
                run(query);
            }));
        });
    }
    let pick: Rc<dyn Fn(usize)> = {
        let (shell, shown, dialog, entry) = (Rc::downgrade(shell), Rc::clone(&shown), dialog.downgrade(), entry.downgrade());
        Rc::new(move |at: usize| {
            let (Some(shell), Some(entry)) = (shell.upgrade(), entry.upgrade()) else { return };
            let Some(hit) = shown.borrow().get(at).cloned() else { return };
            let words = client_core::transcript_search::find_words(&hit, &entry.text());
            if let Some(d) = dialog.upgrade() {
                d.close();
            }
            shell.open(hit.chat.clone());
            // (its words found in it once it's open and drawn (looked for a while): its find bar, its matches shaded)
            let (weak, tries) = (Rc::downgrade(&shell), Cell::new(0));
            glib::timeout_add_local(Duration::from_millis(100), move || {
                let Some(shell) = weak.upgrade() else { return glib::ControlFlow::Break };
                tries.set(tries.get() + 1);
                let open = shell.view.borrow().selected_chat.as_ref() == Some(&hit.chat);
                if !open && tries.get() > 5 {
                    return glib::ControlFlow::Break;
                }
                if open && (shell.chat_len() > 0 || tries.get() > 60) {
                    shell.chat().find.open_with(&shell, &words);
                    return glib::ControlFlow::Break;
                }
                glib::ControlFlow::Continue
            });
        })
    };
    *pick_slot.borrow_mut() = Some(Rc::clone(&pick));
    {
        let pick = Rc::clone(&pick);
        list.connect_row_activated(move |_, row| pick(row.index().max(0) as usize));
    }
    {
        let (pick, list, waiting, asked, answered, pick_first) =
            (Rc::clone(&pick), list.downgrade(), Rc::clone(&waiting), Rc::clone(&asked), Rc::clone(&answered), Rc::clone(&pick_first));
        entry.connect_activate(move |_| {
            // (what's typed not searched yet: its first hit opened once it is)
            if waiting.borrow().is_some() || answered.get() != asked.get() {
                pick_first.set(true);
                return;
            }
            let at = list.upgrade().and_then(|l| l.selected_row()).map_or(0, |r| r.index().max(0) as usize);
            pick(at);
        });
    }
    // (↑ ↓ through the hits from the search field)
    let keys = gtk::EventControllerKey::new();
    {
        let list = list.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            let step = match key {
                gtk::gdk::Key::Down => 1,
                gtk::gdk::Key::Up => -1,
                _ => return glib::Propagation::Proceed,
            };
            let at = list.selected_row().map_or(-1, |r| r.index()) + step;
            if let Some(row) = list.row_at_index(at.max(0)) {
                list.select_row(Some(&row));
                row.grab_focus();
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
    }
    entry.add_controller(keys);
    OPEN.with(|o| o.borrow_mut().push(dialog.downgrade()));
    ENTRY.with(|e| *e.borrow_mut() = Some(entry.downgrade()));
    dialog.present(Some(&shell.window));
    entry.grab_focus();
}

/// A hit's row: its chat and host and when on top, the text around the match under, the match shaded.
fn row(shell: &Rc<Shell>, hit: &Found) -> gtk::ListBoxRow {
    let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).margin_top(4).margin_bottom(4).margin_start(4).margin_end(4).build();
    let when = if hit.at > 0.0 { client_core::when::time_ago(hit.at) } else { String::new() };
    // (yours marked You; a reply in the chat is the chat's: its name already says whose)
    let who = if hit.user { say("transcript_search.you", &[]) } else { String::new() };
    let head = [hit.title.as_str(), who.as_str(), when.as_str()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    // (its host as the chat's own foot names it: the same small pill (BaudeInternal#673), "local" for this machine's)
    let line = gtk::Box::builder().spacing(6).build();
    let host = if shell.is_here(&hit.chat.host) { say("senders.local", &[]) } else { hit.host.clone() };
    line.append(&gtk::Label::builder().label(host).valign(gtk::Align::Center).css_classes(["host-tag", "chat-host", "mono", "caption"]).build());
    line.append(&gtk::Label::builder().label(head).xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["caption", "dim-label"]).build());
    column.append(&line);
    let text = hit.text.replace('\n', " ");
    let body = gtk::Label::builder().label(&text).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(3).ellipsize(gtk::pango::EllipsizeMode::End).build();
    // (shaded as every find in the app is: the found.match tint)
    let [r, g, b, a] = crate::widgets::token_color("found.match").unwrap_or([0xff, 0xc8, 0x00, 89]);
    let attrs = gtk::pango::AttrList::new();
    for (start, end) in client_core::transcript_search::byte_marks(&text, &hit.marks) {
        let mut bg = gtk::pango::AttrColor::new_background(u16::from(r) * 257, u16::from(g) * 257, u16::from(b) * 257);
        bg.set_start_index(start as u32);
        bg.set_end_index(end as u32);
        attrs.insert(bg);
        let mut alpha = gtk::pango::AttrInt::new_background_alpha(u16::from(a) * 257);
        alpha.set_start_index(start as u32);
        alpha.set_end_index(end as u32);
        attrs.insert(alpha);
    }
    body.set_attributes(Some(&attrs));
    column.append(&body);
    gtk::ListBoxRow::builder().child(&column).build()
}
