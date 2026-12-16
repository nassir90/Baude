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
    ref_row_on(&ShellAt(Rc::downgrade(shell)), item, words)
}

/// A box a names' list comes over (Baude's chat box, Record's pages: B-52): what each mark lists, and a Bot's face.
pub trait AtHost {
    /// What @ searches now (ref_search::space's, and names the host's folder has), and the host it's from (its
    /// names first).
    fn space(&self) -> (Vec<RefItem>, String);
    /// The marks that bring a list up: @ everywhere; + (the notebook's pages) and # (the folder's GitHub issues and
    /// pull requests) where the host has them (Record's pages).
    fn marks(&self) -> &'static str {
        "@"
    }
    /// +'s list for what's typed after the + (ref_search::page_items).
    fn pages(&self, _query: &str) -> Vec<RefItem> {
        Vec::new()
    }
    /// #'s list for what's typed after the # (ref_search::issue_search over the folder's), or None while they're
    /// still being asked for: then is called once they're in.
    fn issues(&self, _query: &str, _then: Rc<dyn Fn()>) -> Option<Vec<RefItem>> {
        Some(Vec::new())
    }
    /// A Bot's face in a row, where the window has its picture.
    fn face(&self, _chat: &client_core::state::HostItem, _stamp: &str, _avatar: &adw::Avatar) {}
}

/// Baude's window as the chat box's list's host.
struct ShellAt(std::rc::Weak<Shell>);

impl AtHost for ShellAt {
    fn space(&self) -> (Vec<RefItem>, String) {
        self.0.upgrade().map(|shell| space(&shell)).unwrap_or_default()
    }
    fn face(&self, chat: &client_core::state::HostItem, stamp: &str, avatar: &adw::Avatar) {
        if let Some(shell) = self.0.upgrade() {
            shell.sidebar.load_bot_picture(&shell, &chat.host, &chat.id, stamp, avatar);
        }
    }
}

