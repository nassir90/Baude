//! Find in the chat (chatfind.ChatFind, ⌘F/Ctrl+F): a bar over the chat with the words looked for (the selection's
//! line, if there's one), how many of them ("3 of 12", "No matches"), previous and next, ×. Every match is shaded
//! where the chat's drawn, the current one stronger and scrolled to; Enter and Shift+Enter step, wrapping round;
//! Esc or × closes it, the shading gone. The matching's client-core's (find).

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use client_core::{copy::say, find};
use gtk::{gdk, glib, prelude::*};
use gtk4 as gtk;

use crate::app::Shell;

pub struct FindBar {
    pub bar: gtk::SearchBar,
    entry: gtk::SearchEntry,
    count: gtk::Label,
    matches: RefCell<Vec<(usize, usize)>>,
    at: Cell<Option<usize>>,
}

impl FindBar {
    pub fn new() -> Rc<Self> {
        let entry = gtk::SearchEntry::builder()
            .placeholder_text(say("find.placeholder", &[]))
            .hexpand(true)
            .width_chars(4)
            .build();
        let count = gtk::Label::builder().css_classes(["dim-label", "caption", "numeric"]).build();
        let previous = gtk::Button::builder()
            .icon_name("go-up-symbolic")
            .tooltip_text(say("find.previous", &[]))
            .css_classes(["flat"])
            .build();
        let next = gtk::Button::builder()
            .icon_name("go-down-symbolic")
            .tooltip_text(say("find.next", &[]))
            .css_classes(["flat"])
            .build();
        let line = gtk::Box::builder().spacing(6).build();
        line.append(&entry);
        line.append(&count);
        line.append(&previous);
        line.append(&next);
        let bar = gtk::SearchBar::builder()
            .child(&line)
            .show_close_button(true)
            .css_classes(["find-bar"])
            .build();
        bar.connect_entry(&entry);
        let this = Rc::new(Self {
            bar,
            entry,
            count,
            matches: RefCell::default(),
            at: Cell::new(None),
        });
        for (button, forward) in [(previous, false), (next, true)] {
            let weak = Rc::downgrade(&this);
            button.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.entry.emit_by_name::<()>(if forward { "next-match" } else { "previous-match" }, &[]);
                }
            });
        }
        this
    }

    /// Its handlers, on the window's chat.
    pub fn connect(self: &Rc<Self>, shell: &Rc<Shell>) {
        let (weak, me) = (Rc::downgrade(shell), Rc::downgrade(self));
        self.entry.connect_search_changed(move |entry| {
            if let (Some(shell), Some(me)) = (weak.upgrade(), me.upgrade()) {
                me.look(&shell, &entry.text());
            }
        });
        for (signal, forward) in [("activate", true), ("next-match", true), ("previous-match", false)] {
            let (weak, me) = (Rc::downgrade(shell), Rc::downgrade(self));
            self.entry.connect_local(signal, false, move |_| {
                if let (Some(shell), Some(me)) = (weak.upgrade(), me.upgrade()) {
                    me.step(&shell, forward);
                }
                None
            });
        }
        // (Shift+Enter: the previous one)
        let keys = gtk::EventControllerKey::new();
        let (weak, me) = (Rc::downgrade(shell), Rc::downgrade(self));
        keys.connect_key_pressed(move |_, key, _, mods| {
            if matches!(key, gdk::Key::Return | gdk::Key::KP_Enter) && mods.contains(gdk::ModifierType::SHIFT_MASK) {
                if let (Some(shell), Some(me)) = (weak.upgrade(), me.upgrade()) {
                    me.step(&shell, false);
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.entry.add_controller(keys);
        let weak = Rc::downgrade(shell);
        self.bar.connect_search_mode_enabled_notify(move |bar| {
            if !bar.is_search_mode()
                && let Some(shell) = weak.upgrade()
            {
                shell.chat().transcript.set_find(None);
            }
        });
    }

    /// Opened (⌘F), its words the selection's line if there's one, looked for at once.
    pub fn open(self: &Rc<Self>, shell: &Rc<Shell>) {
        if let Some(selected) = shell.chat().transcript.selected_line() {
            self.entry.set_text(&selected);
        }
        self.bar.set_search_mode(true);
        self.entry.grab_focus();
        self.look(shell, &self.entry.text());
    }

    /// Opened with these words (the find scene).
    pub fn open_with(self: &Rc<Self>, shell: &Rc<Shell>, words: &str) {
        self.entry.set_text(words);
        self.bar.set_search_mode(true);
        self.look(shell, words);
    }

    /// The chat looked through for query: its matches counted and shaded, the one nearest its end current.
    fn look(&self, shell: &Rc<Shell>, query: &str) {
        let matches = find::matches(&shell.chat().transcript.blocks(), query);
        let at = matches.len().checked_sub(1);
        *self.matches.borrow_mut() = matches;
        self.at.set(at);
        self.show(shell, query);
    }

    fn step(&self, shell: &Rc<Shell>, forward: bool) {
        let total = self.matches.borrow().len();
        self.at.set(find::step(self.at.get(), total, forward));
        self.show(shell, &self.entry.text());
    }

    fn show(&self, shell: &Rc<Shell>, query: &str) {
        let total = self.matches.borrow().len();
        self.count.set_text(&find::count(self.at.get(), total, query));
        let current = self.at.get().and_then(|a| self.matches.borrow().get(a).copied());
        if let Some((block, _)) = current {
            shell.chat().transcript.jump_to(block);
        }
        let query = query.trim();
        shell
            .chat()
            .transcript
            .set_find((!query.is_empty()).then(|| (query.to_owned(), current)));
    }
}
