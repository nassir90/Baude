//! A Markdown page written in a line at a time, every line drawn as it reads (Record's page editor, pre-Sayonara's
//! diaryeditor): headings, lists, quotes, code, **bold**, links (client_core::markdown_page's looks); the line being
//! written in a box in its words' place, its own mark (a bullet's -, a heading's #s) drawn, not typed. The side
//! panel's Memory and docs pages (shell::docs_pane) and Record's notes both write in their pages so: each keeps a
//! PageLines and says, as a PageHost, which pages exist, whether it may be written in, what it does as it's changed and
//! where a link goes.

use std::{cell::RefCell, collections::HashMap, ops::Range};

use client_core::markdown_page::{self as page, LineKind, LinkTo, Look};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, FontStyle, FontWeight, HighlightStyle, Hsla, InteractiveElement,
    InteractiveText, IntoElement, KeyDownEvent, ParentElement, SharedString, StatefulInteractiveElement,
    StrikethroughStyle, Styled, StyledText, Subscription, TextLayout, UnderlineStyle, Window, div,
    px, rgba,
};
use gpui_kit::{
    ActiveTheme,
    input::{Input, InputEvent, InputState},
};

pub const MARGIN: f32 = 22.;
const LIST_PAD: f32 = 6.;
/// A list level's indent (the page list's too).
pub const INDENT: f32 = 18.;
const MARKER_COL: f32 = 16.;
/// Each heading's (size against the text's, weight, space above, space below).
pub const HEADINGS: [(f32, FontWeight, f32, f32); 6] = [
    (1.4, FontWeight(800.), 20., 6.),
    (1.22, FontWeight::BOLD, 18., 6.),
    (1.1, FontWeight::SEMIBOLD, 16., 4.),
    (1., FontWeight::MEDIUM, 14., 4.),
    (0.9, FontWeight::MEDIUM, 12., 4.),
    (0.85, FontWeight::MEDIUM, 12., 4.),
];
const HEADING_INK: [f32; 6] = [1., 1., 0.82, 0.7, 0.7, 0.6];

/// What a page's owner says of it.
pub trait PageHost: Sized + 'static {
    fn page_lines(&self) -> &PageLines;
    fn page_lines_mut(&mut self) -> &mut PageLines;
    /// Whether a [[page]] by this name has been written (a link to one that hasn't is drawn grey).
    fn written(&self, name: &str) -> bool;
    /// Whether it may be written in now.
    fn can_write(&self) -> bool;
    /// Its lines changed (what's written taken in): kept, saved a moment after.
    fn lines_changed(&mut self, cx: &mut Context<Self>);
    /// A link in it clicked.
    fn follow(&mut self, to: LinkTo, cx: &mut Context<Self>);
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

/// A row of the page as drawn: one of its lines (struck: part of an agent's change's passage; current: the change
/// picked), or a change's green.
#[derive(Clone, Debug)]
pub enum Row {
    Kept { line: usize, struck: bool, current: bool },
    Green { text: String, current: bool, kind: LineKind, spans: Vec<(Range<usize>, Look)> },
}

/// A page's lines, the one written in, and how each was drawn last.
pub struct PageLines {
    /// What's accepted of the page, by line.
    pub lines: Vec<String>,
    editing: Option<Editing>,
    /// A line to start writing in at the next draw (it needs the window), and where in it.
    pub want_edit: Option<(usize, usize)>,
    /// Its text's size.
    pub body: f32,
    /// A link's just been clicked (the click on its line isn't also a click to write in it).
    pub link_clicked: bool,
    /// Each line as it was drawn last (its text's layout, and where each of its words is in the line as written): a
    /// click on it puts the caret where it was clicked, not at its end.
    drawn: RefCell<HashMap<usize, (TextLayout, Vec<(usize, usize)>, String)>>,
}

impl PageLines {
    pub fn new(body: f32) -> Self {
        Self { lines: Vec::new(), editing: None, want_edit: None, body, link_clicked: false, drawn: RefCell::default() }
    }