/// One name as every list shows it, its host's faces.
pub fn ref_row_on(host: &dyn AtHost, item: &RefItem, words: &[&str]) -> gtk::Box {
    let row = gtk::Box::builder().spacing(8).css_classes(["ref-row"]).build();
    match &item.target {
        RefTarget::Chat { item: chat, bot_picture: Some(stamp) } => {
            let face = adw::Avatar::builder().size(ICON_PX).show_initials(true).text(item.surface.as_str()).valign(gtk::Align::Center).build();
            host.face(chat, stamp, &face);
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

/// What ⌘K and @ search now: every host's chats, then the open chat's folder's names, and the open chat's host
/// (client_core::ref_search::space, both heads').
fn space(shell: &Rc<Shell>) -> (Vec<RefItem>, String) {
    let open = shell.view.borrow().selected_chat.clone();
    shell.network.read(|app| ref_search::space(app, open.as_ref()))
}

/// A name opened: a chat, opened; a name, as its link is (Signal's lookup).
fn open(shell: &Rc<Shell>, item: &RefItem) {
    match &item.target {
        RefTarget::Chat { item: chat, .. } => shell.open(chat.clone()),
        RefTarget::Name { .. } => {
            // (its card over the chat's status line: the palette it was picked in is gone by now)
            crate::side_panel::signal::activate(&shell.chat().status, &client_core::side_panel::signal::links::href(&item.surface, ""));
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
    let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).margin_start(6).margin_end(6).margin_top(8).margin_bottom(6).build();
    let entry = gtk::SearchEntry::builder().placeholder_text(say("common.search", &[])).hexpand(true).build();
    column.append(&entry);
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::Browse).css_classes(["ref-list", "navigation-sidebar"]).build();
    let scroll = gtk::ScrolledWindow::builder().child(&list).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build();
    column.append(&scroll);
    let count = gtk::Label::builder().xalign(1.0).hexpand(true).css_classes(["dim-label", "caption"]).build();
    column.append(&count);
    // (no title over it: its search field at its top, C-39)
    let dialog = adw::Dialog::builder().content_width(760).content_height(520).child(&column).build();
    // (still named for a screen reader)
    dialog.upcast_ref::<gtk::Widget>().update_property(&[gtk::accessible::Property::Label(&say("glossary.title", &[]))]);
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
    attach_list(view, Rc::new(ShellAt(Rc::downgrade(shell))));
}

/// The names' list over any box (Record's pages too: B-52, P277-1): @, and the host's other marks (+ its pages, #
/// GitHub's issues and pull requests), each listing what its host has, a pick written as ref_search::written says.
pub fn attach_list(view: &gtk::TextView, host: Rc<dyn AtHost>) {
    let buffer = view.buffer();
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::Browse).css_classes(["ref-list", "navigation-sidebar"]).build();
    let scroll = gtk::ScrolledWindow::builder()
        .child(&list)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(360)
        .width_request(520)
        .build();
    let count = gtk::Label::builder().xalign(1.0).css_classes(["dim-label", "caption", "pick-count"]).build();
    // (its count close under the list: no tall sliver at its foot)
    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    column.append(&scroll);
    column.append(&count);
    let pop = gtk::Popover::builder().child(&column).has_arrow(false).autohide(false).can_focus(false).position(gtk::PositionType::Top).css_classes(["pick-pop"]).build();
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
        /// Which mark it's for: @, + or #.
        which: char,
        shown: Vec<RefItem>,
        /// The arrows have moved the pick (Enter then takes it, even past a space).
        moved: bool,
    }
    let state = Rc::new(RefCell::new(At { mark: None, which: '@', shown: Vec::new(), moved: false }));
    // (a mark where it starts a list (ref_search::mark_starts: @ and + at a word's start, # anywhere): its place marked)
    let (s, marks) = (state.clone(), host.marks());
    buffer.connect_insert_text(move |buf, at, text| {
        let Some(which) = text.chars().next().filter(|c| text.chars().count() == 1 && marks.contains(*c)) else { return };
        let mut line = *at;
        line.set_line_offset(0);
        let before = buf.text(&line, at, true).to_string();
        if ref_search::mark_starts(&before, before.len(), which) {
            let mut st = s.borrow_mut();
            if let Some(m) = st.mark.take() {
                buf.delete_mark(&m);
            }
            st.mark = Some(buf.create_mark(None, at, true));
            st.which = which;
            st.moved = false;
        }
    });
    // (the word now: its mark's place, what's typed after it; None once it's not on)
    let word = {
        let (s, buffer) = (state.clone(), buffer.clone());
        Rc::new(move || -> Option<(i32, String)> {
            let mark = s.borrow().mark.clone()?;
            let which = s.borrow().which;
            let word = (!mark.is_deleted()).then(|| buffer.iter_at_mark(&mark).offset()).and_then(|a| {
                let caret = buffer.iter_at_mark(&buffer.get_insert()).offset();
                let all = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).to_string();
                // (the buffer's places are characters; ref_search's, bytes. Not in code: an @ there is a decorator's,
                // an address's: ref_search::at_word, both heads')
                let byte = |chars: i32| all.char_indices().nth(chars as usize).map_or(all.len(), |(b, _)| b);
                ref_search::mark_word(&all, byte(a), byte(caret), which).map(|word| (a, word))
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
    // (the list again, for what's typed now; a handle kept for #'s, filled once the issues are in)
    let again: Rc<RefCell<Option<std::rc::Weak<dyn Fn()>>>> = Rc::default();
    let refresh = {
        let (list, count, pop, s, word, view, column) = (list.clone(), count.clone(), pop.clone(), state.clone(), word.clone(), view.clone(), column.clone());
        let (host, again) = (host.clone(), again.clone());
        let scroll = scroll.clone();
        Rc::new(move || {
            let Some((a, q)) = word() else {
                pop.popdown();
                return;
            };
            let which = s.borrow().which;
            let (found, matched, total) = match which {
                '+' => {
                    let pages = host.pages(&q);
                    let n = ref_search::pages_found(&pages);
                    (pages, n, n)
                }
                '#' => {
                    let buffer = view.buffer();
                    let all = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).to_string();
                    let at = all.char_indices().nth(a as usize).map_or(all.len(), |(b, _)| b);
                    let then: Rc<dyn Fn()> = {
                        let again = again.clone();
                        Rc::new(move || {
                            let r = again.borrow().as_ref().and_then(std::rc::Weak::upgrade);
                            if let Some(r) = r {
                                r();
                            }
                        })
                    };
                    match ref_search::issue_waits(&all, at, &q) {
                        true => (Vec::new(), 0, 0),
                        false => {
                            let issues = host.issues(&q, then).unwrap_or_default();
                            let n = issues.len();
                            (issues, n, n)
                        }
                    }
                }
                _ => {
                    let (items, from) = host.space();
                    let (found, matched) = ref_search::search(&items, &q, PICK_LIMIT, &from);
                    (found, matched, items.len())
                }
            };
            if found.is_empty() {
                pop.popdown();
                return;
            }
            while let Some(child) = list.first_child() {
                list.remove(&child);
            }
            let words: Vec<&str> = q.split_whitespace().collect();
            for item in &found {
                list.append(&ref_row_on(host.as_ref(), item, &words));
            }
            // (a scrollbar only where the rows overflow: its own least height left a gap under a list of one or two)
            scroll.set_vscrollbar_policy(if found.len() > 14 { gtk::PolicyType::Automatic } else { gtk::PolicyType::External });
            if let Some(first) = list.row_at_index(0) {
                list.select_row(Some(&first));
            }
            count.set_label(&ref_search::list_foot(which, matched, total));
            s.borrow_mut().shown = found;
            // (its left on the @'s)
            let buffer = view.buffer();
            let rect = view.iter_location(&buffer.iter_at_offset(a));
            let (x, y) = view.buffer_to_window_coords(gtk::TextWindowType::Widget, rect.x(), rect.y());
            crate::widgets::place_popover(&pop, column.upcast_ref(), x, y, rect.height());
        })
    };
    {
        let r: Rc<dyn Fn()> = refresh.clone();
        *again.borrow_mut() = Some(Rc::downgrade(&r));
    }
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
            let name = ref_search::written(s.borrow().which, &item);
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
        let words = !s_k.borrow().moved && s_k.borrow().which == '@' && word_k().is_some_and(|(_, q)| q.trim().contains(' '));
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

/// How long a name's card stays once the pointer's off its name (recordhosts.CARD_LINGER: time to come onto it).
const CARD_LINGER_MS: u64 = 350;

/// A name's card (recordhosts.ref_card): its row as the lists draw it (logo, name, where it is) and what it is
/// (ref_search::card_about), in a box under the pointer.
pub fn name_card(host: &dyn AtHost, item: &RefItem) -> gtk::Box {
    let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).width_request(390).css_classes(["ref-card"]).build();
    column.append(&ref_row_on(host, item, &[]));
    let about = ref_search::card_about(item);
    if !about.is_empty() {
        column.append(
            &gtk::Label::builder()
                .label(about)
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(pango::WrapMode::WordChar)
                .max_width_chars(64)
                .margin_start(ICON_PX + 8)
                .css_classes(["dim-label", "caption"])
                .build(),
        );
    }
    column
}

/// The pointer over an @name in a box (Record's pages: B-52): its card just under the pointer (the name looked up in
/// what @ lists), gone CARD_LINGER_MS after the pointer's off it, unless it's come onto the card. What it gives back
/// shows a name's card at a point of the box, as the pointer there would (false: no such name): for scenes.
pub fn attach_name_cards(view: &gtk::TextView, host: Rc<dyn AtHost>) -> Rc<dyn Fn(&str, f64, f64) -> bool> {
    struct Shown {
        pop: Option<(gtk::Popover, String)>,
        going: Option<glib::SourceId>,
    }
    let shown = Rc::new(RefCell::new(Shown { pop: None, going: None }));
    let stay = {
        let shown = shown.clone();
        Rc::new(move || {
            if let Some(id) = shown.borrow_mut().going.take() {
                id.remove();
            }
        })
    };
    let leave = {
        let shown = shown.clone();
        Rc::new(move || {
            if shown.borrow().pop.is_none() || shown.borrow().going.is_some() {
                return;
            }
            let s = shown.clone();
            let id = glib::timeout_add_local_once(std::time::Duration::from_millis(CARD_LINGER_MS), move || {
                // (taken out first: its popping down may say the pointer's left it, which looks here again)
                let gone = {
                    let mut st = s.borrow_mut();
                    st.going = None;
                    st.pop.take()
                };
                if let Some((pop, _)) = gone {
                    pop.popdown();
                    glib::idle_add_local_once(move || pop.unparent());
                }
            });
            shown.borrow_mut().going = Some(id);
        })
    };
    // (name's card at x, y of the box: false if it's no name @ lists)
    let show: Rc<dyn Fn(&str, f64, f64) -> bool> = {
        let (v, s, st, lv) = (view.downgrade(), shown.clone(), stay.clone(), leave.clone());
        Rc::new(move |name: &str, x: f64, y: f64| {
        let Some(view) = v.upgrade() else { return false };
        if s.borrow().pop.as_ref().is_some_and(|(_, n)| n.eq_ignore_ascii_case(name)) {
            st();
            return true;
        }
        let Some(item) = host.space().0.into_iter().find(|i| i.surface.eq_ignore_ascii_case(name)) else {
            return false;
        };
        st();
        let old = s.borrow_mut().pop.take();
        if let Some((old, _)) = old {
            old.popdown();
            old.unparent();
        }
        let pop = gtk::Popover::builder()
            .child(&name_card(host.as_ref(), &item))
            .has_arrow(false)
            .autohide(false)
            .can_focus(false)
            .position(gtk::PositionType::Bottom)
            .css_classes(["ref-card"])
            .build();
        // (onto the card it stays; off it, it goes)
        let on_card = gtk::EventControllerMotion::new();
        let (st2, lv2) = (st.clone(), lv.clone());
        on_card.connect_enter(move |_, _, _| st2());
        on_card.connect_leave(move |_| lv2());
        pop.add_controller(on_card);
        pop.set_parent(&view);
        // (below the pointer, clear of its arrow)
        pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 14)));
        pop.popup();
        s.borrow_mut().pop = Some((pop, name.to_owned()));
        true
        })
    };
    let motion = gtk::EventControllerMotion::new();
    let (v, sh, lv) = (view.downgrade(), show.clone(), leave.clone());
    motion.connect_motion(move |_, x, y| {
        let Some(view) = v.upgrade() else { return };
        let (bx, by) = view.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
        let name = view.iter_at_location(bx, by).and_then(|at| {
            let buffer = view.buffer();
            let all = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).to_string();
            let byte = all.char_indices().nth(at.offset() as usize).map_or(all.len(), |(b, _)| b);
            client_core::record::markdown::ref_at(&all, byte)
        });
        if !name.is_some_and(|n| sh(&n, x, y)) {
            lv();
        }
    });
    let lv = leave.clone();
    motion.connect_leave(move |_| lv());
    view.add_controller(motion);
    let s = shown.clone();
    view.connect_destroy(move |_| {
        let pop = s.borrow_mut().pop.take();
        if let Some((pop, _)) = pop {
            pop.unparent();
        }
    });
    show
}
