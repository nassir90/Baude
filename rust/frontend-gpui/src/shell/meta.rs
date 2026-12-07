//! Meta's page in the main area (metachat.MetaChat, metacards.MetaCards): schema/ui Meta.panel. The conversation
//! (client_core::meta::view's blocks), its cards and forms, the changes bar, the box with its @ list, and the foot
//! (Rotate, the working dots, the context meter). Its session and tools are client_core::meta::MetaCore's (as the
//! gtk-rs app's): this draws what it says and does what it leaves in its effects.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap},
    rc::Rc,
    time::Duration,
};

use client_core::{
    copy::say,
    meta::{
        Effect, Event, MetaCore,
        forms::{self, FieldKind, FormView},
        settings::Takes,
        store::{self, Store},
        tools::{self, Press, RefItem},
        view::{self, Batch, Block, Hunk, MarkRow, MessageView, SettingView, ToolView},
    },
    state::{HostItem, MainPage, SettingsFile},
};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, FontWeight, HighlightStyle, Hsla, InteractiveElement,
    IntoElement, ParentElement, ScrollHandle, SharedString, StatefulInteractiveElement, Styled,
    StyledText, Window, div, prelude::FluentBuilder, px, relative, svg,
};
use gpui_component::{
    ActiveTheme, Disableable, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    menu::{ContextMenuExt, DropdownMenu, PopupMenuItem},
    switch::Switch,
};
use serde_json::{Value, json};

use super::{
    Shell,
    skin::{Skin, hsla},
    view::{Metrics, code_box, column, flat, fxhash, row, tinted},
};

pub(super) type Core = Rc<RefCell<MetaCore>>;

pub(super) struct MetaState {
    pub(super) core: Option<Core>,
    /// Meta's box: on its page, or down in Meta shell while that's open.
    pub(super) input: Entity<InputState>,
    /// The conversation as drawn last (view::conversation), read again on the core's Redraw.
    messages: Rc<Vec<MessageView>>,
    scroll: ScrollHandle,
    /// The conversation follows its end while it's scrolled there.
    stick: bool,
    /// At work: the dots (and Meta shell's bar).
    pub(super) busy: bool,
    pub(super) tick: u32,
    /// A tool card's Input / Output opened: (message, block, which).
    disclosed: BTreeSet<(usize, usize, u8)>,
    /// A form's text fields, by (form, field): kept as the conversation's drawn again, so what's typed stays.
    fields: HashMap<(String, &'static str), Entity<InputState>>,
    /// The @ list: what's found for what's typed after an @, and the one picked.
    refs: Vec<RefItem>,
    refs_at: usize,
    /// The page Ctrl+M showed Meta from.
    before: Option<MainPage>,
    /// The sidebar's chats Meta changed (till they're kept), and those lit under the card the pointer's over.
    pub(super) marks: BTreeMap<String, String>,
    /// Their notes (the group a chat went to), after their names.
    pub(super) notes: BTreeMap<String, String>,
    pub(super) lit: BTreeSet<String>,
}

impl MetaState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).auto_grow(1, 8));
        // Enter sends (the line break it put in taken out); ⌘/Ctrl+Enter too
        cx.subscribe_in(&input, window, |this, input, event, window, cx| match event {
            InputEvent::PressEnter { .. } => {
                let mut text = input.read(cx).value().to_string();
                let at = input.read(cx).cursor().min(text.len());
                if at > 0 && text.is_char_boundary(at) && text[..at].ends_with('\n') {
                    text.remove(at - 1);
                }
                input.update(cx, |i, cx| i.set_value(text, window, cx));
                if !this.meta.refs.is_empty() {
                    this.meta_refs_pick(this.meta.refs_at, window, cx);
                    return;
                }
                this.meta_submit(window, cx);
            }
            InputEvent::Change => {
                this.meta_refs_look(cx);
                cx.notify();
            }
            _ => {}
        })
        .detach();
        Self {
            core: None,
            input,
            messages: Rc::new(Vec::new()),
            scroll: ScrollHandle::new(),
            stick: true,
            busy: false,
            tick: 0,
            disclosed: BTreeSet::new(),
            fields: HashMap::new(),
            refs: Vec::new(),
            refs_at: 0,
            before: None,
            marks: BTreeMap::new(),
            notes: BTreeMap::new(),
            lit: BTreeSet::new(),
        }
    }
}

/// A theme's diff colour (schema/tokens diff.*), at alpha.
pub(super) fn diff(package: &baude_theme::Theme, _dark: bool, name: &str, alpha: f32) -> Hsla {
    // (metalook.MARK_COLORS: the light colours in both schemes; resolved, else the token's own hex)
    let path = format!("diff.{name}");
    package
        .color(baude_theme::Mode::Light, &path)
        .map(hsla)
        .or_else(|| {
            let mut node = &package.palette(baude_theme::Mode::Light).tokens;
            for part in path.split('.') {
                node = node.get(part)?;
            }
            let hex = node.get("$value")?.get("hex")?.as_str()?.trim_start_matches('#');
            let n = u32::from_str_radix(hex, 16).ok()?;
            Some(gpui::Rgba::from(gpui::rgb(n)).into())
        })
        .unwrap_or(gpui::hsla(0.4, 0.5, 0.5, 1.))
        .opacity(alpha)
}

pub(super) fn number(package: &baude_theme::Theme, key: &str, fallback: f32) -> f32 {
    package.number(baude_theme::Mode::Light, key).unwrap_or(fallback)
}

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

fn tip(text: String) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    move |w, cx| gpui_component::tooltip::Tooltip::new(text.clone()).build(w, cx)
}

impl Shell {
    pub(super) fn meta_core(&self) -> Option<Core> {
        self.meta.core.clone()
    }

