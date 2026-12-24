//! A file's code, read-only (codeview.CodeView, P224-2): its lines numbered, coloured as its language is (off the
//! thread that draws), selectable and copied as the chat's code is (gpui-kit's shared selection), a marked line and a
//! shaded range of lines (the class around it), long lines scrolled sideways or wrapped (code_wrap), Find over it
//! (FindInText: Ctrl/⌘+F, every match shaded and the current one more, "3 of 12", Enter and Shift+Enter, Esc), and its
//! own text size, the same in every code view and apart from the chat's (code_zoom: Ctrl/⌘ + − 0, Ctrl+scroll).
//! Its host (Baude's tab beside the chat, Record's) keeps the settings: Wrap and Zoom are said to it (CodeEvent).

use std::ops::Range;
use std::rc::Rc;

use client_core::code_view::{Doc, Find, ZOOM_STEP, zoom_clamped};
use client_core::copy::say;
use gpui::{
    App, AppContext as _, Context, StatefulInteractiveElement as _, Entity, EventEmitter, FocusHandle, Focusable, HighlightStyle, Hsla, InteractiveElement as _, IntoElement,
    KeyDownEvent, ListAlignment, ListHorizontalSizingBehavior, ListState, ParentElement, Render, ScrollStrategy,
    ScrollEvent, SharedString, Styled, UniformListScrollHandle, Window, div, list,
    prelude::FluentBuilder as _, px, uniform_list,
};
use gpui_kit::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
};

/// What the code view says to its host.
pub enum CodeEvent {
    /// Wrap turned on or off (kept as code_wrap, shared with the chat's code blocks).
    Wrap(bool),
    /// The code's text size now (kept as code_zoom, every code view sized to it).
    Zoom(f64),
}

/// What a code tab's bar does in its window.
pub struct PageActions<H: 'static> {
    /// Wrap turned on or off: kept, and every code tab's with it.
    pub wrap: fn(&mut H, bool, &mut Context<H>),
    /// The file shown in the Files page.
    pub reveal: fn(&mut H, &str, &mut Context<H>),
    /// The person's own editor, as the window's settings have it.
    pub editor: fn(&H) -> Option<String>,
}

/// A code tab's page (codeview.CodePage), Baude's and Record's: its bar (the folder it's in; Find, Wrap, Show in Files,
/// Open in your editor) over its code.
pub fn page<H: 'static>(path: String, view: Entity<CodeView>, home: Option<&str>, actions: PageActions<H>, cx: &mut Context<H>) -> gpui::Stateful<gpui::Div> {
    use crate::ui::bar_button;
    let theme = cx.theme().clone();
    let folder = std::path::Path::new(&path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let folder = client_core::desktop::pretty_path(&folder, home);
    let wrapped = view.read(cx).wrap;
    let PageActions { wrap, reveal, editor } = actions;
    let (find_v, edit_v, edit_path) = (view.clone(), view.clone(), path.clone());
    // (on the window bars' grey, a rule under it, as codeview's code-bar (P137-1))
    let bar = div()
        .flex()
        .items_center()
        .gap(px(2.))
        .px(px(10.))
        .py(px(4.))
        .bg(theme.background)
        .border_b_1()
        .border_color(theme.border)
        .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(theme.muted_foreground).child(folder))
        .child(bar_button("code-find", "adwaita/system-search-symbolic.svg", say("code_view.find_tip", &[]), &theme).on_click(move |_, window, cx| {
            find_v.update(cx, |v, cx| v.open_find(window, cx));
        }))
        .child(
            bar_button("code-wrap", "baude/baude-wrap-symbolic.svg", say("code_view.wrap", &[]), &theme)
                .when(wrapped, |el| el.bg(theme.foreground.opacity(0.12)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    wrap(this, !wrapped, cx);
                    cx.notify();
                })),
        )
        .child(bar_button("code-files", "adwaita/folder-symbolic.svg", say("code_view.show_in_files", &[]), &theme).on_click(cx.listener(move |this, _, _, cx| {
            reveal(this, &path, cx);
        })))
        .child(bar_button("code-editor", "adwaita/document-edit-symbolic.svg", say("code_view.open_in_editor", &[]), &theme).on_click(cx.listener(move |this, _, _, cx| {
            let line = edit_v.read(cx).marked_line().and_then(|l| u32::try_from(l).ok());
            crate::markdown_file::open_in_editor(editor(this).as_deref(), &edit_path, line, cx);
        })));
    div().id("code-page").flex().flex_col().child(bar).child(div().flex_1().min_h_0().child(view))
}

