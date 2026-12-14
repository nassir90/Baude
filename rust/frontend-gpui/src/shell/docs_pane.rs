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
    ops::Range,
    sync::Arc,
    time::{Duration, Instant},
};

use client_core::{
    copy::say,
    docs::{Ask, DocsTarget, DocsView},
    markdown_page::{self as page, LineKind, LinkTo, Look, short_page},
    network::Network,
    review::{Bar, Hold},
    side_panel::slide::Slide,
};
use gpui::{
    AnyElement, App, AppContext, Context, DragMoveEvent, Entity, FocusHandle, FontStyle,
    FontWeight, HighlightStyle, Hsla, InteractiveElement, InteractiveText, IntoElement,
    KeyDownEvent, ParentElement, Render, ScrollHandle, SharedString, StatefulInteractiveElement,
    StrikethroughStyle, Styled, StyledText, Subscription, Task, UnderlineStyle, Window, anchored,
    deferred, div, point, prelude::FluentBuilder, px, relative, rgba,
};
use gpui_kit::{
    ActiveTheme, Disableable, Selectable, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
};

use super::view::{column, flat, icon, row};

/// The page's column, unless the text is full width.
const WIDTH: f32 = 820.;
const MARGIN: f32 = 22.;
const LIST_PAD: f32 = 6.;
const INDENT: f32 = 18.;
const MARKER_COL: f32 = 16.;
const HEADINGS: [(f32, FontWeight, f32, f32); 6] = [
    (1.4, FontWeight(800.), 20., 6.),
    (1.22, FontWeight::BOLD, 18., 6.),
    (1.1, FontWeight::SEMIBOLD, 16., 4.),
    (1., FontWeight::MEDIUM, 14., 4.),
    (0.9, FontWeight::MEDIUM, 12., 4.),
    (0.85, FontWeight::MEDIUM, 12., 4.),
];
const HEADING_INK: [f32; 6] = [1., 1., 0.82, 0.7, 0.7, 0.6];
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

/// The line being written in: its input, and what it's told.
struct Editing {
    line: usize,
    /// The line's own mark (a heading's #s, a bullet's -, a quote's >): kept as it was, drawn rather than written in
    /// the box (pre-Sayonara's page kept it unseen on the caret's line too), put back before what's typed.
    prefix: String,
    input: Entity<InputState>,
    _subs: Vec<Subscription>,
}

/// A row of the page as drawn: one of what's accepted (struck: part of a change's passage), or a change's green.
#[derive(Clone, Debug)]
enum Row {
    Kept {
        line: usize,
        struck: bool,
        current: bool,
    },
    Green {
        text: String,
        current: bool,
        kind: LineKind,
        spans: Vec<(Range<usize>, Look)>,
    },
}

