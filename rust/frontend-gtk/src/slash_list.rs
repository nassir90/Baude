//! The / list over the chat's box (chatinput.SlashCompleter, client_core::slash): while the word the caret's at the
//! end of is a /word (the prompt's first, or a / just typed at a word's start, not in code nor a path), the commands
//! that fit it, Baude's own and then the agent's (its host's), each with whose it is, its arguments and what it does.
//! It goes as the @ list does: ↑ ↓ Page Up and Page Down move, Enter, Tab or a click puts the command in where its
//! /word was, Esc leaves it.

use std::{cell::RefCell, rc::Rc};

use client_core::{copy::say, slash};
use gtk::{gdk, glib, prelude::*};
use gtk4 as gtk;

use crate::app::Shell;

struct Slash {
    /// What was typed after the / when the list was last filled: the pick's kept only while it's the same.
    q: String,
    /// Where a / was just typed (its character offset): past the prompt's start, only that one starts the list.
    typed: Option<gtk::TextMark>,
    shown: Vec<slash::Command>,
    /// The arrows have moved the pick.
    moved: bool,
}

/// The agent's commands as the host the open chat (or the New session) is on has them.
fn agents_commands(shell: &Rc<Shell>) -> Vec<slash::Command> {
    let Some(host) = shell.selection_host() else { return Vec::new() };
    shell.network.read(|app| {
        let init = app.hosts.remotes.get(&host)?.info.as_ref()?.init.as_ref()?.as_ref()?.clone();
        Some(slash::from_init(Some(&init)))
    })
    .unwrap_or_default()
}

fn row(c: &slash::Command) -> gtk::Box {
    // (as a RefRow: its logo, its name, a dim small line on it; the row's own padding its only margin)
    let line = gtk::Box::builder().spacing(8).build();
    let icon = gtk::Image::from_icon_name(if c.claude { "baude-claude-symbolic" } else { "utilities-terminal-symbolic" });
    icon.add_css_class("dim-label");
    line.append(&icon);
    line.append(&gtk::Label::builder().label(format!("/{}", c.name)).xalign(0.0).build());
    let about = gtk::Label::builder()
        .label(slash::about(c))
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["dim-label", "caption"])
        .build();
    if !c.description.is_empty() {
        about.set_tooltip_text(Some(&c.description));
    }
    line.append(&about);
    line
}