pub struct CodeView {
    doc: Option<Rc<Doc>>,
    /// Each line's coloured pieces, once they've been worked out (for the theme's light or dark).
    colours: Rc<Vec<Vec<(Range<usize>, [u8; 3])>>>,
    /// (the load they're for, light or dark): worked out again for another.
    colours_for: Option<(u64, bool)>,
    load: u64,
    /// The marked line (0-based) and the shaded lines.
    marked: Option<usize>,
    shade: Option<Range<usize>>,
    find: Rc<Find>,
    finding: bool,
    find_input: Entity<InputState>,
    wrap: bool,
    zoom: f64,
    /// Ctrl+scroll not yet a whole step, and when it came (CodeView.zoom_scroll).
    scrolled: (f32, std::time::Instant),
    rows: UniformListScrollHandle,
    /// The first line drawn, as the rows were last drawn (where Find starts looking).
    top: Rc<std::cell::Cell<Option<usize>>>,
    wrapped: ListState,
    measured_size: Option<f32>,
    focus: FocusHandle,
    /// A Python file's: the classes and functions around the marked line, and its class (code_context; Python's
    /// CodePage crumbs and class expander), and whether that's open.
    context: (Vec<client_core::code_context::Crumb>, Option<client_core::code_context::Class>),
    class_open: bool,
    /// A Python file's tree, read once as it's loaded (each line marked after asks it: no reading it again).
    python: Option<Rc<client_core::code_context::PythonFile>>,
}

impl EventEmitter<CodeEvent> for CodeView {}

impl Focusable for CodeView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl CodeView {
    /// One wrapping or not, at a text size (the settings' code_wrap and code_zoom).
    pub fn new(wrap: bool, zoom: f64, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let find_input = cx.new(|cx| InputState::new(window, cx).placeholder(say("code_view.find", &[])));
        cx.subscribe_in(&find_input, window, |this, input, event, window, cx| match event {
            InputEvent::Change => {
                let q = input.read(cx).value().to_string();
                this.search(&q, true);
                cx.notify();
            }
            InputEvent::PressEnter { .. } => {
                this.step(if window.modifiers().shift { -1 } else { 1 }, cx);
                cx.notify();
            }
            _ => {}
        })
        .detach();
        Self {
            doc: None,
            colours: Rc::default(),
            colours_for: None,
            load: 0,
            marked: None,
            shade: None,
            find: Rc::default(),
            finding: false,
            find_input,
            wrap,
            zoom: zoom_clamped(zoom),
            scrolled: (0., std::time::Instant::now()),
            rows: UniformListScrollHandle::new(),
            top: Rc::default(),
            measured_size: None,
            wrapped: ListState::new(0, ListAlignment::Top, px(800.)),
            focus: cx.focus_handle(),
            context: (Vec::new(), None),
            class_open: true,
            python: None,
        }
    }

    /// Show text (path picks its colours), line (1-based) marked and a third of the way down, the lines of shade
    /// (1-based, inclusive) shaded; Find, if it's open, finds the same in it.
    pub fn load(&mut self, path: &str, text: &str, line: Option<usize>, shade: Option<(usize, usize)>, cx: &mut Context<Self>) {
        let doc = Rc::new(Doc::new(path, text));
        self.load += 1;
        self.colours = Rc::new(vec![Vec::new(); doc.line_count()]);
        self.colours_for = None;
        self.wrapped.reset(doc.line_count());
        self.top.set(None);
        self.python = client_core::code_context::is_python(path)
            .then(|| client_core::code_context::PythonFile::parse(&doc.text).map(Rc::new))
            .flatten();
        self.doc = Some(doc);
        if self.finding {
            let q = self.find.query.clone();
            self.search(&q, false);
        }
        if line.is_none() {
            self.rows.scroll_to_item(0, ScrollStrategy::Top);
            self.wrapped.scroll_to(gpui::ListOffset { item_ix: 0, offset_in_item: px(0.) });
        }
        self.mark(line, shade, cx);
    }

    /// The file shown, if any.
    pub fn path(&self) -> Option<&str> {
        self.doc.as_deref().map(|d| d.path.as_str())
    }

