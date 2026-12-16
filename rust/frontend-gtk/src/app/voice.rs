use super::*;
use baude_voice::picker::{Account, Choice, Settings};
use baude_voice::provider::Provider;
use baude_voice::{SpaceAction, Call, Controls, Engine, Event, decision};

struct SessionVoice {
    started_meta: bool,
    background: Option<client_core::voice_route::BackgroundHistory>,
    active: client_core::voice_route::Active,
    call: Call,
    cursor: usize,
    rebuilds: u64,
    request: Option<String>,
    answered: Option<String>,
    queued_meta: Vec<String>,
}

/// What a chat well shows of voice, in its own box and status line: the hold hint, what's being said, the call's
/// connection. (The voice itself (its call, its dictation, whose chat they're for) is the window's: Voice, shared by
/// every well, so a call goes on as another well's made active.)
pub(super) struct VoiceUi {
    pub hold: crate::review_bar::HoldHint,
    pub bubble: gtk::Label,
    pub connection: gtk::Label,
    /// Over its box while a call goes on in another chat (BaudeInternal#667): Voice on <chat>, Go to Call, its end.
    pub away: gtk::Box,
    away_title: gtk::Label,
    away_back: gtk::Button,
    away_end: gtk::Button,
}

impl VoiceUi {
    pub fn new() -> Self {
        // (what's being said, wrapped whole in the box (it grows to hold it), never cut to its last words: owner,
        // 2026-12-13, "I want to see the full paragraph before it enters into the model")
        let bubble = gtk::Label::builder().xalign(0.).yalign(0.).can_target(false)
            .wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).max_width_chars(1).hexpand(true)
            .valign(gtk::Align::Start)
            .css_classes(["dim-label", "zoomable"]).margin_start(COMPOSER_PAD)
            .margin_top(COMPOSER_PAD).margin_bottom(COMPOSER_PAD)
            .margin_end(112).visible(false).build();
        // (a pill, centred over the box, in the accent: the call's waves, where it is, a step back to it, its end)
        let away = gtk::Box::builder().spacing(8).halign(gtk::Align::Center).visible(false).css_classes(["voice-away"]).build();
        let waves = gtk::Image::from_icon_name("audio-volume-high-symbolic");
        waves.add_css_class("accent");
        away.append(&waves);
        let away_title = gtk::Label::builder().ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(40).build();
        away.append(&away_title);
        let away_back = gtk::Button::builder().label(say("voice.go_to_call", &[])).css_classes(["flat", "accent"]).build();
        away.append(&away_back);
        let away_end = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text(say("voice.stop_tip", &[]))
            .css_classes(["flat", "circular", "error"])
            .build();
        away.append(&away_end);
        Self {
            hold: crate::review_bar::HoldHint::new(),
            bubble,
            connection: gtk::Label::builder().visible(false)
                .ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(40).build(),
            away,
            away_title,
            away_back,
            away_end,
        }
    }
}

pub(super) struct Voice {
    pub drawer: Cell<bool>,
    floating: RefCell<Option<(gtk::Window, gtk::Image)>>,
    pub meta: Cell<bool>,
    pub codex: Cell<bool>,
    controls: RefCell<Controls>,
    active: Cell<bool>,
    settings: Cell<Settings>,
    id: Cell<u64>,
    session: RefCell<Option<SessionVoice>>,
    owner: RefCell<Option<HostItem>>,
    /// The chat the left bar last marked as the call's (its waves): drawn again as that changes.
    marked: RefCell<Option<HostItem>>,
    dictating_meta: Cell<bool>,
    dictation_owner: RefCell<Option<HostItem>>,
    dictation: RefCell<Option<baude_voice::Dictation>>,
    configuring: Cell<bool>,
    dictating: Cell<bool>,
    /// A send that dictation makes (Enter, or hands-free's pause): it leaves the conversation where it's
    /// scrolled to, as a call's turns do (dispatch_message).
    pub(crate) dictated: Cell<bool>,
    /// That send at once (Space held): queued and sent now if the chat's busy (enqueue_message).
    pub(crate) dictated_now: Cell<bool>,
    /// The next call is a Call (Space held, no →): its turns sent by Space or Enter, not on a pause. Taken as it
    /// starts; a call from the mic button is Call →.
    manual_call: Cell<bool>,
    receiving: Cell<bool>,
}

fn preference() -> std::io::Result<PathBuf> {
    Ok(client_core::network::default_home()?.with_file_name("voice-default"))
}

impl Voice {
    pub fn new() -> Self {
        Self {
            drawer: Cell::new(false),
            floating: RefCell::default(),
            meta: Cell::new(false),
            codex: Cell::new(false),
            controls: RefCell::default(),
            active: Cell::new(false),
            settings: Cell::new(Settings::load(preference())),
            id: Cell::new(0),
            session: RefCell::default(),
            owner: RefCell::default(),
            marked: RefCell::default(),
            dictating_meta: Cell::new(false),
            dictation_owner: RefCell::default(),
            dictation: RefCell::default(),
            configuring: Cell::new(false),
            dictating: Cell::new(false),
            dictated: Cell::new(false),
            dictated_now: Cell::new(false),
            manual_call: Cell::new(false),
            receiving: Cell::new(false),
        }
    }

    pub fn bind_new(&self, id: Option<u64>, item: &HostItem) {
        if self.dictation.borrow().is_some() && self.dictation_owner.borrow().is_none() {
            self.dictation_owner.replace(Some(item.clone()));
        }
        if id == Some(self.id.get())
            && let Some(s) = self.session.borrow_mut().as_mut()
        {
            self.owner.replace(Some(item.clone()));
            s.cursor = 0;
            s.rebuilds = 0;
        }
    }
    pub(super) fn restore_queued(&self, current: &str, queued: &str) -> String {
        let mut slot = self.dictation.borrow_mut();
        baude_voice::Dictation::restore(slot.as_mut().filter(|_| self.dictating.get()), current, queued)
    }
    pub fn active(&self) -> bool {
        self.active.get()
    }
    pub fn stopping(&self) -> bool {
        self.controls.borrow().stopping
    }
    fn codex_available(&self, shell: &Shell) -> bool {
        if self.meta.get() {
            client_core::meta_settings::uses_codex(&shell.settings.current())
        } else {
            self.codex.get()
        }
    }
    fn selected(&self, shell: &Shell) -> Settings {
        self.settings.get().effective(self.codex_available(shell))
    }
}

impl Shell {
    pub(crate) fn voice_busy(&self) -> bool {
        self.chat().voice.active() || self.chat().voice.dictation.borrow().is_some()
    }
    fn provider(&self) -> Provider {
        let host = if self.chat().voice.meta.get() { self.here() } else { self.selection_host() };
        Provider::load(self.voice_preference(true),host)
    }

    fn voice_preference(&self, write: bool) -> std::io::Result<PathBuf> {
        let owner = self.view.borrow().selected_chat.clone();
        let bot = owner.as_ref().filter(|item| {
            self.network.read(|app| {
                app.session(item)
                    .is_some_and(|c| c.bot.as_ref().is_some_and(Option::is_some))
            })
        });
        client_core::voice_route::preference(bot, self.chat().voice.meta.get(), write)
    }
    pub(super) fn voice_here(&self) -> bool {
        let v = &self.chat().voice;
        v.active()
            && !v.meta.get()
            && *v.owner.borrow() == self.view.borrow().selected_chat
    }
    /// The chat a call's going on in (not Meta's), wherever the window's looking (BaudeInternal#667: a call keeps on as
    /// you look at other chats).
    pub(crate) fn voice_owner(&self) -> Option<HostItem> {
        let v = &self.chat().voice;
        v.owner.borrow().clone().filter(|_| v.active() && !v.meta.get())
    }

