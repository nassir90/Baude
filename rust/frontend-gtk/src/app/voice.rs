use super::*;
use baude_voice::picker::{Account, Choice, Settings};
use baude_voice::{Call, Controls, Engine, Event, decision};

struct SessionVoice {
    call: Call,
    owner: Option<HostItem>,
    cursor: usize,
    rebuilds: u64,
    request: Option<String>,
    answered: Option<String>,
}

pub(super) struct Voice {
    pub bubble: gtk::Label,
    pub codex: Cell<bool>,
    controls: RefCell<Controls>,
    active: Cell<bool>,
    settings: Cell<Settings>,
    id: Cell<u64>,
    session: RefCell<Option<SessionVoice>>,
}

fn preference() -> std::io::Result<PathBuf> {
    Ok(client_core::network::default_home()?.with_file_name("voice-default"))
}

impl Voice {
    pub fn new() -> Self {
        let bubble = gtk::Label::builder()
            .halign(gtk::Align::End)
            .xalign(0.)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .max_width_chars(72)
            .css_classes(["user-bubble", "unacked", "zoomable"])
            .margin_bottom(8)
            .margin_end(12)
            .visible(false)
            .build();
        Self {
            bubble,
            codex: Cell::new(false),
            controls: RefCell::default(),
            active: Cell::new(false),
            settings: Cell::new(Settings::load(preference())),
            id: Cell::new(0),
            session: RefCell::default(),
        }
    }

    pub fn bind_new(&self, id: Option<u64>, item: &HostItem) {
        if id == Some(self.id.get())
            && let Some(s) = self.session.borrow_mut().as_mut()
        {
            s.owner = Some(item.clone());
            s.cursor = 0;
            s.rebuilds = 0;
        }
    }
    pub fn active(&self) -> bool {
        self.active.get()
    }
    pub fn stopping(&self) -> bool {
        self.controls.borrow().stopping
    }
    fn selected(&self) -> Settings {
        self.settings.get().effective(self.codex.get())
    }
}

impl Shell {
    pub(super) fn voice_button(&self) -> bool {
        self.chat.input.buffer().char_count() == 0 && !self.chat.attached.get_visible()
    }

    pub(super) fn refresh_voice_button(&self, busy: bool) {
        let send = &self.chat.send;
        let v = &self.chat.voice;
        send.set_opacity(1.);
        for class in [
            "voice-listening",
            "voice-stop",
            "voice-idle",
            "destructive-action",
        ] {
            send.remove_css_class(class)
        }
        if v.active() && v.stopping() {
            set_send_button(send, true);
            send.add_css_class("voice-stop");
        } else if (!v.active() && busy) || !self.voice_button() {
            set_send_button(send, !v.active() && busy);
        } else {
            send.set_icon_name("audio-input-microphone-symbolic");
            send.add_css_class(if v.active() {
                "voice-listening"
            } else {
                "voice-idle"
            });
            send.set_tooltip_text(Some(if v.active() {
                "Turn microphone off"
            } else {
                "Start voice · Hold to choose default"
            }));
        }
    }

    pub(super) fn cancel_voice_reply(self: &Rc<Self>) {
        let v = &self.chat.voice;
        if let Some(s) = v.session.borrow_mut().as_mut() {
            s.call.cancel()
        }
        v.controls.borrow_mut().cancel();
        self.refresh_voice_button(false);
        if self.is_busy() {
            self.control(ChatSetting::Interrupt)
        }
    }

    fn show_preview(&self, text: &str) {
        let label = &self.chat.voice.bubble;
        if label.text().as_str() == text {
            return;
        }
        label.set_text(text);
        label.set_visible(!text.is_empty());
        self.chat
            .greeting
            .follow(self.chat_len() == 0 && text.is_empty());
        if !text.is_empty() {
            self.chat.follow.to_end()
        }
    }

