//! A notebook of docs shown and edited as a Bot's Memory page shows a Bot's (botmemory.BotMemory), as its own entity,
//! for any notebook client_core::docs::DocsView shows: a Bot's (the side panel's Memory page) or the host's Shared
//! notebook (#596's Shared page, as shareddocs.SharedPage wraps BotMemory). Make one with
//! `cx.new(|cx| DocsPane::new(network, runtime, cx))`, render the entity where it goes, and call
//! `pane.update(cx, |p, cx| p.show(Some(DocsTarget { host, session }), cx))` (session: the Bot's id, or
//! client_core::docs::SHARED); refresh(cx) as its agent's turn ends; show_pages(true, cx) for its list of pages.
//!
//! Record's page editor as GPUI draws it: each line drawn as it reads (headings, lists, quotes, code, **bold**, links:
//! client_core::markdown_page's looks), the line the caret's on written in as it is, markup and all; an agent's
//! changes in the page's own lines (struck on red, put in on green, the green not to be written in), decided from the
//! grey review bar under it (Accept and Reject held to decide every one on the page). Its breadcrumb (each part a menu
//! of the pages under it) and its list of pages (sliding shut and open, dragged wider or narrower) on the panel's
//! colour; only the page on the dark inside.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use frontend_gpui::sidebar_tree as tree;
use frontend_gpui::page_lines::{self, PageHost, PageLines, Row};
use client_core::{
    copy::say,
    docs::{Ask, DocsTarget, DocsView},
    markdown_page::{self as page, LinkTo, short_page},
    network::Network,
    review::{Bar, Hold},
    side_panel::slide::Slide,
};
use gpui::{
    AnyElement, App, AppContext, Context, DragMoveEvent, FocusHandle, FontWeight, Hsla, InteractiveElement,
    IntoElement, ParentElement, Render, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Task, Window,
    anchored, deferred, div, point, prelude::FluentBuilder, px, relative,
};
use gpui_kit::{
    ActiveTheme, Disableable, Selectable, Sizable,
    button::{Button, ButtonVariants},
};

use super::view::{column, flat, icon, row};

/// The page's column, unless the text is full width.
const WIDTH: f32 = 820.;
/// The list of pages: as wide at first, and at least.
const PAGES_OPEN: f32 = 200.;
const PAGES_LEAST: f32 = 150.;
const SHUT: f32 = 24.;

struct PagesDrag;

struct Nothing;

impl Render for Nothing {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// A bookmark source's chat: link's session (client_core::record::bookmarks::Source::session).
fn chat_link(uri: &str) -> Option<String> {
    let source = client_core::record::bookmarks::Source { label: String::new(), link: Some(uri.trim().to_owned()) };
    source.session().map(str::to_owned)
}

/// What a pane asks of the window it's in.
pub enum DocsEvent {
    /// A chat: link followed (a bookmark's source): that chat opened, on whichever host has it.
    OpenChat(String),
}

impl gpui::EventEmitter<DocsEvent> for DocsPane {}

pub struct DocsPane {
    core: DocsView,
    network: Network,
    runtime: Arc<tokio::runtime::Runtime>,
    /// The page's lines, drawn row by row while an agent's changes are over it to accept or reject (page_lines).
    page: PageLines,
    /// The page written in, one box formatted as it's typed (page_editor, as Record's notes), while no changes wait.
    editor: Option<gpui::Entity<gpui_kit::input::InputState>>,
    _editor_sub: Option<gpui::Subscription>,
    /// The page's links to pages with nothing on them, drawn grey.
    empty: frontend_gpui::page_looks::EmptyLinks,
    /// The page's text changed other than by typing here: the box given it at the next draw (it wants the window).
    editor_stale: bool,
    pages_open: bool,
    pages_width: f32,
    slide: Option<Slide>,
    drag: Option<(f32, f32)>,
    hold: Option<(bool, Hold)>,
    hold_task: Option<Task<()>>,
    save_task: Option<Task<()>>,
    toast: Option<(String, Instant)>,
    menu: Option<String>,
    scroll: ScrollHandle,
    full_width: bool,
    /// The inside's glass over a theme's scene (its edge, how opaque), if the host page has one.
    pub glass: Option<(Hsla, f32)>,
    /// What the scenes ask of it (pages, pick:PAGE, crumb-menu:N), each done once its data's in.
    scene: Vec<String>,
    focus: FocusHandle,
}

impl DocsPane {
    /// Its text drawn at body (the chat's size at its zoom): drawn again when that's changed.
    pub fn set_body(&mut self, body: f32, cx: &mut Context<Self>) {
        if (self.page.body - body).abs() > 0.01 {
            self.page.body = body;
            cx.notify();
        }
    }

