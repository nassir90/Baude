//! Meta shell (metashell.MetaShell): Ctrl+/ opens a one-line minibuffer under the main area to ask Meta, as wide as
//! it (schema/ui MetaShell.region). Meta's own box comes down into it: the name in the accent, then the box. Asked,
//! what was asked stays, greyed, with a thin bar running along the top while Meta works; then it closes once Meta
//! changed something, holds a form Meta brought up over the box, or says Meta's answer in a line over it.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    rc::Rc,
    time::Duration,
};

use client_core::{
    copy::say,
    meta::{forms, NAME},
    state::MainPage,
};
use gtk::{gdk, glib, prelude::*};
use gtk4 as gtk;

use crate::app::Shell;

const PULSE_MS: u64 = 120;

pub struct MetaShell {
    pub root: gtk::Box,
    bar: gtk::ProgressBar,
    forms: gtk::Box,
    pub echo: gtk::Label,
    asked: gtk::Label,
    stop: gtk::Button,
    slot: gtk::Box,
    pulse: RefCell<Option<glib::SourceId>>,
    back_to: RefCell<Option<glib::WeakRef<gtk::Widget>>>,
    /// The forms and actions there were as a turn began: what it brought up or did, told apart at its end.
    before: RefCell<Option<(BTreeSet<String>, BTreeSet<String>)>>,
    /// Forms held over the box (their ids), out of their replies till they're done.
    held: RefCell<Vec<String>>,
    was_busy: Cell<bool>,
}