    /// The page's text as it's kept.
    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    /// A new text for it (another page, or this one as it's been saved elsewhere): written in nowhere.
    pub fn set_text(&mut self, text: &str) {
        self.lines = text.split('\n').map(str::to_owned).collect();
        self.editing = None;
        self.want_edit = None;
    }

    /// Which line's being written in.
    pub fn editing_line(&self) -> Option<usize> {
        self.editing.as_ref().map(|e| e.line)
    }

    /// Written in nowhere now (what was typed taken in first: take_typed).
    pub fn stop(&mut self) {
        self.editing = None;
    }

    /// Each row a line of the page, with no agent's changes over it.
    pub fn plain_rows(&self) -> Vec<Row> {
        (0..self.lines.len()).map(|line| Row::Kept { line, struck: false, current: false }).collect()
    }
}

/// What's written in the line being written in, taken into the page, and its owner told.
pub fn take_typed<T: PageHost>(this: &mut T, cx: &mut Context<T>) {
    let p = this.page_lines_mut();
    if let Some(editing) = &p.editing {
        // (one line of the page: a line break pasted in it is a space)
        let value = editing.input.read(cx).value().replace(['\n', '\r'], " ");
        if let Some(line) = p.lines.get_mut(editing.line) {
            *line = format!("{}{value}", editing.prefix);
        }
    }
    this.lines_changed(cx);
}

/// How much of a line is its own mark, drawn rather than written while it's written in (markdown_page's marker).
pub fn marker_of<T: PageHost>(this: &T, line: usize) -> usize {
    page::line_looks(&this.page_lines().text(), &|name| this.written(name)).get(line).map_or(0, |l| l.marker)
}

/// A line made the one written in, the caret at col (bytes).
pub fn edit<T: PageHost>(this: &mut T, line: usize, col: usize, window: &mut Window, cx: &mut Context<T>) {
    if !this.can_write() {
        return;
    }
    take_typed(this, cx);
    let line = line.min(this.page_lines().lines.len().saturating_sub(1));
    let whole = this.page_lines().lines.get(line).cloned().unwrap_or_default();
    let mark = marker_of(this, line).min(whole.len());
    let (prefix, text) = (whole[..mark].to_owned(), whole[mark..].to_owned());
    // (as many lines as the paragraph wraps to, wrapped as it was drawn: a long one written in place, not run out on
    // one line that scrolls; its **bold**, links and code drawn as they're typed, as the chat's box)
    let input = cx.new(|cx| InputState::new(window, cx).auto_grow(1, 400).styled(crate::markdown_style::styler()));
    input.update(cx, |state, cx| {
        state.set_value(text.clone(), window, cx);
        let col = col.saturating_sub(mark).min(text.len());
        let col = (0..=col).rev().find(|c| text.is_char_boundary(*c)).unwrap_or(0);
        let character = text[..col].chars().count() as u32;
        state.set_cursor_position(gpui_kit::input::Position { line: 0, character }, window, cx);
        state.focus(window, cx);
    });
    let subs = vec![cx.subscribe_in(&input, window, |this: &mut T, input, event: &InputEvent, window, cx| {
        if let InputEvent::Change = event {
            take_typed(this, cx);
            // (a mark typed or taken away at its start ("- ", "# ", "> "): the line drawn as it now reads, its mark out
            // of the box, the caret where it was)
            if let Some(e) = &this.page_lines().editing {
                let (line, had) = (e.line, e.prefix.len());
                if marker_of(this, line) != had {
                    let at = had + input.read(cx).cursor();
                    edit(this, line, at, window, cx);
                }
            }
        }
    })];
    this.page_lines_mut().editing = Some(Editing { line, prefix, input, _subs: subs });
    cx.notify();
}

