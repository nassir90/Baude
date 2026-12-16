//! Input-only controls shared by Inbox answers and Send Feedback.
use crate::{app::Shell, model_palette, review_bar::HoldHint};
use baude_voice::{
    Dictation, SpaceAction,
    picker::{Choice, Settings},
};
use gtk::{gdk, glib, prelude::*};
use gtk4 as gtk;
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Duration,
};

struct Draft {
    shell: Weak<Shell>,
    input: glib::WeakRef<gtk::TextView>,
    send: glib::WeakRef<gtk::Button>,
    mic: gtk::Button,
    hint: HoldHint,
    gesture: RefCell<Option<Dictation>>,
    down: Cell<bool>,
    /// The last Space press: GTK doesn't mark repeats, so one long after it while `down` means a lost key-up.
    last: Cell<std::time::Instant>,
    margin: i32,
}

pub(crate) fn attach(
    shell: &Rc<Shell>,
    input: &gtk::TextView,
    actions: &gtk::Box,
    send: &gtk::Button,
) {
    let mic = gtk::Button::builder()
        .icon_name("audio-input-microphone-symbolic")
        .tooltip_text("Dictate · Hold to choose input model")
        .focus_on_click(false)
        .css_classes(["composer-send", "voice-idle"])
        .valign(gtk::Align::End)
        .margin_end(send.margin_end())
        .margin_bottom(send.margin_bottom())
        .build();
    let hint = HoldHint::new();
    hint.root.set_valign(gtk::Align::End);
    hint.root.set_margin_end(send.margin_end());
    hint.root.set_margin_bottom(send.margin_bottom());
    actions.append(&hint.root);
    actions.append(&mic);
    let d = Rc::new(Draft {
        shell: Rc::downgrade(shell),
        input: input.downgrade(),
        send: send.downgrade(),
        mic,
        hint,
        gesture: RefCell::default(),
        down: Cell::new(false),
        last: Cell::new(std::time::Instant::now()),
        margin: input.right_margin(),
    });
    let weak = Rc::downgrade(&d);
    d.mic.connect_clicked(move |_| {
        if let Some(d) = weak.upgrade() {
            d.begin(true);
        }
    });
    let press = gtk::GestureLongPress::new();
    press.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = Rc::downgrade(&d);
    press.connect_pressed(move |g, _, _| {
        if let Some(d) = weak.upgrade() {
            g.set_state(gtk::EventSequenceState::Claimed);
            d.stop();
            d.configure();
        }
    });
    d.mic.add_controller(press);
    let weak = Rc::downgrade(&d);
    input.buffer().connect_changed(move |_| {
        if let Some(d) = weak.upgrade() {
            d.sync()
        }
    });
    let weak = Rc::downgrade(&d);
    input.connect_has_focus_notify(move |i| {
        if !i.has_focus()
            && let Some(d) = weak.upgrade()
        {
            d.stop()
        }
    });
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let state = d.clone();
    keys.connect_key_pressed(move |_, key, _, mods| {
        if key == gdk::Key::Escape && state.gesture.borrow().is_some() {
            state.stop();
            return glib::Propagation::Stop;
        }
        if matches!(key, gdk::Key::Return | gdk::Key::KP_Enter)
            && !mods.contains(gdk::ModifierType::SHIFT_MASK)
        {
            state.stop();
        }
        if key == gdk::Key::space && !mods.intersects(gtk::accelerator_get_default_mod_mask()) {
            // (a repeat while Space is down; a press long after one means its key-up was lost: the pending hold
            // dropped, doing nothing, and this press its own, never left swallowing Space)
            let repeat = state.down.get() && state.last.get().elapsed() < Duration::from_millis(2500);
            state.last.set(std::time::Instant::now());
            if repeat {
                return glib::Propagation::Stop;
            }
            state.down.set(false);
            if Dictation::drop_stale(&mut state.gesture.borrow_mut()) {
                state.sync();
            }
            if state.begin(false) {
                return glib::Propagation::Stop;
            }
        }
        glib::Propagation::Proceed
    });
    let state = d.clone();
    keys.connect_key_released(move |_, key, _, _| {
        if key == gdk::Key::space && state.down.replace(false) {
            Dictation::key_up(&mut state.gesture.borrow_mut());
        }
    });
    input.add_controller(keys);
    d.sync();
}