    /// Over the open chat's box while a call goes on in another: Voice on <its chat>, Go to Call, its end; and the
    /// left bar drawn again as the call's chat changes (its waves).
    fn refresh_voice_away(&self) {
        let owner = self.voice_owner();
        let ui = &self.chat().voice_ui;
        match owner.as_ref().filter(|o| self.view.borrow().selected_chat.as_ref() != Some(*o)) {
            Some(owner) => {
                let name = self
                    .network
                    .read(|app| app.session(owner).map(client_core::desktop::chat_title))
                    .unwrap_or_else(|| owner.id.chars().take(8).collect());
                ui.away_title.set_text(&say("voice.on_title", &[("chat", name.as_str().into())]));
                ui.away.set_visible(true);
            }
            None => ui.away.set_visible(false),
        }
        if *self.chat().voice.marked.borrow() != owner {
            self.chat().voice.marked.replace(owner);
            if let Some(shell) = super::shell_for(&self.window) {
                glib::idle_add_local_once(move || shell.sidebar.fill(&shell));
            }
        }
    }

    pub(super) fn voice_button(&self) -> bool {
        self.chat().input.buffer().char_count() == 0 && !self.chat().attached.get_visible()
    }

    fn show_connection(&self, state: Option<baude_voice::Connection>) {
        let label = &self.chat().voice_ui.connection;
        if let Some(state) = state {
            let text = state.label();
            if label.text().as_str() != text {
                label.set_text(text);
                label.set_tooltip_text(Some(text));
                if state == baude_voice::Connection::NoAudio {
                    label.add_css_class("warning");
                } else {
                    label.remove_css_class("warning");
                }
            }
        }
        label.set_visible(state.is_some());
    }

    pub(super) fn refresh_voice_button(&self, busy: bool) {
        let send = &self.chat().send;
        let v = &self.chat().voice;
        let here = self.voice_here();
        let mic = &self.chat().work_mic;
        let gesture = v.dictating.get();
        let listening = (here || gesture) && v.receiving.get();
        use baude_voice::MicPlacement;
        self.sync_meta_capture();
        let holding = self.chat().voice_ui.hold.root.get_visible();
        let action = busy || (here && v.stopping()) || (!gesture && !self.voice_button());
        let placement = MicPlacement::composer(here || gesture || (busy && v.configuring.get()), action, holding);
        send.set_visible(busy || !holding || placement == MicPlacement::Primary);
        mic.set_visible(placement == MicPlacement::Alongside);
        mic.set_sensitive(here || gesture || !self.pending.get());
        mic.set_tooltip_text(Some(if here || gesture {
            "Turn microphone off"
        } else {
            "Start voice · Hold to choose · Hold Space to dictate (⇧ to send by itself)"
        }));
        mic.remove_css_class(if listening {
            "voice-idle"
        } else {
            "voice-listening"
        });
        mic.add_css_class(if listening {
            "voice-listening"
        } else {
            "voice-idle"
        });
        send.set_opacity(1.);
        self.refresh_voice_away();
        for class in [
            "voice-listening",
            "voice-stop",
            "voice-idle",
            "destructive-action",
        ] {
            send.remove_css_class(class)
        }
        if here && (v.stopping() || busy) {
            set_send_button(send, true);
            send.add_css_class("voice-stop");
        } else if (!here && busy) || (!gesture && !self.voice_button()) {
            set_send_button(send, !here && busy);
            if busy && !here {
                send.set_tooltip_text(Some(&format!("{} · Hold Space for voice", say("composer.stop", &[]))));
            }
        } else {
            send.set_icon_name("audio-input-microphone-symbolic");
            send.add_css_class(if listening {
                "voice-listening"
            } else {
                "voice-idle"
            });
            send.set_tooltip_text(Some(if here {
                "Turn microphone off"
            } else {
                "Start voice · Hold to choose default"
            }));
        }
    }

    pub(super) fn cancel_voice_reply(self: &Rc<Self>) {
        let v = &self.chat().voice;
        if let Some(s) = v.session.borrow_mut().as_mut() {
            s.call.cancel()
        }
        v.controls.borrow_mut().cancel();
        self.refresh_voice_button(false);
        if v.meta.get() {
            if let Some(item) = self.meta.chat()
                && let Some(client) = self.network.client(&item.host)
            {
                self.finish(
                    tokio::spawn(async move {
                        client.control_chat(&item.id, &ChatSetting::Interrupt).await
                    }),
                    |_, _| {},
                );
            }
        } else if let Some(owner) = v.owner.borrow().clone()
            && let Some(client) = self.network.client(&owner.host)
        {
            tokio::spawn(async move {
                let _ = client
                    .control_chat(&owner.id, &ChatSetting::Interrupt)
                    .await;
            });
        }
    }

    fn show_preview(&self, text: &str) {
        let label = &self.chat().voice_ui.bubble;
        let visible = !text.is_empty() && self.voice_button();
        if label.text().as_str() == text && label.get_visible() == visible { return; }
        label.set_text(text);
        label.set_visible(visible);
        self.chat()
            .greeting
            .follow(self.chat_len() == 0 && text.is_empty());
        // (and the conversation left where it's scrolled to: what's being said isn't a reason to jump to its end)
    }

    pub(super) fn voice_scene(self: &Rc<Self>, state: &str) {
        let v = &self.chat().voice;
        if let Some(gesture) = baude_voice::Dictation::scene(state.strip_prefix("meta-").unwrap_or(state)) {
            let meta = state.starts_with("meta-");
            if meta { self.meta_shell(true); }
            let pane = self.chat();
            let hint = if meta { &self.meta.hold } else { &pane.voice_ui.hold };
            hint.update(gesture.label, gesture.fill, gesture.expansion);

            *v.dictation.borrow_mut() = Some(gesture);
            self.refresh_voice_button(!meta && self.view.borrow().selected_chat.is_some());
            return;
        }
        v.owner.replace(self.view.borrow().selected_chat.clone());
        v.active.set(true);
        let connection = baude_voice::Connection::scene(state);
        self.show_connection(connection);
        v.receiving.set(connection.is_none_or(|s| s.online()));
        let mut controls = v.controls.borrow_mut();
        controls.start();
        controls.update(matches!(state, "reply" | "cancel"), false);
        if state == "cancel" {
            controls.cancel()
        }
        if let Some(text) = state.strip_prefix("partial:") {
            self.show_preview(text)
        }
        drop(controls);
        self.refresh_voice_button(false);
    }