/// The line written in split at the caret: what's after it a new line under, the caret at its start.
pub fn split_line<T: PageHost>(this: &mut T, window: &mut Window, cx: &mut Context<T>) {
    let Some(editing) = &this.page_lines().editing else { return };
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
    let boxed = !heading && ["[ ] ", "[x] ", "[X] "].iter().any(|b| value[after_number..].starts_with(b));
    let head = after_number + if boxed { 4 } else { 0 };
    let is_item = number.is_some() || !prefix.is_empty() && !heading;
    let empty_item = is_item && value[head..].trim().is_empty();
    // (Enter in the head (before the number or the box): split after it, the item kept whole)
    let at = at.max(head);
    let p = this.page_lines_mut();
    // (Enter on an empty item: the list ended there, the line plain, as a list's ended in a text box)
    if empty_item {
        p.lines[line] = String::new();
        p.editing = None;
        take_typed(this, cx);
        edit(this, line, 0, window, cx);
        return;
    }
    p.lines[line] = format!("{prefix}{}", value[..at].replace('\n', " "));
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
    p.lines.insert(line + 1, format!("{next}{}", value[at..].replace('\n', " ")));
    p.editing = None;
    take_typed(this, cx);
    edit(this, line + 1, start, window, cx);
}

/// Keys the line written in hands on: ↑ and ↓ to the line before or after, Backspace at its start joining it to the
/// one before (or making an item, heading or quote a plain line), Esc leaving it.
pub fn line_keys<T: PageHost>(this: &mut T, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<T>) -> bool {
    let Some(editing) = &this.page_lines().editing else {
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
            cx.defer_in(window, move |this: &mut T, window, cx| {
                if this.page_lines().editing.as_ref().is_none_or(|e| e.line != line) || input.read(cx).cursor() != at {
                    return;
                }
                // (as far into the next line's text as into this one's: its mark counted in)
                if up && line > 0 {
                    let mark = marker_of(this, line - 1);
                    edit(this, line - 1, at + mark, window, cx);
                } else if !up && line + 1 < this.page_lines().lines.len() {
                    let mark = marker_of(this, line + 1);
                    edit(this, line + 1, at + mark, window, cx);
                }
            });
            false
        }
        // (Backspace before the text of a heading, item or quote: it's a plain line, its text kept)
        "backspace" if at == 0 && !prefix.is_empty() => {
            let p = this.page_lines_mut();
            p.lines[line] = value;
            p.editing = None;
            take_typed(this, cx);
            edit(this, line, 0, window, cx);
            true
        }
        "backspace" if at == 0 && line > 0 => {
            let p = this.page_lines_mut();
            let before = p.lines[line - 1].len();
            p.lines[line - 1].push_str(&format!("{prefix}{value}"));
            p.lines.remove(line);
            p.editing = None;
            take_typed(this, cx);
            edit(this, line - 1, before, window, cx);
            true
        }
        "escape" => {
            take_typed(this, cx);
            this.page_lines_mut().editing = None;
            cx.notify();
            true
        }
        _ => false,
    }
}