pub fn attach(shell: &Rc<Shell>, view: &gtk::TextView) {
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
    // (a clear gap above the box: chatinput.SlashCompleter)
    pop.set_offset(0, -10);
    let state = Rc::new(RefCell::new(Slash { q: String::new(), typed: None, shown: Vec::new(), moved: false }));
    // (a / just typed: where it went, so a /word there, past the prompt's start, starts the list; one pasted doesn't)
    let s = state.clone();
    buffer.connect_insert_text(move |buf, at, text| {
        if text != "/" {
            return;
        }
        let mut st = s.borrow_mut();
        if let Some(m) = st.typed.take() {
            buf.delete_mark(&m);
        }
        st.typed = Some(buf.create_mark(None, at, true));
        st.moved = false;
    });
    // (the /word now, as client_core::slash reads it: its character start and what's typed after the /)
    let word = {
        let (s, buffer) = (state.clone(), buffer.clone());
        Rc::new(move || -> Option<(i32, String)> {
            let all = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).to_string();
            let byte = |chars: i32| all.char_indices().nth(chars.max(0) as usize).map_or(all.len(), |(b, _)| b);
            let caret = byte(buffer.iter_at_mark(&buffer.get_insert()).offset());
            let typed = s.borrow().typed.as_ref().filter(|m| !m.is_deleted()).map(|m| byte(buffer.iter_at_mark(m).offset()));
            let (start, q) = slash::word(&all, caret, typed)?;
            Some((all[..start].chars().count() as i32, q))
        })
    };
    let refresh = {
        let (shell, list, count, pop, s, word, view, column) = (shell.clone(), list.clone(), count.clone(), pop.clone(), state.clone(), word.clone(), view.clone(), column.clone());
        Rc::new(move || {
            let Some((at, q)) = word() else {
                pop.popdown();
                return;
            };
            let all = slash::commands(&agents_commands(&shell));
            let found = slash::matches(&all, &q);
            // (what's picked stays picked as the list comes again, the agent's commands coming in)
            // (more typed: the pick starts again at the top)
            if s.borrow().q != q {
                let mut st = s.borrow_mut();
                st.q = q.clone();
                st.moved = false;
            }
            let kept = s.borrow().moved.then(|| list.selected_row().and_then(|r| s.borrow().shown.get(r.index() as usize).map(|c| c.name.clone()))).flatten();
            while let Some(child) = list.first_child() {
                list.remove(&child);
            }
            for c in &found {
                list.append(&row(c));
            }
            let pick = kept.and_then(|name| found.iter().position(|c| c.name == name)).unwrap_or(0);
            if let Some(r) = list.row_at_index(pick as i32) {
                list.select_row(Some(&r));
            }
            count.set_label(&if found.is_empty() { say("meta.nothing_found", &[]) } else { say("meta.found", &[("n", (found.len() as i64).into())]) });
            s.borrow_mut().shown = found;
            // (its left on the /'s)
            let buffer = view.buffer();
            let rect = view.iter_location(&buffer.iter_at_offset(at));
            let (x, y) = view.buffer_to_window_coords(gtk::TextWindowType::Widget, rect.x(), rect.y());
            crate::widgets::place_popover(&pop, column.upcast_ref(), x, y, rect.height());
        })
    };
    let r = refresh.clone();
    buffer.connect_changed(move |_| {
        let r = r.clone();
        glib::idle_add_local_once(move || r());
    });
    let r = refresh.clone();
    buffer.connect_notify_local(Some("cursor-position"), move |_, _| r());
    // (the picked command in place of the /word, the caret after it and a space)
    let accept = {
        let (s, word, list, pop, buffer) = (state.clone(), word.clone(), list.clone(), pop.clone(), buffer.clone());
        Rc::new(move || {
            let Some((at, _)) = word() else { return };
            let Some(c) = list.selected_row().and_then(|r| s.borrow().shown.get(r.index() as usize).cloned()) else { return };
            let mut start = buffer.iter_at_offset(at);
            let mut end = buffer.iter_at_mark(&buffer.get_insert());
            // (a space next already: it goes, so there's one)
            if end.char() == ' ' {
                end.forward_char();
            }
            buffer.begin_user_action();
            buffer.delete(&mut start, &mut end);
            buffer.insert(&mut start, &format!("/{} ", c.name));
            buffer.end_user_action();
            pop.popdown();
        })
    };
    let a = accept.clone();
    list.connect_row_activated(move |_, _| a());
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let (pop_k, list_k, s_k, scroll_k) = (pop.clone(), list.clone(), state.clone(), scroll.clone());
    keys.connect_key_pressed(move |_, key, _, mods| {
        if !pop_k.is_visible() || s_k.borrow().shown.is_empty() {
            return glib::Propagation::Proceed;
        }
        // (⌘Enter / Ctrl+Enter sends, Shift+Enter is a new line: as the @ list leaves them)
        if matches!(key, gdk::Key::Return | gdk::Key::KP_Enter)
            && mods.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::META_MASK | gdk::ModifierType::SHIFT_MASK)
        {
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
                pop_k.popdown();
                return glib::Propagation::Stop;
            }
            _ => return glib::Propagation::Proceed,
        };
        let at = list_k.selected_row().map_or(0, |r| r.index());
        let n = s_k.borrow().shown.len() as i32;
        if let Some(row) = list_k.row_at_index((at + step).clamp(0, (n - 1).max(0))) {
            list_k.select_row(Some(&row));
            if let Some(bounds) = row.compute_bounds(&list_k) {
                let adj = scroll_k.vadjustment();
                let (top, bottom) = (f64::from(bounds.y()), f64::from(bounds.y() + bounds.height()));
                if top < adj.value() {
                    adj.set_value(top);
                } else if bottom > adj.value() + adj.page_size() {
                    adj.set_value(bottom - adj.page_size());
                }
            }
        }
        s_k.borrow_mut().moved = true;
        glib::Propagation::Stop
    });
    view.add_controller(keys);
    let p = pop.clone();
    view.connect_destroy(move |_| p.unparent());
}
