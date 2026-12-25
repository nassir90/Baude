//! One call belongs to one chat. Never route a late transcript by the current
//! selection alone, or approve whatever happens to be the newest request.
use super::lightbox::{LargeView as _, LargeViewHost as _};
use super::linked_media::InView as _;
use super::*;
use frontend_gpui::composer_corner::Corner;
use baude_voice::picker::{Account, Choice, Settings};
use baude_voice::provider::Provider;
use baude_voice::{SpaceAction, Call, Controls, Engine, Event, decision};
use client_core::history::ChatBlock;
use gpui::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    div,
};

#[path = "voice_viewer.rs"]
mod viewer;
pub(super) use viewer::ViewerCard;

#[path = "voice_restart.rs"]
mod restart;

#[cfg(feature = "snapshot")]
#[path = "voice_media_scene.rs"]
mod media_scene;

struct VoiceLease(
    HostItem,
    client_core::network::Network,
    tokio::runtime::Handle,
    // (its transcript held too, for as long)
    #[allow(dead_code)] showing::Showing,
);
impl Drop for VoiceLease {
    fn drop(&mut self) {
        leave_chat(&self.0, &self.1, &self.2);
    }
}

/// When a key was last pressed and not seen let go: a press again soon after is it held, going again. (A key-up can be
/// lost as the window's left, so one long after isn't: the longest wait before a key repeats is 2 s.)
#[derive(Default)]
struct LastPress(Option<std::time::Instant>);

impl LastPress {
    fn again(&mut self, now: std::time::Instant) -> bool {
        self.0.replace(now).is_some_and(|at| now.duration_since(at) < Duration::from_millis(2500))
    }

    fn let_go(&mut self) {
        self.0 = None;
    }
}

#[derive(Default)]
pub(super) struct Voice {
    pub(super) draft_target: Option<gpui::EntityId>,
    pub(super) draft_menu: Option<gpui::EntityId>,
    lease: Option<VoiceLease>,
    background: Option<client_core::voice_route::BackgroundHistory>,
    active: Option<client_core::voice_route::Active>,
    pub(super) meta: bool,
    pub(super) drawer: bool,
    pub(super) drawer_frame: Option<gpui::AnyWindowHandle>,
    pub(super) pick_meta: bool,
    pub(super) floating: bool,
    #[cfg(feature = "snapshot")]
    pub(super) scene_foreground: bool,
    /// The floating card's window, while it's open.
    card: Option<gpui::AnyWindowHandle>,
    failed_card: Option<super::voice_widget::Look>,
    responding: bool,
    started_meta: bool,
    queued_meta: Vec<String>,
    settings: Settings,
    account: Account,
    provider: Provider,
    request: u64,
    pub menu: bool,
    pub call: Option<Call>,
    pub(super) scene_connection: Option<baude_voice::Connection>,
    /// A call's live caption in a screenshot scene, where there's no call.
    pub(super) scene_caption: Option<String>,
    pub(super) dictating_meta: bool,
    /// The next call is a Call (Space held, no →): its turns sent by Space or Enter, not on a pause. A call from the
    /// mic button is Call →.
    pub(super) manual_call: bool,
    /// Space went down for voice (a hold, Space while dictating or in a Call): its repeats swallowed till its
    /// key-up, even once what it began is over (a hold abandoned, a send done).
    pub(super) space_down: bool,
    /// When the chat's box last had an Enter, till its key-up: another soon after is that one held.
    enter_at: LastPress,
    space_at: LastPress,
    pub(super) dictation: Option<baude_voice::Dictation>,
    pub(super) dictation_owner: Option<HostItem>,
    /// A restart's dictation, till its chat's box is back to go on in (voice_restart.rs).
    resuming: Option<client_core::restart::DictationState>,
    owner: Option<HostItem>,
    epoch: u64,
    press: u64,
    pub(super) held: bool,
    pub controls: Controls,
    /// A call's live caption, as the box shows it while nothing's typed, and the words last put in it.
    caption: std::cell::OnceCell<(Entity<InputState>, std::cell::RefCell<String>)>,
    ask: Option<String>,
    pub(super) cursor: usize,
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
    /// A key down in the window: whether it's Space held, going again. (X11 repeats only the key pressed last, so any
    /// other key ends that)
    fn space_again(&mut self, key: &str, now: std::time::Instant) -> bool {
        if key != "space" {
            self.space_at.let_go();
            return false;
        }
        self.space_at.again(now)
    }

    /// The field a live caption's drawn in, holding it: laid out as the draft is, its newest lines in sight.
    pub(super) fn caption_field(&self, caption: &str, window: &mut Window, cx: &mut App) -> Entity<InputState> {
        let (field, last) = self.caption.get_or_init(|| (cx.new(|cx| InputState::new(window, cx).auto_grow(1, 10).shown_only()
            // (no styles of its own: in the colour of what it's drawn in, not a draft's)
            .styled(std::rc::Rc::new(|_, _| Vec::new()))), Default::default()));
        // (against what was asked for, not what it holds: the field turns some characters into line breaks)
        if last.borrow().as_str() != caption {
            *last.borrow_mut() = caption.to_owned();
            field.update(cx, |field, cx| field.set_transcript(caption.to_owned(), window, cx));
        }
        field.clone()
    }

    pub(super) fn widget_active(&self, epoch: u64) -> bool {
        self.epoch == epoch
            && (self.call.is_some() || self.dictation.as_ref().is_some_and(|d| d.listening()))
    }

    pub(super) fn widget_target(&self) -> Option<&HostItem> {
        if self.call.is_some() {
            self.owner.as_ref().filter(|_| !self.meta)
        } else {
            self.dictation_owner.as_ref().filter(|_| !self.dictating_meta && self.draft_target.is_none())
        }
    }

    fn widget_can_send(&self) -> bool {
        self.draft_target.is_none() && self.dictation.as_ref().is_some_and(|d| d.listening())
    }

    /// Whether words are being dictated (or the last of them still coming) into that box: a chat's (None: a new chat's),
    /// or Meta's.
    pub(super) fn dictating_into(&self, owner: Option<&HostItem>, meta: bool) -> bool {
        self.draft_target.is_none() && self.dictating_meta == meta && (meta || self.dictation_owner.as_ref() == owner)
            && self.dictation.as_ref().is_some_and(|d| d.recording())
    }

    fn clear_dictation(&mut self) {
        self.failed_card = None;
        self.dictation = None;
        self.draft_target = None;
        self.dictating_meta = false;
        self.dictation_owner = None;
        self.floating = false;
    }

    fn stop(&mut self) {
        self.failed_card = None;
        self.lease = None;
        self.background = None;
        self.active = None;
        self.call = None;
        self.meta = false;
        self.floating = false;
        self.responding = false;
        self.started_meta = false;
        self.queued_meta.clear();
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
    /// The chat a call's in begun again as another (a New session moved to another host): its call goes with it.
    pub fn moved(&mut self, old: &HostItem, new: &HostItem) {
        if self.owner.as_ref() == Some(old) {
            self.owner = Some(new.clone());
            self.cursor = 0;
        }
    }
    /// old is new from now on (the same chat, its host known by another id): what's said in it goes on.
    pub fn renamed(&mut self, old: &HostItem, new: &HostItem) {
        for owner in [&mut self.owner, &mut self.dictation_owner] {
            if owner.as_ref() == Some(old) {
                *owner = Some(new.clone());
            }
        }
        if let Some(kept) = self.resuming.as_mut().filter(|kept| kept.chat == *old) {
            kept.chat = new.clone();
        }
    }
    pub fn bind_new(&mut self, chat: &HostItem, epoch: Option<u64>) {
        if self.dictation.is_some() && self.dictation_owner.is_none() {
            self.dictation_owner = Some(chat.clone());
        }
        if epoch.is_some() && self.starting() == epoch && self.call.is_some() {
            self.rebuilds = 0;
            self.owner = Some(chat.clone());
            self.waiting = false;
            self.cursor = 0
        }
    }
}
/// A dictated message's last words on their way, and the card it was sent under, if it was shown.
pub(super) struct Leaves {
    pub words: baude_voice::Leaving,
    pub card: Option<super::voice_widget::Look>,
}

impl Shell {
    /// The box dictated into sent, holding `current`: its words leave with it, dictation going on for the next message
    /// unless this ends it (`end`, one stopped already).
    pub(super) fn dictation_leaves(&mut self, current: &str, end: bool, cx: &mut Context<Self>) -> Option<Leaves> {
        let card = (self.voice.floating || self.viewer_card().is_some()).then(|| self.widget_look()).flatten();
        let words = baude_voice::Dictation::leave(&mut self.voice.dictation, current, end)?;
        let over = self.voice.dictation.is_none();
        if over {
            self.float_voice(false, cx);
            self.voice.clear_dictation();
        }
        Some(Leaves { words, card })
    }

    /// A message's last words never came: said, on a card too if that's where it was sent from (the main window
    /// covered). `nothing`: none of it was heard, so none was sent.
    pub(super) fn words_missed(&mut self, card: Option<super::voice_widget::Look>, nothing: bool, why: String, cx: &mut Context<Self>) {
        self.toast(why, cx);
        let Some(look) = card else { return };
        if self.voice.dictation.is_none() {
            return self.failed_card(look, nothing, cx);
        }
        // (a recogniser that's failed ends the dictation going on too, at its own next look: said once it has)
        cx.spawn(async move |owner, cx| {
            cx.background_executor().timer(Duration::from_millis(200)).await;
            let _ = owner.update(cx, |s, cx| s.failed_card(look, nothing, cx));
        })
        .detach();
    }

    fn failed_card(&mut self, mut look: super::voice_widget::Look, nothing: bool, cx: &mut Context<Self>) {
        use super::voice_widget::Status;
        if self.voice.dictation.is_some() || self.voice.call.is_some() { return; }
        look.status = Some(if nothing { Status::NotSent } else { Status::Short });
        self.voice.epoch += 1;
        self.voice.failed_card = Some(look);
        self.float_voice(true, cx);
        let epoch = self.voice.epoch;
        cx.spawn(async move |owner, cx| {
            cx.background_executor().timer(Duration::from_secs(12)).await;
            let _ = owner.update(cx, |s, cx| {
                if s.voice.epoch == epoch && s.voice.failed_card.take().is_some() {
                    s.float_voice(false, cx);
                }
            });
        })
        .detach();
    }

    /// The chat a call's going on in (not Meta's), wherever the window's looking (BaudeInternal#667: a call keeps on
    /// as you look at other chats).
    pub(super) fn voice_owner(&self) -> Option<&HostItem> {
        self.voice.owner.as_ref().filter(|_| self.voice.call.is_some() && !self.voice.meta)
    }

    /// Over another chat's box while a call's going on in one: its waves, Voice on <chat>, Go to Call and its end.
    pub(super) fn voice_away(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let owner = self.voice_owner()?.clone();
        if self.box_key().as_ref() == Some(&owner) {
            return None;
        }
        let theme = gpui_kit::ActiveTheme::theme(&**cx).clone();
        use super::view::{row, tinted};
        let name = self
            .network
            .read(|app| app.session(&owner).map(client_core::desktop::chat_title))
            .unwrap_or_else(|| owner.id.chars().take(8).collect());
        let back = owner.clone();
        Some(
            div()
                .w_full()
                .flex()
                .justify_center()
                .pb(px(6.))
                .child(
                    row()
                        .id("voice-away")
                        .gap(px(8.))
                        .px(px(10.))
                        .py(px(4.))
                        .rounded_full()
                        .bg(theme.primary.opacity(0.12))
                        .child(tinted("adwaita/audio-volume-high-symbolic.svg", theme.primary))
                        .child(div().max_w(px(320.)).truncate().child(say("voice.on_title", &[("chat", name.as_str().into())])))
                        .child(
                            div()
                                .id("voice-away-back")
                                .px(px(8.))
                                .rounded_full()
                                .cursor_pointer()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme.primary)
                                .hover(|s| s.bg(theme.primary.opacity(0.12)))
                                .child(say("voice.go_to_call", &[]))
                                .on_click(cx.listener(move |this, _, window, cx| this.open_chat(back.clone(), window, cx))),
                        )
                        .child(
                            div()
                                .id("voice-away-end")
                                .size(px(22.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .cursor_pointer()
                                .hover(|s| s.bg(theme.danger.opacity(0.15)))
                                .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("voice.stop_tip", &[])).build(window, cx))
                                .child(tinted("adwaita/window-close-symbolic.svg", theme.danger))
                                .on_click(cx.listener(|this, _, _, cx| this.hang_up(cx))),
                        ),
                )
                .into_any_element(),
        )
    }

    pub(super) fn voice_here(&self) -> bool {
        self.voice.call.is_some() && !self.voice.meta && self.voice.owner == self.box_key()
    }
    fn voice_provider(&self) -> Provider {
        let host = if self.voice.meta || (self.voice.menu && self.voice.pick_meta) {
            self.frame.local.clone()
        } else {
            self.box_key().map(|item| item.host).or_else(|| self.host_for_new())
        };
        Provider::load(self.voice_preference(true),host)
    }