    /// The marked line (1-based).
    pub fn marked_line(&self) -> Option<usize> {
        self.marked.map(|l| l + 1)
    }

    /// Mark line (1-based) and shade the lines of shade (1-based, inclusive), the line scrolled into view. A Python
    /// file's: where the line is (its crumbs, its class), the class's lines shaded unless shade's given.
    pub fn mark(&mut self, line: Option<usize>, shade: Option<(usize, usize)>, cx: &mut Context<Self>) {
        self.context = match (&self.doc, &self.python, line) {
            (Some(doc), Some(file), Some(l)) => file.context(&doc.text, l),
            _ => (Vec::new(), None),
        };
        let shade = shade.or_else(|| self.context.1.as_ref().filter(|c| !c.related).map(|c| (c.start, c.end)));
        self.marked = line.filter(|l| *l > 0).map(|l| l - 1);
        self.shade = shade.map(|(a, z)| a.saturating_sub(1)..z);
        if let Some(l) = self.marked {
            self.show_line(l);
        }
        cx.notify();
    }

    fn show_line(&mut self, line: usize) {
        if self.wrap {
            // (a third of the way down, as near as rows of unknown height let it be: a few lines above it at the top)
            self.wrapped.scroll_to(gpui::ListOffset { item_ix: line.saturating_sub(8), offset_in_item: px(0.) });
        } else {
            self.rows.scroll_to_item(line, ScrollStrategy::Center);
        }
    }

    pub fn set_wrap(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.wrap != on {
            self.wrap = on;
            self.top.set(None);
            if let Some(doc) = &self.doc {
                self.wrapped.reset(doc.line_count());
            }
            cx.notify();
        }
    }

    /// The code's text size (another code view's changed it, or the settings have).
    pub fn set_zoom(&mut self, zoom: f64, cx: &mut Context<Self>) {
        let zoom = zoom_clamped(zoom);
        if self.zoom != zoom {
            self.zoom = zoom;
            if let Some(doc) = &self.doc {
                self.wrapped.reset(doc.line_count());
            }
            cx.notify();
        }
    }

    fn zoom_to(&mut self, zoom: f64, cx: &mut Context<Self>) {
        let zoom = zoom_clamped(zoom);
        if zoom != self.zoom {
            self.set_zoom(zoom, cx);
            cx.emit(CodeEvent::Zoom(zoom));
        }
    }

