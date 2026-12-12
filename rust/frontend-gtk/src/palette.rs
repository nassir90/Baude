//! ⌘K (pickers.RefPalette) and the @ list over the box (metalook.RefCompleter, widgets.PickList): the same names
//! (client_core::ref_search), each drawn by the one row both use (ref_row: widgets.RefRow), so they never drift apart.

use std::{cell::RefCell, rc::Rc};

use client_core::{
    copy::say,
    ref_search::{self, RefItem, RefTarget},
};
use gtk::{gdk, glib, pango};
use gtk4 as gtk;
use libadwaita::{self as adw, prelude::*};

use crate::app::Shell;

/// A row's logo and face: this many px.
const ICON_PX: i32 = 18;
/// The @ list's rows at most (its foot still counts them all).
const PICK_LIMIT: usize = 100;

/// One name as every list shows it (widgets.RefRow): its logo, or a Bot's face in its place; its name; a dim line on
/// where it is, never its kind (the logo says it); what was typed lit in both. Rows a fixed height (.ref-list).
pub fn ref_row(shell: &Rc<Shell>, item: &RefItem, words: &[&str]) -> gtk::Box {
    let row = gtk::Box::builder().spacing(8).css_classes(["ref-row"]).build();
    match &item.target {
        RefTarget::Chat { item: chat, bot_picture: Some(stamp) } => {
            let face = adw::Avatar::builder().size(ICON_PX).show_initials(true).text(item.surface.as_str()).valign(gtk::Align::Center).build();
            shell.sidebar.load_bot_picture(shell, &chat.host, &chat.id, stamp, &face);
            row.append(&face);
        }
        RefTarget::Chat { bot_picture: None, .. } if item.what == say("sidebar.bot", &[]) => {
            row.append(&adw::Avatar::builder().size(ICON_PX).show_initials(true).text(item.surface.as_str()).valign(gtk::Align::Center).build());
        }
        _ => {
            let logo = gtk::Image::builder().pixel_size(ICON_PX).valign(gtk::Align::Center).build();
            let colour = row.color();
            let hex = format!(
                "#{:02x}{:02x}{:02x}",
                (colour.red() * 255.0) as u8,
                (colour.green() * 255.0) as u8,
                (colour.blue() * 255.0) as u8
            );
            if let Some(texture) = item.icon.as_deref().and_then(|i| crate::side_panel::signal::logo_texture(i, &hex, ICON_PX * 2)) {
                logo.set_paintable(Some(&texture));
            }
            row.append(&logo);
        }
    }
    let name = gtk::Label::builder().xalign(0.0).ellipsize(pango::EllipsizeMode::Middle).max_width_chars(36).build();
    lit(&name, &item.surface, words, true);
    if item.surface.chars().count() > 36 {
        name.set_tooltip_text(Some(&item.surface));
    }
    let about = gtk::Label::builder()
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(pango::EllipsizeMode::Middle)
        .css_classes(["dim-label", "caption"])
        .build();
    let said = if item.summary != item.what { item.summary.as_str() } else { "" };
    lit(&about, said, words, false);
    // (its whole place under the pointer, or over its relative time the time in full)
    let full_time = item.at.and_then(|at| glib::DateTime::from_unix_local(at as i64).ok()).and_then(|t| t.format("%-d %B %Y, %H:%M").ok());
    if let Some(tip) = item.tip.as_deref().filter(|t| !t.is_empty()).map(str::to_owned).or(full_time.map(Into::into)) {
        about.set_tooltip_text(Some(&tip));
    }
    row.append(&name);
    row.append(&about);
    row.set_opacity(if item.faint { 0.6 } else { 1.0 });
    row
}