    /// The chat open, if it's a Bot: one that can have voice settings of its own.
    fn voice_bot(&self) -> Option<HostItem> {
        self.box_key().filter(|_| {
            self.current()
                .is_some_and(|c| c.bot.as_ref().is_some_and(Option::is_some))
        })
    }

    /// Voice not begun, a model its settings pick not installed: which model, whose settings pick it (a Bot's or Meta's
    /// own, or the default: BaudeInternal#764), and where it's installed. `field`: a box that's no chat's, on the default.
    fn voice_missing(&mut self, missing: baude_voice::Missing, meta: bool, field: bool, cx: &mut Context<Self>) {
        use client_core::voice_route::Chooser;
        let bot = self.voice_bot().filter(|_| !field && !meta);
        let model = ("model", missing.name.into());
        let text = match client_core::voice_route::chooser(bot.as_ref(), meta) {
            _ if !missing.picked => say("voice.model_missing", &[model]),
            Ok(Chooser::Bot) => {
                let name = self.current().map(client_core::desktop::chat_title).unwrap_or_default();
                say("voice.model_missing_chat", &[model, ("chat", name.as_str().into())])
            }
            Ok(Chooser::Meta) => say("voice.model_missing_chat", &[model, ("chat", say("meta_settings.title", &[]).as_str().into())]),
            _ => say("voice.model_missing_default", &[model]),
        };
        self.toast_with(text, Some((say("deps.title", &[]), super::area::ToastAction::OpenDependencies)), 10, cx);
    }

    fn voice_preference(&self, write: bool) -> std::io::Result<PathBuf> {
        client_core::voice_route::preference(
            self.voice_bot().as_ref(),
            self.voice.meta || (self.voice.menu && self.voice.pick_meta),
            write,
        )
    }
    fn voice_codex(&self) -> bool {
        if self.voice.meta || (self.voice.menu && self.voice.pick_meta) {
            return client_core::meta_settings::uses_codex(&self.area.settings);
        }
        self.model_value()
            .is_some_and(|model| client_core::models::program(&model) == "codex")
    }
    /// The box's Stop: a voice call's reply cancelled; else the open chat's turn interrupted, as GTK's send button
    /// does while the chat works (its agent stops what it's doing; what's queued goes as the turn ends).
    pub(super) fn stop_turn(&mut self, cx: &mut Context<Self>) {
        if self.voice_here() {
            return self.voice_cancel(cx);
        }
        // (a New session not started yet has no turn to stop)
        let Some(chat) = self.view.selected_chat.clone().filter(|c| !c.host.is_empty() && !c.id.is_empty()) else { return };
        self.interrupt_turn(chat, cx);
    }

    pub(super) fn interrupt_turn(&mut self, chat: HostItem, cx: &mut Context<Self>) {
        let Some(client) = self.network.client(&chat.host) else { return };
        let task = self.runtime.spawn(async move { client.control_chat(&chat.id, &ChatSetting::Interrupt).await });
        cx.spawn(async move |weak, cx| {
            let failed = match task.await {
                Ok(Ok(_)) => None,
                Ok(Err(e)) => Some(e.to_string()),
                Err(e) => Some(e.to_string()),
            };
            if let Some(why) = failed {
                let _ = weak.update(cx, |this, cx| this.toast(why, cx));
            }
        })
        .detach();
        cx.notify();
    }

    /// The call hung up. Words heard and not yet sent go to the call's own chat: its box if a well shows it (after
    /// anything typed: put as the window's next drawn), else its kept draft; never another chat's box. (Cancelling a
    /// reply only interrupts: voice_cancel.)
    pub(super) fn hang_up(&mut self, cx: &mut Context<Self>) {
        self.keep_heard();
        self.voice.stop();
        cx.notify();
    }

    /// A call ending however (hung up, failed, its chat archived, ended by Meta): what it heard and hadn't sent kept
    /// in its chat, as hang_up says (GTK's stop_voice, its one stop point, does the same).
    pub(super) fn keep_heard(&mut self) {
        let heard = self.voice.controls.preview.unsent().unwrap_or_default().trim().to_owned();
        // (no chat yet, the call's being made: the one it's being made for, the window's open chat)
        let owner = self.voice.owner.clone().or_else(|| self.view.selected_chat.clone());
        if !heard.is_empty() && !self.voice.meta {
            let shown = match &owner {
                Some(chat) => self.with_chat_well(chat, |_| ()).is_some(),
                None => self.view.selected_chat.is_none(),
            };
            if shown {
                self.put_in_box.push(super::outgoing::PutBack { owner: owner.clone(), text: heard, message: false });
            } else if let Some(chat) = owner.clone() {
                let typed = self.drafts.get(&chat).map(|t| t.to_string()).unwrap_or_default();
                self.drafts.insert(chat, joined_words(&typed, &heard).into());
            }
        }
    }