    /// Meta's core and its loops, once the window's made: its events, a tick, the sidebar's marks.
    pub(super) fn meta_connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // (Meta's tools spawn on the runtime; the window's thread stays in it)
        std::mem::forget(self.runtime.enter());
        let _ = tools::RUNTIME.set(self.runtime.handle().clone());
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Event>();
        let store = store::default_path().map(Store::open).unwrap_or_else(|_| Store::in_memory());
        let settings = match SettingsFile::open_default() {
            Ok(s) => s,
            Err(e) => {
                eprintln!("baude: Meta's settings: {e}");
                return;
            }
        };
        let core = Rc::new(RefCell::new(MetaCore::new(store, settings, Some(self.network.clone()), tx)));
        self.meta.core = Some(core.clone());
        cx.spawn_in(window, async move |weak, cx| {
            while let Some(event) = rx.recv().await {
                let gone = weak
                    .update_in(cx, |this, window, cx| {
                        if let Some(core) = this.meta_core() {
                            core.borrow_mut().handle(event);
                        }
                        this.meta_pump(window, cx);
                    })
                    .is_err();
                if gone {
                    break;
                }
            }
        })
        .detach();
        cx.spawn_in(window, async move |weak, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(350)).await;
                let gone = weak
                    .update_in(cx, |this, window, cx| {
                        this.meta.tick = this.meta.tick.wrapping_add(1);
                        if this.meta.tick % 3 == 0
                            && let Some(core) = this.meta_core()
                        {
                            this.meta_window_info(window);
                            core.borrow_mut().tick();
                            if core.borrow_mut().reload() {
                                core.borrow_mut().push_effect(Effect::Redraw);
                            }
                            this.meta_pump(window, cx);
                        }
                        if this.meta.busy || this.meta_shell.open {
                            cx.notify();
                        }
                    })
                    .is_err();
                if gone {
                    break;
                }
            }
        })
        .detach();
        core.borrow_mut().push_effect(Effect::Redraw);
        core.borrow_mut().push_effect(Effect::MarksChanged);
        self.meta_pump(window, cx);
    }

    /// What the window tells Meta of itself: its folder, the chat open, in sight or not.
    fn meta_window_info(&self, window: &Window) {
        let Some(core) = self.meta_core() else { return };
        let Ok(mut c) = core.try_borrow_mut() else { return };
        c.window.cwd = self.cwd.clone().map(Into::into);
        c.window.open_chat = self.view.selected_chat.clone();
        c.window.in_sight = self.view.main == MainPage::Meta && window.is_window_active();
    }

    /// Ctrl+M: Meta shown, the focus in its box; again while it's shown, the page it came from.
    pub(super) fn meta_toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.view.main == MainPage::Meta {
            let page = self.meta.before.take().filter(|p| *p != MainPage::Meta).unwrap_or(MainPage::Chat);
            self.show_main(page, cx);
            if page == MainPage::Chat {
                self.composer.update(cx, |i, cx| i.focus(window, cx));
            }
        } else {
            self.meta.before = Some(self.view.main);
            self.meta_shell_close(window, cx);
            self.show_main(MainPage::Meta, cx);
            self.meta.input.update(cx, |i, cx| i.focus(window, cx));
        }
    }

    /// What Meta's core left to do, done: drawn again, a chat opened, a toast, the box set, the sidebar's marks.
    pub(super) fn meta_pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(core) = self.meta_core() else { return };
        let effects = core.borrow_mut().take_effects();
        let mut draw = false;
        for e in effects {
            match e {
                Effect::Redraw | Effect::RedrawLive => draw = true,
                Effect::MarksChanged => {
                    let marks = core.borrow().chat_marks();
                    self.meta.notes = marks.iter().map(|(k, m)| (k.clone(), m.note.clone())).collect();
                    self.meta.marks = marks.into_iter().map(|(k, m)| (k, m.how)).collect();
                    draw = true;
                }
                Effect::Light { keys, on } => {
                    for k in keys {
                        if on {
                            self.meta.lit.insert(k);
                        } else {
                            self.meta.lit.remove(&k);
                        }
                    }
                }
                Effect::OpenChat(item) => self.meta_open(item, window, cx),
                Effect::PickHost(key) => self.new_host = Some(key),
                Effect::Trash(item) => self.meta_press(&Press::Trash(item), window, cx),
                Effect::Toast(said) => self.toast(&said, cx),
                // (out of sight: the toast stands in for a desktop notification, which GPUI hasn't)
                // (a reply finished, or a question asked, while Meta's out of sight: a desktop notification, as a chat's)
                Effect::Notify(said) => {
                    let shown = window.is_window_active() && self.view.main == MainPage::Meta;
                    if !shown && self.setting_value("notify") != serde_json::Value::Bool(false) {
                        self.banners(cx).post(&client_core::meta::notice(&said), None);
                    }
                }
                Effect::SetBox(text) => self.meta.input.update(cx, |i, cx| i.set_value(text, window, cx)),
                Effect::FocusBox => self.meta.input.update(cx, |i, cx| i.focus(window, cx)),
                Effect::Busy(b) => {
                    self.meta.busy = b;
                    self.meta_shell_busy(b, window, cx);
                }
                Effect::SettingChanged(_) => self.refresh(cx),
            }
        }
        if draw {
            self.meta.messages = Rc::new(view::conversation(&core.borrow()));
            let messages = self.meta.messages.clone();
            self.meta.fields.retain(|(id, _), _| {
                messages.iter().any(|m| m.blocks.iter().any(|b| matches!(b, Block::Form(f) if &f.id == id)))
            });
            if self.meta.stick {
                self.meta.scroll.scroll_to_bottom();
            }
        }
        let c = core.borrow();
        let busy = c.busy() || self.meta.busy && c.turn.is_none() && c.agent.is_none();
        drop(c);
        self.meta.busy = busy;
        cx.notify();
    }

    fn meta_open(&mut self, item: HostItem, window: &mut Window, cx: &mut Context<Self>) {
        self.open_chat(item, window, cx);
        self.show_main(MainPage::Chat, cx);
    }

    /// The box's text sent (or a revert's committed): cleared once it's taken.
    pub(super) fn meta_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(core) = self.meta_core() else { return };
        let text = self.meta.input.read(cx).value().to_string();
        self.meta.refs.clear();
        let sent = core.borrow_mut().submit(&text);
        if sent {
            self.meta.input.update(cx, |i, cx| i.set_value("", window, cx));
            self.meta.stick = true;
        }
        self.meta_pump(window, cx);
    }

    /// A button show put under a reply, pressed.
    fn meta_press(&mut self, press: &Press, window: &mut Window, cx: &mut Context<Self>) {
        match press {
            Press::PickHost(key) => {
                self.new_host = Some(key.clone());
                cx.notify();
            }
            Press::Trash(item) => {
                let title = self
                    .network
                    .read(|app| app.session(item).map(client_core::desktop::chat_title))
                    .unwrap_or_default();
                let host = self.frame.hosts.iter().find(|h| h.key == item.host).map(|h| h.label.clone()).unwrap_or_default();
                let heading = say("trash.heading", &[("title", title.as_str().into())]);
                let body = say("trash.body", &[("where", say("trash.on_host", &[("host", host.as_str().into())]).as_str().into())]);
                let (cancel, go) = (say("common.cancel", &[]), say("trash.move", &[]));
                let answer = window.prompt(gpui::PromptLevel::Warning, &heading, Some(&body), &[cancel.as_str(), go.as_str()], cx);
                let (client, id) = (self.network.client(&item.host), item.id.clone());
                let runtime = self.runtime.clone();
                cx.spawn(async move |_, _| {
                    if answer.await == Ok(1)
                        && let Some(client) = client
                    {
                        runtime.spawn(async move {
                            let _ = tools::ask_host(&client, json!({"op": "delete", "session": id}), "deleted").await;
                        });
                    }
                })
                .detach();
            }
        }
    }

    // ---------------------------------------------------------------- the @ list

    /// What's typed after an @ before the cursor (on its line, up to 40 characters), and where its @ is.
    fn meta_ref_query(&self, cx: &App) -> Option<(String, usize)> {
        let input = self.meta.input.read(cx);
        let text = input.value().to_string();
        let cursor = input.cursor().min(text.len());
        let before = text.get(..cursor)?;
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        let line = &before[line_start..];
        let at = line.rfind('@')?;
        let ok_before = line[..at].chars().last().is_none_or(|c| c.is_whitespace() || c == '(');
        let query = &line[at + 1..];
        (ok_before && query.chars().count() <= 40).then(|| (query.to_owned(), line_start + at))
    }

    fn meta_refs_look(&mut self, cx: &mut Context<Self>) {
        let Some(core) = self.meta_core() else { return };
        self.meta.refs = match self.meta_ref_query(cx) {
            Some((query, _)) => tools::search_refs(&core.borrow(), &query, 8),
            None => Vec::new(),
        };
        self.meta.refs_at = 0;
    }

    /// An @ list's item picked: what's typed after the @ replaced by its name, and a space.
    fn meta_refs_pick(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(it) = self.meta.refs.get(at).cloned() else { return };
        let Some((_, start)) = self.meta_ref_query(cx) else { return };
        let text = self.meta.input.read(cx).value().to_string();
        let cursor = self.meta.input.read(cx).cursor().min(text.len());
        let new = format!("{}@{} {}", &text[..start], it.surface, &text[cursor..]);
        self.meta.input.update(cx, |i, cx| {
            i.set_value(new, window, cx);
            i.focus(window, cx);
        });
        self.meta.refs.clear();
        cx.notify();
    }

    // ---------------------------------------------------------------- drawing

    /// Drawn in the main area while it's shown.
    pub(super) fn meta_view(
        &mut self,
        skin: &Rc<Skin>,
        metrics: Metrics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(core) = self.meta_core() else {
            return div().size_full().into_any_element();
        };
        let messages = self.meta.messages.clone();
        let held: Vec<String> = self.meta_shell.held.clone();
        let mut items = Vec::new();
        let mut pin_at: Option<(usize, FormView)> = None;
        let pinnable = forms::pinnable(&core.borrow());
        for (mi, m) in messages.iter().enumerate() {
            if m.reverted {
                continue;
            }
            if let Some(id) = &pinnable
                && let Some(f) = m.blocks.iter().find_map(|b| match b {
                    Block::Form(f) if &f.id == id => Some(f.clone()),
                    _ => None,
                })
            {
                pin_at = Some((items.len(), f));
            }
            items.push(self.meta_message(mi, m, &held, metrics, window, cx));
        }
        let glass = skin.look.glass.filter(|_| skin.scened());
        // (the form pinned over the conversation's top, once its place has scrolled up past it)
        let pinned = pin_at.and_then(|(ix, f)| {
            let top = self.meta.scroll.bounds().top();
            let place = self.meta.scroll.bounds_for_item(ix)?;
            (place.top() < top - px(8.)).then(|| {
                div()
                    .absolute()
                    .top(px(8.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .px(px(metrics.chat_h))
                    .child(
                        div()
                            .w_full()
                            .bg(theme.background)
                            .rounded(px(metrics.card))
                            .shadow_lg()
                            .child(self.meta_form(&f, metrics, window, cx)),
                    )
            })
        });
        let scroller = div()
            .id("meta-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.meta.scroll)
            .on_scroll_wheel(cx.listener(|this, _, _, cx| {
                let (offset, max) = (this.meta.scroll.offset().y, this.meta.scroll.max_offset().height);
                this.meta.stick = max + offset < px(36.);
                cx.notify();
            }))
            .pt(px(8.))
            .children(items.into_iter().map(|item| {
                div()
                    .w_full()
                    .flex()
                    .justify_center()
                    .px(px(metrics.chat_h))
                    .py(px(5.))
                    // (as wide as the page: metachat.MetaChat has no clamp)
                    .child(div().w_full().child(item))
            }))
            .child(div().h(px(12.)));
        let conversation = div().relative().flex_1().min_h_0().flex().flex_col().child(scroller).children(pinned);

        // over the box: the changes bar; the box; the foot
        let c = core.borrow();
        let changes = view::changes_bar(&c).map(|(said, _)| said);
        let exhausted = c.exhausted();
        let (meter_said, fraction, meter_tip) = c.meter();
        let send_tip = c.send_tip();
        let working = c.busy() || self.meta.busy;
        drop(c);
        let changes = changes.map(|said| {
            row()
                .gap(px(6.))
                .pl(px(10.))
                .pr(px(2.))
                .py(px(1.))
                .rounded(px(number(&self.package, "diff.changes-bar-radius", 8.)))
                .bg(theme.primary.opacity(number(&self.package, "diff.changes-bar-alpha", 0.12)))
                .child(div().flex_1().min_w_0().child(said))
                .child(flat("meta-keep-all").label(say("meta.keep", &[])).on_click(cx.listener(|this, _, w, cx| {
                    if let Some(c) = this.meta_core() {
                        c.borrow_mut().keep_all();
                    }
                    this.meta_pump(w, cx);
                })))
                .child(flat("meta-undo-all").label(say("common.undo", &[])).on_click(cx.listener(|this, _, w, cx| {
                    if let Some(c) = this.meta_core() {
                        c.borrow_mut().undo_all();
                    }
                    this.meta_pump(w, cx);
                })))
        });
        let in_shell = self.meta_shell.open && self.view.main != MainPage::Meta;
        let composer = (!in_shell).then(|| self.meta_box(metrics, glass.is_some(), exhausted.is_some(), working, send_tip, cx));
        let dim = theme.muted_foreground;
        let dots = self.meta.busy.then(|| {
            let lit = (self.meta.tick % 3) as usize;
            row()
                .gap(px(2.))
                .font_weight(FontWeight::BLACK)
                .children((0..3).map(|i| div().opacity(if i == lit { 1. } else { 0.3 }).child("•")))
        });
        let meter = div()
            .id("meta-meter")
            .relative()
            .w(px(110.))
            .h(px(15.))
            .rounded(px(6.))
            .bg(theme.foreground.opacity(0.1))
            .overflow_hidden()
            .tooltip(tip(meter_tip))
            .child(div().absolute().left_0().top_0().bottom_0().w(relative(fraction.unwrap_or(0.) as f32)).bg(theme.primary))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(metrics.caption * 0.85))
                    .text_color(dim)
                    .child(meter_said),
            );
        let foot = row()
            .h(px(26.))
            .gap(px(12.))
            .px(px(2.))
            .text_size(px(metrics.caption))
            .text_color(dim)
            .child(
                flat("meta-rotate")
                    .label(say("sidebar.rotate", &[]))
                    .tooltip(say("meta.rotate_tip", &[]))
                    .on_click(cx.listener(|this, _, w, cx| {
                        if let Some(c) = this.meta_core() {
                            c.borrow_mut().clear(true);
                        }
                        this.meta_pump(w, cx);
                    })),
            )
            .children(dots)
            .child(div().flex_1())
            .child(meter);
        let lower = column()
            .flex_shrink_0()
            .w_full()
            .px(px(10.))
            .pt(px(4.))
            .gap(px(6.))
            .children(changes)
            .children(exhausted.map(|e| div().text_size(px(metrics.caption)).text_color(theme.danger).child(e)))
            .children(composer)
            .child(foot);
        let mut inside = column().flex_1().rounded(px(4.)).border_1().overflow_hidden();
        inside = match glass {
            Some(glass) => inside.border_color(hsla(glass.edge)).bg(theme.list.opacity(glass.pane)),
            None => inside.border_color(theme.border).bg(theme.list),
        };
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .child(inside.child(conversation).child(lower))
            .into_any_element()
    }

    /// Meta's box, as the chat's: the same card and button; the @ list over it while it has something.
    pub(super) fn meta_box(
        &mut self,
        metrics: Metrics,
        glassy: bool,
        off: bool,
        working: bool,
        send_tip: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let send = if working {
            // (as Adwaita's destructive-action: filled red, the square in its foreground)
            flat("meta-stop")
                .bg(theme.danger)
                .hover(|s| s.bg(theme.danger_hover))
                .tooltip(say("composer.stop", &[]))
                .child(tinted("adwaita/media-playback-stop-symbolic.svg", theme.danger_foreground))
                .on_click(cx.listener(|this, _, w, cx| {
                    if let Some(c) = this.meta_core() {
                        c.borrow_mut().stop();
                    }
                    this.meta_pump(w, cx);
                }))
        } else {
            Button::new("meta-send")
                .small()
                .outline()
                .tooltip(send_tip)
                .child(tinted("baude/baude-return-symbolic.svg", theme.foreground))
                .on_click(cx.listener(|this, _, w, cx| this.meta_submit(w, cx)))
        };
        let refs = (!self.meta.refs.is_empty()).then(|| {
            let picked = self.meta.refs_at;
            column()
                .absolute()
                .bottom(px(44.))
                .left(px(8.))
                .w(px(340.))
                .max_h(px(280.))
                .p(px(4.))
                .rounded(px(8.))
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .shadow_lg()
                .children(self.meta.refs.iter().enumerate().map(|(i, it)| {
                    let icon = icon_path(it.icon.as_deref().unwrap_or("mail-attachment-symbolic"));
                    row()
                        .id(("meta-ref", i))
                        .gap(px(8.))
                        .px(px(6.))
                        .py(px(4.))
                        .rounded(px(5.))
                        .cursor_pointer()
                        .when(i == picked, |el| el.bg(theme.accent))
                        .hover(|s| s.bg(theme.accent.opacity(0.6)))
                        .child(svg().path(SharedString::from(icon)).size(px(16.)).text_color(theme.foreground))
                        .child(
                            column()
                                .min_w_0()
                                .child(div().truncate().child(it.surface.clone()))
                                .child(div().truncate().text_size(px(metrics.caption)).text_color(theme.muted_foreground).child(it.summary.clone())),
                        )
                        .on_click(cx.listener(move |this, _, w, cx| this.meta_refs_pick(i, w, cx)))
                }))
        });
        div()
            .relative()
            .w_full()
            .child(
                row()
                    .items_end()
                    .gap(px(6.))
                    .pl(px(10.))
                    .pr(px(6.))
                    .py(px(3.))
                    .rounded(px(metrics.composer))
                    .border_1()
                    .border_color(theme.input)
                    .when(!glassy, |el| el.bg(theme.list))
                    .when(off, |el| el.opacity(0.5))
                    .capture_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, w, cx| {
                        let key = e.keystroke.key.as_str();
                        if !this.meta.refs.is_empty() {
                            let n = this.meta.refs.len();
                            match key {
                                "up" => this.meta.refs_at = (this.meta.refs_at + n - 1) % n,
                                "down" => this.meta.refs_at = (this.meta.refs_at + 1) % n,
                                "tab" => this.meta_refs_pick(this.meta.refs_at, w, cx),
                                "escape" => this.meta.refs.clear(),
                                _ => return,
                            }
                            cx.stop_propagation();
                            cx.notify();
                        } else if key == "escape" && this.meta_core().is_some_and(|c| c.borrow_mut().escape()) {
                            cx.stop_propagation();
                            this.meta_pump(w, cx);
                        }
                    }))
                    .child(div().flex_1().min_w_0().pb(px(2.)).child(Input::new(&self.meta.input).appearance(false).disabled(off)))
                    .child(send),
            )
            .children(refs)
            .into_any_element()
    }

    fn meta_message(
        &mut self,
        mi: usize,
        m: &MessageView,
        held: &[String],
        metrics: Metrics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if m.user {
            return self.meta_user_turn(mi, m, metrics, window, cx);
        }
        let mut reply = column().gap(px(8.));
        for (bi, b) in m.blocks.iter().enumerate() {
            if let Block::Form(f) = b
                && held.contains(&f.id)
            {
                continue;
            }
            if let Some(el) = self.meta_block(mi, bi, b, metrics, window, cx) {
                reply = reply.child(el);
            }
        }
        reply.into_any_element()
    }

    /// Yours: in a bubble on the right, its @references in their colour; the revert button fading in beside it.
    fn meta_user_turn(&mut self, mi: usize, m: &MessageView, metrics: Metrics, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(Block::User { at, text, refs, quote }) = m.blocks.first() else {
            return div().into_any_element();
        };
        let body: AnyElement = if refs.is_empty() {
            markdown(&format!("meta-user-{mi}"), text, theme.mode.is_dark(), window, cx)
        } else {
            let color: Hsla = gpui::rgb(0x2f8f72).into();
            // (drawn without their @s, as the Python app's bubble has them)
            let mut shown = String::new();
            let mut spans = Vec::new();
            let mut from = 0;
            for (_, s, e) in refs.iter() {
                if *e > text.len() || s >= e || *s < from {
                    continue;
                }
                shown.push_str(&text[from..*s]);
                let s2 = if text[*s..].starts_with('@') { s + 1 } else { *s };
                let at = shown.len();
                shown.push_str(&text[s2..*e]);
                spans.push((at, shown.len()));
                from = *e;
            }
            shown.push_str(&text[from..]);
            let text = &shown;
            let highlights: Vec<_> = spans
                .iter()
                .map(|(s, e)| {
                    (*s..*e, HighlightStyle {
                        color: Some(color),
                        background_color: Some(color.opacity(0.14)),
                        font_weight: Some(FontWeight::BOLD),
                        ..Default::default()
                    })
                })
                .collect();
            StyledText::new(text.clone()).with_highlights(highlights).into_any_element()
        };
        let can = self.meta_core().is_some_and(|c| c.borrow().can_revert());
        let at = *at;
        let group = SharedString::from(format!("meta-turn-{mi}"));
        row()
            .group(group.clone())
            .justify_end()
            .items_end()
            .gap(px(6.))
            .pl(px(28.))
            .child(
                div().opacity(0.).group_hover(group, |s| s.opacity(1.)).child(
                    flat(("meta-revert", mi))
                        .child(tinted("adwaita/edit-undo-symbolic.svg", theme.foreground))
                        .tooltip(say("chat_turns.revert", &[]))
                        .disabled(!can)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            let draft = this.meta.input.read(cx).value().to_string();
                            if let Some(c) = this.meta_core() {
                                c.borrow_mut().revert_to(at, &draft);
                            }
                            this.meta_pump(w, cx);
                        })),
                ),
            )
            .child(
                column()
                    .max_w(relative(0.86))
                    .gap(px(6.))
                    .rounded(px(metrics.bubble))
                    .bg(theme.primary.opacity(0.15))
                    .px(px(12.))
                    .py(px(8.))
                    .children(quote.clone().map(|q| div().text_size(px(metrics.caption)).text_color(theme.muted_foreground).child(q)))
                    .child(body),
            )
            .into_any_element()
    }

    fn meta_block(
        &mut self,
        mi: usize,
        bi: usize,
        b: &Block,
        metrics: Metrics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let caption = |t: &str| div().text_size(px(metrics.caption)).text_color(theme.muted_foreground).child(t.to_owned());
        let key = mi * 100 + bi;
        Some(match b {
            Block::User { .. } => return None,
            Block::Warned(t) => caption(t).into_any_element(),
            Block::Prose(t) => markdown(&format!("meta-md-{mi}-{bi}"), t, theme.mode.is_dark(), window, cx),
            Block::Tool(t) => self.meta_tool_card(mi, bi, t, metrics, cx),
            Block::Changes { caption: said, rows, batch, hunks } => self.meta_change_box(mi, bi, said, rows, batch, hunks, metrics, cx),
            Block::Setting(s) => self.meta_setting(key, s, metrics, cx),
            Block::Rows(rows) => {
                let weak = cx.entity().downgrade();
                boxed(&theme, metrics)
                    .children(rows.iter().enumerate().map(|(i, r)| {
                        let item = r.open.clone();
                        let weak = weak.clone();
                        list_row(&theme, metrics, ("meta-row", key * 50 + i), Some(&r.icon), &r.title, &r.subtitle)
                            .child(div().flex_1())
                            .child(svg().path("adwaita/go-next-symbolic.svg").size(px(16.)).text_color(theme.foreground))
                            .cursor_pointer()
                            .on_click(move |_, w, cx| {
                                let _ = weak.update(cx, |this, cx| this.meta_open(item.clone(), w, cx));
                            })
                    }))
                    .into_any_element()
            }
            Block::Changelog(entries) => boxed(&theme, metrics)
                .children(entries.iter().enumerate().map(|(i, (commit, when, subject))| {
                    list_row(&theme, metrics, ("meta-log", key * 50 + i), None, subject, &format!("{when} · {commit}"))
                }))
                .into_any_element(),
            Block::Button(bv) => {
                let press = bv.press.clone();
                let btn = Button::new(("meta-button", key)).label(bv.label.clone()).small();
                let btn = if bv.destructive { btn.danger() } else { btn.outline() };
                div()
                    .child(btn.on_click(cx.listener(move |this, _, w, cx| this.meta_press(&press, w, cx))))
                    .into_any_element()
            }
            Block::Form(f) => self.meta_form(f, metrics, window, cx),
            Block::Compaction { state, said } => row()
                .gap(px(6.))
                .child(tinted(
                    if state == "running" { "adwaita/content-loading-symbolic.svg" } else { "adwaita/view-list-symbolic.svg" },
                    theme.muted_foreground,
                ))
                .child(caption(said))
                .into_any_element(),
            Block::Error(t) => div().text_color(theme.danger).child(t.clone()).into_any_element(),
            Block::Ask { id, text, code, yes } => {
                let id = *id;
                let answer = move |allow: bool| {
                    move |this: &mut Self, _: &gpui::ClickEvent, w: &mut Window, cx: &mut Context<Self>| {
                        if let Some(c) = this.meta_core() {
                            c.borrow_mut().answer(id, allow);
                        }
                        this.meta_pump(w, cx);
                    }
                };
                column()
                    .gap(px(8.))
                    .px(px(10.))
                    .py(px(8.))
                    .border_1()
                    .border_color(theme.warning)
                    .rounded(px(metrics.card))
                    .child(div().child(text.clone()))
                    .children(code.as_ref().map(|c| code_box(c, metrics, &theme)))
                    .child(
                        row()
                            .justify_end()
                            .gap(px(6.))
                            .child(Button::new(("meta-deny", id as usize)).small().label(say("common.deny", &[])).on_click(cx.listener(answer(false))))
                            .child(Button::new(("meta-allow", id as usize)).small().primary().label(yes.clone()).on_click(cx.listener(answer(true)))),
                    )
                    .into_any_element()
            }
        })
    }

    /// A batch's buttons: Keep while any's marked, Undo all of them; Redo once they're undone.
    fn meta_batch(&self, key: usize, batch: &Batch, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut buttons: Vec<(&'static str, String, u8)> = Vec::new();
        if batch.keep {
            buttons.push(("adwaita/object-select-symbolic.svg", say("meta.keep", &[]), 0));
        }
        if batch.undo {
            buttons.push(("adwaita/edit-undo-symbolic.svg", say("common.undo", &[]), 1));
        } else if batch.redo {
            buttons.push(("adwaita/edit-redo-symbolic.svg", say("common.redo", &[]), 2));
        }
        row()
            .gap(px(2.))
            .children(buttons.into_iter().map(|(icon, said, what)| {
                let ids = batch.ids.clone();
                flat(("meta-batch", key * 4 + what as usize))
                    .xsmall()
                    .child(tinted(icon, theme.foreground))
                    .tooltip(said)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if let Some(c) = this.meta_core() {
                            let mut c = c.borrow_mut();
                            match what {
                                0 => c.keep(&ids),
                                1 => {
                                    c.undo_many(&ids, true);
                                }
                                _ => {
                                    c.redo_many(&ids, true);
                                }
                            }
                        }
                        this.meta_pump(w, cx);
                    }))
            }))
            .into_any_element()
    }

    /// A card that lights its changes in the left bar while the pointer's over it.
    fn meta_lights(&self, id: (&'static str, usize), batch: &Batch, card: gpui::Div, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let ids = batch.ids.clone();
        let empty = batch.is_empty();
        card.id(id).when(!empty, |el| {
            el.on_hover(cx.listener(move |this, on: &bool, w, cx| {
                if let Some(c) = this.meta_core() {
                    c.borrow_mut().light(&ids, *on);
                }
                this.meta_pump(w, cx);
            }))
        })
    }

    /// A tool card as the chat has one: its name, what it was for, an edit's hunks or Input (Code), Output; a
    /// spinner while it runs, red if it failed; a call that changed things, its batch's buttons.
    fn meta_tool_card(&mut self, mi: usize, bi: usize, t: &ToolView, metrics: Metrics, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let failed = t.state == "error" || t.state == "interrupted";
        let undone = t.batch.undone && !t.batch.is_empty();
        let disclosed = self.meta.disclosed.clone();
        let toggle = |which: u8, word: &str, cx: &mut Context<Self>| {
            let open = disclosed.contains(&(mi, bi, which));
            div()
                .id(("meta-toggle", mi * 10_000 + bi * 10 + which as usize))
                .px(px(7.))
                .py(px(1.))
                .rounded(px(4.))
                .text_size(px(metrics.body * 0.85 * 0.9))
                .font_weight(FontWeight::BOLD)
                .cursor_pointer()
                .bg(theme.foreground.opacity(if open { 0.18 } else { 0.1 }))
                .child(word.to_owned())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.meta.disclosed.remove(&(mi, bi, which)) {
                        this.meta.disclosed.insert((mi, bi, which));
                    }
                    cx.notify();
                }))
        };
        let mut line = row().gap(px(6.)).min_w_0().child(div().font_weight(FontWeight::BOLD).child(t.title.clone()));
        // (an edit's Input: its hunks, old on red and new on green, rather than its arguments)
        if !t.hunks.is_empty() || t.input.is_some() {
            let word = t.input.as_ref().map_or_else(|| say("meta.input", &[]), |(w, _, _)| w.clone());
            line = line.child(toggle(1, &word, cx));
        }
        if let Some((word, _)) = &t.output {
            line = line.child(toggle(2, word, cx));
        }
        line = line.child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(theme.muted_foreground)
                .when(undone, |el| el.opacity(0.6))
                .child(t.summary.clone()),
        );
        if !t.batch.is_empty() {
            line = line.child(self.meta_batch(mi * 100 + bi, &t.batch, cx));
        }
        if t.state == "running" {
            line = line.child(gpui_component::spinner::Spinner::new().small());
        }
        let mut card = column()
            .gap(px(4.))
            .px(px(10.))
            .py(px(6.))
            .border_1()
            .border_color(if failed { theme.danger } else { theme.border })
            .rounded(px(metrics.card))
            .child(line);
        if !t.hunks.is_empty() && disclosed.contains(&(mi, bi, 1)) {
            card = card.child(hunks(&t.hunks, undone, &self.package, theme.mode.is_dark(), metrics, &theme));
        } else if let Some((_, text, _)) = &t.input
            && t.hunks.is_empty()
            && disclosed.contains(&(mi, bi, 1))
        {
            card = card.child(code_box(text, metrics, &theme));
        }
        if let Some((_, text)) = &t.output
            && disclosed.contains(&(mi, bi, 2))
        {
            card = card.child(code_box(text, metrics, &theme));
        }
        let labels = t.batch.labels.join("\n");
        self.meta_lights(("meta-tool", mi * 100 + bi), &t.batch, card, cx)
            .when(!labels.is_empty(), |el| el.tooltip(tip(labels)))
            .into_any_element()
    }

    /// Chats a call changed: what it did and its buttons, then each chat, painted as the left bar marks it.
    #[allow(clippy::too_many_arguments)]
    fn meta_change_box(
        &mut self,
        mi: usize,
        bi: usize,
        said: &str,
        rows: &[MarkRow],
        batch: &Batch,
        hunk_list: &[Hunk],
        metrics: Metrics,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let dark = theme.mode.is_dark();
        let alpha = number(&self.package, "diff.mark-alpha", 0.28);
        let mut card = column()
            .gap(px(6.))
            .px(px(10.))
            .py(px(6.))
            .border_1()
            .border_color(theme.border)
            .rounded(px(metrics.card))
            .child(
                row()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().when(batch.undone, |el| el.opacity(0.6)).child(said.to_owned()))
                    .when(!batch.is_empty(), |el| el.child(self.meta_batch(mi * 100 + bi, batch, cx))),
            );
        let mut items = column();
        for (i, r) in rows.iter().enumerate() {
            let open = r.open.clone();
            let removed = r.how == "removed";
            let mark = r.live.then(|| match r.how.as_str() {
                "highlight" => theme.primary.opacity(alpha),
                how => diff(&self.package, dark, how, alpha),
            });
            items = items.child(
                div().flex().child(
                    row()
                        .id(("meta-item", mi * 10_000 + bi * 100 + i))
                        .gap(px(6.))
                        .px(px(4.))
                        .py(px(1.))
                        .rounded(px(4.))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.foreground.opacity(0.05)))
                        .tooltip(tip(say("meta.open_item", &[("name", r.name.as_str().into())])))
                        .child(
                            div()
                                .px(px(2.))
                                .rounded(px(3.))
                                .truncate()
                                .when_some(mark, |el, c| el.bg(c))
                                .when(removed && r.live, |el| el.line_through())
                                .child(r.name.clone()),
                        )
                        .when(!r.note.is_empty(), |el| el.child(div().text_size(px(metrics.caption)).opacity(0.75).child(r.note.clone())))
                        .on_click(cx.listener(move |this, _, w, cx| match &open {
                            Some(item) => this.meta_open(item.clone(), w, cx),
                            None if removed => {
                                this.toast("It's in Baude's trash: undo brings it back", cx);
                            }
                            None => {}
                        })),
                ),
            );
        }
        card = card.child(items);
        if !hunk_list.is_empty() {
            card = card.child(hunks(hunk_list, batch.undone, &self.package, dark, metrics, &theme));
        }
        self.meta_lights(("meta-changes", mi * 100 + bi), batch, card, cx).into_any_element()
    }

    /// A setting's row under a reply, as Settings has it (hollow, outlined), to go on adjusting it; what it was before
    /// and the change's Undo (Redo) on it. An access rule's: a row each host (those it changed).
    fn meta_setting(&mut self, key: usize, s: &SettingView, metrics: Metrics, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let weak = cx.entity().downgrade();
        if let Some(rule) = s.name.strip_prefix("access_") {
            const CHOICES: [&str; 3] = ["everybody", "nobody", "chosen"];
            let mut list = boxed(&theme, metrics);
            for (hi, (host, name, said)) in s.hosts.iter().enumerate() {
                let now = CHOICES.iter().find(|c| said.starts_with(**c)).copied().unwrap_or("everybody");
                let (rule, host, weak) = (rule.to_owned(), host.clone(), weak.clone());
                let picker = choice_button(
                    ("meta-access", key * 50 + hi),
                    now,
                    CHOICES.iter().map(|c| (c.to_string(), c.to_string())).collect(),
                    now.to_owned(),
                    false,
                    move |v, _, cx| {
                        let _ = weak.update(cx, |this, _| {
                            if let Some(c) = this.meta_core() {
                                tools::access_row_set(&c.borrow(), &rule, &host, &v);
                            }
                        });
                    },
                );
                list = list.child(setting_row(&theme, metrics, &s.title, Some(name), picker.into_any_element()));
            }
            return list.into_any_element();
        }
        let name = s.name.clone();
        let set = Rc::new(move |value: Value, w: &mut Window, cx: &mut App| {
            let name = name.clone();
            let _ = weak.update(cx, |this, cx| {
                if let Some(c) = this.meta_core() {
                    tools::row_set(&mut c.borrow_mut(), &name, &value);
                }
                this.meta_pump(w, cx);
            });
        });
        let control: AnyElement = match &s.takes {
            Takes::Choice(values) => {
                let label = |v: &str| s.labels.iter().find(|(k, _)| k == v).map(|(_, l)| l.clone()).unwrap_or_else(|| v.to_owned());
                let now = s.value.as_str().map(str::to_owned).unwrap_or_else(|| s.value.to_string());
                let choices: Vec<(String, String)> = values.iter().map(|v| (v.clone(), label(v))).collect();
                let set = set.clone();
                choice_button(("meta-choice", key), &label(&now), choices, now.clone(), false, move |v, w, cx| set(json!(v), w, cx)).into_any_element()
            }
            Takes::Range(lo, hi) => {
                let value = s.value.as_f64().unwrap_or(1.0);
                let (lo, hi) = (*lo, *hi);
                // (theming.settings_size: the zoom's steps of 0.1, one digit)
                let (less, more) = (set.clone(), set.clone());
                row()
                    .gap(px(4.))
                    .child(div().min_w(px(44.)).flex().justify_end().child(format!("{value:.1}")))
                    .child(flat(("meta-less", key)).label("−").on_click(move |_, w, cx| less(json!(((value - 0.1).max(lo) * 100.).round() / 100.), w, cx)))
                    .child(flat(("meta-more", key)).label("+").on_click(move |_, w, cx| more(json!(((value + 0.1).min(hi) * 100.).round() / 100.), w, cx)))
                    .into_any_element()
            }
            Takes::Bool => {
                let set = set.clone();
                Switch::new(("meta-switch", key)).checked(s.value == true).on_click(move |on: &bool, w, cx| set(json!(*on), w, cx)).into_any_element()
            }
        };
        let subtitle = s.subtitle.clone().or_else(|| (!s.note.is_empty()).then(|| s.note.clone()));
        let control = row()
            .gap(px(8.))
            .child(control)
            .when(!s.batch.is_empty(), |el| el.child(self.meta_batch(key, &s.batch, cx)))
            .into_any_element();
        boxed(&theme, metrics)
            .id(("meta-setting", key))
            .when_some(s.tooltip.clone(), |el, t| el.tooltip(tip(t)))
            .child(setting_row(&theme, metrics, &s.title, subtitle.as_deref(), control))
            .into_any_element()
    }

    // ---------------------------------------------------------------- forms

    /// A form's text field, kept by (form, field) so what's typed stays as the conversation's drawn again.
    #[allow(clippy::too_many_arguments)]
    fn meta_field(
        &mut self,
        id: &str,
        field: &'static str,
        value: &str,
        placeholder: &str,
        long: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let key = (id.to_owned(), field);
        if let Some(e) = self.meta.fields.get(&key) {
            return e.clone();
        }
        let (value, placeholder) = (value.to_owned(), placeholder.to_owned());
        let input = cx.new(|cx| {
            let state = InputState::new(window, cx).placeholder(placeholder);
            let mut state = if long { state.auto_grow(4, 10) } else { state };
            state.set_value(value, window, cx);
            state
        });
        let form = id.to_owned();
        cx.subscribe_in(&input, window, move |this, input, event, window, cx| match event {
            InputEvent::Change => {
                let value = input.read(cx).value().to_string();
                if let Some(c) = this.meta_core() {
                    c.borrow_mut().form_edit(&form, field, &value);
                    c.borrow_mut().take_effects();
                }
                cx.notify();
            }
            InputEvent::PressEnter { .. } if !long => this.meta_form_do(&form, true, window, cx),
            _ => {}
        })
        .detach();
        self.meta.fields.insert(key, input.clone());
        input
    }

    fn meta_form_do(&mut self, id: &str, submit: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(core) = self.meta_core() else { return };
        if submit {
            core.borrow_mut().form_submit(id);
        } else {
            core.borrow_mut().form_cancel(id);
        }
        core.borrow_mut().push_effect(Effect::Redraw);
        self.meta_pump(window, cx);
    }

    /// A form's card: its heading, what it says, its fields, what's wrong, Cancel and its own button; submitted or
    /// cancelled, what came of it. Right-click: Pin, Unpin.
    pub(super) fn meta_form(&mut self, f: &FormView, metrics: Metrics, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        // (as it is now: what's typed since the conversation was read)
        let f = self
            .meta_core()
            .and_then(|c| {
                let c = c.borrow();
                forms::all_specs(&c).into_iter().find(|s| s["id"] == f.id.as_str()).map(|spec| forms::view(&c, &spec))
            })
            .unwrap_or_else(|| f.clone());
        let open = f.open();
        let key = (fxhash(&f.id) % 1_000_000) as usize;
        let weak = cx.entity().downgrade();
        let mut grid = column().gap(px(8.)).when(!open, |el| el.opacity(0.6));
        let lone = f.fields.len() == 1;
        for (i, field) in f.fields.iter().enumerate() {
            let widget: AnyElement = match &field.kind {
                FieldKind::Text(placeholder) => {
                    let input = self.meta_field(&f.id, field.name, &field.value, placeholder, false, window, cx);
                    Input::new(&input).small().disabled(!open).into_any_element()
                }
                FieldKind::Long => {
                    let input = self.meta_field(&f.id, field.name, &field.value, "", true, window, cx);
                    Input::new(&input).disabled(!open).into_any_element()
                }
                FieldKind::Choice(choices) => {
                    let now = choices.iter().find(|c| c.0 == field.value).or(choices.first());
                    let label = now.map(|c| c.1.clone()).unwrap_or_default();
                    let (id, name, weak) = (f.id.clone(), field.name, weak.clone());
                    choice_button(
                        ("meta-form-choice", key * 20 + i),
                        &label,
                        choices.iter().map(|c| (c.0.clone(), c.1.clone())).collect(),
                        field.value.clone(),
                        !open,
                        move |v, _, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                if let Some(c) = this.meta_core() {
                                    c.borrow_mut().form_edit(&id, name, &v);
                                    c.borrow_mut().take_effects();
                                }
                                cx.notify();
                            });
                        },
                    )
                    .into_any_element()
                }
            };
            grid = grid.child(
                row()
                    .gap(px(12.))
                    .when(field.kind == FieldKind::Long, |el| el.items_start())
                    // (a form of one field: just it, as the app's own dialog has it; its placeholder says what it is)
                    .when(!lone, |el| el.child(div().w(px(110.)).flex().justify_end().text_color(theme.muted_foreground).child(field.label.clone())))
                    .child(div().flex_1().min_w_0().child(widget)),
            );
        }
        let (cancel_id, go_id) = (f.id.clone(), f.id.clone());
        let buttons = open.then(|| {
            row()
                .justify_end()
                .gap(px(6.))
                .child(
                    Button::new(("meta-form-cancel", key))
                        .small()
                        // (as Adwaita's plain button: filled, not flat)
                        .bg(theme.foreground.opacity(0.1))
                        .label(say("common.cancel", &[]))
                        .on_click(cx.listener(move |this, _, w, cx| this.meta_form_do(&cancel_id, false, w, cx))),
                )
                .child({
                    // (not ready: the accent button at half strength, as Adwaita's insensitive suggested-action)
                    let ready = f.ready;
                    div().when(!ready, |el| el.opacity(0.5)).child(
                        Button::new(("meta-form-go", key))
                            .small()
                            .primary()
                            .label(f.verb.clone())
                            .on_click(cx.listener(move |this, _, w, cx| {
                                if ready {
                                    this.meta_form_do(&go_id, true, w, cx)
                                }
                            })),
                    )
                })
        });
        let pinned = f.pinned;
        let pin_id = f.id.clone();
        let card = column()
            .id(("meta-form", key))
            .gap(px(8.))
            .px(px(12.))
            .py(px(10.))
            .border_1()
            .border_color(theme.border)
            .rounded(px(metrics.card))
            .child(div().font_weight(FontWeight::BOLD).child(f.heading.clone()))
            .when(!f.body.is_empty(), |el| {
                el.child(div().text_size(px(metrics.caption)).text_color(theme.muted_foreground).child(f.body.clone()))
            })
            .child(grid)
            .children(f.wrong.clone().map(|w| div().text_size(px(metrics.caption)).text_color(theme.danger).child(w)))
            .when(!open, |el| {
                el.children(f.said.clone().map(|s| div().text_size(px(metrics.caption)).text_color(theme.muted_foreground).child(s)))
            })
            .children(buttons)
            .when_some(f.tooltip.clone(), |el, t| el.tooltip(tip(t)));
        if !open {
            return card.into_any_element();
        }
        card.context_menu(move |menu, _, _| {
            let (id, weak) = (pin_id.clone(), weak.clone());
            let word = if pinned { say("meta.unpin", &[]) } else { say("meta.pin", &[]) };
            menu.item(PopupMenuItem::new(word).on_click(move |_, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if let Some(c) = this.meta_core() {
                        c.borrow_mut().form_pin(&id, !pinned);
                        c.borrow_mut().take_effects();
                    }
                    cx.notify();
                });
            }))
        })
        .into_any_element()
    }

    /// A scene's --do for Meta: type:TEXT (in the box), busy[:TEXT] (asked, Meta at work), reply:TEXT (Meta answered),
    /// form:NAME (a form brought up), act:GROUP (Meta made a group), send:TEXT (sent to Meta's session), meta-shell
    /// (Meta shell opened), shell-type:TEXT (it opened, TEXT in its box).
    pub(super) fn meta_scene_do(&mut self, what: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(core) = self.meta_core() else { return };
        let (name, value) = what.split_once(':').unwrap_or((what, ""));
        let idle = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            this.meta.busy = false;
            this.meta_shell_busy(false, window, cx);
        };
        match name {
            "meta-shell" => self.meta_shell_open(window, cx),
            "shell-type" => {
                self.meta_shell_open(window, cx);
                self.meta.input.update(cx, |i, cx| i.set_value(value.to_owned(), window, cx));
            }
            "type" => self.meta.input.update(cx, |i, cx| i.set_value(value.to_owned(), window, cx)),
            "busy" => {
                if !value.is_empty() {
                    core.borrow_mut().store.messages.push(json!({"role": "user", "text": value, "t": now()}));
                    core.borrow_mut().push_effect(Effect::Redraw);
                }
                self.meta.busy = true;
                self.meta_pump(window, cx);
                self.meta.busy = true;
                self.meta_shell_busy(true, window, cx);
            }
            "reply" => {
                core.borrow_mut().store.messages.push(json!({"role": "meta", "text": value, "t": now()}));
                core.borrow_mut().push_effect(Effect::Redraw);
                self.meta_pump(window, cx);
                idle(self, window, cx);
            }
            "form" => {
                forms::scene_form(&mut core.borrow_mut(), value, "Here's the form.");
                self.meta_pump(window, cx);
                idle(self, window, cx);
            }
            "act" => {
                {
                    let mut c = core.borrow_mut();
                    c.turn = Some(client_core::meta::core::Turn::default());
                    if let Err(e) = tools::handle(&mut c, "make_group", &json!({"name": value})) {
                        eprintln!("baude: scene act: {e}");
                    }
                    let turn = c.turn.take().unwrap_or_default();
                    c.store.messages.push(json!({"role": "meta", "text": format!("Made the group {value}."), "t": now(), "actions": turn.actions}));
                    c.push_effect(Effect::Redraw);
                }
                self.meta_pump(window, cx);
                idle(self, window, cx);
            }
            "send" => {
                self.meta.input.update(cx, |i, cx| i.set_value(value.to_owned(), window, cx));
                self.meta_submit(window, cx);
            }
            _ => {}
        }
        self.meta_pump(window, cx);
    }
}