pub struct DocsPane {
    core: DocsView,
    network: Network,
    runtime: Arc<tokio::runtime::Runtime>,
    /// What's accepted of the page, by line.
    lines: Vec<String>,
    editing: Option<Editing>,
    /// A line to start writing in at the next draw (it needs the window), and where in it.
    want_edit: Option<(usize, usize)>,
    pages_open: bool,
    pages_width: f32,
    /// Its text's size: the chat's, at the chat's zoom (⌘ + − 0), as its window says (set_body).
    body: f32,
    slide: Option<Slide>,
    drag: Option<(f32, f32)>,
    hold: Option<(bool, Hold)>,
    hold_task: Option<Task<()>>,
    save_task: Option<Task<()>>,
    toast: Option<(String, Instant)>,
    menu: Option<String>,
    scroll: ScrollHandle,
    link_clicked: bool,
    /// Each line as it was drawn last (its text's layout, and where each of its words is in the line as written): a
    /// click on it puts the caret where it was clicked, not at its end.
    drawn: std::cell::RefCell<std::collections::HashMap<usize, (gpui::TextLayout, Vec<(usize, usize)>, String)>>,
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
        if (self.body - body).abs() > 0.01 {
            self.body = body;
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
            lines: Vec::new(),
            editing: None,
            want_edit: None,
            pages_open: false,
            pages_width: PAGES_OPEN,
            body: 15. * 1.05,
            drawn: Default::default(),
            slide: None,
            drag: None,
            hold: None,
            hold_task: None,
            save_task: None,
            toast: None,
            menu: None,
            scroll: ScrollHandle::new(),
            link_clicked: false,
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
            self.lines = self
                .core
                .tracked()
                .kept
                .split('\n')
                .map(str::to_owned)
                .collect();
            self.editing = None;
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
        if let Some(editing) = &self.editing {
            // (one line of the page: a line break pasted in it is a space)
            let value = editing.input.read(cx).value().replace(['\n', '\r'], " ");
            if let Some(line) = self.lines.get_mut(editing.line) {
                *line = format!("{}{value}", editing.prefix);
            }
        }
        let kept = self.lines.join("\n");
        if kept != self.core.tracked().kept {
            self.core.typed(&kept, Instant::now());
            self.arm(cx);
        }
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
            LinkTo::Uri(uri) if uri.contains("://") => cx.open_url(&uri),
            LinkTo::Uri(name) | LinkTo::Ref(name) | LinkTo::Page(name) => {
                self.toast = Some((format!("@{name}: not found"), Instant::now()));
            }
        }
        cx.notify();
    }

    /// A line made the one written in, the caret at col (bytes).
    fn edit(&mut self, line: usize, col: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !(self.core.sensitive && self.core.editable) {
            return;
        }
        self.typed(cx);
        let line = line.min(self.lines.len().saturating_sub(1));
        let whole = self.lines.get(line).cloned().unwrap_or_default();
        let mark = self.marker_of(line).min(whole.len());
        let (prefix, text) = (whole[..mark].to_owned(), whole[mark..].to_owned());
        // (as many lines as the paragraph wraps to, wrapped as it was drawn: a long one written in place, not run out on
        // one line that scrolls; its **bold**, links and code drawn as they're typed, as the chat's box)
        let input = cx.new(|cx| InputState::new(window, cx).auto_grow(1, 400).styled(super::markdown_input::styler()));
        input.update(cx, |state, cx| {
            state.set_value(text.clone(), window, cx);
            let col = col.saturating_sub(mark).min(text.len());
            let col = (0..=col).rev().find(|c| text.is_char_boundary(*c)).unwrap_or(0);
            let character = text[..col].chars().count() as u32;
            state.set_cursor_position(
                gpui_kit::input::Position { line: 0, character },
                window,
                cx,
            );
            state.focus(window, cx);
        });
        let subs = vec![cx.subscribe_in(
            &input,
            window,
            |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.typed(cx);
                    // (a mark typed or taken away at its start ("- ", "# ", "> "): the line drawn as it now reads,
                    // its mark out of the box, the caret where it was)
                    if let Some(e) = &this.editing {
                        let (line, had) = (e.line, e.prefix.len());
                        let now = this.marker_of(line);
                        if now != had {
                            let at = had + input.read(cx).cursor();
                            this.edit(line, at, window, cx);
                        }
                    }
                }
                InputEvent::PressEnter { .. } => {
                    // (Enter's caught before the box's own (the editing row's capture): this is never reached)
                }
                _ => {}
            },
        )];
        self.editing = Some(Editing {
            line,
            prefix,
            input,
            _subs: subs,
        });
        cx.notify();
    }

    /// The line written in split at the caret: what's after it a new line under, the caret at its start.
    fn split_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editing) = &self.editing else { return };
        let (value, at) = {
            let s = editing.input.read(cx);
            (s.value().to_string(), s.cursor())
        };
        let (line, prefix) = (editing.line, editing.prefix.clone());
        let at = at.min(value.len());
        let heading = prefix.starts_with('#');
        // (a numbered item's number is in its text (its indent alone kept): the next item's the number after it)
        let number = (!heading).then(|| numbered(&value)).flatten();
        // (the item's head in its text: its number, then a task box; its words after)
        let after_number = number.map_or(0, |(_, _, rest)| rest);
        let boxed = !heading
            && ["[ ] ", "[x] ", "[X] "].iter().any(|b| value[after_number..].starts_with(b));
        let head = after_number + if boxed { 4 } else { 0 };
        let is_item = number.is_some() || !prefix.is_empty() && !heading;
        let empty_item = is_item && value[head..].trim().is_empty();
        // (Enter in the head (before the number or the box): split after it, the item kept whole)
        let at = at.max(head);
        // (Enter on an empty item: the list ended there, the line plain, as a list's ended in a text box)
        if empty_item {
            self.lines[line] = String::new();
            self.editing = None;
            self.typed(cx);
            self.edit(line, 0, window, cx);
            return;
        }
        self.lines[line] = format!("{prefix}{}", value[..at].replace('\n', " "));
        // (the next line an item of the same list (a box an empty box, a number the next), or the quote going on;
        // under a heading, plain)
        let mut next = if heading { String::new() } else { prefix };
        if let Some((n, delim, _)) = number {
            next.push_str(&format!("{}{delim} ", n + 1));
        }
        if boxed {
            next.push_str("[ ] ");
        }
        let start = next.len();
        self.lines.insert(line + 1, format!("{next}{}", value[at..].replace('\n', " ")));
        self.editing = None;
        self.typed(cx);
        self.edit(line + 1, start, window, cx);
    }

    /// How much of a line is its own mark, drawn rather than written while it's written in (markdown_page's marker).
    fn marker_of(&self, line: usize) -> usize {
        let core = &self.core;
        let written = |name: &str| core.has_file(&core.page_named(name));
        page::line_looks(&self.lines.join("\n"), &written).get(line).map_or(0, |l| l.marker)
    }

    /// Where in the line as written a click at pos on row's drawing lands (its words' place, markup counted back in).
    fn line_at(&self, row: usize, pos: gpui::Point<gpui::Pixels>) -> Option<usize> {
        let drawn = self.drawn.borrow();
        let (layout, map, shown_text) = drawn.get(&row)?;
        let shown = match layout.index_for_position(pos) {
            // (on a letter: before it, or after it past its middle)
            Ok(i) => {
                let next = shown_text.get(i..).and_then(|t| t.chars().next()).map_or(i, |c| i + c.len_utf8());
                match (layout.position_for_index(i), layout.position_for_index(next)) {
                    (Some(a), Some(b)) if b.y == a.y && pos.x > a.x + (b.x - a.x) / 2. => next,
                    _ => i,
                }
            }
            // (past a wrapped row's end: that row's end, not the next row's start)
            Err(i) => match layout.position_for_index(i) {
                Some(at) if at.y > pos.y && i > 0 => {
                    shown_text.get(..i).and_then(|t| t.char_indices().last()).map_or(i, |(b, _)| b)
                }
                _ => i,
            },
        };
        // (the first of the line's places drawn at or after it: a click just past a bold word lands before its hidden
        // closing ** rather than after it)
        map.iter().find(|(_, s)| *s >= shown).map(|(i, _)| *i)
    }

    /// Keys the line written in hands on: ↑ and ↓ to the line before or after, Backspace at its start joining it to
    /// the one before.
    fn line_keys(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(editing) = &self.editing else {
            return false;
        };
        let (line, prefix) = (editing.line, editing.prefix.clone());
        let (value, at) = {
            let s = editing.input.read(cx);
            (s.value().to_string(), s.cursor())
        };
        let plain = event.keystroke.modifiers == gpui::Modifiers::default() && !editing.input.read(cx).is_composing();
        match event.keystroke.key.as_str() {
            // (↑ ↓ move inside a wrapped paragraph first, as a text box's do; only once they can't (the caret on its first
            // or last row: it didn't move) on to the line before or after; with Shift (a selection) or an input method
            // composing, the box's own)
            "up" | "down" if plain => {
                let up = event.keystroke.key == "up";
                let input = editing.input.clone();
                cx.defer_in(window, move |this, window, cx| {
                    if this.editing.as_ref().is_none_or(|e| e.line != line) || input.read(cx).cursor() != at {
                        return;
                    }
                    // (as far into the next line's text as into this one's: its mark counted in)
                    if up && line > 0 {
                        let mark = this.marker_of(line - 1);
                        this.edit(line - 1, at + mark, window, cx);
                    } else if !up && line + 1 < this.lines.len() {
                        let mark = this.marker_of(line + 1);
                        this.edit(line + 1, at + mark, window, cx);
                    }
                });
                false
            }
            // (Backspace before the text of a heading, item or quote: it's a plain line, its text kept)
            "backspace" if at == 0 && !prefix.is_empty() => {
                self.lines[line] = value;
                self.editing = None;
                self.typed(cx);
                self.edit(line, 0, window, cx);
                true
            }
            "backspace" if at == 0 && line > 0 => {
                let before = self.lines[line - 1].len();
                self.lines[line - 1].push_str(&format!("{prefix}{value}"));
                self.lines.remove(line);
                self.editing = None;
                self.typed(cx);
                self.edit(line - 1, before, window, cx);
                true
            }
            "escape" => {
                self.typed(cx);
                self.editing = None;
                cx.notify();
                true
            }
            _ => false,
        }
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
        let mut struck = vec![false; self.lines.len()];
        let mut lit = vec![false; self.lines.len()];
        let mut after: Vec<Vec<Row>> = vec![Vec::new(); self.lines.len() + 1];
        let line_of = |at: usize| kept[..at.min(kept.len())].matches('\n').count();
        for (i, p) in tracked.proposals.iter().enumerate() {
            let is_current = current == Some(i);
            let placed = tracked.placed(i);
            let (first, last) = match placed {
                Some(at) if !p.old.is_empty() => {
                    let end = at + p.old.trim_end_matches('\n').len();
                    (line_of(at), line_of(end))
                }
                _ => (self.lines.len(), self.lines.len()),
            };
            if placed.is_some() && !p.old.is_empty() {
                for n in first..=last.min(self.lines.len().saturating_sub(1)) {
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
                (last + 1).min(self.lines.len())
            } else {
                self.lines.len()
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
            if n < self.lines.len() {
                rows.push(Row::Kept {
                    line: n,
                    struck: struck[n],
                    current: lit[n],
                });
            }
        }
        rows
    }

    fn render_line(
        &self,
        index: usize,
        text: &str,
        kind: LineKind,
        spans: &[(Range<usize>, Look)],
        (struck, green, current): (bool, bool, bool),
        caret_line: bool,
        writing: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let body = self.body;
        let fg = theme.foreground;
        let grey = gpui::hsla(0., 0., 0.54, 1.);
        // (links in the accent's words, light or dark, the picked one's: diaryeditor's accent_text_rgba)
        let accent: Hsla = frontend_gpui::theme::accent_text(cx);
        let quote = frontend_gpui::theme::number_or("markdown.quote-opacity", 0.85, cx);
        let removed = diff_bg("removed", 0.16);
        let added = diff_bg("added", 0.22);
        // (markup off the caret's line, and what's never shown, left out; the rest styled)
        let mut shown = String::new();
        let mut map = Vec::with_capacity(text.len() + 1);
        let caret = caret_line;
        let hide = |at: usize| {
            spans.iter().any(|(r, l)| {
                r.contains(&at)
                    && (matches!(l, Look::Hidden) || matches!(l, Look::Markup) && !caret)
            })
        };
        for (i, ch) in text.char_indices() {
            map.push((i, shown.len()));
            if !hide(i) {
                shown.push(ch);
            }
        }
        map.push((text.len(), shown.len()));
        let to_shown = |at: usize| {
            map.iter()
                .find(|(i, _)| *i >= at)
                .map_or(shown.len(), |(_, s)| *s)
        };
        let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
        let mut links: Vec<(Range<usize>, LinkTo)> = Vec::new();
        for (range, look) in spans {
            let r = to_shown(range.start)..to_shown(range.end);
            if r.is_empty() {
                continue;
            }
            let style = match look {
                Look::Bold => HighlightStyle {
                    font_weight: Some(FontWeight::BOLD),
                    ..Default::default()
                },
                Look::Italic => HighlightStyle {
                    font_style: Some(FontStyle::Italic),
                    ..Default::default()
                },
                Look::Strike => HighlightStyle {
                    strikethrough: Some(StrikethroughStyle {
                        thickness: px(1.),
                        color: None,
                    }),
                    ..Default::default()
                },
                Look::Highlight => HighlightStyle {
                    background_color: Some(gpui::hsla(0.14, 0.92, 0.57, 0.35)),
                    ..Default::default()
                },
                Look::Code => HighlightStyle {
                    background_color: Some(gpui::hsla(0., 0., 0.5, 0.16)),
                    ..Default::default()
                },
                Look::Link => HighlightStyle {
                    color: Some(accent),
                    underline: Some(UnderlineStyle {
                        thickness: px(1.),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                Look::NewLink => HighlightStyle {
                    color: Some(grey),
                    font_style: Some(FontStyle::Italic),
                    underline: Some(UnderlineStyle {
                        thickness: px(1.),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                Look::Ref => HighlightStyle {
                    color: Some(rgba(0x2f8f72ff).into()),
                    font_weight: Some(FontWeight::SEMIBOLD),
                    background_color: Some(rgba(0x4f8a7c24).into()),
                    ..Default::default()
                },
                // (a list's number as its bullets are: bold, in the words' colour)
                Look::Number => HighlightStyle {
                    font_weight: Some(FontWeight::BOLD),
                    ..Default::default()
                },
                Look::Markup if caret_line => HighlightStyle {
                    color: Some(grey),
                    ..Default::default()
                },
                Look::Markup | Look::Hidden => continue,
            };
            highlights.push((r, style));
        }
        for (range, to) in page::links(text) {
            let r = to_shown(range.start)..to_shown(range.end);
            if !r.is_empty() {
                links.push((r, to));
            }
        }
        if struck || green {
            let whole = 0..shown.len();
            highlights.push((
                whole,
                HighlightStyle {
                    background_color: Some(if green { added } else { removed }),
                    strikethrough: struck.then_some(StrikethroughStyle {
                        thickness: px(1.),
                        color: None,
                    }),
                    ..Default::default()
                },
            ));
        }
        let (mut size, mut weight, mut top, mut ink) = (body, FontWeight::NORMAL, 3., fg);
        if let LineKind::Heading(n) = kind {
            let (scale, w, above, _) = HEADINGS[n as usize - 1];
            size = body * scale;
            weight = w;
            top = above * body / 11.;
            ink = fg.opacity(HEADING_INK[n as usize - 1]);
            // (the heading's weight under the rest: its markup grey, at the text's weight)
            let past = map
                .iter()
                .find(|(i, _)| {
                    *i >= spans
                        .first()
                        .filter(|(_, l)| *l == Look::Markup)
                        .map_or(0, |(r, _)| r.end)
                })
                .map_or(0, |(_, s)| *s);
            highlights.insert(
                0,
                (
                    past..shown.len(),
                    HighlightStyle {
                        font_weight: Some(w),
                        ..Default::default()
                    },
                ),
            );
        }
        highlights.sort_by_key(|(r, _)| r.start);
        let highlights = merge_highlights(highlights);
        let styled = StyledText::new(SharedString::from(shown.clone())).with_highlights(highlights);
        // (where a click on it lands, in the line as written: line_at)
        self.drawn.borrow_mut().insert(index, (styled.layout().clone(), map.clone(), shown.clone()));
        let ranges: Vec<Range<usize>> = links.iter().map(|(r, _)| r.clone()).collect();
        let link_to: Vec<LinkTo> = links.into_iter().map(|(_, t)| t).collect();
        let weak = cx.entity().downgrade();
        let text_el: AnyElement = match writing {
            // (the line written in: its box in its words' place, drawn as the line reads around it)
            Some(writing) => writing,
            None => InteractiveText::new(("line", index), styled).on_click(ranges, move |i, _, cx| {
                if let Some(to) = link_to.get(i).cloned() {
                    let _ = weak.update(cx, |pane, cx| {
                        pane.link_clicked = true;
                        pane.follow(to, cx);
                    });
                }
            }).into_any_element(),
        };
        let mut el = div()
            .w_full()
            .pt(px(top))
            .text_size(px(size))
            .font_weight(weight)
            .text_color(ink)
            .min_h(px(size * 1.3));
        el = match kind {
            LineKind::Item { level, bullet } => {
                let start = LIST_PAD + INDENT * level as f32;
                let marker = if bullet {
                    div()
                        .w(px(MARKER_COL))
                        .flex()
                        .justify_end()
                        .font_weight(FontWeight::BOLD)
                        .text_color(fg.opacity(0.7))
                        .child(if level % 2 == 1 { "◦" } else { "•" })
                        .into_any_element()
                } else {
                    div().w(px(0.)).into_any_element()
                };
                el.child(
                    row()
                        .items_start()
                        .pl(px(start))
                        .gap(px(6.))
                        .child(marker)
                        .child(div().flex_1().min_w_0().child(text_el)),
                )
            }
            LineKind::Quote => el.child(
                div()
                    .flex()
                    .flex_row()
                    .child(div().w(px(3.)).bg(fg.opacity(0.25)))
                    .child(div().pl(px(10.)).text_color(fg.opacity(quote)).child(text_el)),
            ),
            LineKind::Code { .. } => el
                .font_family(theme.mono_font_family.clone())
                .text_size(px(size * 0.9))
                // (on the words' colour at .07, as Python's page editor drew a ``` block)
                .bg(fg.opacity(0.07))
                .px(px(12.))
                .child(text_el),
            LineKind::Rule if !shown.is_empty() || text.trim().is_empty() => el.child(text_el),
            LineKind::Rule => el.child(div().my(px(size * 0.6)).h(px(1.)).bg(fg.opacity(0.3))),
            _ => el.child(text_el),
        };
        if current {
            el = el.bg(theme.primary.opacity(0.1));
        }
        el.into_any_element()
    }

    fn page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // (the page's lines' height, as its drawn paragraphs have it: the one being written in drawn so too)
        let line_height = window.text_style().line_height;
        if let Some((line, col)) = self.want_edit.take() {
            self.edit(line, col, window, cx);
        }
        let theme = cx.theme().clone();
        let kept_text = self.lines.join("\n");
        let core = &self.core;
        let written = |name: &str| {
            let p = core.page_named(name);
            core.has_file(&p)
        };
        let looks = page::line_looks(&kept_text, &written);
        let editing = self.editing.as_ref().map(|e| (e.line, e.input.clone()));
        // (the caret's line, its markup shown: the one written in, else the first, where the caret starts)
        let caret_at = editing.as_ref().map_or(0, |(l, _)| *l);
        let rows = self.rows();
        let mut lines = Vec::new();
        let mut after_heading: Option<f32> = None;
        for (i, r) in rows.into_iter().enumerate() {
            let (el, kind) = match r {
                Row::Kept {
                    line,
                    struck,
                    current,
                } => {
                    let look = looks.get(line).cloned().unwrap_or(page::LineLook {
                        kind: LineKind::Plain,
                        spans: Vec::new(),
                        marker: 0,
                    });
                    if let Some((at, input)) = &editing
                        && *at == line
                    {
                        let size = match look.kind {
                            LineKind::Heading(n) => self.body * HEADINGS[n as usize - 1].0,
                            _ => self.body,
                        };
                        // (its lines as far apart as the page's drawn ones: the box's own 1.25rem, whatever the words'
                        // size, put a wrapped paragraph's lines over each other)
                        let writing = Input::new(input).appearance(false).text_size(px(size)).line_height(line_height).h_auto().into_any_element();
                        // (drawn as the line reads: its bullet, its hang, a heading's size; only the box in its words' place)
                        let drawn = self.render_line(i, &self.lines[line].clone(), look.kind, &look.spans, (struck, false, current), true, Some(writing), cx);
                        let el = div()
                            .id(("editing", line))
                            .capture_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                                if this.line_keys(e, window, cx) {
                                    cx.stop_propagation();
                                }
                            }))
                            // (Enter a new line of the page, its text after the caret taken with it, as before: the box's
                            // own Enter makes a line inside it, caught first)
                            .capture_action(cx.listener(|this, _: &gpui_kit::input::Enter, window, cx| {
                                this.split_line(window, cx);
                                cx.stop_propagation();
                            }))
                            .child(drawn)
                            .into_any_element();
                        (el, look.kind)
                    } else {
                        let el = self.render_line(
                            i,
                            &self.lines[line].clone(),
                            look.kind,
                            &look.spans,
                            (struck, false, current),
                            line == caret_at,
                            None,
                            cx,
                        );
                        let len = self.lines[line].len();
                        let el = div()
                            .id(("kept", line))
                            .cursor_text()
                            .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
                                if std::mem::take(&mut this.link_clicked) {
                                    return;
                                }
                                // (the caret where it was clicked, in the line as written: never at its end regardless)
                                let col = ev.mouse_position().and_then(|at| this.line_at(i, at)).unwrap_or(len);
                                this.want_edit = Some((line, col));
                                let _ = window;
                                cx.notify();
                            }))
                            .child(el)
                            .into_any_element();
                        (el, look.kind)
                    }
                }
                Row::Green {
                    text,
                    current,
                    kind,
                    spans,
                } => (
                    self.render_line(i, &text, kind, &spans, (false, true, current), false, None, cx),
                    kind,
                ),
            };
            let pad = match (after_heading.take(), kind) {
                (Some(below), k) if !matches!(k, LineKind::Heading(_)) => below,
                _ => 0.,
            };
            if let LineKind::Heading(n) = kind {
                after_heading = Some(HEADINGS[n as usize - 1].3 * self.body / 11.);
            }
            lines.push(div().pt(px(pad)).child(el));
        }
        let width = if self.full_width { 100_000. } else { WIDTH };
        let weak_end = self.lines.len().saturating_sub(1);
        let end_len = self.lines.last().map_or(0, String::len);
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
                    .px(px(MARGIN))
                    .pt(px(7.))
                    .pb(px(40.))
                    .text_color(theme.foreground)
                    .children(lines)
                    .child(
                        div()
                            .id("page-end")
                            .flex_1()
                            .min_h(px(40.))
                            .cursor_text()
                            .cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                                this.want_edit = Some((weak_end, end_len));
                                cx.notify();
                            })),
                    ),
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
fn diff_bg(kind: &str, alpha: f32) -> Hsla {
    let ([r, g, b], _) = diff_token(kind, None);
    let mut c: Hsla = rgba(u32::from_be_bytes([r, g, b, 0xff])).into();
    c.a = alpha;
    c
}