    pub(super) fn voice_cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(call) = self.voice.call.as_mut() {
            call.cancel();
            self.voice.controls.cancel();
        }
        if self.voice.meta {
            if let Some(item) = self.meta.chat()
                && let Some(client) = self.network.client(&item.host)
            {
                self.runtime.spawn(async move {
                    let _ = client.control_chat(&item.id, &ChatSetting::Interrupt).await;
                });
            }
            cx.notify();
            return;
        }
        if let Some(chat) = self.voice.owner.as_ref()
            && let Some(client) = self.network.client(&chat.host)
        {
            let id = chat.id.clone();
            self.runtime.spawn(async move {
                let _ = client.control_chat(&id, &ChatSetting::Interrupt).await;
            });
        }
        cx.notify();
    }

    pub(super) fn receiving(&self, meta: bool) -> bool {
        (!meta && self.voice.scene_connection.is_some_and(|s| s.online()))
            || (self.voice.draft_target.is_none() && self.voice.dictating_meta == meta && self.voice.dictation.as_ref().is_some_and(|d| d.receiving()))
            || (self.voice.meta == meta && (meta || self.voice_here())
                && self.voice.call.as_ref().is_some_and(Call::receiving))
    }

    pub(super) fn caption(&self, meta: bool) -> &str {
        if let Some(caption) = self.voice.scene_caption.as_deref().filter(|_| meta == self.voice.meta) {
            return caption;
        }
        if if meta { self.voice.meta } else { self.voice_here() } {
            let preview = self.voice.controls.preview.text();
            if meta && let Some(call) = &self.voice.call {
                return call.caption(preview);
            }
            return preview;
        }
        ""
    }

    /// The window left: its keys are let go elsewhere, their key-ups never seen here.
    pub(super) fn window_left(&mut self) {
        self.voice.space_at.let_go();
    }

    pub(super) fn voice_key_up(&mut self, ev: &gpui::KeyUpEvent, cx: &mut Context<Self>) {
        if ev.keystroke.key == "space" {
            self.voice.space_down = false;
            self.voice.space_at.let_go();
        } else if ev.keystroke.key == "enter" {
            self.voice.enter_at.let_go();
        }
        if ev.keystroke.key == "space" && baude_voice::Dictation::key_up(&mut self.voice.dictation) {
            cx.stop_propagation();
        } else if ev.keystroke.key == "space" && self.voice.call.as_mut().and_then(|c| c.release_send()).is_some() {
            // (a Call's Space let go: its turn sent, or nothing if let go too soon)
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// Whether the box the dictation writes into has the focus (the chat's box, Meta's, or an Inbox / Feedback box):
    /// Space anywhere else is that field's own, dictating or not.
    fn dictation_focused(&self, window: &Window, cx: &App) -> bool {
        let focused = |e: &Entity<InputState>| gpui::Focusable::focus_handle(e.read(cx), cx).is_focused(window);
        match self.voice.draft_target {
            Some(id) => self.inbox_inputs.writes.values().chain(self.area.feedback.note.iter())
                .any(|e| e.entity_id() == id && focused(e)),
            None if self.voice.dictating_meta => focused(&self.meta.input),
            // (a frame's box is there whatever the Baude window shows)
            None => (self.active_frame.is_some() || (self.aside.is_none() && !self.view.inbox_open && self.chat_tab_shown()))
                && self.voice.dictation_owner == self.box_key() && focused(&self.composer),
        }
    }

    /// An Enter in the chat's box: whether it's one held, going again (an action doesn't say).
    pub(super) fn enter_again(&mut self) -> bool {
        self.voice.enter_at.again(std::time::Instant::now())
    }

    /// Enter in the chat's box while it's dictated into: what's in it sent, as by Space held, and the dictation goes on.
    /// The box's own Enter, a new line, runs before any key listener: this is asked first (palette.rs at_keys).
    pub(super) fn enter_sends_dictated(&mut self, again: bool, window: &Window, cx: &App) -> bool {
        if self.composer.read(cx).is_composing() || !self.dictation_focused(window, cx) {
            return false;
        }
        let Some(d) = self.voice.dictation.as_mut().filter(|d| d.listening()) else { return false };
        // (held: sent by its first, what's said since the next message's)
        if !again {
            d.send();
        }
        true
    }

    /// Only unhandled Escape reaches here, after the focused view and shell layers.
    pub(super) fn escape_dictation(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        if self.voice.dictation.is_none() || !self.dictation_focused(window, cx) {
            return false;
        }
        // (a sound left playing as the box was gone back to: paused by this press, the dictation's end the next one's)
        if !frontend_gpui::media::play::hush(cx) {
            self.voice.clear_dictation();
        }
        true
    }

    pub(super) fn voice_key_down(&mut self, ev: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let key = &ev.keystroke;
        // (under X11 gpui says no key's held: each time Space goes again comes as a press of its own, BaudeInternal#800)
        let again = self.voice.space_again(&key.key, std::time::Instant::now());
        let held = ev.is_held || (again && cx.compositor_name() == "X11");
        // (a fresh Space (not a repeat) with a hold still pending: its key-up was lost; dropped, doing nothing, never
        // left swallowing every Space after or firing what it reached on the next)
        if key.key == "space" && !held {
            // (a fresh press: whatever the last one began, its key-up was seen or lost)
            self.voice.space_down = false;
            if baude_voice::Dictation::drop_stale(&mut self.voice.dictation) {
                cx.notify();
            }
        }
        // (Space, or Shift+Space: a hold that dictates and sends by itself after a pause)
        let plain = gpui::Modifiers { shift: false, ..key.modifiers } == gpui::Modifiers::default();
        if key.key == "enter" && !key.modifiers.shift && !key.modifiers.alt
            && self.voice.dictation.as_ref().is_some_and(|d| d.listening()) && self.dictation_focused(window, cx) {
            // (Enter, or the send key, while dictating: what's in the box sent, its last words after it)
            if let Some(d) = self.voice.dictation.as_mut() { d.send(); }
        } else if key.key == "enter" && !key.modifiers.shift && !key.modifiers.alt
            && self.voice.dictation.is_none() && self.composer.read(cx).value().is_empty() && self.voice_here()
            && gpui::Focusable::focus_handle(self.composer.read(cx), cx).is_focused(window)
            && let Some(call) = self.voice.call.as_mut().filter(|c| c.manual()) {
            // (a Call's turn: Enter sends it, as Space does, when the box is empty)
            call.send_turn();
        } else if key.key == "space" && !held && plain
            && self.voice.dictation.as_ref().is_some_and(|d| d.listening()) && self.dictation_focused(window, cx) {
            // (Space in the box being dictated into: held, sent; Shift+Space held, sent now; let go too soon, nothing)
            if let Some(d) = self.voice.dictation.as_mut() { d.press_send(key.modifiers.shift); }
            self.voice.space_down = true;
        } else if key.key != "space" || !plain
            // (a dictation stopped and finishing its last words isn't the box's: its Space types)
            || !((self.voice.dictation.as_ref().is_some_and(|d| !d.finishing()) && self.dictation_focused(window, cx))
                || (held && (self.voice.menu || self.voice.space_down || (self.voice.call.as_ref().is_some_and(|c| c.manual())
                    && self.composer.read(cx).value().is_empty()
                    && gpui::Focusable::focus_handle(self.composer.read(cx), cx).is_focused(window))))
                // (never a new hold over a dictation going in another box)
                || (!held && self.voice.dictation.is_none() && self.hold_space(None, key.modifiers.shift, window, cx))) {
            return false;
        }
        window.prevent_default();
        cx.stop_propagation();
        true
    }

    fn move_dictation(&mut self, owner: Option<HostItem>, field: Option<Entity<InputState>>, cx: &mut Context<Self>) {
        let draft = self.composer.read(cx).value();
        if let Some(old) = self.voice.dictation.as_mut().and_then(|d| d.retarget(&draft)) {
            self.finish_previous(old, field, cx);
            self.voice.dictation_owner = owner;
        } else {
            self.voice.clear_dictation();
        }
        cx.notify();
    }

    /// Finalize only the preview we left behind. A later edit or send wins.
    fn finish_previous(&mut self, mut old: baude_voice::Dictation, field: Option<Entity<InputState>>, cx: &mut Context<Self>) {
        let chat = self.voice.widget_target().cloned();
        if field.is_none() && chat.is_none() { return; }
        let expected = old.rendered().to_owned();
        let handle = self.window;
        cx.spawn(async move |weak, cx| {
            let result = loop {
                match old.poll() {
                    // (a send asked for as it was left: its words stay where they are)
                    None | Some(Ok(SpaceAction::Send { .. })) => {}
                    Some(done) => break done,
                }
                cx.background_executor().timer(Duration::from_millis(32)).await;
            };
            // A switch during the final decode must never send into the newly selected chat.
            let text = match result {
                Ok(SpaceAction::Draft(text)) => text,
                Err(why) => {
                    // (one listening on elsewhere says it there)
                    if old.tells_failures() {
                        let _ = weak.update(cx, |this, cx| this.toast_with(why, None, 8, cx));
                    }
                    old.recovery_draft()
                }
                _ => return,
            };
            if text == expected { return; }
            let _ = handle.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if let Some(field) = field {
                        if field.read(cx).value() == expected.as_str() {
                            field.update(cx, |i, cx| i.set_transcript(text, window, cx));
                        }
                        return;
                    }
                    let Some(chat) = chat else { return };
                    let shown = this.with_chat_well(&chat, |s| {
                        if s.composer.read(cx).value() == expected.as_str() && s.draft_put.is_none() {
                            s.composer.update(cx, |i, cx| i.set_transcript(text.clone(), window, cx));
                            s.draft_typed(None, cx);
                        }
                    });
                    if shown.is_none() && this.drafts.get(&chat).is_some_and(|v| v.as_ref() == expected) {
                        this.drafts.insert(chat.clone(), text.into());
                        this.carried_children.insert(chat);
                    }
                    cx.notify();
                });
            });
        }).detach();
    }

    fn hold_space(&mut self, clicked: Option<Entity<InputState>>, hands_free: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let meta = clicked.is_none() && gpui::Focusable::focus_handle(self.meta.input.read(cx), cx).is_focused(window);
        let click = clicked.is_some();
        let target = clicked.or_else(|| self.inbox_inputs.writes.values().chain(self.area.feedback.note.iter())
            .find(|e| gpui::Focusable::focus_handle(e.read(cx), cx).is_focused(window)).cloned());
        let editor = target.is_some();
        let composer = target.unwrap_or_else(|| if meta { self.meta.input.clone() } else { self.composer.clone() });
        let owner = self.box_key();
        if !editor && self.voice.call.is_some() && (if meta { self.voice.meta } else { self.voice_here() })
            && gpui::Focusable::focus_handle(composer.read(cx), cx).is_focused(window)
            && composer.read(cx).value().is_empty() {
            // (a Call's turn sent by Space held, sent now by Shift+Space held; a Call → ends on Space)
            if let Some(call) = self.voice.call.as_mut().filter(|c| c.manual()) {
                call.press_send(hands_free);
                self.voice.space_down = true;
                return true;
            }
            self.keep_heard();
            self.voice.stop();
            cx.notify();
            return true;
        }
        if self.voice.call.is_some() || !gpui::Focusable::focus_handle(composer.read(cx), cx).is_focused(window)
            || (!click && (composer.read(cx).has_selection() || composer.read(cx).cursor() != composer.read(cx).value().len()))
            || (!editor && !meta && ((self.pending && owner.is_some()) || self.read_only().0)) {
            return false;
        }
        self.voice.epoch += 1;
        self.voice.failed_card = None;
        self.voice.floating = false;
        self.voice.dictating_meta = meta;
        let draft = composer.read(cx).value();
        self.voice.dictation_owner = owner;
        self.voice.draft_target = editor.then(|| composer.entity_id());
        self.voice.draft_menu = None;
        let gesture = if editor { baude_voice::Dictation::input_only(&draft, click) }
            else if hands_free { baude_voice::Dictation::hands_free(&draft) }
            else { baude_voice::Dictation::gesture(&draft) };
        self.voice.dictation = Some(gesture);
        self.voice.space_down = !click;
        self.watch_dictation(composer, window, cx);
        // Let the editor insert the first space. Only a hold reclaims it.
        false
    }

    /// #729. Exercise key dispatch and the live editor poller with simulated
    /// words. Use the bundled picture or a local media fixture; no microphone.
    #[cfg(feature = "snapshot")]
    pub(super) fn scene_escape_media(&mut self, path: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let media = match path {
            Some(path) => super::linked_media::File::here(path.as_ref()).expect("local media fixture").shown(),
            None => super::lightbox::Shown {
                data: std::sync::Arc::new(include_bytes!("../../../../tests/parity/fixtures/gallery/docs/flow.png").to_vec().into()),
                name: "flow.png".into(), ..Default::default()
            },
        };
        let composer = self.composer.clone();
        cx.spawn_in(window, async move |owner, cx| {
            // (the chat's box first: dictation begun before it's open is handed over as it opens)
            for _ in 0..200 {
                if !matches!(owner.update(cx, |shell, _| shell.box_key().is_none()), Ok(true)) {
                    break;
                }
                cx.background_executor().timer(Duration::from_millis(50)).await;
            }
            // Snapshot windows can be occluded. Draw between input events so
            // dispatch sees the new focus tree even without a display tick.
            let _ = cx.update(|window, cx| window.draw(cx).clear(cx));
            let _ = owner.update_in(cx, |shell, window, cx| {
                shell.voice.dictation = baude_voice::Dictation::scene("listening");
                shell.voice.dictation_owner = shell.box_key();
                shell.watch_dictation(composer.clone(), window, cx);
                composer.update(cx, |input, cx| input.focus(window, cx));
                shell.open_picture(&media, None, window, cx);
                shell.voice.dictation.as_mut().unwrap().preview.partial("Still".into());
            });
            // (words are typed out as they're heard, at the display's pace: 10 seconds at most)
            for _ in 0..200 {
                cx.background_executor().timer(Duration::from_millis(50)).await;
                if composer.read_with(cx, |i, _| i.value().as_ref() == "Still") {
                    break;
                }
            }
            let _ = cx.update(|window, cx| window.draw(cx).clear(cx));
            let _ = owner.update_in(cx, |shell, window, cx| {
                assert_eq!(composer.read(cx).value().as_ref(), "Still");
                assert!(shell.lightbox_focus(window).is_some_and(|f| f.is_focused(window)));
                frontend_gpui::palette::PaletteOps::open_palette(shell, "", window, cx);
            });
            let _ = cx.update(|window, cx| window.draw(cx).clear(cx));
            let _ = cx.update(|window, cx| {
                window.dispatch_keystroke(gpui::Keystroke::parse("escape").unwrap(), cx);
            });
            let _ = cx.update(|window, cx| window.draw(cx).clear(cx));
            let _ = owner.update_in(cx, |shell, window, _| {
                assert!(shell.area.overlays.is_empty());
                assert!(shell.lightbox_focus(window).is_some_and(|f| f.is_focused(window)));
            });
            let _ = cx.update(|window, cx| {
                window.dispatch_keystroke(gpui::Keystroke::parse("space").unwrap(), cx);
                window.dispatch_keystroke(gpui::Keystroke::parse("escape").unwrap(), cx);
            });
            let _ = owner.update(cx, |shell, _| {
                assert!(!shell.voice.space_down);
                let recording = shell.voice.dictation.as_mut().expect("Escape cancelled dictation");
                assert!(recording.listening());
                recording.preview.partial("Still recording".into());
            });
            for _ in 0..200 {
                cx.background_executor().timer(Duration::from_millis(50)).await;
                let _ = cx.update(|window, cx| window.draw(cx).clear(cx));
                let home = owner.update(cx, |shell, _| shell.lightbox.is_none()).unwrap_or(true);
                if home && composer.read_with(cx, |i, _| i.value().as_ref() == "Still recording") {
                    break;
                }
            }
            let _ = owner.update_in(cx, |shell, window, cx| {
                assert!(shell.lightbox.is_none());
                assert!(shell.dictation_focused(window, cx));
                assert!(shell.voice.dictation.as_ref().is_some_and(|d| d.listening()));
                assert_eq!(composer.read(cx).value().as_ref(), "Still recording");
                eprintln!("voice:escape-media passed for {}", media.name);
                cx.quit();
            });
        }).detach();
    }

    /// Regression scene for #734: the time from a send being decided to the box being empty and the message being
    /// drawn, typed and dictated, and where words spoken straight after the release go. Real key events, a scripted
    /// recogniser and a throwaway host: no microphone, no agent. In a chat at rest; ":busy", one at a turn; ":new",
    /// one not started yet.
    #[cfg(feature = "snapshot")]
    pub(super) fn scene_send_timing(&mut self, chat: &str, window: &mut Window, cx: &mut Context<Self>) {
        use gpui::PlatformInput;
        const TYPED: &str = "Typed and sent by hand.";
        const FIRST: &str = "Dictated and sent by letting go of Space.";
        const SECOND: &str = "Spoken straight after the release.";
        let decode = Duration::from_millis(std::env::var("SCENE_DECODE_MS").ok().and_then(|ms| ms.parse().ok()).unwrap_or(300));
        let tail: u64 = std::env::var("SCENE_TAIL_MS").ok().and_then(|ms| ms.parse().ok()).unwrap_or(100);
        let space = |down: bool| {
            let keystroke = gpui::Keystroke::parse("space").unwrap();
            if down {
                PlatformInput::KeyDown(gpui::KeyDownEvent { keystroke, is_held: false, prefer_character_input: false })
            } else {
                PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke })
            }
        };
        let (busy, new) = (chat == ":busy", chat == ":new");
        cx.spawn_in(window, async move |owner, cx| {
            let wait = |cx: &gpui::AsyncWindowContext, ms| cx.background_executor().timer(Duration::from_millis(ms));
            // (the chat attached, and at rest or at its turn)
            let mut calm = 0;
            while calm < 5 {
                wait(cx, 100).await;
                let ready = owner.update(cx, |s, _| if new {
                    !s.pending && s.host_for_new().is_some_and(|h| s.network.client(&h).is_some())
                } else {
                    s.history_key.is_some() && !s.shown.is_empty() && s.chat_busy() == busy
                }).unwrap_or(false);
                calm = if ready { calm + 1 } else { 0 };
            }
            // (a new chat's first message the dictated one)
            for typed in [true, false].into_iter().filter(|typed| !(new && *typed)) {
                let text = if typed { TYPED } else { FIRST };
                let mut speaker = None;
                let _ = owner.update_in(cx, |s, window, cx| {
                    s.composer.update(cx, |input, cx| {
                        input.focus(window, cx);
                        if typed { input.set_value(text, window, cx); }
                    });
                    if !typed { speaker = Some(s.scene_dictate(false, decode, window, cx)); }
                });
                wait(cx, 300).await;
                if !typed {
                    // (the last word ends `tail` before the key's let go)
                    let _ = cx.update(|window, cx| { window.dispatch_event(space(true), cx); });
                    wait(cx, 500 - tail).await;
                    speaker.as_ref().unwrap().say(text);
                    wait(cx, tail).await;
                }
                let at = std::time::Instant::now();
                // (⌘↵ in a busy chat goes as the keys are let go, which only a keyboard can say: what that does)
                let _ = if typed && busy { owner.update_in(cx, |s, window, cx| s.send(window, cx)) } else { cx.update(|window, cx| if typed {
                    window.dispatch_keystroke(gpui::Keystroke::parse(if cfg!(target_os = "macos") { "cmd-enter" } else { "ctrl-enter" }).unwrap(), cx);
                } else {
                    window.dispatch_event(space(false), cx);
                }) };
                let (mut cleared, mut drawn, mut spoke) = (None, None, false);
                while at.elapsed() < Duration::from_millis(if typed { 1500 } else { 3500 }) {
                    let _ = owner.update(cx, |s, cx| {
                        if cleared.is_none() && s.composer.read(cx).value().is_empty() { cleared = Some(at.elapsed()); }
                        // (the caption runs a word behind: what's drawn is told by its first words)
                        if drawn.is_none() && s.scene_drawn(cx).iter().any(|t| t.starts_with(&text[..16])) { drawn = Some(at.elapsed()); }
                    });
                    if !typed && !spoke && at.elapsed() >= Duration::from_millis(250) {
                        spoke = true;
                        speaker.as_ref().unwrap().say(SECOND);
                    }
                    wait(cx, 1).await;
                }
                let ms = |t: Option<Duration>| t.map_or("never".into(), |t| format!("{:.0} ms", t.as_secs_f64() * 1000.));
                eprintln!("send-timing {}: cleared {}, drawn {}", if typed { "typed" } else { "dictated" }, ms(cleared), ms(drawn));
                if !typed {
                    let _ = owner.update(cx, |s, cx| {
                        eprintln!("send-timing messages: {:?}", s.scene_drawn(cx).iter().rev().take(2).rev().collect::<Vec<_>>());
                        eprintln!("send-timing box: {:?}", s.composer.read(cx).value());
                    });
                }
            }
            // (what was said after the release sent too, the same way: each message goes once, in order)
            let _ = cx.update(|window, cx| { window.dispatch_event(space(true), cx); });
            wait(cx, 500).await;
            let _ = cx.update(|window, cx| { window.dispatch_event(space(false), cx); });
            wait(cx, 2500).await;
            let _ = owner.update(cx, |s, cx| {
                eprintln!("send-timing in the end: {:?}, box {:?}, still going {}",
                    s.scene_drawn(cx), s.composer.read(cx).value(), s.outbox.iter().count());
            });
            eprintln!("send-timing done");
        }).detach();
    }

    /// `voice:recording:FILE` (#764): Space held and let go in the open chat's box, a person's dictation in all but the
    /// microphone, FILE's sound heard in its place (Dictation::hear). Says what's in the box and what's said of it.
    #[cfg(feature = "snapshot")]
    pub(super) fn scene_recording(&mut self, file: &str, window: &mut Window, cx: &mut Context<Self>) {
        use gpui::PlatformInput;
        baude_voice::Dictation::hear(file.as_ref()).expect("a recording to hear");
        let key = |down: bool| {
            let keystroke = gpui::Keystroke::parse("space").unwrap();
            if down {
                PlatformInput::KeyDown(gpui::KeyDownEvent { keystroke, is_held: false, prefer_character_input: false })
            } else {
                PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke })
            }
        };
        cx.spawn_in(window, async move |owner, cx| {
            let wait = |cx: &gpui::AsyncWindowContext, ms| cx.background_executor().timer(Duration::from_millis(ms));
            let mut calm = 0;
            while calm < 5 {
                wait(cx, 100).await;
                let ready = owner.update(cx, |s, _| s.history_key.is_some() && !s.shown.is_empty() && !s.chat_busy()).unwrap_or(false);
                calm = if ready { calm + 1 } else { 0 };
            }
            let _ = owner.update_in(cx, |s, window, cx| {
                s.voice.scene_foreground = true;
                s.composer.update(cx, |input, cx| input.focus(window, cx));
            });
            let _ = cx.update(|window, cx| window.draw(cx).clear(cx));
            let _ = cx.update(|window, cx| { window.dispatch_event(key(true), cx); });
            wait(cx, 400).await;
            let _ = cx.update(|window, cx| { window.dispatch_event(key(false), cx); });
            let start = std::time::Instant::now();
            let (mut listened, mut last) = (false, String::new());
            while start.elapsed() < Duration::from_secs(14) {
                wait(cx, 16).await;
                let seen = owner.update(cx, |s, cx| {
                    let listening = s.voice.dictation.as_ref().is_some_and(|d| d.recording());
                    let said = s.area.toasts.last().map(|t| t.text.clone()).or_else(|| s.failure.clone());
                    (listening, s.composer.read(cx).value().to_string(), said)
                });
                let Ok((listening, text, said)) = seen else { return };
                listened |= listening;
                if text != last {
                    eprintln!("recording {:5.2}s box {text:?}", start.elapsed().as_secs_f32());
                    last = text;
                }
                if let Some(said) = said {
                    eprintln!("recording {:5.2}s said {said:?}, listened first: {listened}, box {last:?}", start.elapsed().as_secs_f32());
                    break;
                }
            }
            // (SCENE_PRESS=1: the notice's own button pressed)
            if std::env::var_os("SCENE_PRESS").is_some() {
                let _ = owner.update_in(cx, |s, window, cx| {
                    let button = s.area.toasts.last().and_then(|t| t.button.clone());
                    let (_, action) = button.expect("a button on the notice");
                    s.toast_action(action, window, cx);
                });
            }
            eprintln!("recording done, still listening: {}", owner.update(cx, |s, _| s.voice.dictation.is_some()).unwrap_or(false));
        })
        .detach();
    }

    /// Scripted dictation begun in the box shown (Meta's: `meta`).
    #[cfg(feature = "snapshot")]
    fn scene_dictate(&mut self, meta: bool, decode: Duration, window: &mut Window, cx: &mut Context<Self>) -> baude_voice::Speaker {
        let (dictation, speaker) = baude_voice::Dictation::scripted("", decode);
        let input = if meta { self.meta.input.clone() } else { self.composer.clone() };
        input.update(cx, |input, cx| input.focus(window, cx));
        self.voice.epoch += 1;
        self.voice.dictating_meta = meta;
        self.voice.draft_target = None;
        self.voice.dictation = Some(dictation);
        self.voice.dictation_owner = if meta { None } else { self.box_key() };
        self.watch_dictation(input, window, cx);
        speaker
    }

    /// Regression scenes for #734's edges, what became of the words said on stderr, "send-edge CASE passed" last. A send
    /// decided, its last words still coming, and then: left (a new chat's: another chat opened), back (taken back to
    /// the box), restart, quit; silent (typed with dictation on, nothing said, the recogniser slow); meta (two at once).
    #[cfg(feature = "snapshot")]
    pub(super) fn scene_send_edge(&mut self, case: String, window: &mut Window, cx: &mut Context<Self>) {
        const WORDS: &str = "Sent with its last words late.";
        const DRAFT: &str = "Another chat's draft.";
        cx.spawn_in(window, async move |owner, cx| {
            let wait = |cx: &gpui::AsyncWindowContext, ms| cx.background_executor().timer(Duration::from_millis(ms));
            // (what a step waits for looked for at each draw, not given a time a busy machine may miss; what's checked after
            // says what was there instead. Less than the slow recogniser's: a send waiting on that is a failure)
            let till = async |cx: &mut gpui::AsyncWindowContext, seen: &dyn Fn(&Self, &mut Context<Self>) -> bool| {
                let start = std::time::Instant::now();
                while start.elapsed() < Duration::from_secs(12) && !owner.update(cx, |s, cx| seen(s, cx)).unwrap_or(true) {
                    wait(cx, 16).await;
                }
            };
            let heard = |s: &Self, _: &mut Context<Self>| s.voice.dictation.as_ref().is_some_and(|d| !d.rendered().is_empty());
            let (new, meta) = (case == "left", case == "meta");
            let mut calm = 0;
            while calm < 5 {
                wait(cx, 100).await;
                let ready = owner.update(cx, |s, _| if new || meta {
                    !s.pending && s.host_for_new().is_some_and(|h| s.network.client(&h).is_some())
                } else {
                    s.history_key.is_some() && !s.shown.is_empty() && !s.chat_busy()
                }).unwrap_or(false);
                calm = if ready { calm + 1 } else { 0 };
            }
            if new {
                // (the launch's own chat let go of: a page with none yet, as when its start failed)
                let _ = owner.update(cx, |s, cx| {
                    s.view.selected_chat = None;
                    s.history = Rc::new(ChatHistory::default());
                    s.history_key = None;
                    s.reshape(None);
                    s.refresh(cx);
                });
                wait(cx, 300).await;
            }
            let chats = |s: &Shell| s.network.read(|app| app.hosts.remotes.iter().flat_map(|(host, r)| {
                r.chats.iter().map(|c| HostItem { host: host.clone(), id: c.id.clone() })
            }).collect::<Vec<_>>());
            let before = owner.update(cx, |s, _| chats(s)).unwrap();
            let slow = Duration::from_millis(if case == "silent" { 20_000 } else { 700 });
            let speaker = owner.update_in(cx, |s, window, cx| {
                s.voice.drawer |= meta;
                s.scene_dictate(meta, slow, window, cx)
            }).unwrap();
            wait(cx, 200).await;
            if case == "silent" {
                let _ = owner.update_in(cx, |s, window, cx| s.composer.update(cx, |i, cx| i.set_value(WORDS, window, cx)));
            } else {
                speaker.say(WORDS);
            }
            till(cx, &heard).await;
            let send = |s: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| if meta {
                s.meta_send(window, cx)
            } else {
                s.send_box(super::outgoing::How { now: false, dictated: true }, window, cx)
            };
            let _ = owner.update_in(cx, send);
            let left = usize::from(case != "silent");
            till(cx, &|s, cx| s.composer.read(cx).value().is_empty() && s.outbox.iter().count() == left).await;
            let going = |s: &Shell| s.outbox.iter().map(|m| m.text.clone()).collect::<Vec<_>>();
            let (chat, drafts) = owner.update_in(cx, |s, window, cx| {
                assert_eq!(s.composer.read(cx).value().as_ref(), "");
                assert_eq!(s.outbox.iter().count(), left, "{:?}", going(s));
                let chat = s.view.selected_chat.clone();
                match case.as_str() {
                    "left" => {
                        let other = s.network.read(|app| app.hosts.remotes.iter().find_map(|(host, r)| {
                            r.chats.iter().find(|c| c.draft != Some(true)).map(|c| HostItem { host: host.clone(), id: c.id.clone() })
                        })).expect("a chat to open");
                        s.drafts.insert(other.clone(), DRAFT.into());
                        s.carried_children.insert(other.clone());
                        s.open_chat(other.clone(), window, cx);
                        return (Some(other), None);
                    }
                    "back" => {
                        let id = s.outbox.iter().next().unwrap().id.clone();
                        assert!(s.take_back(&id, cx));
                    }
                    "restart" => {
                        let mut drafts = client_core::restart::RestartDrafts::default();
                        s.keep_unsent(&mut drafts);
                        return (chat, Some(drafts.finish(Vec::new()).drafts));
                    }
                    "quit" => s.send_unsent(),
                    _ => {}
                }
                (chat, None)
            }).unwrap();
            if meta {
                // (the next said and sent while the first's last words are still being made out)
                let _ = owner.update_in(cx, |s, window, cx| {
                    speaker.say("And a second one.");
                    send(s, window, cx);
                    assert_eq!(s.outbox.iter().count(), 2, "{:?}", going(s));
                });
            }
            let sent = |s: &Self| s.outbox.iter().next().is_none();
            let to_meta = |s: &Self| s.meta.blocks.iter().filter(|b| matches!(b.as_ref(), ChatBlock::User(_))).count();
            match case.as_str() {
                "left" => till(cx, &|s, _| sent(s) && chats(s).len() > before.len()).await,
                // (nothing's to come of it: twice as long as its last words take)
                "back" => wait(cx, 1500).await,
                "restart" => {}
                "quit" => till(cx, &|s, cx| s.scene_drawn(cx).iter().any(|t| !t.is_empty() && WORDS.starts_with(t.as_str()))).await,
                "meta" => till(cx, &|s, _| to_meta(s) == 2).await,
                _ => till(cx, &|s, cx| sent(s) && s.scene_drawn(cx).iter().any(|t| t == WORDS)).await,
            }
            let _ = owner.update_in(cx, |s, window, cx| {
                let (box_now, drawn) = (s.composer.read(cx).value().to_string(), s.scene_drawn(cx));
                let times = drawn.iter().filter(|t| *t == WORDS).count();
                eprintln!("send-edge {case}: box {box_now:?}, drawn {drawn:?}, on their way {:?}", going(s));
                match case.as_str() {
                    "left" => {
                        // (the chat opened still open, its draft its own; the new one there, for the next step)
                        assert_eq!((&s.view.selected_chat, box_now.as_str(), times), (&chat, DRAFT, 0));
                        let made: Vec<_> = chats(s).into_iter().filter(|c| !before.contains(c)).collect();
                        assert_eq!(made.len(), 1, "a chat of its own");
                        s.open_chat(made[0].clone(), window, cx);
                    }
                    "back" => assert_eq!((box_now.as_str(), times), (WORDS, 0)),
                    "restart" => {
                        let kept = drafts.expect("drafts");
                        assert!(kept.len() == 1 && kept[0].0 == chat && WORDS.starts_with(&kept[0].1) && !kept[0].1.is_empty(), "{kept:?}");
                    }
                    "quit" => assert!(drawn.iter().any(|t| !t.is_empty() && WORDS.starts_with(t.as_str())), "{drawn:?}"),
                    "meta" => {
                        let said: Vec<String> = s.meta.blocks.iter().filter_map(|b| match b.as_ref() {
                            ChatBlock::User(t) => Some(t.to_string()),
                            _ => None,
                        }).collect();
                        assert_eq!(said, [WORDS, "And a second one."], "going {:?}", going(s));
                    }
                    _ => assert_eq!((box_now.as_str(), times), ("", 1)),
                }
            });
            if case == "left" {
                till(cx, &|s, cx| s.scene_drawn(cx) == [WORDS]).await;
                let _ = owner.update(cx, |s, cx| {
                    let (box_now, drawn) = (s.composer.read(cx).value().to_string(), s.scene_drawn(cx));
                    eprintln!("send-edge left, its own chat: box {box_now:?}, drawn {drawn:?}");
                    assert_eq!((box_now.as_str(), drawn), ("", vec![WORDS.to_owned()]));
                });
            }
            eprintln!("send-edge {case} passed");
        }).detach();
    }

    /// Your messages as the chat draws them, those still on their way too.
    #[cfg(feature = "snapshot")]
    pub(super) fn scene_drawn(&self, cx: &mut Context<Self>) -> Vec<String> {
        let mut said: Vec<String> = self.shown.iter().filter_map(|b| match b.as_ref() {
            ChatBlock::User(text) => Some(text.to_string()),
            _ => None,
        }).collect();
        if let Some(chat) = &self.view.selected_chat {
            let mut queued = self.network.read(|app| client_core::queue::queued(app, chat));
            let (sent, waiting) = self.outgoing_shown(&queued, cx);
            said.extend(sent.into_iter().map(|m| m.text));
            queued.extend(waiting);
            said.extend(queued.into_iter().map(|t| t.text));
        }
        said
    }

    pub(super) fn watch_dictation(&self, composer: Entity<InputState>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(gesture) = &self.voice.dictation else { return };
        let mut ready = false;
        let mut caption_visible = false;
        let started = gesture.started();
        let epoch = self.voice.epoch;
        let editor = self.voice.draft_target.is_some();
        let meta = self.voice.dictating_meta;
        cx.spawn_in(window, async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let more = weak
                    .update_in(cx, |this, window, cx| {
                        let Some(active) = this.voice.dictation.as_ref().filter(|d| this.voice.epoch == epoch && d.started() == started) else {
                            return false;
                        };
                        let chat = !editor && !meta;
                        let composer = if chat { this.composer.clone() } else { composer.clone() };
                        let focused = gpui::Focusable::focus_handle(composer.read(cx), cx).is_focused(window);
                        let owner = this.box_key();
                        let moved = chat && owner != this.voice.dictation_owner;
                        let blocked = chat && this.read_only().0;
                        let foreground = window.is_window_active();
                        #[cfg(feature = "snapshot")]
                        let foreground = foreground || this.voice.scene_foreground;
                        // Only the initial hold needs focus. The editor still owns its
                        // recording under a menu, image, page or another application.
                        let cancel = blocked || this.voice.call.is_some()
                            || (!active.recording() && !active.needs_input() && (!foreground || !focused || moved));
                        if moved && !cancel && active.listening() {
                            this.move_dictation(owner, None, cx);
                        } else if moved || cancel {
                            if active.recording() && chat && let Some(mut old) = this.voice.dictation.take() {
                                old.release();
                                this.finish_previous(old, None, cx);
                            }
                            this.voice.clear_dictation();
                            cx.notify();
                            return false;
                        }
                        this.float_voice(!foreground && this.voice.dictation.as_ref().is_some_and(|d| d.listening()), cx);
                        let wanted = this.voice.dictation.as_ref().filter(|d| d.started() == started && d.needs_input())
                            .map(|_| Settings::load(if editor { preference() } else if meta {
                                client_core::voice_route::preference(None, true, false)
                            } else { this.voice_preference(false) }));
                        // (a hold, its audio about to start: its local models not installed, said where to install them,
                        // nothing started to fail quietly)
                        if let Some(Err(missing)) = wanted.map(baude_voice::models_ready) {
                            this.voice.clear_dictation();
                            this.voice_missing(missing, meta, editor, cx);
                            cx.notify();
                            return false;
                        }
                        let input = wanted.map(|s| s.input);
                        let owner_open = this.box_key().is_some();
                        let viewer = this.viewer_card().is_some();
                        let Some(d) = this.voice.dictation.as_mut() else {
                            return false;
                        };
                        if d.started() != started {
                            return false;
                        }
                        if let Some(input) = input { d.set_input(input); }
                        let showing = !d.label.is_empty();
                        let current = composer.read(cx).value();
                        let done = d.poll_editor(&current);
                        // Expire the viewer card's last caption even if no more words arrive.
                        let caption = viewer && d.recent_caption().is_some();
                        if done.is_some() || !d.recording() || d.rendered() != current.as_ref()
                            || showing || ready != d.receiving() || caption_visible != caption {
                            caption_visible = caption;
                            ready = d.receiving();
                            cx.notify();
                        }
                        let Some(result) = done else {
                            if current.as_ref() != d.rendered() {
                                let text = d.rendered().to_owned();
                                composer.update(cx, |i, cx| {
                                    i.set_transcript(text, window, cx);
                                });
                            }
                            return true;
                        };
                        // (Call from Space held, no →: its turns sent by Space or Enter; Shift's Call →, after a pause)
                        let manual = !d.is_hands_free();
                        if let Ok(SpaceAction::Send { now }) = result {
                            // (a chat being started or moved: sent once it is, where ⌘↵ leaves what's typed)
                            if chat && this.pending && owner_open {
                                d.ask_again(now);
                                return true;
                            }
                            if meta {
                                this.meta_send(window, cx);
                            } else {
                                this.send_box(super::outgoing::How { now, dictated: true }, window, cx);
                            }
                            // (dictation goes on, into the emptied box; one that couldn't go left its words where they are)
                            return this.voice.dictation.as_ref().is_some_and(|d| d.started() == started);
                        }
                        if result.is_err() && d.recording() {
                            let draft = d.recovery_draft();
                            if draft != current.as_ref() {
                                composer.update(cx, |i, cx| i.set_transcript(draft, window, cx));
                            }
                        }
                        this.float_voice(false, cx);
                        this.voice.clear_dictation();
                        match result {
                            Ok(SpaceAction::Call) => {
                                this.voice.manual_call = manual;
                                this.start_voice(meta, cx);
                                this.voice.manual_call = false;
                            }
                            Ok(SpaceAction::Configure) if editor => this.voice.draft_menu = Some(composer.entity_id()),
                            Ok(SpaceAction::Configure) => this.open_voice_picker(meta, window, cx),
                            Ok(SpaceAction::Draft(text)) if !text.is_empty() => composer
                                .update(cx, |i, cx| {
                                    i.set_transcript(text, window, cx);
                                }),
                            Err(e) => this.toast_with(e, None, 8, cx),
                            _ => {}
                        }
                        false
                    });
                match more {
                    Ok(true) => {}
                    Ok(false) => break,
                    // (its window's closed, a frame's: the Baude window's to go on with, never left listening unwatched)
                    Err(_) => {
                        let app: &mut gpui::AsyncApp = cx;
                        let _ = weak.update(app, |this, cx| this.watch_from_main(started, composer, cx));
                        break;
                    }
                }
            }
        })
        .detach();
    }

    /// A dictation begun in a window that's closed since, watched from the Baude window.
    fn watch_from_main(&mut self, started: std::time::Instant, composer: Entity<InputState>, cx: &mut Context<Self>) {
        let (weak, main) = (cx.entity().downgrade(), self.window);
        cx.defer(move |cx| {
            let _ = main.update(cx, |_, window, cx| {
                weak.update(cx, |this, cx| {
                    if this.voice.dictation.as_ref().is_some_and(|d| d.started() == started) {
                        this.watch_dictation(composer, window, cx);
                    }
                })
            });
        });
    }

    pub(super) fn voice_press(&mut self, meta: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.voice.held = false;
        self.voice.press += 1;
        let press = self.voice.press;
        let timer = cx.background_executor().timer(Duration::from_millis(440));
        cx.spawn_in(window, async move |weak, cx| {
            timer.await;
            let _ = weak.update_in(cx, |this, window, cx| {
                if this.voice.press == press && this.voice.call.is_none() {
                    this.voice.held = true;
                    this.open_voice_picker(meta, window, cx);
                }
            });
        })
        .detach();
    }
    fn open_voice_picker(&mut self, meta: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.voice.pick_meta = meta;
        self.voice.menu = true;
        self.voice.settings = Settings::load(self.voice_preference(false));
        self.voice.provider = self.voice_provider();

        self.menu = None;
        self.model_search.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        if self.voice.settings.effective(self.voice_codex()).output == Engine::Codex {
            self.fetch_voices(None, cx);
        }
        cx.notify()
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
        if let Some(d) = self.voice.dictation.as_mut().filter(|d| d.recording()) {
            d.release();
            cx.notify();
            return;
        }
        if self.voice_here() || self.voice.meta {
            self.hang_up(cx);
            return;
        }
        self.start_voice(false, cx);
    }
    pub(super) fn start_voice(&mut self, meta: bool, cx: &mut Context<Self>) {
        if self.voice.dictation.is_some() || (!meta && (self.pending || self.read_only().0)) {
            return;
        }
        let previous = self.voice.call.take();
        self.voice.stop();
        self.voice.meta = meta;
        self.voice.settings = Settings::load(self.voice_preference(false));
        self.voice.provider = self.voice_provider();
        let settings = self.voice.settings.effective(self.voice_codex());
        // (one not begun leaves nothing of itself, Meta's settings read for the next chat's voice least of all: stop)
        if let Err(mut missing) = baude_voice::call_ready(settings) {
            // (a voice stood in for the one picked: no setting names it)
            missing.picked &= settings.output == self.voice.settings.output || baude_voice::models_ready(settings).is_err();
            self.voice.stop();
            return self.voice_missing(missing, meta, false, cx);
        }
        let provider = if settings.output == Engine::Codex {
            match self.voice.provider.resolve(&self.network) {
                Ok(client) => client,
                Err(error) => {self.voice.stop();self.toast(error.to_string(),cx);return;}
            }
        } else { None };
        let mut call = match Call::handoff(
            previous,
            self.runtime.handle(),
            settings,
            client_core::voice_route::call_history(self.network.clone(), if meta {
                client_core::voice_route::meta_target(&self.network, &self.area.settings, self.meta.chat(),
                    self.meta.resuming.then(|| self.frame.local.clone()).flatten())
            } else { self.box_key() }),
            provider,
        ) {
            Ok(mut c) => {
                c.set_manual(self.voice.manual_call);
                c
            }
            Err(error) => {
                self.voice.stop();
                self.toast_with(format!("{error:#}"), None, 8, cx);
                return;
            }
        };
        self.voice.owner = self.box_key();
        let bot = self.voice.owner.clone().filter(|_| !meta);
        self.voice.active = Some(client_core::voice_route::Active::claim(bot));
        self.voice.cursor = if meta {
            self.meta.blocks.len()
        } else {
            self.history.settled()
        };
        self.voice.rebuilds = self.history.rebuilds;
        if !meta && let Some(prefix) = self.history.blocks[self.voice.cursor..].iter().find_map(|block| match block {
            ChatBlock::Reply(text) => Some(text),
            _ => None,
        }) {
            call.join_reply(prefix);
        }
        let start_now = !meta && self.voice.owner.is_none() && call.engine == Engine::Codex;
        self.voice.call = Some(call);
        self.voice.controls.start();
        if start_now {
            self.start_voice_chat(cx);
            if self.voice.call.is_none() { cx.notify(); return; }
        }
        let epoch = self.voice.epoch;
        let handle = self.window;
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let visible_window = weak.update(cx, |this, _| {
                    if this.voice.meta { this.voice.drawer_frame.unwrap_or(handle) } else { handle }
                }).unwrap_or(handle);
                let active = visible_window
                    .update(cx, |_, w, _| w.is_window_active())
                    .unwrap_or(false);
                if !weak
                    .update(cx, |this, cx| {
                        if this.voice.epoch != epoch || this.voice.call.is_none() {
                            return false;
                        }
                        if !this.voice.meta
                            && this.voice.lease.is_none()
                            && let Some(owner) = this.voice.owner.clone()
                        {
                            held_attach(&owner, 1);
                            let showing = showing::Showing::new(owner.clone(), &this.network);
                            this.voice.lease = Some(VoiceLease(
                                owner,
                                this.network.clone(),
                                this.runtime.handle().clone(),
                                showing,
                            ));
                        }
                        let here = if this.voice.meta {
                            this.voice.drawer || this.aside == Some(Aside::Meta)
                        } else {
                            this.voice_here() && !this.view.inbox_open && this.aside.is_none()
                        };
                        let float = !(active
                            && (this.voice.meta || this.quad.as_ref().is_none_or(|q| matches!(q.active, client_core::panes::PaneId::Chat(_))))
                            && here
                            && !this
                                .terminal
                                .as_ref()
                                .is_some_and(|t| t.read(cx).over_window()));
                        this.float_voice(float, cx);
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
        if self.voice.active.as_ref().is_none_or(|a| !a.current()) {
            self.voice.stop();
            cx.notify();
            return;
        }
        let meta = if self.voice.meta { self.meta.chat() } else { None };
        if self.voice.call.as_ref().is_some_and(|call| call.engine == Engine::Codex) {
            if self.voice.meta {
                if self.meta.starting || self.meta.resuming { return; }
                if client_core::voice_route::meta_target(&self.network, &self.area.settings, meta.clone(), None).is_none() {
                    if self.voice.started_meta {
                        self.voice.stop();
                        self.toast("Could not start Meta voice chat", cx);
                    } else {
                        self.voice.started_meta = true;
                        self.meta_say(None, String::new(), cx);
                    }
                    return;
                }
            } else if self.voice.waiting { return; }
        }
        let target = if self.voice.meta { meta.as_ref() } else { self.voice.owner.as_ref() };
        if let Some(active) = self.voice.active.as_mut() {
            if let Some(tx) = active.bind(&self.network, self.runtime.handle(), target, self.voice.meta)
                && let Some(call) = self.voice.call.as_mut()
            {
                call.record_to(tx);
            }
            if let Some(error) = active.error() { self.toast(error, cx); }
        }
        if let Some(route) = self.voice.active.as_ref().and_then(|a| a.take_route(meta)) {
            self.apply_voice_route(route, cx);
            return;
        }
        if self.voice.meta {
            self.meta_voice_tick(cx);
            return;
        }
        let here = self.voice_here();
        let (working, codex, archived) = self.network.read(|app| {
            let chat = self
                .voice
                .owner
                .as_ref()
                .and_then(|owner| app.session(owner));
            (
                chat.is_some_and(|c| {
                    matches!(c.state, Some(SessionState::Working | SessionState::Waiting))
                }),
                chat.and_then(|c| c.model.as_ref()?.as_deref())
                    .map(|m| client_core::models::program(m) == "codex"),
                chat.is_some_and(|c| c.archived == Some(true)),
            )
        });
        if self.voice.call.as_ref().is_some_and(|call| call.engine == Engine::Codex)
            && codex == Some(false) {
            self.failure = Some("Codex Realtime stopped because the chat changed models.".into());
            self.keep_heard();
            self.voice.stop();
            cx.notify();
            return;
        }
        if archived
            || (!here && self.voice.owner.is_none())
            || self.voice.owner.as_ref().is_some_and(|owner| {
                client_core::main_menu::read_only(&self.area.settings, &owner.id)
            })
        {
            self.keep_heard();
            self.voice.stop();
            cx.notify();
            return;
        }
        // (Space held in a Call: its chip drawn as it grows)
        if self.voice.call.as_ref().is_some_and(|c| c.send_hint().is_some()) {
            cx.notify();
        }
        while let Some(call) = self.voice.call.as_mut() {
            let event = match call.try_event(self.pending, self.voice.ask.as_deref()) {
                Ok(e) => e,
                Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                    self.failure = Some("Voice disconnected. Restart voice to reconnect.".into());
                    self.keep_heard();
                    self.voice.stop();
                    cx.notify();
                    return;
                }
                Err(_) => break,
            };
            match event {
                Event::Failed(error) => {
                    self.keep_heard();
                    self.voice.stop();
                    self.toast_with(error, None, 8, cx);
                }
                Event::Status(msg) if msg.starts_with("No microphone") => self.toast(msg,cx),
                Event::SpeechStarted | Event::Status(_) | Event::Caption(_) => {}
                Event::Partial(text) => self.voice.controls.preview.partial(text),
                Event::Transcript(text) => {
                    self.voice.controls.preview.sent(&text);
                }
                Event::Said(text) => self.voice_said(text, cx),
                Event::Cut => {}
            }
            cx.notify()
        }
        if self.voice.call.is_none() {
            return;
        }
        let speaking = self.voice.call.as_ref().is_some_and(Call::speaking);
        self.voice.controls.update(working, speaking);
        if here
            && let Some(ChatBlock::User(text)) = self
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
        if here {
            let asks = self.chat_asks();
            let next = match asks.list.as_slice() {
                [ask]
                    if !asks.answered.contains(&ask.request_id)
                        && ask.tool.as_ref().and_then(Option::as_deref)
                            != Some("AskUserQuestion") =>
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
        }
        let Some(owner) = self.voice.owner.as_ref() else {
            return;
        };
        let history = if self.history_key.as_ref() == Some(owner) && self.voice.background.is_none()
        {
            &*self.history
        } else {
            let first = self.voice.background.is_none();
            let bg = self.voice.background.get_or_insert_with(Default::default);
            bg.update(&self.network, owner);
            if first {
                self.voice.rebuilds = bg.history.rebuilds;
            }
            &bg.history
        };
        let end = history.settled();
        // Pagination and transcript replacement invalidate block offsets.
        if self.voice.rebuilds != history.rebuilds || self.voice.cursor > end {
            self.voice.cursor = end;
            self.voice.rebuilds = history.rebuilds;
        }
        if self.voice.cursor < end {
            for block in &history.blocks[self.voice.cursor..end] {
                let call = self.voice.call.as_mut().unwrap();
                match block {
                    ChatBlock::User(_) => call.user_turn(),
                    ChatBlock::Reply(text) => call.reply(text, true),
                    _ => {}
                }
            }
            self.voice.cursor = end;
        }
        if let Some(text) = history.blocks[end..].iter().find_map(|block| match block {
            ChatBlock::Reply(text) => Some(text),
            _ => None,
        }) {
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
        if !self.voice_here()
            && let Some(owner) = self.voice.owner.clone()
        {
            let (busy, blocked) = self.network.read(|app| {
                let chat = app.session(&owner);
                (
                    chat.is_some_and(|c| {
                        matches!(c.state, Some(SessionState::Working | SessionState::Waiting))
                    }),
                    chat.is_some_and(|c| c.asks.as_ref().is_some_and(|a| !a.is_empty())),
                )
            });
            if blocked || decision(&text).is_some() {
                self.failure = Some("Review the request in the voice chat".into());
            } else {
                self.say_turn(Some(owner), text, busy, cx);
            }
            return;
        }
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
                let how = if allow {
                    super::tool_cards::AskHow::Allow
                } else {
                    super::tool_cards::AskHow::Deny
                };
                self.answer_ask(chat, ask.request_id.clone(), how, cx);
            } else {
                self.failure = Some("No single pending request to answer".into())
            }
            return;
        }
        if let Some(chat) = self.voice.owner.clone()
            && self.chat_busy()
        {
            return self.say_turn(Some(chat), text, true, cx);
        }
        if !self.chat_asks().list.is_empty() {
            self.failure = Some("Review the pending request first".into());
            return;
        }
        self.say_turn(self.voice.owner.clone(), text, false, cx);
    }

    /// A call's turn said (outgoing.rs): busy, queued (Space held for it: sent now), else its answer listened for.
    fn say_turn(&mut self, owner: Option<HostItem>, text: String, busy: bool, cx: &mut Context<Self>) {
        let mut now = false;
        if let Some(call) = self.voice.call.as_mut() {
            if busy { now = call.take_now() } else { call.resume() }
        }
        self.say_spoken(owner, text, now, cx);
    }

    /// A chat being started for the call.
    pub(super) fn voice_starting(&mut self) {
        self.voice.waiting = true;
    }

    /// It couldn't be: no host to start it on.
    pub(super) fn voice_not_started(&mut self) {
        self.voice.stop();
        self.failure = Some("Connect to a host to start a voice chat".into());
    }

    fn start_voice_chat(&mut self, cx: &mut Context<Self>) {
        self.voice_starting();
        self.start(self.cwd.clone(), cx);
        if !self.pending { self.voice_not_started(); }
    }
    fn fetch_voices(&mut self, pick: Option<String>, cx: &mut Context<Self>) {
        self.voice.account = Account::Loading;
        self.voice.request += 1;
        let id = self.voice.request;
        let write = pick.is_some();
        let task = self.runtime.spawn(self.voice.provider.clone().voices(self.network.clone(),pick));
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
        if let Choice::Provider(key) = choice {
            let path = self.voice_preference(true);
            if let Err(e) = self.voice.provider.select(path,key) {self.toast(e.to_string(),cx);return;}
            self.fetch_voices(None,cx);
            cx.notify();
            return;
        }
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
        if let Err(e) = settings.save(self.voice_preference(true)) {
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
        use frontend_gpui::pick_list::{self, PickList, PickRow};
        let theme = cx.theme().clone();
        let fg = theme.popover_foreground;
        let mut rows = if self.voice.settings.effective(self.voice_codex()).output == Engine::Codex {
            self.voice.provider.rows(&self.network)
        } else {Vec::new()};
        rows.extend(self.voice.settings.rows(self.voice_codex(), &self.voice.account));
        let ink = model_palette::Ink { fg, dim: theme.muted_foreground };
        let mut choices = std::collections::HashMap::new();
        let rows: Vec<PickRow> = rows.into_iter().map(|r| {
            // (two hosts, or two voices, can have one name)
            let own = match &r.choice {
                Some(Choice::Provider(id) | Choice::Account(id)) => id.as_str(),
                _ => "",
            };
            let key = format!("{}/{}/{own}", r.group, r.label);
            let row = PickRow {
                words: r.words(),
                group: Some(r.group.to_owned()),
                mark: Some(pick_list::mark(r.icon, ink)),
                ticked: r.checked,
                barred: r.choice.is_none(),
                ..PickRow::new(key.clone(), r.label)
            };
            if let Some(choice) = r.choice { choices.insert(key, choice); }
            row
        }).collect();
        let shell = cx.entity().downgrade();
        let list = PickList::new("voice-model", &self.model_search, rows, ink, say("model_picker.none", &[]), move |key, window, cx| {
            let Some(choice) = choices.get(key).cloned() else { return };
            let _ = shell.update(cx, |this, cx| this.pick_voice(choice, window, cx));
        });
        // (the local models its voices need not installed: said at its top, and where to install them)
        let missing = baude_voice::models_ready(self.voice.settings.clone()).err().map(|why| {
            view::column()
                .gap(px(4.))
                .px(px(8.))
                .pt(px(6.))
                .pb(px(4.))
                .child(div().text_xs().child(why.to_string()))
                .child(
                    div()
                        .id("voice-deps")
                        .text_xs()
                        .cursor_pointer()
                        .text_color(theme.link)
                        .child(say("deps.title", &[]))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.voice.menu = false;
                            this.open_voice_dependencies(window, cx);
                        })),
                )
        });
        view::column()
            .children(missing)
            .id("voice-menu")
            .w(px(290.))
            .p_1()
            .gap(px(4.))
            .rounded_lg()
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
            .child(list)
            .into_any_element()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn space_after_another_key_is_a_press_of_its_own() {
        let (mut voice, start) = (Voice::default(), std::time::Instant::now());
        let mut key = |key, ms| voice.space_again(key, start + Duration::from_millis(ms));
        assert!(!key("space", 0));
        assert!(key("space", 660));
        // (its key-up named by another symbol, Shift+Space's on some layouts, so not known for it; a letter typed)
        assert!(!key("a", 700));
        assert!(!key("space", 800));
    }

    #[test]
    fn a_key_going_again_is_held_till_its_let_go() {
        let (mut key, start) = (LastPress::default(), std::time::Instant::now());
        let at = |ms| start + Duration::from_millis(ms);
        // (held: X11 says each repeat as a press, the first after the desktop's wait)
        assert_eq!([0, 660, 700, 740].map(|ms| key.again(at(ms))), [false, true, true, true]);
        // (let go, and tapped at once)
        key.let_go();
        assert!(!key.again(at(800)));
        // (its key-up lost as another window was gone to)
        assert!(!key.again(at(9000)));
    }

    #[test]
    fn approval_requires_explicit_words() {
        assert_eq!(decision("Approve request."), Some(true));
        assert_eq!(decision("deny this request"), Some(false));
        for s in ["yes", "don't approve request", "approve request and delete"] {
            assert_eq!(decision(s), None)
        }
    }
    #[test]
    fn auxiliary_dictation_never_marks_the_open_chat_as_its_destination() {
        let chat = HostItem { host: "studio".into(), id: "one".into() };
        let mut voice = Voice { dictation_owner: Some(chat.clone()), ..Default::default() };
        assert_eq!(voice.widget_target(), Some(&chat));
        voice.dictating_meta = true;
        assert_eq!(voice.widget_target(), None);
        voice.clear_dictation();
        assert_eq!(voice.widget_target(), None);
        assert!(!voice.widget_active(voice.epoch));
    }

    #[test]
    fn a_send_takes_only_the_words_dictated_into_its_own_box() {
        let chat = |id: &str| HostItem { host: "studio".into(), id: id.into() };
        let mut voice = Voice {
            dictation: baude_voice::Dictation::scene("listening"),
            dictation_owner: Some(chat("one")),
            ..Default::default()
        };
        assert!(voice.dictating_into(Some(&chat("one")), false));
        assert!(!voice.dictating_into(Some(&chat("two")), false) && !voice.dictating_into(None, false));
        assert!(!voice.dictating_into(None, true));
        voice.dictating_meta = true;
        assert!(voice.dictating_into(None, true) && !voice.dictating_into(Some(&chat("one")), false));
        voice.clear_dictation();
        assert!(!voice.dictating_into(None, false));
    }

    #[test]
    fn skips_code() {
        assert_eq!(baude_voice::prose("Done.\n```sh\ncommand\n```"), "Done.")
    }
}