    /// Space (or Shift+Space, `hands_free`) pressed in a box: while dictating, sends what's in the box; else
    /// starts a hold (Dictate, Call, Configure as it's let go; Shift: dictation that sends by itself after a pause).
    fn hold_space(self: &Rc<Self>, meta: bool, hands_free: bool) -> bool {
        let v = &self.chat().voice;
        if let Some(d) = v.dictation.borrow_mut().as_mut() {
            // (Space in the box being dictated into: tapped, ended to edit; held, sent; held long, sent now. In the
            // other box, it's that box's own Space)
            // (stopped, finishing its last words: Space is the box's again)
            if d.finishing() || (meta != v.dictating_meta.get() && d.listening()) { return false; }
            if d.listening() { d.press_send(); }
            return true;
        }
        let owner = self.view.borrow().selected_chat.clone();
        let input = if meta { &self.meta.input } else { &self.chat().input };
        if v.active() && input.buffer().char_count() == 0 && (if meta { v.meta.get() } else { self.voice_here() }) {
            // (a Call's turn sent by Space: a tap sends it, held sends it now; a Call → ends on Space)
            if let Some(s) = v.session.borrow_mut().as_mut().filter(|s| s.call.manual()) {
                s.call.press_send();
                return true;
            }
            self.stop_voice();
            return true;
        }
        if v.active()
            || input.buffer().has_selection() || input.buffer().cursor_position() != input.buffer().char_count()
            || (!meta && (self.pending.get() || self.chat().attached.get_visible() || !self.voice_allowed(&owner)))
        {
            return false;
        }
        let buffer = input.buffer();
        let draft = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true);
        v.dictation_owner.replace(owner);
        let gesture = if hands_free { baude_voice::Dictation::hands_free(&draft) }
            else { baude_voice::Dictation::gesture(&draft) };
        let started = gesture.started();
        *v.dictation.borrow_mut() = Some(gesture);
        let input = input.clone();
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(16), move || {
            let Some(shell) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let voice = &shell.chat().voice;
            let mut slot = voice.dictation.borrow_mut();
            let Some(d) = slot.as_mut() else {
                return glib::ControlFlow::Break;
            };
            if d.started() != started {
                return glib::ControlFlow::Break;
            }
            let buffer = input.buffer();
            let current = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true);
            if d.needs_input() {
                let wanted = Settings::load(if meta {
                    client_core::voice_route::preference(None, true, false)
                } else { shell.voice_preference(false) });
                // (a Dictate hold let go, its models not installed: said where to install them, in the box's own page,
                // nothing started to fail quietly; asked only now, never on each Space typed)
                if let Err(why) = baude_voice::models_ready(wanted) {
                    slot.take();
                    drop(slot);
                    shell.clear_hold();
                    if meta { shell.meta.noted(why.to_string()) } else { shell.noted(why.to_string()) }
                    shell.refresh_voice_button(shell.is_busy());
                    return glib::ControlFlow::Break;
                }
                d.set_input(wanted.input);
            }
            let pending = if meta { shell.meta.pending() } else { shell.pending.get() };
            let done = if voice.active()
                || (!input.has_focus() && (!d.recording() || meta))
                || !input.root().and_downcast::<gtk::Window>().is_some_and(|w| w.is_active())
                || (!meta && (shell.view.borrow().selected_chat != *voice.dictation_owner.borrow()
                    || shell.chat().attached.get_visible() || !shell.voice_allowed(&voice.dictation_owner.borrow())))
            {
                // (stopped by focus or a window going: what's been heard so far kept in the box, never dropped; but
                // not when the box is another chat's now (its own draft and typing stay as they are))
                let moved = !meta && shell.view.borrow().selected_chat != *voice.dictation_owner.borrow();
                let heard = d.rendered();
                Some(Ok(SpaceAction::Draft(if moved || !heard.starts_with(current.as_str()) { String::new() } else { heard.to_owned() })))
            } else if pending && d.recording() && d.receiving() {
                return glib::ControlFlow::Continue;
            } else {
                d.poll_editor(current.as_str())
            };
            let Some(result) = done else {
                let pane = shell.chat();
                let hint = if meta { &shell.meta.hold } else { &pane.voice_ui.hold };
                let changed = hint.root.get_visible() != !d.label.is_empty();
                if changed || !d.label.is_empty() {
                    hint.update(d.label, d.fill, d.expansion);
                }
                let listening = d.listening();
                let ready = d.receiving();
                let reception_changed = voice.receiving.replace(ready) != ready;
                let update = (current.as_str() != d.rendered()).then(|| d.rendered().to_owned());
                drop(slot);
                if let Some(text) = update {
                    buffer.set_text(&text);
                    buffer.place_cursor(&buffer.end_iter());
                }
                if meta {
                    voice.dictating_meta.set(listening);
                    shell.sync_meta_capture();
                    if listening && reception_changed { shell.meta_hold_mic(ready); }
                } else {
                    let transitioned = voice.dictating.replace(listening) != listening;
                    if changed || transitioned || reception_changed { shell.refresh_voice_button(shell.is_busy()); }
                }
                return glib::ControlFlow::Continue;
            };
            if let Ok(SpaceAction::Send(text) | SpaceAction::SendNow(text)) = &result {
                let now = matches!(result, Ok(SpaceAction::SendNow(_)));
                drop(slot);
                if meta { shell.meta.ask(text); }
                else {
                    buffer.set_text(text);
                    voice.dictated.set(true);
                    voice.dictated_now.set(now);
                    shell.send();
                    voice.dictated.set(false);
                    voice.dictated_now.set(false);
                }
                return glib::ControlFlow::Continue;
            }
            // (Call from Space held, no →: its turns sent by Space or Enter; Shift's Call →, after a pause)
            let manual = slot.take().is_some_and(|d| !d.is_hands_free());
            drop(slot);
            shell.clear_hold();
            match result {
                Ok(SpaceAction::Call) if meta => {
                    voice.manual_call.set(manual);
                    voice.meta.set(true);
                    shell.begin_voice(None);
                    voice.manual_call.set(false);
                    if !voice.active() { voice.meta.set(false); }
                }
                Ok(SpaceAction::Call) => {
                    voice.manual_call.set(manual);
                    shell.toggle_voice();
                    voice.manual_call.set(false);
                }
                Ok(SpaceAction::Configure) => {
                    voice.meta.set(meta);
                    voice.configuring.set(!meta);
                    shell.refresh_voice_button(shell.is_busy());
                    shell.open_voice_picker();
                }
                Ok(SpaceAction::Draft(text)) if !text.is_empty() => {
                    buffer.set_text(&text);
                    buffer.place_cursor(&buffer.end_iter());
                }
                Err(e) => shell.noted(e),
                _ => {}
            }
            shell.refresh_voice_button(shell.is_busy());
            glib::ControlFlow::Break
        });
        true
    }

    fn meta_hold_mic(&self, active: bool) {
        self.meta.mic.remove_css_class(if active { "voice-idle" } else { "voice-listening" });
        self.meta.mic.add_css_class(if active { "voice-listening" } else { "voice-idle" });
    }

    fn clear_hold(&self) {
        self.meta_hold_mic(false);
        self.chat().voice.dictating_meta.set(false);
        self.meta.caption.set_text("");
        self.meta.caption.set_visible(false);
        self.meta.sync_hint();
        self.chat().voice.dictating.set(false);
        self.chat().voice.receiving.set(false);
        self.show_preview("");
        self.chat().voice_ui.hold.update("", 0., 0.);
        self.meta.hold.update("", 0., 0.);
        self.sync_meta_capture();
    }

    pub(crate) fn wire_voice_keys(self: &Rc<Self>, window: &gtk::Window) {
        // Suppress auto-repeat until the physical key is released.
        let held = Rc::new(Cell::new(false));
        let reset = held.clone();
        window.connect_is_active_notify(move |w| {
            if !w.is_active() {
                reset.set(false);
            }
        });
        let down = held.clone();
        let last = Rc::new(Cell::new(std::time::Instant::now()));
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(shell) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if key == gdk::Key::Escape && shell.chat().voice.dictation.borrow_mut().take().is_some() {
                shell.clear_hold();
                shell.refresh_voice_button(shell.is_busy());
                return glib::Propagation::Stop;
            }
            // (Enter, or the send key, while dictating: what's in the box sent once the last words are in;
            // Shift+Enter still a new line)
            if matches!(key, gdk::Key::Return | gdk::Key::KP_Enter)
                && !state.intersects(gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::ALT_MASK)
                && let Some(d) = shell.chat().voice.dictation.borrow_mut().as_mut().filter(|d| d.listening())
            {
                d.send();
                return glib::Propagation::Stop;
            }
            // (a Call's turn: Enter sends it, as Space does, when the box is empty)
            if matches!(key, gdk::Key::Return | gdk::Key::KP_Enter)
                && !state.intersects(gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::ALT_MASK)
                && shell.chat().input.has_focus()
                && shell.chat().input.buffer().char_count() == 0
                && shell.voice_here()
                && let Some(s) = shell.chat().voice.session.borrow_mut().as_mut().filter(|s| s.call.manual())
            {
                s.call.send_turn();
                return glib::Propagation::Stop;
            }
            if key == gdk::Key::space {
                // (GTK doesn't mark a key's repeats: a press while Space is down within a repeat's reach is one; one
                // after a longer gap means its key-up was lost (another window had it), never left swallowing Space)
                let repeat = down.get() && last.get().elapsed() < Duration::from_millis(2500);
                last.set(std::time::Instant::now());
                if repeat {
                    return glib::Propagation::Stop;
                }
                down.set(false);
            }
            // (only the chat's box and Meta's: Space typed anywhere else is that field's own, dictating or not)
            if key == gdk::Key::space
                && (shell.chat().input.has_focus() || shell.meta.input.has_focus())
                && !state.difference(gdk::ModifierType::SHIFT_MASK).intersects(gtk::accelerator_get_default_mod_mask())
            {
                let meta = shell.meta.input.has_focus();
                // Let the editor insert the first space. Only a hold reclaims it.
                let voice = &shell.chat().voice;
                // (a hold still pending from a press whose key-up was lost: dropped first, so this press isn't eaten)
                if baude_voice::Dictation::drop_stale(&mut voice.dictation.borrow_mut()) {
                    shell.clear_hold();
                }
                let consume = voice.dictation.borrow().is_some() || voice.active();
                if shell.hold_space(meta, state.contains(gdk::ModifierType::SHIFT_MASK)) {
                    down.set(true);
                    if consume { return glib::Propagation::Stop; }
                }
            }
            glib::Propagation::Proceed
        });
        let weak = Rc::downgrade(self);
        keys.connect_key_released(move |_, key, _, _| {
            if key == gdk::Key::space
                && held.replace(false)
                && let Some(shell) = weak.upgrade()
            {
                if !baude_voice::Dictation::key_up(&mut shell.chat().voice.dictation.borrow_mut()) {
                    let hold = shell.chat().voice.session.borrow_mut().as_mut().and_then(|s| s.call.release_send());
                    // (a Call's tap: ended, what's been said left in the box to edit)
                    if hold == Some(baude_voice::SendHold::Edit) {
                        shell.stop_voice();
                    }
                }
            }
        });
        window.add_controller(keys);
    }

    pub(super) fn finish_dictation(&self, meta: bool) -> bool {
        let v = &self.chat().voice;
        if !(if meta { v.dictating_meta.get() } else { v.dictating.get() }) { return false; }
        if let Some(d) = v.dictation.borrow_mut().as_mut() { d.release(); }
        true
    }

    fn sync_meta_capture(&self) {
        use baude_voice::MicPlacement;
        let v = &self.chat().voice;
        let active = v.active() && v.meta.get();
        let dictating = v.dictating_meta.get();
        let holding = self.meta.hold.root.get_visible();
        let text = self.meta.input.buffer().char_count() != 0;
        let stop = active && v.stopping();
        let send = text && !dictating && !holding;
        self.meta.send_button.set_visible(send);
        self.meta.stop.set_visible(stop);
        self.meta.mic.set_visible(MicPlacement::composer(active || dictating, send || stop, holding) != MicPlacement::Hidden);
    }

    pub(super) fn wire_voice(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.meta.input.buffer().connect_changed(move |_| {
            if let Some(shell) = weak.upgrade() { shell.sync_meta_capture(); }
        });
        let weak = Rc::downgrade(self);
        self.meta.stop.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() { shell.cancel_voice_reply(); }
        });
        self.wire_voice_keys(self.window.upcast_ref());

        let weak = Rc::downgrade(self);
        self.meta.mic.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                if shell.finish_dictation(true) { return; }
                if shell.chat().voice.meta.get() && shell.chat().voice.active() {
                    shell.stop_voice()
                } else {
                    shell.switch_voice(None)
                }
            }
        });
        let weak = Rc::downgrade(self);
        let press = gtk::GestureLongPress::new();
        press.set_propagation_phase(gtk::PropagationPhase::Capture);
        press.connect_pressed(move |g, _, _| {
            if let Some(shell) = weak.upgrade()
                && !shell.chat().voice.active()
            {
                g.set_state(gtk::EventSequenceState::Claimed);
                shell.chat().voice.meta.set(true);
                shell.open_voice_picker();
            }
        });
        self.meta.mic.add_controller(press);
        let weak = Rc::downgrade(self);
        self.window.connect_hide(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.stop_voice();
            }
        });
    }

    /// The active well's voice buttons wired (its mic, its send held for the voice picker, its box's changes): every
    /// well's, as it's wired (Shell::wire_well).
    pub(super) fn wire_voice_well(self: &Rc<Self>) {
        // (the pill over another chat's box: Go to Call opens the call's chat, ✕ ends the call)
        let weak = Rc::downgrade(self);
        self.chat().voice_ui.away_back.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade()
                && let Some(owner) = shell.voice_owner()
            {
                shell.select(owner);
            }
        });
        let weak = Rc::downgrade(self);
        self.chat().voice_ui.away_end.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.stop_voice();
            }
        });
        let weak = Rc::downgrade(self);
        self.chat().work_mic.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                if !shell.finish_dictation(false) { shell.toggle_voice() }
            }
        });
        let hold = gtk::GestureLongPress::new();
        hold.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        hold.connect_pressed(move |g, _, _| {
            if let Some(shell) = weak.upgrade()
                && !shell.chat().voice.active()
            {
                g.set_state(gtk::EventSequenceState::Claimed);
                shell.open_voice_picker();
            }
        });
        self.chat().work_mic.add_controller(hold);
        let weak = Rc::downgrade(self);
        self.chat().input.buffer().connect_changed(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.refresh_voice_button(shell.is_busy());
            }
        });
        let weak = Rc::downgrade(self);
        self.chat().attached.connect_visible_notify(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.refresh_voice_button(shell.is_busy());
            }
        });
        let hold = gtk::GestureLongPress::new();
        hold.set_propagation_phase(gtk::PropagationPhase::Capture);
        hold.set_button(1);
        let weak = Rc::downgrade(self);
        hold.connect_pressed(move |gesture, _, _| {
            let Some(shell) = weak.upgrade() else { return };
            if !shell.voice_button() || shell.is_busy() || shell.chat().voice.active() {
                return;
            }
            gesture.set_state(gtk::EventSequenceState::Claimed);
            shell.open_voice_picker();
        });
        self.chat().send.add_controller(hold);
    }

    pub(super) fn configure_while_working(self: &Rc<Self>) {
        self.chat().voice.configuring.set(true);
        self.refresh_voice_button(true);
        self.open_voice_picker();
    }

    pub(super) fn open_voice_picker(self: &Rc<Self>) {
        self.chat()
            .voice
            .settings
            .set(Settings::load(self.voice_preference(false)));
        use crate::model_palette;
        let (menu, search, list, none) = model_palette::widgets();
        let meta = self.chat().voice.meta.get();
        // (the local models its voices need not installed: said at its top, and where to install them, as terminal,
        // Kubernetes and Docker say what they need)
        if let Err(why) = baude_voice::models_ready(self.chat().voice.settings.get())
            && let Some(content) = menu.child().and_downcast::<gtk::Box>()
        {
            let row = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).margin_bottom(4).build();
            row.append(&gtk::Label::builder().label(why.to_string()).xalign(0.0).wrap(true).css_classes(["caption"]).build());
            let open = gtk::Button::builder().label(say("deps.title", &[])).halign(gtk::Align::Start).css_classes(["flat"]).build();
            let (weak, pop) = (Rc::downgrade(self), menu.downgrade());
            open.connect_clicked(move |_| {
                if let Some(p) = pop.upgrade() {
                    p.popdown();
                }
                if let Some(shell) = weak.upgrade() {
                    crate::settings::open(&shell, Some("dependencies"));
                }
            });
            row.append(&open);
            content.prepend(&row);
        }
        let button = if meta {
            &self.meta.mic
        } else if self.chat().work_mic.is_visible() {
            &self.chat().work_mic
        } else {
            &self.chat().send
        };
        menu.set_parent(button);
        menu.set_position(gtk::PositionType::Top);
        menu.add_css_class("voice-palette");
        // Anchor inside the button so the tail sits just above the mic glyph.
        let weak = Rc::downgrade(self);
        menu.connect_closed(move |_| {
            if let Some(shell) = weak.upgrade()
                && !shell.chat().voice.active()
            {
                shell.chat().voice.meta.set(false);
                shell.chat().voice.configuring.set(false);
                shell.refresh_voice_button(shell.is_busy());
            }
        });
        menu.set_pointing_to(Some(&gtk::gdk::Rectangle::new(
            0,
            9,
            button.width(),
            (button.height() - 9).max(1),
        )));
        menu.connect_closed(|menu| menu.unparent());
        search.set_placeholder_text(Some("Search voices and models"));
        let picker = Rc::new(VoicePicker {
            shell: Rc::downgrade(self),
            list: list.downgrade(),
            search: search.downgrade(),
            menu: menu.downgrade(),
            none: none.downgrade(),
            options: RefCell::default(),
            account: RefCell::default(),
            loading: Cell::new(false),
            provider: RefCell::new(self.provider()),
            request: Cell::new(0),
        });
        let p = picker.clone();
        list.connect_row_activated(move |_, row| {
            let choice = p
                .options
                .borrow()
                .get(row.index() as usize)
                .cloned()
                .flatten();
            if let Some(choice) = choice {
                p.choose(choice)
            }
        });
        let p = picker.clone();
        search.connect_search_changed(move |_| p.render());
        picker.render();
        menu.popup();
        search.grab_focus();
    }
    pub(super) fn failed_voice_start(&self, id: Option<u64>) {
        if id == Some(self.chat().voice.id.get()) { self.stop_voice(); }
    }

    fn stop_voice(&self) {
        // (words heard but not yet sent when the call ends: put in the box, after anything typed, never lost)
        // (the call's own chat's: its box if it's the one open, else its kept draft, never another chat's box)
        let heard = self.chat().voice.controls.borrow().preview.unsent().unwrap_or_default().trim().to_owned();
        let owner = self.chat().voice.owner.borrow().clone();
        if !heard.is_empty() && !self.chat().voice.meta.get() {
            let joined = |typed: &str| {
                let typed = typed.trim_end();
                if typed.is_empty() { heard.clone() } else { format!("{typed} {heard}") }
            };
            if owner == self.view.borrow().selected_chat {
                let buffer = self.chat().input.buffer();
                let typed = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).to_string();
                buffer.set_text(&joined(&typed));
                buffer.place_cursor(&buffer.end_iter());
            } else {
                let mut drafts = self.drafts.borrow_mut();
                let typed = drafts.get(&owner).cloned().unwrap_or_default();
                drafts.insert(owner.clone(), joined(&typed));
            }
        }
        self.show_connection(None);
        self.chat().voice.session.borrow_mut().take();
        self.chat().voice.owner.take();
        self.chat().voice.meta.set(false);
        self.meta.caption.set_visible(false);
        self.meta.sync_hint();
        self.meta.mic.remove_css_class("voice-listening");
        self.meta.mic.remove_css_class("voice-stop");
        self.meta.mic.add_css_class("voice-idle");
        self.meta
            .mic
            .set_icon_name("audio-input-microphone-symbolic");
        self.meta.mic.set_opacity(1.);
        if let Some((w, _)) = self.chat().voice.floating.take() {
            w.destroy()
        }
        self.chat().voice.active.set(false);
        self.chat().voice.receiving.set(false);
        self.chat().voice.controls.replace(Controls::default());
        self.show_preview("");
        self.refresh_voice_button(self.is_busy());
    }

    fn voice_allowed(&self, item: &Option<HostItem>) -> bool {
        item.as_ref().is_none_or(|item| {
            !client_core::main_menu::read_only(&self.settings.current(), &item.id)
                && !self
                    .network
                    .read(|app| app.session(item).is_some_and(|c| c.archived == Some(true)))
        })
    }

    pub(super) fn toggle_voice(self: &Rc<Self>) {
        let voice = &self.chat().voice;
        if voice.active() && !self.voice_here() {
            self.stop_voice();
            self.begin_voice(None);
            return;
        }
        if voice.active() {
            self.stop_voice();
            return;
        }
        self.begin_voice(None);
    }
    fn begin_voice(self: &Rc<Self>, previous: Option<Call>) {
        let voice = &self.chat().voice;
        if voice.dictation.borrow().is_some() {return;}
        let owner = if voice.meta.get() {
            client_core::voice_route::meta_target(&self.network, &self.settings.current(), self.meta.chat(),
                self.meta.pending().then(|| self.here()).flatten())
        } else {
            self.view.borrow().selected_chat.clone()
        };
        if !voice.meta.get() && (self.pending.get() || !self.voice_allowed(&owner)) {
            return;
        }
        voice
            .settings
            .set(Settings::load(self.voice_preference(false)));
        let settings = voice.settings.get().effective(if voice.meta.get() {
                voice.codex_available(self)
            } else {
                owner.as_ref().and_then(|item| self.network.read(|app| {
                    app.session(item)?.model.as_ref()?.as_deref().map(|m| client_core::models::program(m) == "codex")
                })).unwrap_or_else(|| voice.codex_available(self))
            });
        let provider = if settings.output == Engine::Codex {
            match self.provider().resolve(&self.network) {
                Ok(client) => client,
                Err(error) => { self.noted(error.to_string()); return; }
            }
        } else { None };
        let mut call = match Call::handoff(
            previous,
            &tokio::runtime::Handle::current(),
            settings,
            client_core::voice_route::call_history(self.network.clone(), owner.clone()),
            provider,
        ) {
            Ok(mut call) => {
                call.set_manual(voice.manual_call.replace(false));
                call
            }
            Err(e) => {
                self.noted(e.to_string());
                return;
            }
        };
        let id = voice.id.get() + 1;
        voice.id.set(id);
        let history = self.history.borrow();
        if !voice.meta.get() && history.0 == owner
            && let Some(prefix) = history.1.blocks[history.1.settled()..].iter().find_map(|block| match block {
                ChatBlock::Reply(text) => Some(text),
                _ => None,
            })
        {
            call.join_reply(prefix);
        }
        let bot = owner.clone().filter(|_| !voice.meta.get());
        let start_now = !voice.meta.get() && owner.is_none() && call.engine == Engine::Codex;
        self.show_connection(call.connection().filter(|_| !voice.meta.get()));
        voice.owner.replace(owner);
        voice.session.replace(Some(SessionVoice {
            started_meta: false,
            background: None,
            active: client_core::voice_route::Active::claim(bot),
            call,
            cursor: if voice.meta.get() {
                self.meta.answers.borrow().len()
            } else {
                history.1.settled()
            },
            rebuilds: history.1.rebuilds,
            request: None,
            answered: None,
            queued_meta: Vec::new(),
        }));
        voice.controls.borrow_mut().start();
        voice.active.set(true);
        drop(history);
        if start_now {
            self.dispatch_message(String::new(), None, None, Some(id));
            if !self.pending.get() {
                self.stop_voice();
                self.noted("Connect to a host to start a voice chat".into());
                return;
            }
        }
        self.float_voice();
        self.refresh_voice_button(self.is_busy());
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(25), move || {
            let Some(shell) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if shell.chat().voice.id.get() != id || !shell.chat().voice.active() {
                return glib::ControlFlow::Break;
            }
            if let Err(e) = shell.voice_tick(id) {
                let codex = shell.chat().voice.session.borrow().as_ref().is_some_and(|s| s.call.engine == Engine::Codex);
                shell.stop_voice();
                if !e.is_empty() {
                    crate::dialogs::toast(&shell.window, &e);
                    if !codex { shell.noted(e); }
                }
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }

    fn voice_tick(self: &Rc<Self>, id: u64) -> Result<(), String> {
        let voice = &self.chat().voice;
        let selected = self.view.borrow().selected_chat.clone();
        let mut session = voice.session.borrow_mut();
        let Some(s) = session.as_mut() else {
            return Err(String::new());
        };
        if !s.active.current() {
            return Err(String::new());
        }
        let meta = if voice.meta.get() { self.meta.chat() } else { None };
        if voice.meta.get() && s.call.engine == Engine::Codex {
            if self.meta.pending() { return Ok(()); }
            if client_core::voice_route::meta_target(&self.network, &self.settings.current(), meta.clone(), None).is_none() {
                if s.started_meta { return Err("Could not start Meta voice chat".into()); }
                s.started_meta = true;
                drop(session);
                self.meta.send_text(String::new());
                return Ok(());
            }
        }
        let item = voice.owner.borrow().clone();
        if !voice.meta.get() && s.call.engine == Engine::Codex && item.is_none() && self.pending.get() {
            return Ok(());
        }
        let target = if voice.meta.get() { meta.as_ref() } else { item.as_ref() };
        if let Some(tx) = s.active.bind(&self.network, &tokio::runtime::Handle::current(), target, voice.meta.get()) {
            s.call.record_to(tx);
        }
        if let Some(error) = s.active.error() { self.noted(error); }
        if let Some(route) = s.active.take_route(meta) {
            drop(session);
            self.route_voice(route);
            return Ok(());
        }

        let same = selected == item;
        self.sync_widget(same);
        if voice.meta.get() {
            drop(session);
            return self.meta_tick();
        }
        self.show_connection(s.call.connection().filter(|_| same));
        let (working, codex) = self.network.read(|app| {
            let chat = item.as_ref().and_then(|i| app.session(i));
            (
                chat.is_some_and(busy),
                chat.and_then(|c| c.model.as_ref()?.as_deref())
                    .map(|m| client_core::models::program(m) == "codex"),
            )
        });
        // The new session's model can be absent until the first host update.
        // An unknown model must not tear down a call started on Codex.
        if s.call.engine == Engine::Codex && codex == Some(false) && !(same && voice.codex.get()) {
            return Err("Codex Realtime stopped because the chat changed models.".into());
        }
        if (!same && item.is_none())
            || !self.voice_allowed(&item)
        {
            return Err(String::new());
        }
        // Avoid cloning the session and tool payloads on every caption tick.
        let (blocked, request) = self.network.read(|app| {
            let asks = item
                .as_ref()
                .and_then(|item| app.session(item))
                .and_then(|c| c.asks.as_deref())
                .unwrap_or_default();
            let request = match asks {
                [ask]
                    if ask.tool.as_ref().and_then(Option::as_deref) != Some("AskUserQuestion") =>
                {
                    Some(ask.request_id.clone())
                }
                _ => None,
            };
            (!asks.is_empty(), request)
        });
        // (Space held in a Call: the chip says what letting it go does, as dictation's does)
        if voice.dictation.borrow().is_none() {
            let chip = if voice.meta.get() { &self.meta.hold } else { &self.chat().voice_ui.hold };
            let hint = s.call.send_hint();
            if hint.is_some() || chip.root.get_visible() {
                let (label, fill, expansion) = hint.unwrap_or(("", 0., 0.));
                chip.update(label, fill, expansion);
            }
        }
        loop {
            match s.call.try_event(self.pending.get(), s.request.as_deref()) {
                Ok(Event::Status(msg)) if msg.starts_with("No microphone") => {
                    crate::dialogs::toast(&self.window, &msg);
                    self.noted(msg);
                }
                Ok(Event::Failed(e)) => return Err(e),
                Ok(Event::SpeechStarted | Event::Status(_) | Event::Caption(_)) => {}
                Ok(Event::Partial(text)) => voice.controls.borrow_mut().preview.partial(text),
                Ok(Event::Transcript(text)) => {
                    voice.controls.borrow_mut().preview.sent(&text);
                }
                Ok(Event::Said(text)) => {
                    if text.trim().is_empty() {
                        continue;
                    }
                    voice.controls.borrow_mut().next_turn();
                    voice.controls.borrow_mut().preview.clear();
                    if let Some(allow) = decision(&text) {
                        if let (Some(key), Some(chat)) = (&request, &item)
                            && request == s.request
                            && request != s.answered
                            && let Some(client) = self.network.client(&chat.host)
                        {
                            s.call.resume();
                            s.answered = request.clone();
                            let key = key.clone();
                            let chat = chat.clone();
                            let task = tokio::spawn(async move {
                                client.answer_permission(&chat.id, &key, allow).await
                            });
                            self.finish(task, |shell, ()| shell.refresh());
                        } else {
                            self.noted("No single request to answer".into())
                        }
                    } else if let Some(chat) = item.clone().filter(|_| working) {
                        self.show_preview("");
                        // (Space held for this turn: sent at once, by the queued message's own Send now)
                        let now = s.call.take_now();
                        drop(session);
                        voice.dictated_now.set(now);
                        let queued = self.enqueue_message(chat, text);
                        voice.dictated_now.set(false);
                        if !queued {
                            return Err("Voice message could not reach the host".into());
                        }
                        return Ok(());
                    } else if !blocked {
                        s.call.resume();
                        voice.controls.borrow_mut().preview.sent(&text);
                        if !same && let Some(chat) = item.as_ref() {
                            let client = self
                                .network
                                .client(&chat.host)
                                .ok_or("Voice host is offline")?;
                            let network = self.network.clone();
                            let chat = chat.clone();
                            let task = tokio::spawn(async move {
                                let uuid = client.send_chat_with(&chat.id, &text, &[]).await?;
                                network.said(&chat.host, &chat.id, &uuid, &text);
                                Ok(())
                            });
                            drop(session);
                            self.finish(task, |shell, ()| shell.refresh());
                            return Ok(());
                        }
                        self.show_preview(&text);
                        drop(session);
                        self.send_message(String::new(), text, item, Some(id));
                        return Ok(());
                    } else {
                        self.noted("Finish the pending request first".into())
                    }
                }
                Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                    return Err("Voice disconnected".into());
                }
                Err(_) => break,
            }
        }
        if request != s.request {
            s.request = request.clone();
            if request.is_some() {
                s.call
                    .say("A tool needs permission. Review the request on screen.".into())
            }
        }
        let busy = working;
        let mut controls = voice.controls.borrow_mut();
        let was_stopping = controls.stopping;
        controls.update(busy, s.call.speaking());
        if same
            && let Some(ChatBlock::User(text)) = self
                .history
                .borrow()
                .1
                .blocks
                .iter()
                .rev()
                .take(6)
                .find(|b| matches!(b, ChatBlock::User(_)))
        {
            controls.preview.acknowledged(text);
        }
        let ready = s.call.receiving();
        let changed = voice.receiving.replace(ready) != ready || was_stopping != controls.stopping;
        let opacity = if controls.stopping || !self.voice_button() {
            1.
        } else {
            if s.call.hearing() {
                controls.pulse()
            } else {
                1.
            }
        };
        let preview = controls.preview.text().to_owned();
        drop(controls);
        self.show_preview(if same { &preview } else { "" });
        self.chat()
            .send
            .set_opacity(if same { opacity.into() } else { 1. });
        self.indicate(s.call.speaking(), busy, opacity);
        let shown = self.history.borrow();
        if let Some(chat) = item.as_ref() {
            let history = if shown.0 == item && s.background.is_none() {
                &*shown.1
            } else {
                let first = s.background.is_none();
                let bg = s.background.get_or_insert_with(Default::default);
                bg.update(&self.network, chat);
                if first {
                    s.rebuilds = bg.history.rebuilds;
                }
                &bg.history
            };
            let end = history.settled();
            if history.rebuilds == s.rebuilds && s.cursor < end {
                for block in &history.blocks[s.cursor..end] {
                    match block {
                        ChatBlock::User(_) => s.call.user_turn(),
                        ChatBlock::Reply(text) => s.call.reply(text, true),
                        _ => {}
                    }
                }
            }
            if let Some(text) = history.blocks[end..].iter().find_map(|block| match block {
                ChatBlock::Reply(text) => Some(text),
                _ => None,
            }) {
                s.call.reply(text, false);
            }
            s.cursor = end;
            s.rebuilds = history.rebuilds;
        }
        drop(shown);
        drop(session);
        if changed && same {
            self.refresh_voice_button(busy)
        }
        Ok(())
    }
}