    /// A toast over the pane, gone 4 s on.
    fn say(&mut self, toast: String, cx: &mut Context<Self>) {
        self.toast = Some((toast, Instant::now()));
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            let _ = this.update(cx, |pane, cx| {
                if pane
                    .toast
                    .as_ref()
                    .is_some_and(|(_, at)| at.elapsed() >= Duration::from_secs(4))
                {
                    pane.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn new(
        network: Network,
        runtime: Arc<tokio::runtime::Runtime>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            core: DocsView::new(),
            network,
            runtime,
            // (its text at the chat's size, at its zoom: set_body)
            page: PageLines::new(15. * 1.05),
            editor: None,
            _editor_sub: None,
            empty: Default::default(),
            editor_stale: false,
            pages_open: false,
            pages_width: PAGES_OPEN,
            slide: None,
            drag: None,
            hold: None,
            hold_task: None,
            save_task: None,
            toast: None,
            menu: None,
            scroll: ScrollHandle::new(),
            full_width: true,
            glass: None,
            scene: Vec::new(),
            focus: cx.focus_handle(),
        }
    }

    /// The notebook shown (None: none), read from its host.
    pub fn show(&mut self, target: Option<DocsTarget>, cx: &mut Context<Self>) {
        if let Some(t) = &target {
            let alive = self
                .network
                .read(|app| client_core::side_panel::memory::alive(app, &t.host));
            self.core.set_alive(alive);
        }
        let asks = self.core.show(target);
        self.send(asks, cx);
        self.after(cx);
    }

    /// Read again, its host's reach looked at again (the page opened once more).
    pub fn recheck(&mut self, cx: &mut Context<Self>) {
        if let Some(host) = self.core.target().map(|t| t.host.clone()) {
            let alive = self.network.read(|app| client_core::side_panel::memory::alive(app, &host));
            self.core.set_alive(alive);
        }
        self.refresh(cx);
        cx.notify();
    }

    /// Read again (its agent's turn ended: it may have written in it).
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let asks = self.core.refresh();
        self.send(asks, cx);
    }

    /// The list of pages beside the page, or not.
    pub fn show_pages(&mut self, on: bool, cx: &mut Context<Self>) {
        if on == self.pages_open {
            return;
        }
        let now = Instant::now();
        let from = self.pages_drawn(now);
        self.pages_open = on;
        self.slide = Some(Slide::new(
            from as f64,
            if on { self.pages_width as f64 } else { 0. },
        ));
        cx.notify();
    }

    pub fn set_full_width(&mut self, full: bool) {
        self.full_width = full;
    }

    /// What the scenes ask of it.
    pub fn set_scene(&mut self, asks: &[String]) {
        self.scene = asks
            .iter()
            .filter(|a| {
                *a == "pages"
                    || *a == "host:gone"
                    || ["pick:", "crumb-menu:", "hold:"]
                        .iter()
                        .any(|p| a.starts_with(p))
            })
            .cloned()
            .collect();
    }

    /// What's written saved now (the window closing).
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        let asks = self.core.stop();
        self.send(asks, cx);
    }

    fn pages_drawn(&self, now: Instant) -> f32 {
        match &self.slide {
            Some(slide) => slide.at(now) as f32,
            None if self.pages_open => self.pages_width,
            None => 0.,
        }
    }

    fn send(&mut self, asks: Vec<Ask>, cx: &mut Context<Self>) {
        for ask in asks {
            let client = self.network.client(&ask.host);
            let request = ask.request;
            let token = ask.token;
            let task = self.runtime.spawn(async move {
                let Some(client) = client else {
                    return Err("the server isn't there".into());
                };
                request.send(&client).await
            });
            cx.spawn(async move |this, cx| {
                let reply = task.await.unwrap_or_else(|e| Err(e.to_string()));
                let _ = this.update(cx, |pane, cx| {
                    let asks = pane.core.took(token, reply, Instant::now());
                    pane.send(asks, cx);
                    pane.after(cx);
                });
            })
            .detach();
        }
    }

    /// Drawn again after the core changed: the page's lines afresh if it changed other than by typing, the save timer
    /// set, toasts said, the scenes' asks done.
    fn after(&mut self, cx: &mut Context<Self>) {
        if self.core.take_reload() {
            let kept = self.core.tracked().kept.clone();
            self.page.set_text(&kept);
            self.editor_stale = true;
        }
        if let Some(toast) = self.core.take_toasts().pop() {
            self.say(toast, cx);
        }
        self.arm(cx);
        if self.core.listed() && self.core.sensitive && !self.scene.is_empty() {
            let ask = self.scene.remove(0);
            if let Some(rest) = ask.strip_prefix("hold:") {
                // (hold:accept:0.5: Accept held halfway, once there are changes to decide)
                if self.core.bar().n == 0 {
                    self.scene.insert(0, ask);
                } else {
                    let (which, at) = rest.split_once(':').unwrap_or((rest, "0.5"));
                    self.hold = Some((which == "accept", Hold::frozen(at.parse().unwrap_or(0.5))));
                }
            } else if ask == "host:gone" {
                self.host_gone(cx);
            } else if ask == "pages" {
                self.show_pages(true, cx);
                self.after(cx);
            } else if let Some(page) = ask.strip_prefix("pick:") {
                self.pick(page.to_owned(), cx);
            } else if let Some(n) = ask.strip_prefix("crumb-menu:") {
                let n: usize = n.parse().unwrap_or(0);
                self.menu = self
                    .core
                    .crumbs()
                    .into_iter()
                    .filter(|(_, _, menu)| *menu)
                    .nth(n)
                    .map(|(here, ..)| here);
            }
        }
        cx.notify();
    }

    /// Its host put out of reach (the scenes' host:gone): deactivated through the network, so its link and client go,
    /// and read again, which fails; the page kept as it was last read, greyed under the line saying so. Activated
    /// again a moment later, so the sandbox's hosts file is left as it was (nothing re-reads it here till asked).
    fn host_gone(&mut self, cx: &mut Context<Self>) {
        let Some(host) = self.core.target().map(|t| t.host.clone()) else {
            return;
        };
        // (in the network's runtime: activating a host starts its connection there, as the shell starts the network)
        {
            let _inside = self.runtime.enter();
            self.network.deactivate(&host, true);
        }
        self.core.set_alive(false);
        self.refresh(cx);
        let (network, runtime) = (self.network.clone(), self.runtime.clone());
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1500))
                .await;
            let _inside = runtime.enter();
            network.deactivate(&host, false);
        })
        .detach();
    }

    fn arm(&mut self, cx: &mut Context<Self>) {
        let Some(due) = self.core.due() else {
            self.save_task = None;
            return;
        };
        let wait = due.saturating_duration_since(Instant::now()) + Duration::from_millis(5);
        self.save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |pane, cx| {
                let asks = pane.core.tick(Instant::now());
                pane.send(asks, cx);
                pane.after(cx);
            });
        }));
    }

    fn pick(&mut self, page: String, cx: &mut Context<Self>) {
        self.typed(cx);
        self.menu = None;
        let asks = self.core.pick(&page);
        self.send(asks, cx);
        self.after(cx);
    }

    /// What's written in the editing line taken into the page, and saved a moment after.
    fn typed(&mut self, cx: &mut Context<Self>) {
        page_lines::take_typed(self, cx);
    }

    fn follow(&mut self, to: LinkTo, cx: &mut Context<Self>) {
        let page = match &to {
            LinkTo::Page(name) => Some(self.core.page_named(name)),
            LinkTo::Uri(uri) => self.core.md_link(uri),
            LinkTo::Ref(_) => None,
        };
        if let Some(page) = page {
            return self.pick(page, cx);
        }
        match to {
            // (a bookmark's source, its chat (BaudeInternal#621): opened by the window the pane's in)
            LinkTo::Uri(uri) if chat_link(&uri).is_some() => {
                if let Some(session) = chat_link(&uri) {
                    cx.emit(DocsEvent::OpenChat(session));
                }
            }
            LinkTo::Uri(uri) if uri.contains("://") => cx.open_url(&uri),
            LinkTo::Uri(name) | LinkTo::Ref(name) | LinkTo::Page(name) => {
                self.toast = Some((format!("@{name}: not found"), Instant::now()));
            }
        }
        cx.notify();
    }

    fn decide(&mut self, accept: bool, all: bool, cx: &mut Context<Self>) {
        self.typed(cx);
        let asks = self.core.decide(accept, all, Instant::now());
        self.send(asks, cx);
        self.after(cx);
    }

    fn press(&mut self, accept: bool, cx: &mut Context<Self>) {
        let mut hold = Hold::default();
        hold.press();
        self.hold = Some((accept, hold));
        self.hold_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let done = this
                    .update(cx, |pane, cx| {
                        cx.notify();
                        let full = pane
                            .hold
                            .as_ref()
                            .and_then(|(_, h)| h.fill())
                            .is_some_and(|f| f >= 1.);
                        if full {
                            pane.hold = None;
                            pane.decide(accept, true, cx);
                        }
                        full || pane.hold.is_none()
                    })
                    .unwrap_or(true);
                if done {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn release(&mut self, accept: bool, cx: &mut Context<Self>) {
        if let Some((held, mut hold)) = self.hold.take()
            && held == accept
            && hold.release()
        {
            self.hold_task = None;
            self.decide(accept, false, cx);
        }
        cx.notify();
    }

    /// The rows of the page: what's accepted, by line, each change's passage struck (unless it only adds) and its
    /// green after it.
    fn rows(&self) -> Vec<Row> {
        let tracked = self.core.tracked();
        let current = self.core.current();
        let kept = &tracked.kept;
        let n_lines = self.page.lines.len();
        let mut struck = vec![false; n_lines];
        let mut lit = vec![false; n_lines];
        let mut after: Vec<Vec<Row>> = vec![Vec::new(); n_lines + 1];
        let line_of = |at: usize| kept[..at.min(kept.len())].matches('\n').count();
        for (i, p) in tracked.proposals.iter().enumerate() {
            let is_current = current == Some(i);
            let placed = tracked.placed(i);
            let (first, last) = match placed {
                Some(at) if !p.old.is_empty() => {
                    let end = at + p.old.trim_end_matches('\n').len();
                    (line_of(at), line_of(end))
                }
                _ => (n_lines, n_lines),
            };
            if placed.is_some() && !p.old.is_empty() {
                for n in first..=last.min(n_lines.saturating_sub(1)) {
                    if !p.adds() {
                        struck[n] = true;
                    }
                    lit[n] |= is_current && !p.adds();
                }
            }
            let green = if p.adds() { p.green() } else { p.new.as_str() };
            let green = green.strip_suffix('\n').unwrap_or(green);
            let looks = page::line_looks(green, &|name| {
                let p = self.core.page_named(name);
                self.core.has_file(&p)
            });
            let slot = if placed.is_some() && !p.old.is_empty() {
                (last + 1).min(n_lines)
            } else {
                n_lines
            };
            for (text, look) in green.split('\n').zip(looks) {
                after[slot].push(Row::Green {
                    text: text.to_owned(),
                    current: is_current,
                    kind: look.kind,
                    spans: look.spans,
                });
            }
        }
        let mut rows = Vec::new();
        for (n, slot) in after.iter_mut().enumerate() {
            rows.append(slot);
            if n < n_lines {
                rows.push(Row::Kept {
                    line: n,
                    struck: struck[n],
                    current: lit[n],
                });
            }
        }
        rows
    }

    fn page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        // (written in as one box while nothing waits to be decided and it may be written in; an agent's changes over
        // it, row by row, to accept or reject)
        let deciding = !self.core.tracked().proposals.is_empty();
        let lines = if !deciding && self.can_write() {
            let kept = self.core.tracked().kept.clone();
            *self.empty.borrow_mut() = kept
                .split('\n')
                .flat_map(page::links)
                .filter_map(|(_, to)| match to {
                    LinkTo::Page(name) if !self.core.has_file(&self.core.page_named(&name)) => Some(name),
                    _ => None,
                })
                .collect();
            let editor = match self.editor.clone() {
                Some(editor) => {
                    // (read again from its host: given to the box unless it's being typed in, so nothing typed since
                    // the last save is lost; given once it's left)
                    let typing = gpui::Focusable::focus_handle(editor.read(cx), cx).is_focused(window);
                    if self.editor_stale && !typing {
                        self.editor_stale = false;
                        frontend_gpui::page_editor::set_text(&editor, &kept, window, cx);
                    }
                    editor
                }
                None => {
                    let editor = frontend_gpui::page_editor::new_input(&kept, &self.scroll, self.empty.clone(), window, cx);
                    self._editor_sub = Some(frontend_gpui::page_editor::watch(&editor, window, cx, |this: &mut Self, _, text, cx| {
                        if text != this.core.tracked().kept {
                            this.page.set_text(&text);
                            this.core.typed(&text, Instant::now());
                            this.arm(cx);
                        }
                    }));
                    self.editor_stale = false;
                    self.editor = Some(editor.clone());
                    editor
                }
            };
            let me = cx.entity().downgrade();
            vec![frontend_gpui::page_editor::view("docs-text", &editor, self.page.body, move |to, _, cx| {
                let _ = me.update(cx, |this, cx| this.follow(to, cx));
            })]
        } else {
            self.editor_stale = true;
            let rows = self.rows();
            page_lines::rows_view(self, rows, window, cx)
        };
        let width = if self.full_width { 100_000. } else { WIDTH };
        div()
            .id("docs-page")
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(
                column()
                    .w_full()
                    .max_w(px(width))
                    .mx_auto()
                    .px(px(page_lines::MARGIN))
                    .pt(px(7.))
                    .pb(px(40.))
                    .text_color(theme.foreground)
                    .children(lines),
            )
            .into_any_element()
    }

    fn review_bar(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let mut bar: Bar = self.core.bar();
        if !bar.shown() {
            return None;
        }
        bar.holding = self
            .hold
            .as_ref()
            .and_then(|(accept, h)| h.fill().map(|f| (*accept, if f < 1. { f } else { 0. })));
        let text = bar.text();
        let compact = self.pages_open;
        let action = |accept: bool, this: &Self, cx: &mut Context<Self>| {
            let name = if accept { "accept" } else { "reject" };
            let fill = this
                .hold
                .as_ref()
                .filter(|(a, _)| *a == accept)
                .and_then(|(_, h)| h.fill())
                .unwrap_or(0.);
            div()
                .id(name)
                .relative()
                .rounded(px(6.))
                .overflow_hidden()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, _, _, cx| this.press(accept, cx)),
                )
                .on_mouse_up(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, _, _, cx| this.release(accept, cx)),
                )
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    if !over && this.hold.as_ref().is_some_and(|(a, _)| *a == accept) {
                        this.hold = None;
                        this.hold_task = None;
                        cx.notify();
                    }
                }))
                .tooltip(move |window, cx| {
                    gpui_kit::tooltip::Tooltip::new(say(
                        if accept {
                            "bot_memory.accept_visible"
                        } else {
                            "bot_memory.reject_visible"
                        },
                        &[],
                    ))
                    .build(window, cx)
                })
                // (rounded itself: a box's clip is square, so the round box over it didn't round its fill)
                .child(
                    div()
                        .h(px(26.))
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .rounded(px(6.))
                        .bg(theme.primary)
                        .text_color(theme.primary_foreground)
                        .child(say(
                            if accept {
                                "bot_memory.accept"
                            } else {
                                "bot_memory.reject"
                            },
                            &[],
                        )),
                )
                .child(
                    hold_fill(fill),
                )
        };
        let actions = row()
            .gap(px(4.))
            .child(action(true, self, cx))
            .child(action(false, self, cx));
        let step = bar.can_step();
        let arrow = |id: &'static str, path: &'static str, tip: String, delta: i32| {
            flat(id)
                .disabled(!step)
                .tooltip(tip)
                .child(icon(path).text_color(theme.foreground))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.core.step(delta);
                    cx.notify();
                }))
        };
        let top = row()
            .gap(px(2.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.5))
                    .child(text),
            )
            .child(arrow(
                "prev-change",
                "adwaita/go-up-symbolic.svg",
                say("bot_memory.previous_change", &[]),
                -1,
            ))
            .child(arrow(
                "next-change",
                "adwaita/go-down-symbolic.svg",
                say("bot_memory.next_change", &[]),
                1,
            ));
        let (top, under) = if compact {
            (top, Some(actions))
        } else {
            (top.child(actions), None)
        };
        Some(
            column()
                .gap(px(4.))
                .pl(px(12.))
                .pr(px(8.))
                .py(px(4.))
                .bg(theme.foreground.opacity(0.14))
                .when(!bar.enabled, |el| el.opacity(0.5))
                .child(top)
                .children(under)
                .into_any_element(),
        )
    }
}