impl Shell {
    fn apply_voice_route(&mut self, route: client_core::voice_route::Route, cx: &mut Context<Self>) {
        use client_core::voice_route::Route;
        match route {
            Route::End => {
                self.keep_heard();
                self.voice.stop();
            }
            Route::Meta => {
                // (handed over in a call: Meta's voice and dictation set up as the call's were, if it has none of its
                // own, not left to be configured: owner, 2026-12-13, "the meta shell should have dictation configured
                // already". A handover only: a Meta mic press doesn't come here)
                if self.voice.call.is_some()
                    && let Ok(meta_file) = client_core::voice_route::preference(None, true, true)
                    && !meta_file.is_file()
                {
                    let _ = self.voice.settings.save(Ok(meta_file));
                }
                // A previous drawer may still belong to another frame. Bring
                // the call owner's bottom composer forward before audio starts.
                self.voice.drawer_frame = None;
                self.voice.drawer = true;
                if self.aside == Some(Aside::Meta) { self.aside = None; }
                self.meta_refresh(cx);
                let handle = self.window;
                let weak = cx.entity().downgrade();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            if this.voice.drawer && this.voice.drawer_frame.is_none() {
                                window.activate_window();
                                this.meta.input.update(cx, |i, cx| i.focus(window, cx));
                            }
                        });
                    });
                });
                self.start_voice(true, cx);
            }
            Route::Bot(item) => {
                let previous = self.voice.call.take();
                self.voice.stop();
                self.voice.drawer = false;
                self.voice.drawer_frame = None;
                let handle = self.window;
                let weak = cx.entity().downgrade();
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.open_chat(item, window, cx);
                            if this.pending || this.read_only().0 {
                                return;
                            }
                            this.voice.call = previous;
                            this.start_voice(false, cx);
                        });
                    });
                });
            }
        }
        cx.notify();
    }

    fn meta_voice_tick(&mut self, cx: &mut Context<Self>) {
        let working = self.meta.chat().is_some_and(|item| {
            self.network.read(|app| {
                app.session(&item).is_some_and(|c| {
                    matches!(c.state, Some(SessionState::Working | SessionState::Waiting))
                })
            })
        });
        let pending = working
            || self.meta.starting
            || self.meta.resuming
            // (what's in it already is no answer to what's said now)
            || self.meta.talk.opening()
            || !self.meta.input.read(cx).value().is_empty();
        while let Some(call) = self.voice.call.as_mut() {
            match call.try_event(false, None) {
                Ok(Event::Status(msg)) if msg.starts_with("No microphone") => self.toast(msg,cx),
                Ok(Event::Failed(e)) => {
                    self.toast_with(e, None, 8, cx);
                    self.voice.stop();
                    break;
                }
                Ok(Event::Partial(s)) => self.voice.controls.preview.partial(s),
                Ok(Event::Transcript(text)) => {
                    self.voice.controls.preview.sent(&text);
                }
                Ok(Event::Said(text)) => {
                    self.voice.controls.preview.clear();
                    self.voice.queued_meta.push(text);
                    break;
                }
                Ok(_) => {}
                Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                    self.voice.stop();
                    break;
                }
                Err(_) => break,
            }
        }
        if !pending
            && !self.voice.queued_meta.is_empty()
            && let Some(call) = self.voice.call.as_mut()
        {
            let text = std::mem::take(&mut self.voice.queued_meta).join(" ");
            self.voice.cursor = self.meta.blocks.len();
            self.voice.responding = true;
            call.resume();
            self.say_meta(text, cx);
            return;
        }
        if let Some(call) = self.voice.call.as_mut() {
            self.voice.controls.update(working, call.speaking());
            if self.voice.responding
                && let Some(answer) = self
                    .meta
                    .blocks
                    .iter()
                    .skip(self.voice.cursor)
                    .rev()
                    .find_map(|b| match b.as_ref() {
                        ChatBlock::Reply(s) => Some(s),
                        _ => None,
                    })
            {
                call.reply(answer, !working);
                if !working {
                    self.voice.responding = false
                }
            }
        }
        cx.notify()
    }

    pub(super) fn voice_badge(&self, cx: &mut Context<Self>) -> AnyElement {
        let owner = self
            .network
            .read(|app| app.session(self.voice.owner.as_ref()?).cloned());
        let name = if self.voice.meta {
            "Meta".into()
        } else {
            owner
                .as_ref()
                .map(client_core::desktop::chat_title)
                .unwrap_or_else(|| "Baude".into())
        };
        let picture = self
            .voice
            .owner
            .as_ref()
            .filter(|_| !self.voice.meta)
            .and_then(|item| {
                let bot = owner.as_ref()?.bot.as_ref()?.as_ref()?;
                let stamp = bot.picture.as_ref()?.as_ref()?.to_string();
                self.bot_pictures
                    .get(&(item.host.clone(), item.id.clone(), stamp))
                    .cloned()
            });
        let avatar = if let Some(picture) = picture {
            use gpui::StyledImage;
            frontend_gpui::faces::shaded(
                gpui::img(picture)
                    .size_full()
                    .rounded_full()
                    .object_fit(gpui::ObjectFit::Cover),
                48.,
            )
        } else {
            prefs_kit::avatar(&name, 48.)
        };
        let call = self.voice.call.as_ref().unwrap();
        let working = self.voice.controls.stopping;
        let stop = working && !call.speaking();
        let color = if stop {
            cx.theme().danger
        } else if call.receiving() || call.speaking() {
            cx.theme().primary
        } else {
            cx.theme().muted_foreground
        };
        let symbol = if call.speaking() {
            "adwaita/audio-volume-high-symbolic.svg"
        } else if working {
            "adwaita/media-playback-stop-symbolic.svg"
        } else {
            "adwaita/audio-input-microphone-symbolic.svg"
        };
        div()
            .id("voice-badge")
            .absolute()
            .top(px(if self.voice.floating { 6. } else { 56. }))
            .right(px(if self.voice.floating { 6. } else { 18. }))
            .size(px(50.))
            .cursor_pointer()
            .child(avatar)
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .right_0()
                    .rounded(px(6.))
                    .bg(cx.theme().list)
                    .child(
                        div()
                            .rounded(px(6.))
                            .p(px(3.))
                            .bg(color.opacity(if stop { 0.22 } else { 0.14 }))
                            .opacity(if call.hearing() {
                                self.voice.controls.pulse(cx.reduce_motion())
                            } else {
                                1.
                            })
                            .child(prefs_kit::icon(symbol, 16.).text_color(color)),
                    ),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if working {
                    this.voice_cancel(cx)
                } else {
                    this.keep_heard();
                    this.voice.stop();
                    cx.notify()
                }
            }))
            .into_any_element()
    }
}

