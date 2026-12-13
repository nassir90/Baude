//! One call belongs to one chat. Never route a late transcript by the current
//! selection alone, or approve whatever happens to be the newest request.
use super::*;
use baude_voice::picker::{Account, Choice, Settings};
use baude_voice::{Call, Controls, Engine, Event, decision};
use client_core::history::ChatBlock;
use gpui::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    div,
};

#[derive(Default)]
pub(super) struct Voice {
    settings: Settings,
    account: Account,
    request: u64,
    pub menu: bool,
    pub call: Option<Call>,
    owner: Option<HostItem>,
    epoch: u64,
    press: u64,
    held: bool,
    pub controls: Controls,
    ask: Option<String>,
    cursor: usize,
    rebuilds: u64,
    waiting: bool,
}
fn preference() -> std::io::Result<PathBuf> {
    Ok(client_core::network::default_home()?.with_file_name("voice-default"))
}
impl Voice {
    pub fn load() -> Self {
        Self {
            settings: Settings::load(preference()),
            ..Default::default()
        }
    }
    fn stop(&mut self) {
        self.call = None;
        self.owner = None;
        self.epoch += 1;
        self.menu = false;
        self.ask = None;
        self.waiting = false;
        self.controls = Controls::default();
    }
    pub fn starting(&self) -> Option<u64> {
        self.waiting.then_some(self.epoch)
    }
    pub fn failed_start(&mut self, epoch: Option<u64>) {
        if epoch.is_some() && self.starting() == epoch {
            self.stop();
        }
    }
    pub fn bind_new(&mut self, chat: &HostItem, epoch: Option<u64>) {
        if epoch.is_some() && self.starting() == epoch && self.call.is_some() {
            self.rebuilds = 0;
            self.owner = Some(chat.clone());
            self.waiting = false;
            self.cursor = 0
        }
    }
}
impl Shell {
    fn voice_codex(&self) -> bool {
        self.model_value()
            .is_some_and(|model| client_core::models::program(&model) == "codex")
    }
    pub(super) fn voice_cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(call) = self.voice.call.as_mut() {
            call.cancel();
            self.voice.controls.cancel();
        }
        if self.scene_busy
            || self.current().is_some_and(|c| {
                matches!(c.state, Some(SessionState::Working | SessionState::Waiting))
            })
        {
            self.setting(ChatSetting::Interrupt, cx);
        }
        cx.notify();
    }

    pub(super) fn voice_press(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.voice.held = false;
        self.voice.press += 1;
        let press = self.voice.press;
        let timer = cx.background_executor().timer(Duration::from_millis(440));
        cx.spawn_in(window, async move |weak, cx| {
            timer.await;
            let _ = weak.update_in(cx, |this, window, cx| {
                if this.voice.press == press && this.voice.call.is_none() {
                    this.voice.held = true;
                    this.voice.menu = true;
                    this.menu = None;
                    this.model_search.update(cx, |input, cx| {
                        input.set_value("", window, cx);
                        input.focus(window, cx);
                    });
                    if this.voice.settings.effective(this.voice_codex()).output == Engine::Codex {
                        this.fetch_voices(None, cx);
                    }
                    cx.notify()
                }
            });
        })
        .detach();
    }
    pub(super) fn voice_release(&mut self) {
        self.voice.press += 1;
    }
    pub(super) fn voice_click(&mut self, cx: &mut Context<Self>) {
        self.voice_release();
        if self.voice.held {
            self.voice.held = false;
            return;
        }
        if self.voice.call.is_some() {
            self.voice.stop();
            cx.notify();
            return;
        }
        if self.pending || self.read_only().0 {
            return;
        }
        self.voice.stop();
        let call = match Call::start(
            self.runtime.handle(),
            self.voice.settings.effective(self.voice_codex()),
        ) {
            Ok(c) => c,
            Err(error) => {
                self.failure = Some(error.to_string());
                cx.notify();
                return;
            }
        };
        self.voice.owner = self.box_key();
        self.voice.cursor = self.history.settled();
        self.voice.rebuilds = self.history.rebuilds;
        self.voice.call = Some(call);
        self.voice.controls.start();
        let epoch = self.voice.epoch;
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                if !weak
                    .update(cx, |this, cx| {
                        if this.voice.epoch != epoch || this.voice.call.is_none() {
                            return false;
                        }
                        this.voice_tick(cx);
                        true
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }
    fn voice_tick(&mut self, cx: &mut Context<Self>) {
        if self
            .voice
            .call
            .as_ref()
            .is_some_and(|call| !call.engine.available(self.voice_codex()))
            || self.voice.owner != self.box_key()
            || self.view.inbox_open
            || self.aside.is_some()
            || self.read_only().0
        {
            self.voice.stop();
            cx.notify();
            return;
        }
        while let Some(call) = self.voice.call.as_mut() {
            let event = match call.try_event(self.pending, self.voice.ask.as_deref()) {
                Ok(e) => e,
                Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                    self.voice.stop();
                    cx.notify();
                    return;
                }
                Err(_) => break,
            };
            match event {
                Event::Failed(error) => {
                    self.failure = Some(error);
                    self.voice.stop();
                }
                Event::SpeechStarted | Event::Status(_) | Event::Caption(_) => {}
                Event::Partial(text) => self.voice.controls.preview.partial(text),
                Event::Said(text) => self.voice_said(text, cx),
            }
            cx.notify()
        }
        if self.voice.call.is_none() {
            return;
        }
        let working = self.current().is_some_and(|c| {
            matches!(c.state, Some(SessionState::Working | SessionState::Waiting))
        });
        let speaking = self.voice.call.as_ref().is_some_and(Call::speaking);
        self.voice.controls.update(working, speaking);
        if let Some(ChatBlock::User(text)) = self
            .history
            .blocks
            .iter()
            .rev()
            .take(6)
            .find(|b| matches!(b, ChatBlock::User(_)))
        {
            self.voice.controls.preview.acknowledged(text);
        }
        cx.notify();
        let asks = self.chat_asks();
        let next = match asks.list.as_slice() {
            [ask]
                if !asks.answered.contains(&ask.request_id)
                    && ask.tool.as_ref().and_then(Option::as_deref) != Some("AskUserQuestion") =>
            {
                Some(ask)
            }
            _ => None,
        };
        let key = next.map(|a| a.request_id.clone());
        if self.voice.ask != key {
            self.voice.ask = key;
            if let Some(ask) = next {
                let tool = ask
                    .tool
                    .as_ref()
                    .and_then(Option::as_deref)
                    .unwrap_or("a tool");
                let prompt = format!("{tool} needs permission. Review the request on screen.");
                self.voice.call.as_ref().unwrap().say(prompt);
            }
            cx.notify();
        }
        if self.voice.owner.is_none() || self.history_key != self.voice.owner {
            return;
        }
        let end = self.history.settled();
        // Pagination and transcript replacement invalidate block offsets.
        if self.voice.rebuilds != self.history.rebuilds || self.voice.cursor > end {
            self.voice.cursor = end;
            self.voice.rebuilds = self.history.rebuilds;
        }
        if self.voice.cursor < end {
            for block in &self.history.blocks[self.voice.cursor..end] {
                let call = self.voice.call.as_mut().unwrap();
                match block {
                    ChatBlock::User(_) => call.user_turn(),
                    ChatBlock::Reply(text) => call.reply(text, true),
                    _ => {}
                }
            }
            self.voice.cursor = end;
        }
        if let Some(text) = self.history.blocks[end..]
            .iter()
            .find_map(|block| match block {
                ChatBlock::Reply(text) => Some(text),
                _ => None,
            })
        {
            self.voice.call.as_mut().unwrap().reply(text, false);
        }
    }
    fn voice_said(&mut self, text: String, cx: &mut Context<Self>) {
        let text = text.trim().to_owned();
        if text.is_empty() {
            return;
        }
        self.voice.controls.next_turn();
        self.voice.controls.preview.clear();
        if let Some(allow) = decision(&text) {
            let asks = self.chat_asks();
            if let ([ask], Some(chat)) = (asks.list.as_slice(), self.voice.owner.clone())
                && self.voice.ask.as_deref() == Some(&ask.request_id)
                && !asks.answered.contains(&ask.request_id)
            {
                if let Some(call) = self.voice.call.as_mut() {
                    call.resume()
                }
                self.voice.ask = None;
                let how = if allow { super::tool_cards::AskHow::Allow } else { super::tool_cards::AskHow::Deny };
                self.answer_ask(chat, ask.request_id.clone(), how, cx);
            } else {
                self.failure = Some("No single pending request to answer".into())
            }
            return;
        }
        if let Some(chat) = self.voice.owner.clone()
            && self.chat_busy()
        {
            self.queue_change(chat, QueueChange::Add(text), cx);
            return;
        }
        if !self.chat_asks().list.is_empty() {
            self.failure = Some("Review the pending request first".into());
            return;
        }
        if let Some(call) = self.voice.call.as_mut() {
            call.resume()
        }
        self.voice.controls.preview.sent(&text);
        self.send_spoken(self.voice.owner.clone(), text, cx);
    }
    pub fn send_spoken(&mut self, owner: Option<HostItem>, text: String, cx: &mut Context<Self>) {
        match owner {
            Some(chat) => {
                if let Some(client) = self.network.client(&chat.host) {
                    let network = self.network.clone();
                    let task = self.runtime.spawn(async move {
                        let uuid = client.send_chat_with(&chat.id, &text, &[]).await?;
                        network.said(&chat.host, &chat.id, &uuid, &text);
                        Ok::<_, client_core::connection::Error>(())
                    });
                    cx.spawn(async move |weak, cx| {
                        if let Ok(Err(err)) = task.await {
                            let _ = weak.update(cx, |this, cx| {
                                this.failure = Some(err.to_string());
                                cx.notify()
                            });
                        }
                    })
                    .detach();
                } else {
                    self.failure = Some("Voice message could not reach the host".into());
                }
            }
            None => {
                self.voice.waiting = true;
                self.start(self.cwd.clone(), Some(text.into()), cx);
                if !self.pending {
                    self.voice.stop();
                    self.failure = Some("Connect to a host to start a voice chat".into())
                }
            }
        }
    }
    fn fetch_voices(&mut self, pick: Option<String>, cx: &mut Context<Self>) {
        self.voice.account = Account::Loading;
        self.voice.request += 1;
        let id = self.voice.request;
        let write = pick.is_some();
        let task = self.runtime.spawn(baude_voice::account_voices(pick));
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |this, cx| {
                if this.voice.request != id {
                    return;
                }
                this.voice.account = match result {
                    Ok(Ok(list)) => list,
                    _ => {
                        if write {
                            this.failure = Some("Could not save the Codex account voice".into())
                        }
                        Account::Error("Codex voice settings unavailable".into())
                    }
                };
                cx.notify()
            });
        })
        .detach();
    }

    fn pick_voice(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        let codex = self.voice_codex();
        if let Choice::Account(id) = choice {
            if codex && self.voice.settings.output == Engine::Codex {
                self.fetch_voices(Some(id), cx)
            }
            cx.notify();
            return;
        }
        let close = matches!(choice, Choice::Voice(_));
        let mut settings = self.voice.settings;
        settings.choose(choice, codex);
        if let Err(e) = settings.save(preference()) {
            self.failure = Some(e.to_string());
            cx.notify();
            return;
        }
        self.voice.settings = settings;
        if close {
            self.voice.menu = false;
        } else {
            self.model_search
                .update(cx, |input, cx| input.set_value("", window, cx));
            if settings.effective(codex).output == Engine::Codex {
                self.fetch_voices(None, cx)
            }
        }
        cx.notify();
    }
    pub(super) fn voice_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        use gpui::FontWeight;
        use gpui_kit::input::Input;
        let theme = cx.theme().clone();
        let fg = theme.popover_foreground;
        let query = self.model_search.read(cx).value().to_lowercase();
        let mut list = view::column().gap(px(2.));
        let mut group = "";
        let rows = self
            .voice
            .settings
            .rows(self.voice_codex(), &self.voice.account);
        for (i, r) in rows.into_iter().enumerate() {
            let haystack = format!("{} {}", r.group, r.label).to_lowercase();
            if !query.split_whitespace().all(|w| haystack.contains(w)) {
                continue;
            }
            if group != r.group {
                group = r.group;
                list = list.child(
                    div()
                        .px(px(8.))
                        .pt(px(8.))
                        .pb(px(2.))
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme.muted_foreground)
                        .child(group),
                );
            }
            let mark = prefs_kit::icon(prefs_kit::icon_path(r.icon), 16.)
                .text_color(fg)
                .into_any_element();
            let row = model_palette::model_row(
                format!("voice-row-{i}").into(),
                mark,
                &r.label,
                r.checked,
                fg,
            ).font_weight(FontWeight::NORMAL);
            if let Some(choice) = r.choice {
                list = list.child(
                    row.cursor_pointer()
                        .hover(move |s| s.bg(fg.opacity(0.08)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.pick_voice(choice.clone(), window, cx)
                        })),
                );
            } else {
                list = list.child(row)
            }
        }
        if group.is_empty() {
            list = list.child(
                div()
                    .p_2()
                    .text_color(theme.muted_foreground)
                    .child(say("model_picker.none", &[])),
            )
        }
        view::column()
            .id("voice-menu")
            .w(px(290.))
            .p_1()
            .gap(px(4.))
            .rounded_lg()
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_color(fg)
            .shadow_md()
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.voice.menu = false;
                cx.notify()
            }))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.voice.menu = false;
                    cx.stop_propagation();
                    cx.notify()
                }
            }))
            .child(Input::new(&self.model_search))
            .child(
                div()
                    .id("voice-model-list")
                    .max_h(px(420.))
                    .overflow_y_scroll()
                    .child(list),
            )
            .into_any_element()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn approval_requires_explicit_words() {
        assert_eq!(decision("Approve request."), Some(true));
        assert_eq!(decision("deny this request"), Some(false));
        for s in ["yes", "don't approve request", "approve request and delete"] {
            assert_eq!(decision(s), None)
        }
    }
    #[test]
    fn skips_code() {
        assert_eq!(baude_voice::prose("Done.\n```sh\ncommand\n```"), "Done.")
    }
}