    /// Find opened (Ctrl/⌘+F, the bar's button): its box focused, what's in it found again.
    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finding = true;
        let q = self.find_input.read(cx).value().to_string();
        if !q.is_empty() && self.find.matches.is_empty() {
            self.search(&q, true);
        }
        self.find_input.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// Find opened with text in its box, found (a scene's, Find's from elsewhere).
    pub fn find_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.to_owned();
        self.find_input.update(cx, |s, cx| s.set_value(text, window, cx));
        let q = self.find_input.read(cx).value().to_string();
        self.search(&q, true);
        self.open_find(window, cx);
    }

    pub fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finding = false;
        self.find = Rc::default();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn finding(&self) -> bool {
        self.finding
    }

    fn search(&mut self, q: &str, scroll: bool) {
        let Some(doc) = self.doc.clone() else { return };
        // (the first at or after the top of what's shown)
        // (none drawn yet: from the marked line, where it'll be shown)
        let top = match self.top.get() {
            None => self.marked.unwrap_or(0),
            Some(_) if self.wrap => self.wrapped.logical_scroll_top().item_ix,
            Some(top) => top,
        };
        Rc::make_mut(&mut self.find).search(&doc, q, top);
        if scroll && let Some(l) = self.find.current_line() {
            self.show_line(l);
        }
    }

    fn step(&mut self, by: isize, cx: &App) {
        if self.find.matches.is_empty() {
            let q = self.find_input.read(cx).value().to_string();
            self.search(&q, true);
            return;
        }
        Rc::make_mut(&mut self.find).step(by);
        if let Some(l) = self.find.current_line() {
            self.show_line(l);
        }
    }

    fn on_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let cmd = if cfg!(target_os = "macos") { k.modifiers.platform } else { k.modifiers.control };
        match k.key.as_str() {
            "f" if cmd => self.open_find(window, cx),
            "g" if cmd => {
                self.step(if k.modifiers.shift { -1 } else { 1 }, cx);
                cx.notify();
            }
            "escape" if self.finding => self.close_find(window, cx),
            "=" | "+" if cmd => self.zoom_to(self.zoom + ZOOM_STEP, cx),
            "-" if cmd => self.zoom_to(self.zoom - ZOOM_STEP, cx),
            "0" if cmd => self.zoom_to(1.0, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Ctrl+scroll over the code: a wheel's notch a step, a touchpad's small deltas adding up to steps (50 px to one),
    /// from nothing again after a pause or on turning back (CodeView.zoom_scroll).
    fn on_wheel(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !(e.modifiers.control || e.modifiers.platform) {
            return;
        }
        let (dy, pixels) = match e.delta {
            gpui::ScrollDelta::Pixels(p) => (f32::from(p.y), true),
            gpui::ScrollDelta::Lines(l) => (l.y, false),
        };
        let (mut total, last) = self.scrolled;
        if last.elapsed().as_millis() > 400 || total * dy < 0. {
            total = 0.;
        }
        total += if pixels { dy / 50. } else { dy };
        let steps = total.trunc();
        self.scrolled = (total - steps, std::time::Instant::now());
        if steps != 0. {
            self.zoom_to(self.zoom + f64::from(steps) * ZOOM_STEP, cx);
        }
        cx.stop_propagation();
    }

    /// A Python file's crumbs (module › class A › def f, each a link to its line) and its class (Class: @deco Name(bases)
    /// lines a–b, its doc, its members to go to), as CodePage.show draws them; nothing for another file.
    fn context_view(&mut self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let (crumbs, class) = self.context.clone();
        if crumbs.is_empty() && class.is_none() {
            return None;
        }
        let theme = cx.theme().clone();
        let link = crate::theme::accent_text(cx);
        let marked = self.marked.map(|l| l + 1);
        let stem = self.doc.as_ref().and_then(|d| std::path::Path::new(&d.path).file_stem().map(|s| s.to_string_lossy().into_owned())).unwrap_or_default();
        let mut trail = div().flex().flex_wrap().items_center().gap(px(4.)).text_size(px(12.)).child(div().child(stem));
        for (n, c) in crumbs.iter().enumerate() {
            let line = c.line;
            trail = trail.child(div().text_color(theme.muted_foreground).child("›")).child(
                div()
                    .id(("code-crumb", n))
                    .text_color(link)
                    .cursor_pointer()
                    .hover(|s| s.underline())
                    .child(format!("{} {}", c.kind, c.name))
                    .on_click(cx.listener(move |this, _, _, cx| this.mark(Some(line), None, cx))),
            );
        }
        let mut col = div().flex().flex_col().gap(px(4.)).px(px(10.)).pt(px(6.)).pb(px(4.)).when(!crumbs.is_empty(), |el| el.child(trail));
        if let Some(cls) = class {
            let open = self.class_open;
            let what = say(if cls.related { "code_view.related_class" } else { "code_view.class_label" }, &[]);
            let deco: String = cls.decorators.iter().map(|d| format!("@{d}  ")).collect();
            let bases = if cls.bases.is_empty() { String::new() } else { format!("({})", cls.bases.join(", ")) };
            let lines = say("code_view.lines", &[("start", cls.start.into()), ("end", cls.end.into())]);
            let mono = theme.mono_font_family.clone();
            let head = div()
                .id("code-class")
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .cursor_pointer()
                .child(gpui_kit::Icon::empty().path(if open { "adwaita/pan-down-symbolic.svg" } else { "adwaita/pan-end-symbolic.svg" }).size(px(12.)))
                .child(format!("{what}:"))
                .child(
                    div()
                        .flex()
                        .font_family(mono)
                        .child(deco)
                        .child(div().font_weight(gpui::FontWeight::BOLD).child(cls.name.clone()))
                        .child(bases),
                )
                .child(div().text_color(theme.muted_foreground).child(lines))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.class_open = !this.class_open;
                    cx.notify();
                }));
            col = col.child(head);
            if open {
                if !cls.doc.is_empty() {
                    col = col.child(div().text_size(px(12.)).text_color(theme.muted_foreground).child(cls.doc.clone()));
                }
                let mut chips = div().flex().flex_wrap().gap(px(2.));
                let all = std::iter::once(client_core::code_context::Crumb { kind: "class", name: cls.name.clone(), line: cls.start.max(1) })
                    .chain(cls.members.iter().cloned());
                for (n, m) in all.enumerate() {
                    let current = Some(m.line) == marked || (m.kind == "def" && crumbs.iter().any(|c| c.line == m.line));
                    let line = m.line;
                    let tip = say("code_view.member_tip", &[("kind", m.kind.into()), ("name", m.name.as_str().into()), ("line", line.into())]);
                    chips = chips.child(
                        div()
                            .id(("code-member", n))
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(5.))
                            .text_size(px(12.))
                            .cursor_pointer()
                            .when(current, |el| el.bg(theme.foreground.opacity(0.12)))
                            .hover(|s| s.bg(theme.foreground.opacity(0.08)))
                            .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                            .child(m.name.clone())
                            .on_click(cx.listener(move |this, _, _, cx| this.mark(Some(line), None, cx))),
                    );
                }
                col = col.child(chips);
            }
        }
        Some(col.into_any_element())
    }

    /// The colours, worked out off the thread that draws for this load in light or dark.
    fn colour(&mut self, dark: bool, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.clone() else { return };
        if self.colours_for == Some((self.load, dark)) {
            return;
        }
        self.colours_for = Some((self.load, dark));
        let (load, doc) = (self.load, (*doc).clone());
        cx.spawn(async move |this, cx| {
            let colours = cx.background_executor().spawn(async move { doc.colours(dark) }).await;
            let _ = this.update(cx, |this, cx| {
                if this.colours_for == Some((load, dark)) {
                    this.colours = Rc::new(colours);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

/// A colour (rgb) as gpui's.
pub(crate) fn rgb(c: [u8; 3]) -> Hsla {
    gpui::Rgba { r: f32::from(c[0]) / 255., g: f32::from(c[1]) / 255., b: f32::from(c[2]) / 255., a: 1. }.into()
}

impl Render for CodeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let dark = theme.mode.is_dark();
        self.colour(dark, cx);
        let mono: SharedString = theme.mono_font_family.clone();
        let size = f32::from(gpui_kit::scaled_code_size(theme.mono_font_size)) * self.zoom as f32;
        if self.measured_size.replace(size).is_some_and(|old| old != size) {
            self.wrapped.remeasure();
        }
        let line_h = (size * 1.45).round();
        // (the marked line and the shaded range: codeview's paragraph backgrounds)
        let (marked_bg, shade_bg): (Hsla, Hsla) = if dark {
            (gpui::rgba(0xffd66633).into(), gpui::rgba(0x78a0ff14).into())
        } else {
            (gpui::rgba(0xffc80038).into(), gpui::rgba(0x3584e40f).into())
        };
        let found = crate::theme::token_or("found.match", gpui::hsla(0.13, 1., 0.5, 0.3), cx);
        let found_now = crate::theme::token_or("found.current", gpui::hsla(0.1, 1., 0.5, 0.7), cx);
        let count = self.doc.as_ref().map_or(0, |d| d.line_count());
        let gutter_w = (count.max(1).to_string().len().max(2) as f32) * size * 0.62 + 18.;
        let (doc, colours, find) = (self.doc.clone(), self.colours.clone(), self.find.clone());
        let (marked, shade, wrap) = (self.marked, self.shade.clone(), self.wrap);
        let (muted, fg) = (theme.muted_foreground, theme.foreground);
        let id_base = SharedString::from(format!("code:{}", self.path().unwrap_or_default()));
        let row = Rc::new(move |n: usize, window: &mut Window, cx: &mut App| {
            let Some(doc) = doc.as_ref() else { return div().into_any_element() };
            let text = doc.line(n);
            let mut highlights: Vec<(Range<usize>, HighlightStyle)> = colours
                .get(n)
                .map(|l| l.iter().map(|(r, c)| (r.clone(), HighlightStyle { color: Some(rgb(*c)), ..Default::default() })).collect())
                .unwrap_or_default();
            // (the matches over the colours: gpui wants highlights apart, so a match's colour cut out of what's under it)
            let mut hits: Vec<(Range<usize>, bool)> = find.on_line(n).collect();
            if !hits.is_empty() {
                hits.sort_by_key(|(r, _)| r.start);
                let mut apart = Vec::new();
                for (r, s) in highlights {
                    let mut from = r.start;
                    for (h, _) in hits.iter().filter(|(h, _)| h.start < r.end && h.end > r.start) {
                        if h.start > from {
                            apart.push((from..h.start, s));
                        }
                        from = from.max(h.end);
                    }
                    if from < r.end {
                        apart.push((from..r.end, s));
                    }
                }
                for (h, now) in &hits {
                    let color = colours.get(n).and_then(|l| l.iter().find(|(r, _)| r.start <= h.start && h.start < r.end)).map(|(_, c)| rgb(*c));
                    apart.push((h.clone(), HighlightStyle { color, background_color: Some(if *now { found_now } else { found }), ..Default::default() }));
                }
                apart.retain(|(r, _)| r.start < r.end);
                apart.sort_by_key(|(r, _)| r.start);
                highlights = apart;
            }
            let shown: SharedString = if text.is_empty() { " ".into() } else { text.to_owned().into() };
            let words = gpui_kit::text::SharedText::new(SharedString::from(format!("{id_base}:{n}")), shown, highlights, window, cx);
            let is_marked = marked == Some(n);
            div()
                .flex()
                .w_full()
                .min_h(px(line_h))
                .when(shade.as_ref().is_some_and(|s| s.contains(&n)), |el| el.bg(shade_bg))
                .when(is_marked, |el| el.bg(marked_bg))
                .child(
                    div()
                        .w(px(gutter_w))
                        .flex_shrink_0()
                        .pr(px(10.))
                        .text_right()
                        .text_color(if is_marked { fg } else { muted.opacity(0.7) })
                        .child((n + 1).to_string()),
                )
                .child(div().flex_1().min_w_0().pr(px(10.)).when(!wrap, |el| el.whitespace_nowrap()).child(words))
                .into_any_element()
        });
        let body = if wrap {
            let (row, top) = (row.clone(), self.top.clone());
            list(self.wrapped.clone(), move |n, window, cx| {
                top.set(Some(top.get().map_or(n, |t| t.min(n))));
                row(n, window, cx)
            })
            .size_full()
            .into_any_element()
        } else {
            let (row, top) = (row.clone(), self.top.clone());
            uniform_list(SharedString::from("code-rows"), count, move |range, window, cx| {
                top.set(Some(range.start));
                range.map(|n| row(n, window, cx)).collect()
            })
            .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
            .track_scroll(&self.rows)
            .size_full()
            .into_any_element()
        };
        let context = self.context_view(cx);
        let bar = self.finding.then(|| {
            let label = self.find.label();
            let flat = |id: &'static str, icon: &'static str, tip: String| {
                Button::new(id).ghost().small().icon(gpui_kit::Icon::empty().path(icon)).tooltip(tip)
            };
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .px(px(8.))
                .py(px(4.))
                .border_b_1()
                .border_color(theme.border)
                .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                    if e.keystroke.key == "escape" {
                        this.close_find(window, cx);
                        cx.stop_propagation();
                    }
                }))
                .child(div().flex_1().child(Input::new(&self.find_input).small()))
                .child(div().min_w(px(72.)).text_right().text_size(px(12.)).text_color(muted).child(label))
                .child(flat("code-find-prev", "adwaita/go-up-symbolic.svg", say("find.previous", &[])).on_click(cx.listener(|this, _, _, cx| {
                    this.step(-1, cx);
                    cx.notify();
                })))
                .child(flat("code-find-next", "adwaita/go-down-symbolic.svg", say("find.next", &[])).on_click(cx.listener(|this, _, _, cx| {
                    this.step(1, cx);
                    cx.notify();
                })))
                .child(flat("code-find-close", "adwaita/window-close-symbolic.svg", say("common.close", &[])).on_click(cx.listener(|this, _, window, cx| {
                    this.close_find(window, cx);
                })))
        });
        div()
            .id("code-view")
            .track_focus(&self.focus)
            .key_context("CodeView")
            .on_key_down(cx.listener(Self::on_key))
            // (clicked: its keys its own, ⌘F finding in it and ⌘+ sizing it)
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, window, cx| {
                if !this.focus.contains_focused(window, cx) {
                    window.focus(&this.focus, cx);
                }
            }))
            .on_scroll(cx.listener(Self::on_wheel))
            .size_full()
            .flex()
            .flex_col()
            // (no ground of its own: the place it's in (the chat's well, a tab's page) shows through)
            .children(context)
            .children(bar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .pt(px(6.))
                    .font_family(mono)
                    .text_size(px(size))
                    .line_height(px(line_h))
                    .child(body),
            )
    }
}