struct VoiceWidget {
    owner: gpui::WeakEntity<Shell>,
    epoch: u64,
}
/// A button or picker from an earlier recording cannot act on a later one.
struct WidgetActs {
    floating: bool,
    owner: gpui::WeakEntity<Shell>,
    target: Option<HostItem>,
    epoch: u64,
}

impl WidgetActs {
    fn active(&self, shell: &Shell) -> bool {
        shell.voice.widget_active(self.epoch) && self.floating == shell.voice.floating
            && (self.floating || shell.viewer_card().is_some())
    }
}

impl super::voice_widget::Act for WidgetActs {
    fn floating(&self) -> bool { self.floating }

    fn pause(&self, cx: &mut App) {
        let _ = self.owner.update(cx, |s, cx| {
            if !self.active(s) { return; }
            if let Some(call) = &s.voice.call {
                call.set_mic_muted(!call.mic_muted());
            } else if let Some(d) = &mut s.voice.dictation {
                d.toggle_mute();
            }
            cx.notify();
        });
    }

    fn choose(&self, window: &mut Window, cx: &mut App) {
        if !self.floating {
            let _ = self.owner.update(cx, |s, cx| {
                if self.active(s) { s.viewer_search(window, cx); }
            });
            return;
        }
        let owner = self.owner.clone();
        let epoch = self.epoch;
        let pick = Rc::new(move |item, picker: &mut Window, cx: &mut App| {
            picker.remove_window();
            let Some(shell) = owner.upgrade() else { return };
            if !shell.read(cx).voice.floating { return; }
            let handle = shell.read(cx).window;
            let _ = handle.update(cx, |_, window, cx| {
                shell.update(cx, |s, cx| s.switch_voice(epoch, item, window, cx));
            });
        });
        super::voice_widget::open_sessions(self.owner.clone(), epoch, pick, window, cx);
    }