impl Draft {
    fn stop(&self) {
        self.down.set(false);
        self.gesture.borrow_mut().take();
        self.sync();
    }
    fn sync(&self) {
        let (Some(input), Some(send)) = (self.input.upgrade(), self.send.upgrade()) else {
            return;
        };
        let slot = self.gesture.borrow();
        let d = slot.as_ref();
        let hint = d.filter(|d| !d.label.is_empty());
        if let Some(d) = hint {
            self.hint.update(d.label, d.fill, d.expansion);
        } else if self.hint.root.get_visible() {
            self.hint.update("", 0., 0.);
        }
        let active = d.is_some_and(Dictation::receiving);
        let text = !input
            .buffer()
            .text(
                &input.buffer().start_iter(),
                &input.buffer().end_iter(),
                false,
            )
            .trim()
            .is_empty()
            && !d.is_some_and(Dictation::visible);
        send.set_visible(text);
        self.mic.set_visible(!text && hint.is_none());
        input.set_right_margin(self.margin + hint.map_or(0, |d| (d.expansion * 80.) as i32));
        self.mic.remove_css_class(if active {
            "voice-idle"
        } else {
            "voice-listening"
        });
        self.mic.add_css_class(if active {
            "voice-listening"
        } else {
            "voice-idle"
        });
    }
    fn begin(self: &Rc<Self>, click: bool) -> bool {
        let Some(input) = self.input.upgrade() else {
            return false;
        };
        if let Some(d) = self.gesture.borrow_mut().as_mut() {
            // (stopped, finishing its last words: Space is the box's again)
            if d.finishing() {
                return false;
            }
            if d.recording() {
                d.release();
            }
            if !click {
                self.down.set(true);
            }
            return true;
        }
        if self.shell.upgrade().is_none_or(|s| s.voice_busy()) {
            return false;
        }
        let buffer = input.buffer();
        if !click && (buffer.has_selection() || buffer.cursor_position() != buffer.char_count()) {
            return false;
        }
        if click {
            input.grab_focus();
        }
        let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true);
        let d = Dictation::input_only(&text, click);
        let start = d.started();
        self.down.set(!click);
        self.gesture.replace(Some(d));
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(16), move || {
            let Some(state) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let mut slot = state.gesture.borrow_mut();
            let Some(d) = slot.as_mut().filter(|d| d.started() == start) else {
                return glib::ControlFlow::Break;
            };
            let Some(input) = state.input.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if !input.has_focus()
                || !input.is_mapped()
                || !input
                    .root()
                    .and_downcast::<gtk::Window>()
                    .is_some_and(|w| w.is_active())
            {
                drop(slot);
                state.stop();
                return glib::ControlFlow::Break;
            }
            if d.needs_input() {
                d.set_input(
                    Settings::load(client_core::voice_route::preference(None, false, false)).input,
                );
            }
            let buffer = input.buffer();
            let current = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true);
            let result = d.poll_editor(current.as_str());
            let update = match &result {
                Some(Ok(SpaceAction::Draft(text))) if !text.is_empty() => Some(text.clone()),
                None if current.as_str() != d.rendered() => Some(d.rendered().to_owned()),
                _ => None,
            };
            if result.is_some() {
                slot.take();
            }
            drop(slot);
            if let Some(text) = update {
                buffer.set_text(&text);
                buffer.place_cursor(&buffer.end_iter());
            }
            state.sync();
            match result {
                None => return glib::ControlFlow::Continue,
                Some(Ok(SpaceAction::Configure)) => state.configure(),
                Some(Err(e)) => crate::dialogs::toast(&input, &e),
                _ => {}
            }
            glib::ControlFlow::Break
        });
        click
    }

    fn configure(&self) {
        let (menu, search, list, none) = model_palette::widgets();
        search.set_visible(false);
        none.set_visible(false);
        menu.set_position(gtk::PositionType::Top);
        let Some(send) = self.send.upgrade() else {
            return;
        };
        menu.set_parent(if send.get_visible() { &send } else { &self.mic });
        menu.add_css_class("voice-palette");
        list.append(&model_palette::heading("Input Model"));
        let settings = Settings::load(client_core::voice_route::preference(None, false, false));
        let rows = settings.input_rows();
        for r in &rows {
            list.append(&model_palette::model_row(Some(r.icon), &r.label, r.checked).0);
        }
        let weak = menu.downgrade();
        list.connect_row_activated(move |_, row| {
            let Some(Choice::Input(input)) = rows
                .get((row.index() - 1) as usize)
                .and_then(|r| r.choice.clone())
            else {
                return;
            };
            let mut s = Settings::load(client_core::voice_route::preference(None, false, false));
            s.input = input;
            if let Err(e) = s.save(client_core::voice_route::preference(None, false, true)) {
                crate::dialogs::toast(row, &e.to_string());
            }
            if let Some(m) = weak.upgrade() {
                m.popdown();
            }
        });
        menu.connect_closed(|m| m.unparent());
        menu.popup();
    }
}