/// Overlapping highlights made runs that don't overlap, each the later's style over the earlier's.
fn merge_highlights(
    highlights: Vec<(Range<usize>, HighlightStyle)>,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut cuts: Vec<usize> = highlights
        .iter()
        .flat_map(|(r, _)| [r.start, r.end])
        .collect();
    cuts.sort();
    cuts.dedup();
    let mut out = Vec::new();
    for pair in cuts.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let mut style: Option<HighlightStyle> = None;
        for (r, s) in &highlights {
            if r.start <= a && b <= r.end {
                style = Some(match style {
                    Some(st) => st.highlight(*s),
                    None => *s,
                });
            }
        }
        if let Some(style) = style {
            out.push((a..b, style));
        }
    }
    out
}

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
            for (i, name) in names.iter().enumerate() {
                let depth = name.matches(':').count();
                let file = self.core.has_file(name);
                let mark = self.core.mark(name).map(str::to_owned);
                let picked = *name == shown_page;
                // (tree lines: one down from each parent to its last child, then across)
                let later_sibling = |d: usize| {
                    names[i + 1..]
                        .iter()
                        .take_while(|n| n.matches(':').count() >= d)
                        .any(|n| n.matches(':').count() == d)
                };
                let mut guides = Vec::new();
                for d in 1..=depth {
                    let x = 6. + (d - 1) as f32 * INDENT + 5.;
                    let last_here = d == depth;
                    let through = later_sibling(d);
                    if last_here {
                        guides.push(
                            div()
                                .absolute()
                                .left(px(x))
                                .top_0()
                                .when(through, |el| el.bottom_0())
                                .when(!through, |el| el.h(relative(0.5)))
                                .w(px(1.))
                                .bg(theme.foreground.opacity(0.3)),
                        );
                        guides.push(
                            div()
                                .absolute()
                                .left(px(x + 1.))
                                .top(relative(0.5))
                                .w(px(INDENT - 9.))
                                .h(px(1.))
                                .bg(theme.foreground.opacity(0.3)),
                        );
                    } else if through {
                        guides.push(
                            div()
                                .absolute()
                                .left(px(x))
                                .top_0()
                                .bottom_0()
                                .w(px(1.))
                                .bg(theme.foreground.opacity(0.3)),
                        );
                    }
                }
                let mut label = div().truncate().child(short_page(name).to_owned());
                if !file {
                    label = label.text_color(theme.muted_foreground);
                }
                if let Some(kind) = &mark
                    && matches!(kind.as_str(), "added" | "edited" | "moved" | "removed")
                {
                    label = label.bg(diff_bg(kind, 0.28));
                    if kind == "removed" {
                        label = label.line_through();
                    }
                }
                let pick = name.clone();
                list = list.child(
                    div()
                        .id(SharedString::from(format!("page:{name}")))
                        .relative()
                        .mx(px(6.))
                        .my(px(1.))
                        .h(px(26.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .pl(px(6. + depth as f32 * INDENT))
                        .pr(px(4.))
                        .cursor_pointer()
                        .when(picked, |el| el.bg(theme.foreground.opacity(0.1)))
                        .hover(|el| el.bg(theme.foreground.opacity(0.06)))
                        .children(guides)
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| this.pick(pick.clone(), cx))),
                );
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
        if let Some((line, _)) = &self.core.offline {
            inside = inside.child(
                div()
                    .px(px(12.))
                    .py(px(8.))
                    .bg(theme.foreground.opacity(0.08))
                    .text_color(theme.foreground.opacity(0.75))
                    .child(line.clone()),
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

/// A diff colour from the tokens (client_core::review's one diff palette) and the alpha a token gives, if it names one.
pub fn diff_token(kind: &str, alpha: Option<&str>) -> ([u8; 3], f32) {
    let a = alpha
        .and_then(|path| client_core::review::diff_number(path.trim_start_matches("diff.")))
        .unwrap_or(1.) as f32;
    (client_core::review::diff_color(kind), a)
}

pub(super) fn hold_fill(fill: f32) -> gpui::Div {
    div().absolute().top_0().left_0().bottom_0()
        .w(relative(fill)).rounded(px(6.)).bg(gpui::hsla(0., 0., 1., 0.32))
}

/// A numbered item's number at its text's start ("3. ", "12) "): the number, its . or ), and where its words start.
fn numbered(text: &str) -> Option<(u64, char, usize)> {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    // (nine digits at most, as CommonMark's ordered lists: a longer one isn't one)
    if digits > 9 {
        return None;
    }
    let delim = text[digits..].chars().next().filter(|c| *c == '.' || *c == ')')?;
    let spaces = text[digits + 1..].bytes().take_while(|b| *b == b' ').count();
    (digits > 0 && spaces > 0).then(|| (text[..digits].parse().ok(), delim, digits + 1 + spaces)).and_then(|(n, d, r)| Some((n?, d, r)))
}