struct VoicePicker {
    shell: std::rc::Weak<Shell>,
    menu: glib::WeakRef<gtk::Popover>,
    list: glib::WeakRef<gtk::ListBox>,
    search: glib::WeakRef<gtk::SearchEntry>,
    none: glib::WeakRef<gtk::Label>,
    options: RefCell<Vec<Option<Choice>>>,
    account: RefCell<Account>,
    loading: Cell<bool>,
    provider: RefCell<Provider>,
    request: Cell<u64>,
}
impl VoicePicker {
    fn render(self: &Rc<Self>) {
        let (Some(shell), Some(list), Some(search), Some(none)) = (
            self.shell.upgrade(),
            self.list.upgrade(),
            self.search.upgrade(),
            self.none.upgrade(),
        ) else {
            return;
        };
        let v = &shell.chat().voice;
        let selected = v.selected(&shell);
        if selected.output == Engine::Codex
            && matches!(*self.account.borrow(), Account::Loading)
            && !self.loading.get()
        {
            self.fetch(None);
        }
        let query = search.text().to_lowercase();
        let mut group = "";
        let mut rows = self.options.borrow_mut();
        rows.clear();
        list.remove_all();
        let mut choices = if selected.output == Engine::Codex { self.provider.borrow().rows(&shell.network) } else { Vec::new() };
        choices.extend(selected.rows(v.codex_available(&shell), &self.account.borrow()));
        for row in choices {
            let haystack = format!("{} {}", row.group, row.label).to_lowercase();
            if !query.split_whitespace().all(|w| haystack.contains(w)) {
                continue;
            }
            if group != row.group {
                group = row.group;
                list.append(&crate::model_palette::heading(group));
                rows.push(None);
            }
            let (widget, _) =
                crate::model_palette::model_row(Some(row.icon), &row.label, row.checked);
            widget.set_activatable(row.choice.is_some());
            if row.choice.is_some() {
                widget.set_cursor_from_name(Some("pointer"))
            }
            if matches!(row.choice, Some(Choice::Account(_))) {
                widget.set_tooltip_text(Some("Changes your Codex account voice"));
            }
            list.append(&widget);
            rows.push(row.choice);
        }
        none.set_visible(rows.is_empty());
    }
    fn choose(self: &Rc<Self>, choice: Choice) {
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let v = &shell.chat().voice;
        let codex = v.codex_available(&shell);
        if let Choice::Provider(key) = choice {
            let result = self.provider.borrow_mut().select(shell.voice_preference(true),key);
            if let Err(e) = result {shell.noted(e.to_string()); return;}
            self.fetch(None);
            self.render();
            return;
        }
        if let Choice::Account(id) = choice {
            if codex && v.selected(&shell).output == Engine::Codex && !self.loading.get() {
                self.fetch(Some(id));
                self.render();
            }
            return;
        }
        let close = matches!(choice, Choice::Voice(_));
        let mut settings = v.settings.get();
        settings.choose(choice, codex);
        if let Err(e) = settings.save(shell.voice_preference(true)) {
            shell.noted(e.to_string());
            return;
        }
        v.settings.set(settings);
        if close {
            if let Some(menu) = self.menu.upgrade() {
                menu.popdown()
            }
        } else {
            if let Some(search) = self.search.upgrade() {
                search.set_text("")
            }
            self.render();
        }
    }
    fn fetch(self: &Rc<Self>, pick: Option<String>) {
        self.loading.set(true);
        self.account.replace(Account::Loading);
        let write = pick.is_some();
        let Some(shell) = self.shell.upgrade() else { return };
        let request = self.request.get()+1;
        self.request.set(request);
        let task = tokio::spawn(self.provider.borrow().clone().voices(shell.network.clone(),pick));
        let p = self.clone();
        glib::spawn_future_local(async move {
            let account = match task.await {
                Ok(Ok(a)) => a,
                _ => {
                    if write && let Some(s) = p.shell.upgrade() {
                        s.noted("Could not save the Codex account voice".into())
                    }
                    Account::Error("Codex voice settings unavailable".into())
                }
            };
            if request != p.request.get() {return;}
            p.account.replace(account);
            p.loading.set(false);
            p.render();
        });
    }
}

