//! The box's keys and its lists (windowproc.on_key, composerview's keys, chatinput.SlashCompleter,
//! ChatRefCompleter): Enter a new line or a list's next item, Ctrl/⌘+Enter sends, Tab and Alt+↑↓ move list items,
//! * ` / around a selection mark it, the / and @ lists opened as they're typed and picked from with ↑↓ Tab Enter.

use std::rc::Rc;

use client_core::composer::{
    mentions::{self, LIMIT},
    sends, slash,
    text::{self, Change},
};
use gtk::{gdk, glib};
use gtk4 as gtk;
use libadwaita::prelude::*;

use super::{Composer, pick::Row};

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

impl Composer {
    /// The keys and the lists wired to the box.
    pub(super) fn connect_keys(self: &Rc<Self>) {
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(me) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if me.key(key, state) {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        self.view.add_controller(keys);
        // (a / or @ typed: where it was, so its list opens on one typed, not one the caret's moved onto)
        let weak = Rc::downgrade(self);
        self.buffer.connect_insert_text(move |_, at, inserted| {
            let Some(me) = weak.upgrade() else { return };
            if me.is_putting() {
                return;
            }
            let offset = at.offset() as usize;
            if let Some(slash_at) = slash::typed_slash(inserted, offset) {
                me.state.borrow_mut().slash_typed = Some(slash_at);
            }
            if inserted == "@" && mentions::starts_search(&me.text(), offset) {
                me.state.borrow_mut().ref_at = Some(offset);
                me.state.borrow_mut().ref_moved = false;
            }
        });
        let weak = Rc::downgrade(self);
        self.buffer.connect_changed(move |_| {
            if let Some(me) = weak.upgrade() {
                me.typed();
                me.complete();
            }
        });
        let weak = Rc::downgrade(self);
        self.slash.connect_pick(move || {
            if let Some(me) = weak.upgrade() {
                me.pick_slash();
            }
        });
        let weak = Rc::downgrade(self);
        self.refs.connect_pick(move || {
            if let Some(me) = weak.upgrade() {
                me.pick_ref();
            }
        });
        let weak = Rc::downgrade(self);
        self.view.connect_has_focus_notify(move |view| {
            if let Some(me) = weak.upgrade()
                && !view.has_focus()
            {
                me.slash.hide();
                me.refs.hide();
            }
        });
    }

    /// A key in the box: true if it's taken.
    fn key(self: &Rc<Self>, key: gdk::Key, state: gdk::ModifierType) -> bool {
        let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
        let meta = state.contains(gdk::ModifierType::META_MASK);
        let alt = state.contains(gdk::ModifierType::ALT_MASK);
        let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
        // the lists first (handle_key)
        for (list, slash) in [(&self.slash, true), (&self.refs, false)] {
            if !list.is_open() {
                continue;
            }
            match key {
                gdk::Key::Up => {
                    list.step(-1);
                    self.state.borrow_mut().ref_moved = true;
                    return true;
                }
                gdk::Key::Down => {
                    list.step(1);
                    self.state.borrow_mut().ref_moved = true;
                    return true;
                }
                gdk::Key::Escape => {
                    list.hide();
                    let mut st = self.state.borrow_mut();
                    st.slash_typed = None;
                    st.ref_at = None;
                    return true;
                }
                gdk::Key::Tab => {
                    if slash {
                        self.pick_slash()
                    } else {
                        self.pick_ref()
                    }
                    return true;
                }
                gdk::Key::Return | gdk::Key::KP_Enter if !ctrl && !meta => {
                    let take = slash || {
                        let st = self.state.borrow();
                        mentions::enter_picks(
                            st.ref_word.as_ref().map_or("", |(_, q)| q.as_str()),
                            st.ref_moved,
                        )
                    };
                    if take && list.picked().is_some() {
                        if slash {
                            self.pick_slash()
                        } else {
                            self.pick_ref()
                        }
                        return true;
                    }
                }
                _ => {}
            }
        }
        let content = self.text();
        let (anchor, caret) = self.selection();
        let (a, b) = (anchor.min(caret), anchor.max(caret));
        // (just formatted, and Left or Right: outside its marks)
        if let Some((wa, wb)) = self.state.borrow_mut().wrapped.take()
            && (key == gdk::Key::Left || key == gdk::Key::Right)
            && !shift
            && (wa, wb) == (a, b)
        {
            let to = text::leave_wrapped(&content, a, b, key == gdk::Key::Right);
            self.select(to, to);
            return true;
        }
        // Tab: a list item in or out a level (tab_key)
        if key == gdk::Key::Tab || key == gdk::Key::ISO_Left_Tab {
            if ctrl || meta || alt {
                return false;
            }
            let step = if shift || key == gdk::Key::ISO_Left_Tab {
                -1
            } else {
                1
            };
            if let Some(change) = text::indent(&content, a, b, step) {
                self.apply(&change);
                return true;
            }
            return false;
        }
        // Alt+↑↓: a list item past its neighbour
        if (key == gdk::Key::Up || key == gdk::Key::Down) && alt && !(ctrl || meta || shift) {
            return match text::move_item(&content, caret, if key == gdk::Key::Up { -1 } else { 1 })
            {
                Some(Some(change)) => {
                    self.apply(&change);
                    true
                }
                Some(None) => true,
                None => false,
            };
        }
        // * ` / around a selection: bold, code, italic
        if !(ctrl || meta)
            && a != b
            && let Some(ch) = key.to_unicode()
            && matches!(ch, '*' | '`' | '/')
            && let Some(change) = text::wrap_selection(&content, a, b, ch)
        {
            let select = change.select;
            self.apply(&change);
            self.state.borrow_mut().wrapped = select.map(|(x, y)| (x.min(y), x.max(y)));
            return true;
        }
        // (GTK binds only ⌘V on a Mac: Ctrl+V pastes there as well)
        if cfg!(target_os = "macos") && ctrl && (key == gdk::Key::v || key == gdk::Key::V) {
            self.view.emit_paste_clipboard();
            return true;
        }
        if key == gdk::Key::BackSpace && a == b && !(ctrl || meta || alt) {
            if let Some(change) = text::quote_backspace(&content, caret) {
                self.apply(&change);
                return true;
            }
            return false;
        }
        if key == gdk::Key::Return || key == gdk::Key::KP_Enter {
            if !sends(ctrl, meta) {
                // (Enter: a new line, a list's next item; Shift+Enter a plain one)
                if shift {
                    return false;
                }
                if let Some(change) = text::newline(&content, caret) {
                    self.apply(&change);
                    return true;
                }
                return false;
            }
            self.send_now();
            return true;
        }
        if key == gdk::Key::Escape {
            let on = self.on_escape.borrow().clone();
            return on.is_some_and(|on| on());
        }
        false
    }

    /// Enter's send (on_send): a send id for the emptying, so the host's draft empties with it.
    pub fn send_now(self: &Rc<Self>) {
        self.slash.hide();
        self.refs.hide();
        let on = self.on_send.borrow().clone();
        if let Some(on) = on {
            self.state.borrow_mut().send_id = Some(uuid_v4());
            on();
            self.state.borrow_mut().send_id = None;
        }
    }

    /// The / and @ lists as the text and caret now are.
    pub(super) fn complete(self: &Rc<Self>) {
        let content = self.text();
        let caret = self.caret();
        let typed = self.state.borrow().slash_typed;
        let word = slash::word(&content, caret, typed);
        if let Some((start, q)) = word.clone() {
            let commands = self.state.borrow().commands.clone();
            let found = slash::matches(&commands, &q);
            if found.is_empty() {
                self.slash.hide();
            } else {
                let rows: Vec<Row> = found
                    .iter()
                    .map(|c| Row {
                        icon: None,
                        name: format!(
                            "/{}{}",
                            c.name,
                            if c.argument_hint.is_empty() {
                                String::new()
                            } else {
                                format!(" {}", c.argument_hint)
                            }
                        ),
                        about: slash::about(c),
                        tip: None,
                        faint: false,
                        words: vec![q.clone()],
                    })
                    .collect();
                let n = rows.len();
                self.slash.fit(&self.card);
                self.slash.show(
                    rows,
                    Some(0),
                    &slash::found(n),
                    false,
                    Some(super::PickList::over(
                        self.view.upcast_ref(),
                        start,
                        &self.card,
                    )),
                );
            }
            self.state.borrow_mut().slash_word = Some((start, q));
            self.refs.hide();
            return;
        }
        self.state.borrow_mut().slash_word = None;
        self.slash.hide();
        let at = self.state.borrow().ref_at;
        let found = at.and_then(|at| mentions::word(&content, at, caret, false));
        match found {
            Some((start, q)) => {
                self.state.borrow_mut().ref_word = Some((start, q.clone()));
                let st = self.state.borrow();
                let Some(space) = &st.space else {
                    drop(st);
                    self.refs.fit(&self.card);
                    self.refs.show(
                        vec![],
                        None,
                        "",
                        true,
                        Some(super::PickList::over(
                            self.view.upcast_ref(),
                            start,
                            &self.card,
                        )),
                    );
                    return;
                };
                let (items, total) = space.search(&q, LIMIT, now());
                let rows: Vec<Row> = items
                    .iter()
                    .map(|item| Row {
                        icon: Some(item.icon.clone()).filter(|i| !i.is_empty()),
                        name: item.name().to_owned(),
                        about: item.summary.clone(),
                        tip: item.tip.clone(),
                        faint: item.faint,
                        words: q.split_whitespace().map(str::to_owned).collect(),
                    })
                    .collect();
                let busy = space.busy;
                drop(st);
                let note = if total > rows.len() {
                    client_core::copy::say("references.more", &[("n", (total - rows.len()).into())])
                } else {
                    String::new()
                };
                self.refs.fit(&self.card);
                let first = (!rows.is_empty()).then_some(0);
                self.refs.show(
                    rows,
                    first,
                    &note,
                    busy,
                    Some(super::PickList::over(
                        self.view.upcast_ref(),
                        start,
                        &self.card,
                    )),
                );
            }
            None => {
                let mut st = self.state.borrow_mut();
                st.ref_word = None;
                if at.is_some_and(|at| caret <= at) {
                    st.ref_at = None;
                }
                drop(st);
                self.refs.hide();
            }
        }
        self.restyle();
    }

    /// The / list's pick put in for the word (SlashCompleter.pick): "/name " with the caret after it.
    fn pick_slash(self: &Rc<Self>) {
        let Some(i) = self.slash.picked() else { return };
        let Some((start, q)) = self.state.borrow().slash_word.clone() else {
            return;
        };
        let commands = self.state.borrow().commands.clone();
        let found = slash::matches(&commands, &q);
        let Some(command) = found.get(i) else { return };
        let content = self.text();
        let change = slash::replace(
            &content,
            start,
            self.caret(),
            &format!("/{} ", command.name),
        );
        self.slash.hide();
        self.state.borrow_mut().slash_typed = None;
        self.apply(&change);
    }

    /// The @ list's pick put in for the search (RefCompleter.pick): its canonical @name and a space.
    fn pick_ref(self: &Rc<Self>) {
        let Some(i) = self.refs.picked() else { return };
        let Some((start, q)) = self.state.borrow().ref_word.clone() else {
            return;
        };
        let name = {
            let st = self.state.borrow();
            let Some(space) = &st.space else { return };
            let (items, _) = space.search(&q, LIMIT, now());
            let Some(item) = items.get(i) else { return };
            item.canonical.clone()
        };
        let content = self.text();
        let insert = format!("@{} ", name.trim_start_matches('@'));
        let change: Change = slash::replace(&content, start, self.caret(), &insert);
        {
            let mut st = self.state.borrow_mut();
            st.ref_at = None;
            st.ref_word = None;
        }
        self.refs.hide();
        self.apply(&change);
    }
}

fn uuid_v4() -> String {
    glib::uuid_string_random().to_string()
}