/// A diff colour as Record draws a change: the light theme's, at alpha.
impl Render for DocsPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let now = Instant::now();
        if let Some(slide) = &self.slide {
            if slide.done(now) {
                self.slide = None;
            } else {
                window.request_animation_frame();
            }
        }
        let shown = self.core.target().is_some();
        // the bar: breadcrumb, Open in Record, the list's toggle
        let bar = (self.core.listed() && shown).then(|| {
            let crumbs = self.core.crumbs();
            let last = crumbs.len() - 1;
            let mut trail = row().flex_1().min_w_0().overflow_hidden();
            for (i, (here, label, menu)) in crumbs.into_iter().enumerate() {
                if i > 0 {
                    trail = trail.child(
                        div()
                            .text_color(theme.muted_foreground)
                            .px(px(2.))
                            .child("/"),
                    );
                }
                let text = div()
                    .when(i == last, |el| el.font_weight(FontWeight::BOLD))
                    .child(label);
                if !menu {
                    trail = trail.child(div().px(px(6.)).child(text));
                    continue;
                }
                let open = self.menu.as_deref() == Some(here.as_str());
                let entries: Vec<(String, bool)> = if open {
                    self.core
                        .under(&here)
                        .into_iter()
                        .map(|n| (n.clone(), self.core.has_file(n)))
                        .collect()
                } else {
                    Vec::new()
                };
                let key = here.clone();
                let mut crumb = div()
                    .id(SharedString::from(format!("crumb:{here}")))
                    .relative()
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|el| el.bg(theme.foreground.opacity(0.08)))
                    .when(open, |el| el.bg(theme.foreground.opacity(0.12)))
                    .child(text)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = if this.menu.as_deref() == Some(key.as_str()) {
                            None
                        } else {
                            Some(key.clone())
                        };
                        cx.notify();
                    }));
                if open {
                    let mut list = column()
                        .min_w(px(140.))
                        .p(px(6.))
                        .rounded(px(10.))
                        .bg(theme.popover)
                        .text_color(theme.popover_foreground)
                        .shadow_lg();
                    for (name, file) in entries {
                        let pick = name.clone();
                        list = list.child(
                            div()
                                .id(SharedString::from(format!("menu:{name}")))
                                .px(px(10.))
                                .py(px(6.))
                                .rounded(px(6.))
                                .cursor_pointer()
                                .hover(|el| el.bg(theme.foreground.opacity(0.08)))
                                .when(!file, |el| el.text_color(theme.muted_foreground))
                                .child(short_page(&name).to_owned())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.pick(pick.clone(), cx);
                                })),
                        );
                    }
                    crumb = crumb.child(deferred(
                        anchored()
                            .anchor(gpui::Anchor::TopLeft)
                            .offset(point(px(0.), px(30.)))
                            .child(list),
                    ));
                }
                trail = trail.child(crumb);
            }
            row()
                .gap(px(4.))
                .pl(px(8.))
                .pr(px(6.))
                .py(px(4.))
                .child(trail)
                .child(
                    flat("open-in-record")
                        .tooltip(say("bot_memory.open_in_record", &[]))
                        .child(
                            icon("adwaita/document-open-symbolic.svg").text_color(theme.foreground),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            let Some(t) = this.core.target().cloned() else {
                                return;
                            };
                            let notebook = format!("bot:{}", t.session);
                            super::app_dialogs::launch_record(
                                this,
                                client_core::record_launch::Open::Notebook {
                                    host: &t.host,
                                    notebook: &notebook,
                                },
                                cx,
                                Self::say,
                            );
                        })),
                )
                .child(
                    Button::new("all-docs")
                        .ghost()
                        .small()
                        .selected(self.pages_open)
                        .tooltip(say("bot_memory.all_docs", &[]))
                        .child(icon("adwaita/view-list-symbolic.svg").text_color(theme.foreground))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let on = !this.pages_open;
                            this.show_pages(on, cx);
                        })),
                )
        });
        // the list of pages
        let pages_w = self.pages_drawn(now);
        let pages = (pages_w > 0.5).then(|| {
            let shown_page = self.core.shown_page().to_owned();
            let names: Vec<String> = self.core.pages().to_vec();
            let mut list = column().w(px(self.pages_width.max(pages_w))).py(px(2.));
            let depths: Vec<_> = names.iter().map(|name| name.matches(':').count()).collect();
            for (i, name) in names.iter().enumerate() {
                let file = self.core.has_file(name);
                let mark = self.core.mark(name).map(str::to_owned);
                let picked = *name == shown_page;
                let guides = tree::Geometry::pages(&depths, i).segments(tree::ROW, theme.foreground.opacity(0.3));
                let mut label = div().truncate().child(short_page(name).to_owned());
                if !file {
                    label = label.text_color(theme.muted_foreground);
                }
                if let Some(kind) = &mark
                    && matches!(kind.as_str(), "added" | "edited" | "moved" | "removed")
                {
                    label = label.bg(page_lines::diff_bg(kind, 0.28));
                    if kind == "removed" {
                        label = label.line_through();
                    }
                }
                let pick = name.clone();
                list = list.child(tree::wrap(
                    tree::line(depths[i])
                        .id(SharedString::from(format!("page:{name}")))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .when(picked, |el| el.bg(theme.foreground.opacity(0.1)))
                        .hover(|el| el.bg(theme.foreground.opacity(0.06)))
                        .child(label.flex_1().min_w_0())
                        .on_click(cx.listener(move |this, _, _, cx| this.pick(pick.clone(), cx))).into_any_element(),
                    guides,
                ));
            }
            div()
                .w(px(pages_w))
                .flex_shrink_0()
                .h_full()
                .overflow_hidden()
                .child(
                    div()
                        .id("pages-list")
                        .h_full()
                        .overflow_y_scroll()
                        .child(list),
                )
        });
        // the inside: the offline line, the status page or the page, the review bar
        let mut inside = column()
            .flex_1()
            .min_w_0()
            .rounded(px(4.))
            .border_1()
            .overflow_hidden();
        inside = match self.glass {
            Some((edge, pane)) => inside.border_color(edge).bg(theme.list.opacity(pane)),
            None => inside.border_color(theme.border).bg(theme.list),
        };
        // (what couldn't be done, plainly; what the host said, raw, in its tooltip)
        if let Some((line, why)) = &self.core.offline {
            let why = why.clone();
            inside = inside.child(
                div()
                    .id("docs-offline")
                    .px(px(12.))
                    .py(px(8.))
                    .bg(theme.foreground.opacity(0.08))
                    .text_color(theme.foreground.opacity(0.75))
                    .child(line.clone())
                    .when_some(why, |el, why| el.tooltip(move |w, cx| gpui_kit::tooltip::Tooltip::new(why.clone()).build(w, cx))),
            );
        }
        let sensitive = self.core.sensitive;
        if let Some(status) = self.core.status.clone() {
            inside = inside.child(
                column()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(px(12.))
                    .text_color(theme.foreground)
                    .child(
                        icon("adwaita/document-edit-symbolic.svg")
                            .size(px(128.))
                            .text_color(theme.foreground.opacity(0.5)),
                    )
                    .child(
                        div()
                            .text_size(px(24.))
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .child(status.title),
                    )
                    .when(!status.text.is_empty(), |el| {
                        el.child(div().child(status.text))
                    }),
            );
        } else if shown {
            let page = self.page(window, cx);
            inside = inside.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .flex()
                    .when(!sensitive, |el| el.opacity(0.5))
                    .child(page),
            );
        }
        if let Some(bar) = self.review_bar(cx) {
            inside = inside.child(bar);
        }
        if let Some((toast, _)) = &self.toast {
            inside = inside.child(
                div().relative().child(
                    div()
                        .absolute()
                        .bottom(px(12.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px(px(16.))
                                .py(px(8.))
                                .rounded(px(18.))
                                .bg(gpui::hsla(0., 0., 0.18, 0.95))
                                .text_color(gpui::white())
                                .child(toast.clone()),
                        ),
                ),
            );
        }
        let rule = pages.is_some().then(|| {
            div()
                .id("pages-rule")
                .w(px(8.))
                .h_full()
                .cursor_col_resize()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, e: &gpui::MouseDownEvent, _, _| {
                        this.drag = Some((f32::from(e.position.x), this.pages_width));
                    }),
                )
                .on_drag(PagesDrag, |_, _, _, cx: &mut App| cx.new(|_| Nothing))
        });
        column()
            .id("docs-pane")
            .size_full()
            .track_focus(&self.focus)
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<PagesDrag>, _, cx| {
                let Some((x, from)) = this.drag else { return };
                let want = from + (f32::from(e.event.position.x) - x);
                if want < SHUT {
                    if this.pages_open {
                        this.drag = None;
                        this.show_pages(false, cx);
                    }
                } else {
                    this.pages_width = want.max(PAGES_LEAST);
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(|this, _: &PagesDrag, _, cx| {
                this.drag = None;
                cx.notify();
            }))
            .children(bar)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .children(pages)
                    .children(rule)
                    .child(inside),
            )
    }
}


pub(super) fn hold_fill(fill: f32) -> gpui::Div {
    div().absolute().top_0().left_0().bottom_0()
        .w(relative(fill)).rounded(px(6.)).bg(gpui::hsla(0., 0., 1., 0.32))
}

impl PageHost for DocsPane {
    fn page_lines(&self) -> &PageLines {
        &self.page
    }

    fn page_lines_mut(&mut self) -> &mut PageLines {
        &mut self.page
    }

    fn written(&self, name: &str) -> bool {
        self.core.has_file(&self.core.page_named(name))
    }

    fn can_write(&self) -> bool {
        self.core.sensitive && self.core.editable
    }

    /// Kept as the page's text, its save timer set (core.typed).
    fn lines_changed(&mut self, cx: &mut Context<Self>) {
        let kept = self.page.text();
        if kept != self.core.tracked().kept {
            self.core.typed(&kept, Instant::now());
            self.arm(cx);
        }
    }

    fn follow(&mut self, to: LinkTo, cx: &mut Context<Self>) {
        DocsPane::follow(self, to, cx);
    }
}