impl Shell {
    pub(crate) fn meta_in(&self, workspace: &gtk::Box) -> bool {
        self.meta.below.parent().as_ref() == Some(workspace.upcast_ref())
    }

    pub(crate) fn meta_shell(self: &Rc<Self>, open: bool) {
        self.dock_meta(&self.workspace, open);
    }

    pub(crate) fn dock_meta(self: &Rc<Self>, workspace: &gtk::Box, open: bool) {
        let page = &self.meta;
        if open && workspace == &self.workspace && self.main_stack.visible_child_name().as_deref() == Some("meta") {
            page.input.grab_focus();
            return;
        }
        if self.chat().voice.drawer.replace(open) == open && (!open || self.meta_in(workspace)) {
            return;
        }
        if let Some(parent) = page.below.parent().and_downcast::<gtk::Box>() {
            parent.remove(&page.below)
        }
        page.statusbar.set_visible(!open);
        page.below.set_margin_top(if open { 12 } else { 0 });
        page.below.set_margin_bottom(if open { 12 } else { 6 });
        page.sync_hint();
        page.echo.set_visible(open && !page.echo.text().is_empty());
        if open {
            #[cfg(target_os = "macos")]
            if let Some(window) = workspace.root().and_downcast::<gtk::Window>() {
                emission_gtk::keys_to_gtk(&window);
            }
            workspace.append(&page.below);
            page.below.add_css_class("meta-shell");
            page.refresh(self);
            page.input.grab_focus();
        } else {
            page.below.remove_css_class("meta-shell");
            page.root.insert_child_after(&page.below, Some(&page.scroller));
            if workspace == &self.workspace { self.chat().input.grab_focus(); }
        }
    }