    pub(super) fn voice_scene(&self, state: &str) {
        let v = &self.chat.voice;
        v.active.set(true);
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

    pub(super) fn wire_voice(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.chat.input.buffer().connect_changed(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.refresh_voice_button(shell.is_busy());
            }
        });
        let weak = Rc::downgrade(self);
        self.chat.attached.connect_visible_notify(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.refresh_voice_button(shell.is_busy());
            }
        });
        let weak = Rc::downgrade(self);
        self.window.connect_hide(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.stop_voice();
            }
        });
        let hold = gtk::GestureLongPress::new();
        hold.set_propagation_phase(gtk::PropagationPhase::Capture);
        hold.set_button(1);
        let weak = Rc::downgrade(self);
        hold.connect_pressed(move |gesture, _, _| {
            let Some(shell) = weak.upgrade() else { return };
            if !shell.voice_button() || shell.is_busy() || shell.chat.voice.active() {
                return;
            }
            gesture.set_state(gtk::EventSequenceState::Claimed);
            shell.open_voice_picker();
        });
        self.chat.send.add_controller(hold);
    }

    pub(super) fn open_voice_picker(self: &Rc<Self>) {
        use crate::model_palette;
        let (menu, search, list, none) = model_palette::widgets();
        menu.set_parent(&self.chat.send);
        menu.set_position(gtk::PositionType::Top);
        menu.add_css_class("voice-palette");
        // Anchor inside the button so the tail sits just above the mic glyph.
        let button = &self.chat.send;
        menu.set_pointing_to(Some(&gtk::gdk::Rectangle::new(
            0, 9, button.width(), (button.height() - 9).max(1),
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
    fn stop_voice(&self) {
        self.chat.voice.session.borrow_mut().take();
        self.chat.voice.active.set(false);
        self.chat.voice.controls.replace(Controls::default());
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
        let voice = &self.chat.voice;
        if voice.active() {
            self.stop_voice();
            return;
        }
        let owner = self.view.borrow().selected_chat.clone();
        if self.pending.get() || !self.voice_allowed(&owner) {
            return;
        }
        let call = match Call::start(&tokio::runtime::Handle::current(), voice.selected()) {
            Ok(call) => call,
            Err(e) => {
                self.noted(e.to_string());
                return;
            }
        };
        let id = voice.id.get() + 1;
        voice.id.set(id);
        let history = self.history.borrow();
        voice.session.replace(Some(SessionVoice {
            call,
            owner,
            cursor: history.1.settled(),
            rebuilds: history.1.rebuilds,
            request: None,
            answered: None,
        }));
        voice.controls.borrow_mut().start();
        voice.active.set(true);
        self.refresh_voice_button(false);
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(25), move || {
            let Some(shell) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if shell.chat.voice.id.get() != id || !shell.chat.voice.active() {
                return glib::ControlFlow::Break;
            }
            if let Err(e) = shell.voice_tick(id) {
                shell.stop_voice();
                if !e.is_empty() {
                    shell.noted(e)
                }
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }

    fn voice_tick(self: &Rc<Self>, id: u64) -> Result<(), String> {
        let voice = &self.chat.voice;
        let item = self.view.borrow().selected_chat.clone();
        let mut session = voice.session.borrow_mut();
        let Some(s) = session.as_mut() else {
            return Err(String::new());
        };
        if !s.call.engine.available(voice.codex.get())
            || item != s.owner
            || !self.voice_allowed(&item)
            || self.view.borrow().inbox_open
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
        loop {
            match s.call.try_event(self.pending.get(), s.request.as_deref()) {
                Ok(Event::Failed(e)) => return Err(e),
                Ok(Event::SpeechStarted | Event::Status(_) | Event::Caption(_)) => {}
                Ok(Event::Partial(text)) => voice.controls.borrow_mut().preview.partial(text),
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
                    } else if let Some(chat) = item.clone().filter(|_| self.is_busy()) {
                        self.show_preview("");
                        drop(session);
                        if !self.enqueue_message(chat, text) {
                            return Err("Voice message could not reach the host".into());
                        }
                        return Ok(());
                    } else if !blocked {
                        s.call.resume();
                        voice.controls.borrow_mut().preview.sent(&text);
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
        let busy = self.is_busy();
        let mut controls = voice.controls.borrow_mut();
        let was_stopping = controls.stopping;
        controls.update(busy, s.call.speaking());
        if let Some(ChatBlock::User(text)) = self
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
        let changed = was_stopping != controls.stopping;
        let opacity = if controls.stopping || !self.voice_button() {
            1.
        } else {
            controls.pulse()
        };
        let preview = controls.preview.text().to_owned();
        drop(controls);
        self.show_preview(&preview);
        if changed {
            self.refresh_voice_button(busy)
        }
        self.chat.send.set_opacity(opacity.into());
        let history = self.history.borrow();
        if item.is_some() && history.0 == item {
            let end = history.1.settled();
            if history.1.rebuilds == s.rebuilds && s.cursor < end {
                for block in &history.1.blocks[s.cursor..end] {
                    match block {
                        ChatBlock::User(_) => s.call.user_turn(),
                        ChatBlock::Reply(text) => s.call.reply(text, true),
                        _ => {}
                    }
                }
            }
            if let Some(text) = history.1.blocks[end..]
                .iter()
                .find_map(|block| match block {
                    ChatBlock::Reply(text) => Some(text),
                    _ => None,
                })
            {
                s.call.reply(text, false);
            }
            s.cursor = end;
            s.rebuilds = history.1.rebuilds;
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
        let v = &shell.chat.voice;
        let selected = v.selected();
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
        for row in selected.rows(v.codex.get(), &self.account.borrow()) {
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
        let v = &shell.chat.voice;
        let codex = v.codex.get();
        if let Choice::Account(id) = choice {
            if codex && v.selected().output == Engine::Codex && !self.loading.get() {
                self.fetch(Some(id));
                self.render();
            }
            return;
        }
        let close = matches!(choice, Choice::Voice(_));
        let mut settings = v.settings.get();
        settings.choose(choice, codex);
        if let Err(e) = settings.save(preference()) {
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
        let task = tokio::spawn(baude_voice::account_voices(pick));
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
            p.account.replace(account);
            p.loading.set(false);
            p.render();
        });
    }
}