    fn send(&self, cx: &mut App) {
        let _ = self.owner.update(cx, |s, cx| {
            if self.active(s) && s.voice.widget_can_send()
                && s.voice.widget_target() == self.target.as_ref()
                && let Some(d) = &mut s.voice.dictation
            {
                d.send_from_card();
                cx.notify();
            }
        });
    }

    fn end(&self, cx: &mut App) {
        let _ = self.owner.update(cx, |s, cx| {
            if s.voice.epoch != self.epoch || s.voice.floating != self.floating { return; }
            if s.voice.failed_card.take().is_some() {
                s.float_voice(false, cx);
            } else if self.active(s) {
                if let Some(d) = &mut s.voice.dictation {
                    d.release();
                    s.float_voice(false, cx);
                } else if s.voice.call.is_some() {
                    s.hang_up(cx);
                }
                cx.notify();
            }
        });
    }
}

impl Shell {
    /// The floating card's buttons, as it has them, with no card up (a hidden run's would show).
    #[cfg(feature = "snapshot")]
    pub(super) fn scene_card(&self, cx: &mut Context<Self>) -> Rc<dyn super::voice_widget::Act> {
        Rc::new(WidgetActs { floating: true, owner: cx.weak_entity(), epoch: self.voice.epoch, target: self.voice.widget_target().cloned() })
    }