/// text in label, what was typed lit (as Find lights it; letters: letter by letter where a word isn't whole).
fn lit(label: &gtk::Label, text: &str, words: &[&str], letters: bool) {
    let escape = |t: &str| glib::markup_escape_text(t).to_string();
    let chars: Vec<char> = text.chars().collect();
    let mut markup = String::new();
    let mut at = 0;
    for (a, b) in ref_search::find_spans(text, words, letters) {
        markup.push_str(&escape(&chars[at..a].iter().collect::<String>()));
        markup.push_str(&format!("<b>{}</b>", escape(&chars[a..b].iter().collect::<String>())));
        at = b;
    }
    markup.push_str(&escape(&chars[at.min(chars.len())..].iter().collect::<String>()));
    label.set_markup(&markup);
}

/// What ⌘K and @ search now: every host's chats, then the open chat's folder's names, and the open chat's host.
fn space(shell: &Rc<Shell>) -> (Vec<RefItem>, String) {
    let (mut items, host) = shell.network.read(|app| {
        (ref_search::chat_items(app), app.hosts.remotes.values().find(|r| r.mine()).map(|r| r.key.clone()).unwrap_or_default())
    });
    let host = shell.view.borrow().selected_chat.as_ref().map_or(host, |i| i.host.clone());
    if let Some(folder) = shell.current_chat().and_then(|c| c.cwd.clone().flatten()).filter(|_| shell.is_here(&host)) {
        items.extend(ref_search::name_items(&folder, &host));
    }
    (items, host)
}

/// A name opened: a chat, opened; a name, as its link is (Signal's lookup).
fn open(shell: &Rc<Shell>, item: &RefItem) {
    match &item.target {
        RefTarget::Chat { item: chat, .. } => shell.open(chat.clone()),
        RefTarget::Name { .. } => {
            // (its card over the chat's status line: the palette it was picked in is gone by now)
            crate::side_panel::signal::activate(&shell.chat.status, &client_core::side_panel::signal::links::href(&item.surface, ""));
        }
    }
}

/// ⌘K / Ctrl+K: every name, searched as you type (each word, any order, best first), Up/Down/Page keys pick, Enter or
/// a click opens it, Esc closes; "matched out of total" at its foot (pickers.RefPalette).
pub fn open_palette(shell: &Rc<Shell>) {
    // (one at a time: ⌘K in it again just leaves it be)
    // (one at a time in each window)
    thread_local!(static OPEN: RefCell<Vec<glib::WeakRef<adw::Dialog>>> = RefCell::default());
    let here = shell.window.upcast_ref::<gtk::Window>().clone();
    if OPEN.with(|o| o.borrow().iter().filter_map(glib::WeakRef::upgrade).any(|d| d.root().and_downcast::<gtk::Window>().as_ref() == Some(&here))) {
        return;
    }
    let (items, host) = space(shell);
    let items = Rc::new(items);
    let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).margin_start(12).margin_end(12).margin_top(12).margin_bottom(8).build();
    let entry = gtk::SearchEntry::builder().placeholder_text(say("common.search", &[])).hexpand(true).build();
    column.append(&entry);
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::Browse).css_classes(["ref-list", "navigation-sidebar"]).build();
    let scroll = gtk::ScrolledWindow::builder().child(&list).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build();
    column.append(&scroll);
    let count = gtk::Label::builder().xalign(1.0).hexpand(true).css_classes(["dim-label", "caption"]).build();
    column.append(&count);
    let dialog = adw::Dialog::builder().title(say("glossary.title", &[])).content_width(760).content_height(520).child(&column).build();
    let shown: Rc<RefCell<Vec<RefItem>>> = Rc::default();
    let fill = {
        let (shell, items, list, count, shown, host) = (shell.clone(), items.clone(), list.clone(), count.clone(), shown.clone(), host.clone());
        Rc::new(move |q: &str| {
            let (found, matched) = ref_search::search(&items, q, ref_search::SEARCH_LIMIT, &host);
            while let Some(child) = list.first_child() {
                list.remove(&child);
            }
            let words: Vec<&str> = q.split_whitespace().collect();
            for item in &found {
                list.append(&ref_row(&shell, item, &words));
            }
            if let Some(first) = list.row_at_index(0) {
                list.select_row(Some(&first));
            }
            count.set_label(&say("glossary.count", &[("matched", (matched as i64).into()), ("total", (items.len() as i64).into())]));
            *shown.borrow_mut() = found;
        })
    };
    fill("");
    let f = fill.clone();
    entry.connect_search_changed(move |e| f(&e.text()));
    let choose = {
        let (shell, shown, dialog) = (shell.clone(), shown.clone(), dialog.downgrade());
        Rc::new(move |at: i32| {
            let Some(item) = shown.borrow().get(at.max(0) as usize).cloned() else { return };
            if let Some(d) = dialog.upgrade() {
                d.close();
            }
            open(&shell, &item);
        })
    };
    let (c, l) = (choose.clone(), list.clone());
    entry.connect_activate(move |_| {
        if let Some(row) = l.selected_row() {
            c(row.index());
        }
    });
    let c = choose.clone();
    list.connect_row_activated(move |_, row| c(row.index()));
    let d = dialog.downgrade();
    entry.connect_stop_search(move |_| {
        if let Some(d) = d.upgrade() {
            d.close();
        }
    });
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let (l, sc) = (list.clone(), scroll.clone());
    keys.connect_key_pressed(move |_, key, _, _| {
        let step = match key {
            gdk::Key::Up => -1,
            gdk::Key::Down => 1,
            gdk::Key::Page_Up => -10,
            gdk::Key::Page_Down => 10,
            _ => return glib::Propagation::Proceed,
        };
        let at = l.selected_row().map_or(0, |r| r.index());
        let mut n = 0;
        while l.row_at_index(n).is_some() {
            n += 1;
        }
        if n > 0
            && let Some(row) = l.row_at_index((at + step).clamp(0, n - 1))
        {
            l.select_row(Some(&row));
            show_row(&sc, &row);
        }
        glib::Propagation::Stop
    });
    entry.add_controller(keys);
    OPEN.with(|o| {
        let mut o = o.borrow_mut();
        o.retain(|d| d.upgrade().is_some());
        o.push(dialog.downgrade());
    });
    dialog.present(Some(&shell.window));
    entry.grab_focus();
}