    fn switch_voice(self: &Rc<Self>, bot: Option<HostItem>) {
        let previous = self.chat().voice.session.take().map(|s| s.call);
        self.stop_voice();
        if let Some(item) = bot {
            self.meta_shell(false);
            self.open(item);
        } else {
            if self.main_stack.visible_child_name().as_deref() == Some("meta") {
                self.show_main("chat");
            }
            self.window.present();
            self.meta_shell(true);
            self.meta.input.grab_focus();
            self.chat().voice.meta.set(true);
        }
        self.begin_voice(previous);
        if !self.chat().voice.active() {
            self.chat().voice.meta.set(false)
        }
    }
    fn route_voice(self: &Rc<Self>, route: client_core::voice_route::Route) {
        use client_core::voice_route::Route;
        match route {
            Route::End => self.stop_voice(),
            Route::Bot(item) => self.switch_voice(Some(item)),
            Route::Meta => {
                // (handed over in a call: Meta's voice and dictation set up as the call's were, if it has none of its
                // own, not left to be configured: owner, 2026-12-13)
                if self.chat().voice.active()
                    && let Ok(meta_file) = client_core::voice_route::preference(None, true, true)
                    && !meta_file.is_file()
                {
                    let _ = self.chat().voice.settings.get().save(Ok(meta_file));
                }
                self.switch_voice(None)
            }
        }
    }
    pub(super) fn widget_scene(self: &Rc<Self>, state: &str) {
        self.voice_scene(if state == "widget-working" {
            "reply"
        } else {
            "listening"
        });
        self.float_voice();
        self.indicate(state == "widget-speaking", state == "widget-working", 1.);
    }
    pub(super) fn widget_window(&self) -> Option<gtk::Window> {
        self.chat()
            .voice
            .floating
            .borrow()
            .as_ref()
            .map(|(w, _)| w.clone())
    }
    fn sync_widget(&self, same: bool) {
        let v = &self.chat().voice;
        let showing = if v.meta.get() {
            self.meta.input.is_mapped()
        } else {
            same && self.chat().input.is_mapped()
        };
        let mut covered = false;
        #[cfg(not(windows))]
        if let Some(view) = crate::terminal::view::view() {
            covered = view.root.is_mapped()
                && view.root.root().as_ref() == Some(self.window.upcast_ref());
        }
        let visible = if v.meta.get() {
            !showing || !self.meta.input.root().and_downcast::<gtk::Window>().is_some_and(|w| w.is_active())
        } else {
            covered || !showing || !self.window.is_active() || !self.window.is_mapped()
                || self.frame_headers.visible_child_name().as_deref() != Some("chat")
        };
        if let Some((w, _)) = v.floating.borrow().as_ref()
            && w.is_visible() != visible
        {
            w.set_visible(visible);
        }
    }
    fn float_voice(self: &Rc<Self>) {
        let v = &self.chat().voice;
        let item = self.view.borrow().selected_chat.clone();
        let bot = if v.meta.get() {
            None
        } else {
            self.current_chat().and_then(|c| c.bot.flatten())
        };
        let name = if v.meta.get() {
            "Meta"
        } else {
            bot.as_ref().map(|b| b.name.as_str()).unwrap_or("Baude")
        };
        let avatar = adw::Avatar::builder()
            .size(52)
            .text(name)
            .show_initials(true)
            .build();
        if let (Some(item), Some(stamp)) =
            (item, bot.as_ref().and_then(|b| b.picture.clone().flatten()))
        {
            self.sidebar
                .load_bot_picture(self, &item.host, &item.id, &stamp.to_string(), &avatar);
        }
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&avatar));
        let icon = gtk::Image::builder()
            .icon_name("audio-input-microphone-symbolic")
            .css_classes(["voice-badge"])
            .build();
        // Keep the composer surface opaque behind the translucent accent.
        let surface = gtk::Box::builder()
            .halign(gtk::Align::End)
            .valign(gtk::Align::End)
            .css_classes(["card", "voice-surface"])
            .build();
        surface.append(&icon);
        overlay.add_overlay(&surface);
        let button = gtk::Button::builder()
            .child(&overlay)
            .tooltip_text(format!("Talking to {name} · Stop reply or turn off voice"))
            .css_classes(["flat", "circular"])
            .build();
        let handle = gtk::WindowHandle::new();
        handle.set_child(Some(&button));
        let w = gtk::Window::builder()
            .title(format!("Voice · {name}"))
            .focusable(false)
            .decorated(false)
            .resizable(false)
            .css_classes(["voice-widget"])
            .child(&handle)
            .build();
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                if shell.chat().voice.stopping() {
                    shell.cancel_voice_reply()
                } else {
                    shell.stop_voice()
                }
            }
        });
        let weak = Rc::downgrade(self);
        w.connect_close_request(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.stop_voice()
            }
            glib::Propagation::Proceed
        });
        let weak = w.downgrade();
        self.window.connect_destroy(move |_| {
            if let Some(w) = weak.upgrade() {
                w.destroy()
            }
        });
        #[cfg(target_os = "macos")]
        w.connect_realize(|w| emission_gtk::float_above(w.upcast_ref()));
        v.floating.replace(Some((w, icon)));
        if v.session.borrow().is_none() {
            self.widget_window().unwrap().set_visible(true)
        } else {
            self.sync_widget(true)
        }
    }
    fn indicate(&self, speaking: bool, working: bool, opacity: f32) {
        let v = &self.chat().voice;
        let key = if speaking {
            "audio-volume-high-symbolic"
        } else if working && v.stopping() {
            "media-playback-stop-symbolic"
        } else {
            "audio-input-microphone-symbolic"
        };
        if let Some((_, icon)) = v.floating.borrow().as_ref() {
            if icon.icon_name().as_deref() != Some(key) {
                icon.set_icon_name(Some(key))
            }
            if key == "media-playback-stop-symbolic" {
                icon.remove_css_class("voice-listening");
                icon.add_css_class("voice-stop")
            } else {
                icon.remove_css_class("voice-stop");
                if speaking || v.receiving.get() { icon.add_css_class("voice-listening") }
                else { icon.remove_css_class("voice-listening") }
            }
            icon.set_opacity(opacity.into());
        }
        if v.meta.get() {
            self.meta_hold_mic(v.receiving.get());
            self.meta.mic.set_opacity(opacity.into());
        }
    }
    fn meta_tick(self: &Rc<Self>) -> Result<(), String> {
        let v = &self.chat().voice;
        let mut session = v.session.borrow_mut();
        let s = session.as_mut().unwrap();
        let chat = self.meta.chat();
        let working = chat
            .as_ref()
            .is_some_and(|item| self.network.read(|app| app.session(item).is_some_and(busy)));
        let wait = !self.meta.ready_for_voice() || working;
        loop {
            match s.call.try_event(false, None) {
                Ok(Event::Status(msg)) if msg.starts_with("No microphone") => self.noted(msg),
                Ok(Event::Failed(e)) => return Err(e),
                Ok(Event::Partial(text)) => v.controls.borrow_mut().preview.partial(text),
                Ok(Event::Transcript(text)) => {
                    v.controls.borrow_mut().preview.sent(&text);
                }
                Ok(Event::Said(text)) => {
                    v.controls.borrow_mut().preview.clear();
                    s.queued_meta.push(text);
                    break;
                }
                Ok(_) => {}
                Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                    return Err("Voice disconnected".into());
                }
                Err(_) => break,
            }
        }
        // Voice navigation is immediate even while Meta works. Never overwrite
        // a typed draft, or carry a pending utterance through a handoff.
        if !wait && !s.queued_meta.is_empty() {
            let text = std::mem::take(&mut s.queued_meta).join(" ");
            s.call.resume();
            s.request = Some(text.clone());
            s.cursor = self.meta.answers.borrow().len();
            drop(session);
            self.meta.ask(&text);
            return Ok(());
        }
        let replies = self.meta.answers.borrow();
        if s.request.is_some() && replies.len() > s.cursor {
            s.call.reply(replies.last().unwrap(), !working);
            if !working {
                s.cursor = replies.len();
                s.request = None
            }
        }
        let speaking = s.call.speaking();
        let mut controls = v.controls.borrow_mut();
        let changed = controls.stopping;
        controls.update(working, speaking);
        let changed = changed != controls.stopping;
        let opacity = if s.call.hearing() {
            controls.pulse()
        } else {
            1.
        };
        v.receiving.set(s.call.receiving());
        let preview = s.call.caption(controls.preview.text());
        if self.meta.caption.text().as_str() != preview {
            self.meta.caption.set_text(preview);
        }
        self.meta.caption.set_visible(!preview.is_empty() && self.meta.input.buffer().char_count() == 0);
        self.meta.sync_hint();
        drop(controls);
        self.indicate(speaking, working, opacity);
        if changed {
            self.refresh_voice_button(false)
        }
        Ok(())
    }
}