    pub(super) fn voice_destination(&self, item: &HostItem, session: &Session) -> bool {
        session.archived != Some(true)
            && session.draft != Some(true)
            && session.account_disabled != Some(true)
            && !client_core::main_menu::active_elsewhere(Some(session))
            && !client_core::main_menu::read_only(&self.area.settings, &item.id)
    }

    /// The main composer changes without raising its window. Use the same
    /// capture boundary as a sidebar click, or the call's normal handoff.
    fn switch_voice(&mut self, epoch: u64, item: HostItem, window: &mut Window, cx: &mut Context<Self>) {
        if !self.voice.widget_active(epoch) || self.voice.widget_target() == Some(&item)
            || self.pending || !self.network.read(|app| {
                app.hosts.remotes.get(&item.host).is_some_and(|host| host.alive())
                    && app.session(&item).is_some_and(|chat| self.voice_destination(&item, chat))
            })
        {
            return;
        }
        let field = if self.voice.dictating_meta {
            Some(self.meta.input.clone())
        } else {
            self.voice.draft_target.and_then(|id| self.inbox_inputs.writes.values()
                .chain(self.area.feedback.note.iter()).find(|e| e.entity_id() == id).cloned())
        };
        let call = self.voice.call.as_ref().map(|c| (c.manual(), c.mic_muted()));
        if call.is_some() {
            self.keep_heard();
            self.put_back(window, cx);
        }
        self.open_chat(item.clone(), window, cx);
        if let Some((manual, paused)) = call {
            self.voice.drawer = false;
            self.voice.drawer_frame = None;
            self.voice.manual_call = manual;
            self.start_voice(false, cx);
            self.voice.manual_call = false;
            if let Some(call) = &self.voice.call { call.set_mic_muted(paused); }
        } else {
            let auxiliary = self.voice.dictating_meta || self.voice.draft_target.is_some();
            self.move_dictation(Some(item), field, cx);
            if auxiliary && self.voice.dictation.is_some() {
                // Meta may have been in a detached frame. Resume polling
                // in the main window and retire the old window's timer.
                self.voice.epoch += 1;
                self.voice.floating = false;
                self.voice.dictating_meta = false;
                self.voice.draft_target = None;
                self.watch_dictation(self.composer.clone(), window, cx);
            }
        }
        cx.notify();
    }

    fn widget_look(&self) -> Option<super::voice_widget::Look> {
        if let Some(look) = &self.voice.failed_card { return Some(look.clone()); }
        let (paused, caption) = if let Some(d) = self.voice.dictation.as_ref().filter(|d| d.listening()) {
            (d.mic_muted(), d.recent_caption().unwrap_or_default())
        } else {
            (self.voice.call.as_ref()?.mic_muted(), self.voice.controls.preview.text())
        };
        let target = self.voice.widget_target();
        let (name, face, picture) = self.network.read(|app| {
            let item = target?;
            let chat = app.session(item)?;
            let name = desktop::chat_title(chat);
            // A child can belong to a Bot on another host. Use the same
            // host resolution as its Memory page and the sidebar image cache.
            let bot = client_core::side_panel::memory::memory_of(app, item, chat)
                .map(|b| HostItem { host: b.host, id: b.session });
            let identity = bot.as_ref().and_then(|b| Some((b, app.session(b)?)));
            let face = identity.map(|(_, bot)| desktop::chat_title(bot))
                .or_else(|| chat.bot_of.as_ref()?.as_ref()?.name.clone().flatten())
                .unwrap_or_else(|| name.clone());
            let picture = identity.and_then(|(id, bot)| super::voice_widget::picture(self, id, bot));
            Some((name, face, picture))
        }).unwrap_or_else(|| {
            let name = if self.voice.meta || self.voice.dictating_meta {
                "Meta".into()
            } else if let Some(id) = self.voice.draft_target {
                if self.area.feedback.note.iter().any(|e| e.entity_id() == id) { "Feedback" } else { "Inbox" }.into()
            } else {
                say("sidebar.new_session", &[])
            };
            (name.clone(), name, None)
        });
        Some(super::voice_widget::Look {
            status: None,
            can_send: self.voice.widget_can_send(),
            name, face, picture, paused, caption: caption.into(), radius: view::Metrics::of(&self.package).composer,
        })
    }
}

