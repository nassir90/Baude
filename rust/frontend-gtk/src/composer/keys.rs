//! The box's keys and its lists (windowproc.on_key, composerview's keys, chatinput.SlashCompleter,
//! ChatRefCompleter): Enter a new line or a list's next item, Ctrl/⌘+Enter sends, Tab and Alt+↑↓ move list items,
//! * ` / around a selection mark it, the / and @ lists opened as they're typed and picked from with ↑↓ Tab Enter.

use std::rc::Rc;

use client_core::composer::{
    boxed::{ListKind, now},
    sends,
    text::{self},
};
use gtk::{gdk, glib};
use gtk4 as gtk;
use libadwaita::prelude::*;

use super::{Composer, pick::Row};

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
            let content = me.text();
            me.state.borrow_mut().inserted(inserted, offset, &content);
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
                    self.state.borrow_mut().close_lists();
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
                    let take = self.state.borrow().enter_picks(if slash {
                        ListKind::Slash
                    } else {
                        ListKind::Ref
                    });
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
        let found = self.state.borrow_mut().complete(&content, caret, now());
        let (list, other) = match found.as_ref().map(|c| c.kind) {
            Some(ListKind::Slash) => (&self.slash, &self.refs),
            _ => (&self.refs, &self.slash),
        };
        other.hide();
        match found {
            Some(c) => {
                list.fit(&self.card);
                list.show(
                    c.rows,
                    c.first,
                    &c.note,
                    c.busy,
                    Some(super::PickList::over(
                        self.view.upcast_ref(),
                        c.start,
                        &self.card,
                    )),
                );
            }
            None => list.hide(),
        }
        self.restyle();
    }

    fn pick(self: &Rc<Self>, kind: ListKind) {
        let list = if kind == ListKind::Slash { &self.slash } else { &self.refs };
        let Some(i) = list.picked() else { return };
        let (content, caret) = (self.text(), self.caret());
        let change = self
            .state
            .borrow_mut()
            .pick(kind, i, &content, caret, now());
        if let Some(change) = change {
            list.hide();
            self.apply(&change);
        }
    }

    /// The / list's pick put in for the word (SlashCompleter.pick).
    fn pick_slash(self: &Rc<Self>) {
        self.pick(ListKind::Slash);
    }

    /// The @ list's pick put in for the search (RefCompleter.pick).
    fn pick_ref(self: &Rc<Self>) {
        self.pick(ListKind::Ref);
    }
}

fn uuid_v4() -> String {
    glib::uuid_string_random().to_string()
}