impl MetaShell {
    pub fn new() -> Self {
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .visible(false)
            .focusable(true)
            .css_classes(["meta-shell"])
            .build();
        let bar = gtk::ProgressBar::builder().visible(false).can_target(false).css_classes(["meta-shell-bar"]).build();
        root.append(&bar);
        let forms = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .visible(false)
            .margin_start(8)
            .margin_end(8)
            .margin_top(8)
            .css_classes(["meta-ui"])
            .build();
        root.append(&forms);
        let echo = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .lines(3)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .visible(false)
            .margin_start(14)
            .margin_end(14)
            .margin_top(8)
            .selectable(true)
            .css_classes(["meta-shell-echo"])
            .build();
        root.append(&echo);
        let line = gtk::Box::builder().spacing(8).margin_start(12).margin_end(6).margin_top(6).margin_bottom(6).build();
        let prompt = gtk::Label::builder().label(NAME).css_classes(["meta-shell-prompt"]).build();
        line.append(&prompt);
        let asked = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .visible(false)
            .hexpand(true)
            .margin_top(5)
            .margin_bottom(5)
            .css_classes(["dim-label", "meta-shell-asked"])
            .build();
        line.append(&asked);
        let stop = gtk::Button::builder()
            .icon_name("media-playback-stop-symbolic")
            .visible(false)
            .tooltip_text(say("common.stop", &[]))
            .css_classes(["flat"])
            .build();
        line.append(&stop);
        let slot = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).build();
        line.append(&slot);
        root.append(&line);
        Self {
            root,
            bar,
            forms,
            echo,
            asked,
            stop,
            slot,
            pulse: RefCell::default(),
            back_to: RefCell::default(),
            before: RefCell::default(),
            held: RefCell::default(),
            was_busy: Cell::new(false),
        }
    }

    pub fn connect(&self, shell: &Rc<Shell>) {
        crate::app::clicked(&self.stop, shell, |shell| {
            if let Some(c) = shell.meta.core() {
                c.borrow_mut().stop();
            }
            crate::meta::pump(shell);
        });
        // (Esc the box, its @ list and the form didn't take: Meta stopped if it's at work, else the shell closed)
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(shell);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(shell) = weak.upgrade() else { return glib::Propagation::Proceed };
            if key != gdk::Key::Escape || state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK) {
                return glib::Propagation::Proceed;
            }
            let busy = shell.meta.core().is_some_and(|c| c.borrow().busy());
            if busy {
                if let Some(c) = shell.meta.core() {
                    c.borrow_mut().stop();
                }
                crate::meta::pump(&shell);
            } else {
                shell.meta_shell.close(&shell);
            }
            glib::Propagation::Stop
        });
        self.root.add_controller(keys);
    }

    pub fn shown(&self, shell: &Rc<Shell>) -> bool {
        self.root.is_visible() && shell.meta.composer.parent().is_some_and(|p| p == self.slot)
    }

    pub fn toggle(&self, shell: &Rc<Shell>) {
        if self.shown(shell) {
            self.close(shell);
        } else {
            self.open(shell);
        }
    }

    /// Meta's box down here, the focus in it; Meta's page already shown: its box focused there.
    pub fn open(&self, shell: &Rc<Shell>) {
        if shell.view.borrow().main == MainPage::Meta {
            shell.meta.input.grab_focus();
            return;
        }
        if self.shown(shell) {
            shell.meta.input.grab_focus();
            return;
        }
        let focus = gtk::prelude::GtkWindowExt::focus(&shell.window);
        let weak = glib::WeakRef::new();
        weak.set(focus.filter(|f| !f.is_ancestor(&shell.meta.root)).as_ref());
        *self.back_to.borrow_mut() = Some(weak);
        let composer = &shell.meta.composer;
        if let Some(parent) = composer.parent().and_then(|p| p.downcast::<gtk::Box>().ok()) {
            parent.remove(composer);
        }
        self.slot.append(composer);
        self.echo.set_visible(false);
        self.root.set_visible(true);
        let busy = shell.meta.core().is_some_and(|c| c.borrow().busy());
        self.busy(shell, busy);
        shell.meta.input.grab_focus();
    }

    /// Meta's box (and the form held) back in Meta's page, the keys back where they were.
    pub fn close(&self, shell: &Rc<Shell>) {
        if !self.shown(shell) {
            return;
        }
        self.put_back(shell);
        let target = self.back_to.borrow_mut().take().and_then(|w| w.upgrade());
        match target {
            Some(t) => {
                t.grab_focus();
            }
            None => {
                shell.chat.input.grab_focus();
            }
        }
    }

    fn put_back(&self, shell: &Rc<Shell>) {
        let composer = &shell.meta.composer;
        if composer.parent().is_none_or(|p| p != self.slot) {
            return;
        }
        self.pulse(false);
        self.release(shell);
        self.slot.remove(composer);
        self.slot.set_visible(true);
        if let Some(column) = shell.meta.changes.parent().and_then(|p| p.downcast::<gtk::Box>().ok()) {
            // (after the changes bar and the exhausted line: where it was)
            let after = shell.meta.changes.next_sibling();
            column.insert_child_after(composer, after.as_ref());
        }
        self.asked.set_visible(false);
        self.echo.set_visible(false);
        self.root.set_visible(false);
    }

    /// Meta at work, or done: what was asked greyed and the bar running; at its end, what came of it.
    pub fn busy(&self, shell: &Rc<Shell>, busy: bool) {
        if !self.root.is_visible() {
            self.was_busy.set(busy);
            return;
        }
        self.pulse(busy);
        let Some(core) = shell.meta.core() else { return };
        if busy {
            let c = core.borrow();
            let asked = c.store.messages.iter().rev().find(|m| m["role"] == "user").and_then(|m| m["text"].as_str()).unwrap_or("");
            self.asked.set_label(&asked.split_whitespace().collect::<Vec<_>>().join(" "));
            let forms_now: BTreeSet<String> = forms::all_specs(&c).iter().filter_map(|s| s["id"].as_str().map(str::to_owned)).collect();
            let actions: BTreeSet<String> = c.store.actions.iter().filter_map(|a| a["id"].as_str().map(str::to_owned)).collect();
            drop(c);
            *self.before.borrow_mut() = Some((forms_now, actions));
            self.release(shell);
            self.echo.set_visible(false);
        }
        self.asked.set_visible(busy);
        self.stop.set_visible(busy);
        self.slot.set_visible(!busy);
        if busy {
            self.root.grab_focus();
        }
        if !busy && self.was_busy.replace(false) || !busy && self.before.borrow().is_some() {
            let weak = Rc::downgrade(shell);
            glib::idle_add_local_once(move || {
                if let Some(shell) = weak.upgrade() {
                    shell.meta_shell.turn_ended(&shell);
                }
            });
        }
        self.was_busy.set(busy);
    }

    /// A turn's end: a form it brought up held over the box; something it changed, the shell closed; else its answer
    /// in a line over the box.
    fn turn_ended(&self, shell: &Rc<Shell>) {
        let Some((forms_before, actions_before)) = self.before.borrow_mut().take() else { return };
        if !self.shown(shell) {
            return;
        }
        let Some(core) = shell.meta.core() else { return };
        let c = core.borrow();
        let new: Vec<String> = forms::all_specs(&c)
            .iter()
            .filter(|s| s["state"].as_str().unwrap_or("open") == "open")
            .filter_map(|s| s["id"].as_str().map(str::to_owned))
            .filter(|id| !forms_before.contains(id))
            .collect();
        let acted = c.store.actions.iter().any(|a| a["id"].as_str().is_some_and(|id| !actions_before.contains(id)));
        let reply = c.store.messages.last().filter(|m| m["role"] == "meta").and_then(|m| m["text"].as_str()).unwrap_or("").to_owned();
        drop(c);
        if !new.is_empty() {
            self.hold(shell, new);
            shell.meta.input.grab_focus();
        } else if acted {
            let weak = Rc::downgrade(shell);
            glib::idle_add_local_once(move || {
                if let Some(shell) = weak.upgrade() {
                    shell.meta_shell.close(&shell);
                }
            });
        } else {
            self.echo.set_label(&reply.split_whitespace().collect::<Vec<_>>().join(" "));
            self.echo.set_visible(!reply.is_empty());
            shell.meta.input.grab_focus();
        }
    }

    /// The forms Meta brought up, over the box; once they're all submitted or cancelled, the shell's done.
    fn hold(&self, shell: &Rc<Shell>, ids: Vec<String>) {
        for id in &ids {
            if let Some(w) = shell.meta.form_widget(id) {
                if let Some(parent) = w.parent().and_then(|p| p.downcast::<gtk::Box>().ok()) {
                    parent.remove(&w);
                }
                w.remove_css_class("meta-pinned");
                self.forms.append(&w);
            }
        }
        self.forms.set_visible(true);
        *self.held.borrow_mut() = ids;
        let weak = Rc::downgrade(shell);
        glib::timeout_add_local(Duration::from_millis(200), move || {
            let Some(shell) = weak.upgrade() else { return glib::ControlFlow::Break };
            let held = shell.meta_shell.held.borrow().clone();
            if held.is_empty() {
                return glib::ControlFlow::Break;
            }
            let done = shell.meta.core().is_some_and(|c| {
                let c = c.borrow();
                let specs = forms::all_specs(&c);
                held.iter().all(|id| specs.iter().find(|s| s["id"] == id.as_str()).is_none_or(|s| s["state"].as_str().unwrap_or("open") != "open"))
            });
            if done {
                let weak = Rc::downgrade(&shell);
                glib::timeout_add_local_once(Duration::from_millis(600), move || {
                    if let Some(shell) = weak.upgrade() {
                        shell.meta_shell.close(&shell);
                    }
                });
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }

    /// Forms held put back in their replies (the conversation drawn again takes them).
    fn release(&self, shell: &Rc<Shell>) {
        if self.held.borrow_mut().drain(..).count() == 0 {
            return;
        }
        while let Some(w) = self.forms.first_child() {
            self.forms.remove(&w);
        }
        self.forms.set_visible(false);
        if let Some(c) = shell.meta.core() {
            c.borrow_mut().push_effect(client_core::meta::Effect::Redraw);
        }
        let weak = Rc::downgrade(shell);
        glib::idle_add_local_once(move || {
            if let Some(shell) = weak.upgrade() {
                crate::meta::pump(&shell);
            }
        });
    }

    fn pulse(&self, on: bool) {
        self.bar.set_visible(on);
        let mut pulse = self.pulse.borrow_mut();
        if on && pulse.is_none() {
            let bar = self.bar.clone();
            *pulse = Some(glib::timeout_add_local(Duration::from_millis(PULSE_MS), move || {
                bar.pulse();
                glib::ControlFlow::Continue
            }));
        } else if !on && let Some(id) = pulse.take() {
            id.remove();
        }
    }

    /// Drawn again with Meta's conversation: a form held stays over the box (not taken back into its reply).
    pub fn refresh(&self, shell: &Rc<Shell>) {
        for id in self.held.borrow().iter() {
            if let Some(w) = shell.meta.form_widget(id)
                && w.parent().is_none_or(|p| p != self.forms)
            {
                if let Some(parent) = w.parent().and_then(|p| p.downcast::<gtk::Box>().ok()) {
                    parent.remove(&w);
                }
                self.forms.append(&w);
            }
        }
    }
}