/// Where in the line as written a click at pos on row's drawing lands (its words' place, markup counted back in).
fn line_at(p: &PageLines, row: usize, pos: gpui::Point<gpui::Pixels>) -> Option<usize> {
    let drawn = p.drawn.borrow();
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

/// One line of the page drawn as it reads (its markup off unless it's the caret's line; struck or green, an agent's
/// change's); writing: the box it's being written in, in its words' place.
#[allow(clippy::too_many_arguments)]
pub fn render_line<T: PageHost>(
    this: &T,
    index: usize,
    text: &str,
    kind: LineKind,
    spans: &[(Range<usize>, Look)],
    (struck, green, current): (bool, bool, bool),
    caret_line: bool,
    writing: Option<AnyElement>,
    cx: &mut Context<T>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let body = this.page_lines().body;
    let fg = theme.foreground;
    let grey = gpui::hsla(0., 0., 0.54, 1.);
    // (links in the accent's words, light or dark, the picked one's: diaryeditor's accent_text_rgba)
    let accent: Hsla = crate::theme::accent_text(cx);
    let quote = crate::theme::number_or("markdown.quote-opacity", 0.85, cx);
    let removed = diff_bg("removed", 0.16);
    let added = diff_bg("added", 0.22);
    // (markup off the caret's line, and what's never shown, left out; the rest styled)
    let mut shown = String::new();
    let mut map = Vec::with_capacity(text.len() + 1);
    let hide = |at: usize| {
        spans.iter().any(|(r, l)| r.contains(&at) && (matches!(l, Look::Hidden) || matches!(l, Look::Markup) && !caret_line))
    };
    for (i, ch) in text.char_indices() {
        map.push((i, shown.len()));
        if !hide(i) {
            shown.push(ch);
        }
    }
    map.push((text.len(), shown.len()));
    let to_shown = |at: usize| map.iter().find(|(i, _)| *i >= at).map_or(shown.len(), |(_, s)| *s);
    let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    let mut links: Vec<(Range<usize>, LinkTo)> = Vec::new();
    for (range, look) in spans {
        let r = to_shown(range.start)..to_shown(range.end);
        if r.is_empty() {
            continue;
        }
        let style = match look {
            Look::Bold => HighlightStyle { font_weight: Some(FontWeight::BOLD), ..Default::default() },
            Look::Italic => HighlightStyle { font_style: Some(FontStyle::Italic), ..Default::default() },
            Look::Strike => HighlightStyle {
                strikethrough: Some(StrikethroughStyle { thickness: px(1.), color: None }),
                ..Default::default()
            },
            Look::Highlight => HighlightStyle { background_color: Some(gpui::hsla(0.14, 0.92, 0.57, 0.35)), ..Default::default() },
            Look::Code => HighlightStyle { background_color: Some(gpui::hsla(0., 0., 0.5, 0.16)), ..Default::default() },
            Look::Link => HighlightStyle {
                color: Some(accent),
                underline: Some(UnderlineStyle { thickness: px(1.), ..Default::default() }),
                ..Default::default()
            },
            Look::NewLink => HighlightStyle {
                color: Some(grey),
                font_style: Some(FontStyle::Italic),
                underline: Some(UnderlineStyle { thickness: px(1.), ..Default::default() }),
                ..Default::default()
            },
            Look::Ref => HighlightStyle {
                color: Some(rgba(0x2f8f72ff).into()),
                font_weight: Some(FontWeight::SEMIBOLD),
                background_color: Some(rgba(0x4f8a7c24).into()),
                ..Default::default()
            },
            // (a list's number as its bullets are: bold, in the words' colour)
            Look::Number => HighlightStyle { font_weight: Some(FontWeight::BOLD), ..Default::default() },
            Look::Markup if caret_line => HighlightStyle { color: Some(grey), ..Default::default() },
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
        highlights.push((
            0..shown.len(),
            HighlightStyle {
                background_color: Some(if green { added } else { removed }),
                strikethrough: struck.then_some(StrikethroughStyle { thickness: px(1.), color: None }),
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
            .find(|(i, _)| *i >= spans.first().filter(|(_, l)| *l == Look::Markup).map_or(0, |(r, _)| r.end))
            .map_or(0, |(_, s)| *s);
        highlights.insert(0, (past..shown.len(), HighlightStyle { font_weight: Some(w), ..Default::default() }));
    }
    highlights.sort_by_key(|(r, _)| r.start);
    let highlights = merge_highlights(highlights);
    let styled = StyledText::new(SharedString::from(shown.clone())).with_highlights(highlights);
    // (where a click on it lands, in the line as written: line_at)
    this.page_lines().drawn.borrow_mut().insert(index, (styled.layout().clone(), map.clone(), shown.clone()));
    let ranges: Vec<Range<usize>> = links.iter().map(|(r, _)| r.clone()).collect();
    let link_to: Vec<LinkTo> = links.into_iter().map(|(_, t)| t).collect();
    let weak = cx.entity().downgrade();
    let text_el: AnyElement = match writing {
        // (the line written in: its box in its words' place, drawn as the line reads around it)
        Some(writing) => writing,
        None => InteractiveText::new(("line", index), styled)
            .on_click(ranges, move |i, _, cx| {
                if let Some(to) = link_to.get(i).cloned() {
                    let _ = weak.update(cx, |this: &mut T, cx| {
                        this.page_lines_mut().link_clicked = true;
                        this.follow(to, cx);
                    });
                }
            })
            .into_any_element(),
    };
    let mut el = div().w_full().pt(px(top)).text_size(px(size)).font_weight(weight).text_color(ink).min_h(px(size * 1.3));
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
                div()
                    .flex()
                    .flex_row()
                    .min_w_0()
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

/// The page's rows drawn (each line as it reads, the one written in its box; a click on a line writes in it there; a
/// heading's space under it), for its owner's column to hold, and the place under them a click on writes at its end.
pub fn rows_view<T: PageHost>(this: &mut T, rows: Vec<Row>, window: &mut Window, cx: &mut Context<T>) -> Vec<AnyElement> {
    // (the page's lines' height, as its drawn paragraphs have it: the one being written in drawn so too)
    let line_height = window.text_style().line_height;
    if let Some((line, col)) = this.page_lines_mut().want_edit.take() {
        edit(this, line, col, window, cx);
    }
    let kept_text = this.page_lines().text();
    let looks = page::line_looks(&kept_text, &|name| this.written(name));
    let editing = this.page_lines().editing.as_ref().map(|e| (e.line, e.input.clone()));
    // (the caret's line, its markup shown: the one written in; none while none is, so a page read is drawn whole)
    let caret_at = editing.as_ref().map(|(l, _)| *l);
    let body = this.page_lines().body;
    let mut out = Vec::new();
    let mut after_heading: Option<f32> = None;
    for (i, r) in rows.into_iter().enumerate() {
        let (el, kind) = match r {
            Row::Kept { line, struck, current } => {
                let look = looks
                    .get(line)
                    .cloned()
                    .unwrap_or(page::LineLook { kind: LineKind::Plain, spans: Vec::new(), marker: 0 });
                let text = this.page_lines().lines.get(line).cloned().unwrap_or_default();
                if let Some((at, input)) = &editing
                    && *at == line
                {
                    let size = match look.kind {
                        LineKind::Heading(n) => body * HEADINGS[n as usize - 1].0,
                        _ => body,
                    };
                    // (its lines as far apart as the page's drawn ones, in proportion to its words' size: the body's
                    // line height on a heading's bigger letters cut them off at the bottom)
                    let spacing = line_height.to_pixels(px(body).into(), window.rem_size()) * (size / body);
                    let writing =
                        Input::new(input).appearance(false).px_0().py_0().text_size(px(size)).line_height(spacing).h_auto().into_any_element();
                    // (drawn as the line reads: its bullet, its hang, a heading's size; only the box in its words' place)
                    let drawn = render_line(this, i, &text, look.kind, &look.spans, (struck, false, current), true, Some(writing), cx);
                    let el = div()
                        .id(("editing", line))
                        .capture_key_down(cx.listener(|this: &mut T, e: &KeyDownEvent, window, cx| {
                            if line_keys(this, e, window, cx) {
                                cx.stop_propagation();
                            }
                        }))
                        // (Enter or Shift+Enter a new line of the page, its text after the caret taken with it: the
                        // box's own newline actions caught first)
                        .capture_action(cx.listener(|this: &mut T, _: &gpui_kit::input::Enter, window, cx| {
                            split_line(this, window, cx);
                            cx.stop_propagation();
                        }))
                        .capture_action(cx.listener(|this: &mut T, _: &gpui_kit::input::ShiftEnter, window, cx| {
                            split_line(this, window, cx);
                            cx.stop_propagation();
                        }))
                        .child(drawn)
                        .into_any_element();
                    (el, look.kind)
                } else {
                    let el = render_line(this, i, &text, look.kind, &look.spans, (struck, false, current), caret_at == Some(line), None, cx);
                    let len = text.len();
                    let el = div()
                        .id(("kept", line))
                        .cursor_text()
                        .on_click(cx.listener(move |this: &mut T, ev: &gpui::ClickEvent, _, cx| {
                            if std::mem::take(&mut this.page_lines_mut().link_clicked) {
                                return;
                            }
                            // (the caret where it was clicked, in the line as written: never at its end regardless)
                            let col = ev.mouse_position().and_then(|at| line_at(this.page_lines(), i, at)).unwrap_or(len);
                            this.page_lines_mut().want_edit = Some((line, col));
                            cx.notify();
                        }))
                        .child(el)
                        .into_any_element();
                    (el, look.kind)
                }
            }
            Row::Green { text, current, kind, spans } => {
                (render_line(this, i, &text, kind, &spans, (false, true, current), false, None, cx), kind)
            }
        };
        let pad = match (after_heading.take(), kind) {
            (Some(below), k) if !matches!(k, LineKind::Heading(_)) => below,
            _ => 0.,
        };
        if let LineKind::Heading(n) = kind {
            after_heading = Some(HEADINGS[n as usize - 1].3 * body / 11.);
        }
        out.push(div().pt(px(pad)).child(el).into_any_element());
    }
    let end = this.page_lines().lines.len().saturating_sub(1);
    let end_len = this.page_lines().lines.last().map_or(0, String::len);
    out.push(
        div()
            .id("page-end")
            .flex_1()
            .min_h(px(40.))
            .cursor_text()
            .on_click(cx.listener(move |this: &mut T, _, _, cx| {
                this.page_lines_mut().want_edit = Some((end, end_len));
                cx.notify();
            }))
            .into_any_element(),
    );
    out
}

/// A diff colour (client_core::review's one diff palette) at an alpha.
pub fn diff_bg(kind: &str, alpha: f32) -> Hsla {
    let [r, g, b] = client_core::review::diff_color(kind);
    let mut c: Hsla = rgba(u32::from_be_bytes([r, g, b, 0xff])).into();
    c.a = alpha;
    c
}

/// Overlapping highlights made runs that don't overlap, each the later's style over the earlier's.
fn merge_highlights(highlights: Vec<(Range<usize>, HighlightStyle)>) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut cuts: Vec<usize> = highlights.iter().flat_map(|(r, _)| [r.start, r.end]).collect();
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

/// The tree lines of a list of pages (a sub-page's name its parent's, a colon, then its own) at row i, drawn over the
/// row from its left edge: one down from each parent to its last child, then across to the child (Baude's tree line,
/// as Record's and a Bot's docs' page lists have them). start: where the first level's line is, in from the row's edge.
pub fn page_guides(names: &[String], i: usize, start: f32, color: Hsla) -> Vec<AnyElement> {
    let depth_of = |n: &String| n.matches(':').count();
    let depth = names.get(i).map_or(0, depth_of);
    // (whether a later row at this depth comes before the list climbs out of it: the line goes on past this row)
    let later_sibling = |d: usize| {
        names[i + 1..].iter().take_while(|n| depth_of(n) >= d).any(|n| depth_of(n) == d)
    };
    let mut guides = Vec::new();
    for d in 1..=depth {
        let x = start + (d - 1) as f32 * INDENT;
        let through = later_sibling(d);
        if d == depth {
            guides.push(
                div()
                    .absolute()
                    .left(px(x))
                    .top_0()
                    .when(through, |el| el.bottom_0())
                    .when(!through, |el| el.h(gpui::relative(0.5)))
                    .w(px(1.))
                    .bg(color)
                    .into_any_element(),
            );
            guides.push(
                div()
                    .absolute()
                    .left(px(x + 1.))
                    .top(gpui::relative(0.5))
                    .w(px(INDENT - 9.))
                    .h(px(1.))
                    .bg(color)
                    .into_any_element(),
            );
        } else if through {
            guides.push(div().absolute().left(px(x)).top_0().bottom_0().w(px(1.)).bg(color).into_any_element());
        }
    }
    guides
}