impl gpui::Render for VoiceWidget {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.owner.upgrade().and_then(|owner| {
            let shell = owner.read(cx);
            if shell.voice.epoch != self.epoch || !shell.voice.floating { return None; }
            Some((shell.widget_look()?, shell.voice.widget_target().cloned()))
        });
        let Some((look, target)) = state else {
            window.remove_window();
            return div().into_any_element();
        };
        // A final caption expires even while Baude's window is covered.
        if !look.caption.is_empty() { window.request_animation_frame(); }
        let acts = Rc::new(WidgetActs { floating: true, owner: self.owner.clone(), epoch: self.epoch, target });
        // This panel has no gpui_kit::Root to set the composer's rem size. The
        // window root stretches, so measure its natural-height child instead.
        window.set_rem_size(cx.theme().font_size);
        let owner = self.owner.clone();
        let epoch = self.epoch;
        view::column().child(super::voice_widget::card(look, cx.theme(), Some(acts)))
            .on_children_prepainted(move |children, window, cx| {
                let Some(card) = children.first() else { return };
                let height = card.size.height.ceil();
                let previous = window.viewport_size().height;
                if height == previous { return; }
                let mut bounds = window.bounds();
                bounds.size = gpui::size(card.size.width, height);
                window.resize(bounds.size);
                // GPUI can resize a window but cannot move it programmatically.
                // Reopen only when growing in place would clip a dragged card.
                if height > previous && let Some(display) = window.display(cx) {
                    let fitted = super::voice_widget::fit(bounds, display.visible_bounds());
                    if fitted != bounds {
                        let this = window.window_handle();
                        let owner = owner.clone();
                        cx.defer(move |cx| {
                            let _ = owner.update(cx, |s, cx| {
                                if s.voice.card == Some(this) && s.voice.epoch == epoch && s.voice.floating {
                                    s.show_voice_widget(epoch, Some((fitted, display.id())), cx);
                                }
                            });
                        });
                    }
                }
            })
            .into_any_element()
    }
}
/// Once what's running is over: it may be the card's own button.
fn close_card(card: Option<gpui::AnyWindowHandle>, cx: &mut App) {
    if let Some(card) = card {
        cx.defer(move |cx| { let _ = card.update(cx, |_, window, _| window.remove_window()); });
    }
}

impl Shell {
    fn float_voice(&mut self, show: bool, cx: &mut Context<Self>) {
        if self.voice.floating != show {
            self.voice.floating = show;
            // (closed here, not by its next frame: a window that's covered draws none)
            close_card(self.voice.card.take(), cx);
            if show {
                self.show_voice_widget(self.voice.epoch, None, cx);
            }
            cx.notify();
        }
    }

    fn show_voice_widget(
        &self, epoch: u64, placement: Option<(gpui::Bounds<gpui::Pixels>, gpui::DisplayId)>, cx: &mut Context<Self>,
    ) {
        use gpui::{
            AppContext, WindowBackgroundAppearance, WindowBounds, WindowOptions,
        };
        let handle = self.window;
        cx.spawn(async move |weak, cx| {
            let owner = weak.clone();
            let (bounds, display_id) = if let Some((bounds, id)) = placement {
                (bounds, Some(id))
            } else {
                let Ok((mut bounds, display)) = handle.update(cx, |_, w, cx| (w.bounds(), w.display(cx))) else {
                    return;
                };
                bounds.origin.x += bounds.size.width - px(super::voice_widget::WIDTH + 28.);
                bounds.origin.y += px(80.);
                bounds.size = gpui::size(px(super::voice_widget::WIDTH), px(super::voice_widget::HEIGHT));
                if let Some(display) = &display {
                    bounds = super::voice_widget::fit(bounds, display.visible_bounds());
                }
                (bounds, display.map(|d| d.id()))
            };
            let out = cx
                .open_window(
                    WindowOptions {
                        kind: super::voice_widget::KIND,
                        display_id,
                        focus: false,
                        titlebar: None,
                        is_resizable: false,
                        window_bounds: Some(WindowBounds::Windowed(bounds)),
                        window_background: WindowBackgroundAppearance::Transparent,
                        ..Default::default()
                    },
                    move |window, cx| {
                        super::voice_widget::keep_on_top(window, true);
                        let this = window.window_handle();
                        cx.new(|cx| {
                            if let Some(shell) = owner.upgrade() {
                                cx.observe(&shell, |_, _, cx| cx.notify()).detach();
                                cx.observe_release(&shell, |_, _, cx| cx.notify()).detach();
                            }
                            let source = owner.clone();
                            cx.on_release(move |_, cx| {
                                let _ = source.update(cx, |s, cx| {
                                    // (this card, not one opened since)
                                    if s.voice.card == Some(this) {
                                        s.voice.card = None;
                                        s.voice.floating = false;
                                        cx.notify()
                                    }
                                });
                            })
                            .detach();
                            VoiceWidget { owner, epoch }
                        })
                    },
                )
                .await;
            let _ = weak.update(cx, |s, cx| {
                let wanted = s.voice.epoch == epoch && s.voice.floating;
                match out {
                    Ok(card) if wanted => close_card(s.voice.card.replace(card.into()), cx),
                    Ok(card) => close_card(Some(card.into()), cx),
                    Err(_) if wanted => s.voice.floating = false,
                    Err(_) => {}
                }
            });
        })
        .detach();
    }
}

#[cfg(feature = "snapshot")]
impl Shell {
    /// voice:state-[draft-]STATE: the chat's box in each state the phone's test rig draws it in (Screens.voiceStates),
    /// with the same words, for the two side by side (BaudeInternal#806).
    pub(super) fn state_scene(&mut self, state: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (draft, state) = state.strip_prefix("draft-").map_or((false, state), |s| (true, s));
        let mut text = if draft { "Put the sync fixes first, then settings, and" } else { "" }.to_owned();
        if matches!(state, "words" | "sending") {
            if draft { text.push(' '); }
            text.push_str("then thank everyone who sent one in.");
        }
        self.scene_no_draft = true;
        self.composer.update(cx, |input, cx| input.set_transcript(text, window, cx));
        self.voice.dictation = baude_voice::Dictation::scene(match state {
            "hold" => "hold-dictate",
            "starting" => "listening",
            "listening" | "words" => "receiving",
            _ => "",
        });
        self.voice.scene_connection = baude_voice::Connection::scene(match state {
            "call-starting" => "rtc-connecting",
            "call-listening" | "call-words" => "rtc-connected",
            _ => "",
        });
        if state == "call-words" {
            self.voice.scene_caption = Some("Could you also group the fixes by area and then put the ones about sync at the top?".into());
        }
        if state == "error" {
            self.toast("No microphone", cx);
        }
    }

    /// voice:wrap-[meta-][long-]STATE: a draft of several lines in the box (long-: its last line reaching the buttons)
    /// in one of the states whose buttons differ: idle, hold (Space held), recording, released (held, then let go),
    /// or call (its live caption, the box empty).
    pub(super) fn wrap_scene(&mut self, state: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (meta, state) = state.strip_prefix("meta-").map_or((false, state), |s| (true, s));
        let (long, state) = state.strip_prefix("long-").map_or((false, state), |s| (true, s));
        let mut text = String::from("Please go through the recording from this morning and mark every point where the \
            speaker pauses for longer than two seconds. Keep the notes in the order they were made, put the time beside \
            each one, and leave out the parts where somebody else is talking over them.\nKeep the headings short.\n");
        text.push_str(if long {
            "Then send me the list with the last sentence of every section included, so that I can check each of them \
             against the recording myself before it goes out to everybody else on Monday, and thank them all"
        } else {
            "Then send me the list."
        });
        self.scene_no_draft = true;
        (self.voice.dictating_meta, self.voice.meta) = (meta, meta);
        if state == "call" {
            self.voice.scene_caption = Some(text);
            self.voice.scene_connection = Some(baude_voice::Connection::Connected);
            return;
        }
        let input = if meta { self.meta.input.clone() } else { self.composer.clone() };
        input.update(cx, |input, cx| input.set_transcript(text, window, cx));
        self.voice.dictation = match state {
            "hold" | "released" => baude_voice::Dictation::scene("hold-dictate"),
            "recording" => baude_voice::Dictation::scene("listening"),
            _ => None,
        };
        if state == "released" {
            // (drawn held first, so what's shown after is what letting go leaves)
            cx.spawn(async move |weak, cx| {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                let _ = weak.update(cx, |this, cx| {
                    this.voice.clear_dictation();
                    cx.notify();
                });
            }).detach();
        }
    }
}

impl Shell {
    pub(super) fn stop_draft(&mut self, input: &Entity<InputState>) {
        if self.voice.draft_target == Some(input.entity_id()) {
            self.voice.clear_dictation();
        }
        self.voice.draft_menu = None;
    }

    pub(super) fn draft_action(&self, input: &Entity<InputState>,
        send: impl Fn(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
        cx: &mut Context<Self>) -> Corner {
        let id = input.entity_id();
        let active = self.voice.dictation.as_ref().filter(|_| self.voice.draft_target == Some(id));
        if let Some(hint) = active.and_then(|d| Self::draft_hint(d, cx)) { return Corner::default().chip(Some(hint)); }
        let submit = !input.read(cx).value().trim().is_empty() && !active.is_some_and(|d| d.visible());
        let color = if submit { cx.theme().foreground } else if active.is_some_and(|d| d.receiving()) {
            cx.theme().primary
        } else { cx.theme().muted_foreground };
        let icon = if submit { "baude/baude-return-symbolic.svg" } else { "adwaita/audio-input-microphone-symbolic.svg" };
        let input = input.clone();
        let mut button = view::row().id(gpui::SharedString::from(format!("draft-{id:?}")))
            .relative().size(px(28.)).flex_none().rounded(px(8.)).justify_center()
            .bg(color.opacity(0.14)).hover(move |el| el.bg(color.opacity(0.22)))
            .cursor_pointer().child(view::tinted(icon, color));
        if !submit && active.is_none() {
            button = button.on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, _, _, cx| {
                this.voice.held = false;
                this.voice.press += 1;
                let press = this.voice.press;
                cx.spawn(async move |weak, cx| {
                    cx.background_executor().timer(Duration::from_millis(440)).await;
                    let _ = weak.update(cx, |this, cx| {
                        if press == this.voice.press {
                            this.voice.held = true;
                            this.voice.draft_menu = Some(id);
                            cx.notify();
                        }
                    });
                }).detach();
            })).on_mouse_up(gpui::MouseButton::Left,cx.listener(|this,_,_,_|this.voice_release()))
              .on_mouse_up_out(gpui::MouseButton::Left,cx.listener(|this,_,_,_|this.voice_release()));
        }
        if self.voice.draft_menu == Some(id) {
            let fg = cx.theme().foreground;
            let mut list = view::column().id("draft-models").w(px(288.)).p(px(8.))
                .bg(cx.theme().popover).rounded(px(12.)).shadow_lg().occlude()
                .on_mouse_down_out(cx.listener(|this,_,_,cx| { this.voice.draft_menu = None; cx.notify(); }))
                .child(div().p(px(6.)).text_sm().child("Input Model"));
            for (i,r) in Settings::load(preference()).input_rows().into_iter().enumerate() {
                let Some(Choice::Input(model)) = r.choice else { continue };
                let mark = prefs_kit::icon(prefs_kit::icon_path(r.icon), 16.).text_color(fg);
                list = list.child(model_palette::model_row(format!("draft-model-{i}").into(),
                    mark.into_any_element(), &r.label, r.checked, fg)
                    .on_click(cx.listener(move |this,_,_,cx| {
                        cx.stop_propagation();
                        let mut settings = Settings::load(preference());
                        settings.input = model;
                        if let Err(e) = settings.save(preference()) { this.toast(e.to_string(),cx); }
                        this.voice.draft_menu = None;
                        cx.notify();
                    })));
            }
            button = button.child(div().absolute().bottom(px(30.)).right_0().child(
                gpui::deferred(gpui_kit::anchored().anchor(gpui::Anchor::BottomRight)
                    .snap_to_window_with_margin(px(8.)).child(list)).with_priority(2)));
        }
        Corner::default().button(Some(button.on_click(cx.listener(move |this,_,window,cx| {
            cx.stop_propagation();
            if submit { send(this,window,cx); return; }
            if std::mem::take(&mut this.voice.held) { return; }
            input.update(cx,|i,cx|i.focus(window,cx));
            if let Some(d) = this.voice.dictation.as_mut() {
                if this.voice.draft_target == Some(id) { d.release(); }
            } else {
                this.hold_space(Some(input.clone()),false,window,cx);
            }
        }))))
    }
}

/// Heard words after what's typed (a space between).
pub(super) fn joined_words(typed: &str, heard: &str) -> String {
    let typed = typed.trim_end();
    if typed.is_empty() { heard.to_owned() } else { format!("{typed} {heard}") }
}