/// The @ list over the box: an @ typed at a word's start starts it; what's typed after it is its search (spaces and
/// all) till Enter or Tab puts the picked name in its place (@name, @{a name} with spaces, a space after), Esc leaves
/// it, as do a new line or the caret back before the @.
pub fn attach_at_list(shell: &Rc<Shell>, view: &gtk::TextView) {
    let buffer = view.buffer();
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::Browse).css_classes(["ref-list", "navigation-sidebar"]).build();
    let scroll = gtk::ScrolledWindow::builder()
        .child(&list)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(360)
        .width_request(520)
        .build();
    let count = gtk::Label::builder().xalign(1.0).css_classes(["dim-label", "caption"]).build();
    let column = gtk::Box::new(gtk::Orientation::Vertical, 4);
    column.append(&scroll);
    column.append(&count);
    let pop = gtk::Popover::builder().child(&column).has_arrow(false).autohide(false).can_focus(false).position(gtk::PositionType::Top).build();
    pop.set_parent(view);
    // (the pointer picks a row only once it's moved over the list: resting where the list came up as you typed, it
    // picked the row that came under it, and Enter took that, not the first)
    list.set_can_target(false);
    let rest: Rc<std::cell::Cell<Option<(f64, f64)>>> = Rc::default();
    let moves = gtk::EventControllerMotion::new();
    let (r, l, p) = (rest.clone(), list.clone(), pop.downgrade());
    // (where the pointer is in the window, not the list: the list moves as it's filled, under a still pointer)
    let moved = move |x: f64, y: f64| match {
        let at = p.upgrade().and_then(|p| p.surface()).and_downcast::<gdk::Popup>().map(|s| (s.position_x() as f64, s.position_y() as f64));
        let (x, y) = at.map_or((x, y), |(sx, sy)| (x + sx, y + sy));
        (r.get(), x, y)
    } {
        (None, x, y) => r.set(Some((x, y))),
        (Some((a, b)), x, y) if (x - a).abs() + (y - b).abs() > 2.0 => l.set_can_target(true),
        _ => {}
    };
    let m = moved.clone();
    moves.connect_enter(move |_, x, y| m(x, y));
    moves.connect_motion(move |_, x, y| moved(x, y));
    pop.add_controller(moves);
    let (r, l) = (rest.clone(), list.clone());
    pop.connect_closed(move |_| {
        l.set_can_target(false);
        r.set(None);
    });
    struct At {
        mark: Option<gtk::TextMark>,
        shown: Vec<RefItem>,
        /// The arrows have moved the pick (Enter then takes it, even past a space).
        moved: bool,
    }
    let state = Rc::new(RefCell::new(At { mark: None, shown: Vec::new(), moved: false }));
    // (an @ at a word's start: its place marked)
    let s = state.clone();
    buffer.connect_insert_text(move |buf, at, text| {
        if text != "@" {
            return;
        }
        let mut before = *at;
        let starts = at.starts_line() || (before.backward_char() && (before.char().is_whitespace() || "([{\"'".contains(before.char())));
        if starts {
            let mut st = s.borrow_mut();
            if let Some(m) = st.mark.take() {
                buf.delete_mark(&m);
            }
            st.mark = Some(buf.create_mark(None, at, true));
            st.moved = false;
        }
    });
    // (the @word now: its start, what's typed after the @; None once it's not on)
    let word = {
        let (s, buffer) = (state.clone(), buffer.clone());
        Rc::new(move || -> Option<(i32, String)> {
            let mark = s.borrow().mark.clone()?;
            let word = (!mark.is_deleted()).then(|| buffer.iter_at_mark(&mark).offset()).and_then(|a| {
                let caret = buffer.iter_at_mark(&buffer.get_insert()).offset();
                let typed = buffer.text(&buffer.iter_at_offset(a), &buffer.iter_at_offset(caret.max(a)), true).to_string();
                let all = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).to_string();
                // (not in code: an @ there is a decorator's, an address's)
                (caret > a && typed.starts_with('@') && !typed.contains('\n') && !ref_search::in_code(&all, a as usize))
                    .then(|| (a, typed[1..].trim_start_matches('{').to_owned()))
            });
            // (once it's over, over for good: its @ deleted, a new line, the caret before it, a send)
            if word.is_none() {
                if let Some(m) = s.borrow_mut().mark.take() {
                    if !m.is_deleted() {
                        buffer.delete_mark(&m);
                    }
                }
            }
            word
        })
    };
    let refresh = {
        let (shell, list, count, pop, s, word, view) = (shell.clone(), list.clone(), count.clone(), pop.clone(), state.clone(), word.clone(), view.clone());
        Rc::new(move || {
            let Some((a, q)) = word() else {
                pop.popdown();
                return;
            };
            let (items, host) = space(&shell);
            let (found, matched) = ref_search::search(&items, &q, PICK_LIMIT, &host);
            if found.is_empty() {
                pop.popdown();
                return;
            }
            while let Some(child) = list.first_child() {
                list.remove(&child);
            }
            let words: Vec<&str> = q.split_whitespace().collect();
            for item in &found {
                list.append(&ref_row(&shell, item, &words));
            }
            if let Some(first) = list.row_at_index(0) {
                list.select_row(Some(&first));
            }
            count.set_label(&say("glossary.count", &[("matched", (matched as i64).into()), ("total", (items.len() as i64).into())]));
            s.borrow_mut().shown = found;
            // (its left on the @'s)
            let buffer = view.buffer();
            let rect = view.iter_location(&buffer.iter_at_offset(a));
            let (x, y) = view.buffer_to_window_coords(gtk::TextWindowType::Widget, rect.x(), rect.y());
            pop.set_pointing_to(Some(&gdk::Rectangle::new(x, y, 1, rect.height())));
            pop.popup();
        })
    };
    let r = refresh.clone();
    buffer.connect_changed(move |_| {
        let r = r.clone();
        glib::idle_add_local_once(move || r());
    });
    let r = refresh.clone();
    buffer.connect_notify_local(Some("cursor-position"), move |_, _| r());
    // (the picked name in place of the @word, a space after it)
    let accept = {
        let (s, word, list, pop, buffer) = (state.clone(), word.clone(), list.clone(), pop.clone(), buffer.clone());
        Rc::new(move || {
            let Some((a, _)) = word() else { return };
            let Some(item) = list.selected_row().and_then(|r| s.borrow().shown.get(r.index() as usize).cloned()) else { return };
            let name = if item.surface.contains(char::is_whitespace) { format!("@{{{}}} ", item.surface) } else { format!("@{} ", item.surface) };
            if let Some(m) = s.borrow_mut().mark.take() {
                buffer.delete_mark(&m);
            }
            let mut start = buffer.iter_at_offset(a);
            let mut end = buffer.iter_at_mark(&buffer.get_insert());
            buffer.begin_user_action();
            buffer.delete(&mut start, &mut end);
            buffer.insert(&mut start, &name);
            buffer.end_user_action();
            pop.popdown();
        })
    };
    let a = accept.clone();
    list.connect_row_activated(move |_, _| a());
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let scroll_k = scroll.clone();
    let (pop_k, list_k, s_k, buf_k, word_k) = (pop.clone(), list.clone(), state.clone(), buffer.clone(), word.clone());
    keys.connect_key_pressed(move |_, key, _, mods| {
        if !pop_k.is_visible() {
            return glib::Propagation::Proceed;
        }
        // (⌘Enter / Ctrl+Enter always sends, Shift+Enter is a new line, and Enter is a new line while what's typed
        // after the @ is more than a word, till the arrows move to a pick: chatinput.ChatRefCompleter)
        let sends = mods.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::META_MASK);
        let words = !s_k.borrow().moved && word_k().is_some_and(|(_, q)| q.trim().contains(' '));
        if matches!(key, gdk::Key::Return | gdk::Key::KP_Enter) && (sends || mods.contains(gdk::ModifierType::SHIFT_MASK) || words) {
            if let Some(m) = s_k.borrow_mut().mark.take() {
                buf_k.delete_mark(&m);
            }
            pop_k.popdown();
            return glib::Propagation::Proceed;
        }
        let step = match key {
            gdk::Key::Up => -1,
            gdk::Key::Down => 1,
            gdk::Key::Page_Up => -10,
            gdk::Key::Page_Down => 10,
            gdk::Key::Tab | gdk::Key::Return | gdk::Key::KP_Enter => {
                accept();
                return glib::Propagation::Stop;
            }
            gdk::Key::Escape => {
                if let Some(m) = s_k.borrow_mut().mark.take() {
                    buf_k.delete_mark(&m);
                }
                pop_k.popdown();
                return glib::Propagation::Stop;
            }
            _ => return glib::Propagation::Proceed,
        };
        let at = list_k.selected_row().map_or(0, |r| r.index());
        let mut n = 0;
        while list_k.row_at_index(n).is_some() {
            n += 1;
        }
        if let Some(row) = list_k.row_at_index((at + step).clamp(0, (n - 1).max(0))) {
            list_k.select_row(Some(&row));
            show_row(&scroll_k, &row);
        }
        s_k.borrow_mut().moved = true;
        glib::Propagation::Stop
    });
    view.add_controller(keys);
    let p = pop.clone();
    view.connect_destroy(move |_| p.unparent());
}

/// The picked row scrolled into sight, the focus left where it is (in the search, in the box).
fn show_row(scroll: &gtk::ScrolledWindow, row: &gtk::ListBoxRow) {
    let Some(bounds) = row.compute_bounds(&scroll.child().unwrap_or_else(|| row.clone().upcast())) else { return };
    let adj = scroll.vadjustment();
    let (top, bottom) = (bounds.y() as f64, (bounds.y() + bounds.height()) as f64);
    if top < adj.value() {
        adj.set_value(top);
    } else if bottom > adj.value() + adj.page_size() {
        adj.set_value(bottom - adj.page_size());
    }
}