fn markdown(id: &str, text: &str, dark: bool, window: &mut Window, cx: &mut App) -> AnyElement {
    super::view::markdown_view(SharedString::from(id.to_owned()), text, dark, window, cx).into_any_element()
}

/// Settings' boxed list, hollow and outlined (metalook's .meta-ui).
fn boxed(theme: &gpui_component::Theme, metrics: Metrics) -> gpui::Div {
    column().mt(px(2.)).border_1().border_color(theme.border).rounded(px(metrics.card)).overflow_hidden()
}

fn list_row(
    theme: &gpui_component::Theme,
    metrics: Metrics,
    id: (&'static str, usize),
    icon: Option<&str>,
    title: &str,
    subtitle: &str,
) -> gpui::Stateful<gpui::Div> {
    row()
        .id(id)
        .gap(px(12.))
        .px(px(12.))
        .py(px(7.))
        .hover(|s| s.bg(theme.foreground.opacity(0.04)))
        .children(icon.map(|i| svg().path(SharedString::from(icon_path(&i))).size(px(16.)).text_color(theme.foreground)))
        .child(
            column()
                .min_w_0()
                .child(div().truncate().child(title.to_owned()))
                .when(!subtitle.is_empty(), |el| {
                    el.child(div().truncate().text_size(px(metrics.caption)).text_color(theme.muted_foreground).child(subtitle.to_owned()))
                }),
        )
}

fn setting_row(theme: &gpui_component::Theme, metrics: Metrics, title: &str, subtitle: Option<&str>, control: AnyElement) -> gpui::Div {
    row()
        .gap(px(12.))
        .px(px(12.))
        .py(px(8.))
        .min_h(px(50.))
        .child(
            column()
                .flex_1()
                .min_w_0()
                .child(div().child(title.to_owned()))
                .children(subtitle.map(|s| div().text_size(px(metrics.caption)).text_color(theme.muted_foreground).child(s.to_owned()))),
        )
        .child(control)
}

/// A drop-down of choices (value, label), the one picked ticked; picked: on_pick(value).
fn choice_button(
    id: (&'static str, usize),
    label: &str,
    choices: Vec<(String, String)>,
    now: String,
    disabled: bool,
    on_pick: impl Fn(String, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let on_pick = Rc::new(on_pick);
    Button::new(id)
        .small()
        .outline()
        .label(label.to_owned())
        .dropdown_caret(true)
        .disabled(disabled)
        .dropdown_menu(move |mut menu, _, _| {
            for (value, label) in &choices {
                let (value, pick) = (value.clone(), on_pick.clone());
                menu = menu.item(PopupMenuItem::new(label.clone()).checked(*value == now).on_click(move |_, w, cx| pick(value.clone(), w, cx)));
            }
            menu
        })
}

/// An edit's hunks as the chat shows them: what it replaces on red, then what it puts in on green.
fn hunks(list: &[Hunk], dim: bool, package: &baude_theme::Theme, dark: bool, metrics: Metrics, theme: &gpui_component::Theme) -> AnyElement {
    column()
        .gap(px(6.))
        .mt(px(4.))
        .when(dim, |el| el.opacity(0.55))
        .children(list.iter().map(|h| {
            let mut b = column()
                .rounded(px(metrics.code))
                .bg(theme.foreground.opacity(0.06))
                .p(px(8.))
                .font_family(theme.mono_font_family.clone())
                .text_size(px(metrics.mono));
            if let Some(path) = &h.path {
                b = b.child(div().text_size(px(metrics.caption)).text_color(theme.muted_foreground).child(path.clone()));
            }
            for (text, how, sign) in [(&h.old, "removed", "-"), (&h.new, "added", "+")] {
                for line in text.lines() {
                    b = b.child(div().bg(diff(package, dark, how, 0.18)).child(format!("{sign} {line}")));
                }
            }
            b
        }))
        .into_any_element()
}

/// An icon's asset: Baude's own (baude-…) in baude/, the rest Adwaita's.
fn icon_path(name: &str) -> String {
    if name.starts_with("baude-") { format!("baude/{name}.svg") } else { format!("adwaita/{name}.svg") }
}
