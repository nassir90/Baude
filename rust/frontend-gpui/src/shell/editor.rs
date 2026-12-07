//! The composer's text box for GPUI (composerview.ComposerView, ComposerMarkdown): a multi-line editor whose markdown
//! is drawn as it's typed, from client-core's `text::style` (headings at their sizes, **bold**, *italic*, `code`
//! shaded, fenced blocks on one rounded shade, quotes with their bar, a mark hidden off the caret's line), with the
//! caret, selection, IME, the clipboard and undo. Its keys' edits (Enter, Tab, Alt+↑↓, * ` / around a selection) are
//! client-core's too, applied here as one undo step each.

use std::ops::Range;

use client_core::composer::text::{self, Change, LineKind, Tag};
use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, Focusable, FontStyle, FontWeight, GlobalElementId, Hsla, KeyDownEvent,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, Style,
    TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, WrappedLine, div, fill, point, prelude::*, px,
    relative, size,
};

/// What the editor tells its owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditorEvent {
    /// The text changed by hand (typed, pasted, a key's edit), not put in by the app.
    Typed,
    /// The caret moved (the / and @ lists follow it).
    Moved,
    /// Text typed at a character offset, told before it goes in (a / or @ opening its list).
    Inserted(String, usize),
    /// Pasted content that isn't text (an image): its bytes and type.
    PastedImage(Vec<u8>, String),
}

impl gpui::EventEmitter<EditorEvent> for Editor {}

/// The editor's look: its colours and sizes, set by the window from the theme.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub text: Hsla,
    pub dim: Hsla,
    pub accent: Hsla,
    pub selection: Hsla,
    pub font: SharedString,
    pub mono: SharedString,
    pub size: Pixels,
    pub line: f32,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            text: gpui::black(),
            dim: gpui::black().opacity(0.5),
            accent: gpui::blue(),
            selection: gpui::blue().opacity(0.25),
            font: "Inter".into(),
            mono: "monospace".into(),
            size: px(14.),
            line: 1.4,
        }
    }
}

/// One source line as drawn: its text less the marks hidden, the map back, its shaped lines.
#[derive(Clone)]
struct Para {
    /// The line's bytes in the text (its break not included).
    src: Range<usize>,
    /// (shown text's start, the source byte it's from, its length) for each shown piece.
    map: Vec<(usize, usize, usize)>,
    shown_len: usize,
    lines: Option<WrappedLine>,
    top: Pixels,
    height: Pixels,
    line_height: Pixels,
    left: Pixels,
}

impl Para {
    fn to_shown(&self, src: usize) -> usize {
        for &(d, s, n) in &self.map {
            if src < s {
                return d;
            }
            if src <= s + n {
                return d + (src - s);
            }
        }
        self.shown_len
    }

    fn to_src(&self, shown: usize) -> usize {
        for &(d, s, n) in &self.map {
            if shown <= d + n {
                return s + shown.saturating_sub(d).min(n);
            }
        }
        self.src.end
    }
}

pub struct Editor {
    focus: FocusHandle,
    pub content: String,
    /// Bytes.
    selected: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    paras: Vec<Para>,
    bounds: Option<Bounds<Pixels>>,
    selecting: bool,
    caret_was: Option<usize>,
    /// What * ` / just formatted (chars): Left or Right leaves its marks.
    wrapped: Option<(usize, usize)>,
    undo: Vec<(String, Range<usize>)>,
    redo: Vec<(String, Range<usize>)>,
    pub look: Look,
    pub placeholder: SharedString,
    /// The room kept at the right for the buttons, and the text's margin.
    pub right: Pixels,
    pub pad: Pixels,
    /// The editor's most height before it scrolls, and how far it's scrolled.
    pub most: Pixels,
    scroll: Pixels,
    content_height: Pixels,
    /// Code blocks' and quotes' lines (for their shades and bars).
    code_blocks: Vec<(usize, usize)>,
    quotes: Vec<(usize, usize)>,
}

/// What a frame paints, copied out of the editor (painting needs the app's context to itself).
struct Drawn {
    paras: Vec<Para>,
    code_blocks: Vec<(usize, usize)>,
    quotes: Vec<(usize, usize)>,
    selected: Range<usize>,
    content_empty: bool,
    placeholder: SharedString,
    pad: Pixels,
    right: Pixels,
    caret: usize,
    caret_at: Option<Point<Pixels>>,
}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Editor {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            content: String::new(),
            selected: 0..0,
            reversed: false,
            marked: None,
            paras: Vec::new(),
            bounds: None,
            selecting: false,
            caret_was: None,
            wrapped: None,
            undo: Vec::new(),
            redo: Vec::new(),
            look: Look::default(),
            placeholder: SharedString::default(),
            right: px(70.),
            pad: px(10.),
            most: px(client_core::composer::MOST_HEIGHT as f32),
            scroll: px(0.),
            content_height: px(0.),
            code_blocks: Vec::new(),
            quotes: Vec::new(),
        }
    }

    pub fn caret_byte(&self) -> usize {
        if self.reversed { self.selected.start } else { self.selected.end }
    }

    /// The caret, in characters.
    pub fn caret(&self) -> usize {
        text::char_at(&self.content, self.caret_byte())
    }

    /// (anchor, caret) in characters.
    pub fn selection(&self) -> (usize, usize) {
        let anchor = if self.reversed { self.selected.end } else { self.selected.start };
        (text::char_at(&self.content, anchor), self.caret())
    }

    /// Text put in by the app (a draft, a send's emptying): not typed, no undo step; the caret where given (chars).
    pub fn put(&mut self, value: &str, caret: Option<(usize, usize)>, cx: &mut Context<Self>) {
        self.content = value.to_owned();
        let n = text::chars(value);
        let (a, b) = caret.unwrap_or((n, n));
        self.select_chars(a.min(n), b.min(n));
        // ("- " drawn as a bullet in what's put in too, as ComposerMarkdown does on any change)
        self.bullets();
        self.marked = None;
        self.undo.clear();
        self.redo.clear();
        cx.notify();
    }

    pub fn select_chars(&mut self, anchor: usize, caret: usize) {
        let (a, b) = (text::byte_at(&self.content, anchor), text::byte_at(&self.content, caret));
        self.reversed = b < a;
        self.selected = a.min(b)..a.max(b);
    }

    /// A key's change applied as one undo step, its selection set after it; told as typed.
    pub fn apply(&mut self, change: &Change, cx: &mut Context<Self>) {
        self.push_undo();
        self.content = change.apply(&self.content);
        if let Some((a, b)) = change.select {
            self.select_chars(a, b);
        } else {
            let at = change.edits.last().map_or(self.caret(), |e| e.start + text::chars(&e.insert));
            self.select_chars(at, at);
        }
        self.bullets();
        cx.emit(EditorEvent::Typed);
        cx.notify();
    }

    fn push_undo(&mut self) {
        self.undo.push((self.content.clone(), self.selected.clone()));
        if self.undo.len() > 200 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// "- " made a bullet as it's typed (ComposerMarkdown: in the same step as what made it).
    fn bullets(&mut self) {
        let edits = text::make_bullets(&self.content);
        if edits.is_empty() {
            return;
        }
        let (a, b) = self.selection();
        let change = Change { edits, select: None };
        let (a, b) = (change.map(a), change.map(b));
        self.content = change.apply(&self.content);
        self.select_chars(a, b);
    }

    fn replace(&mut self, range: Range<usize>, new: &str, cx: &mut Context<Self>) {
        self.push_undo();
        self.content.replace_range(range.clone(), new);
        let at = range.start + new.len();
        self.selected = at..at;
        self.reversed = false;
        self.marked = None;
        self.bullets();
        cx.emit(EditorEvent::Typed);
        cx.notify();
    }

    fn move_to(&mut self, at: usize, select: bool, cx: &mut Context<Self>) {
        if select {
            let anchor = if self.reversed { self.selected.end } else { self.selected.start };
            self.reversed = at < anchor;
            self.selected = at.min(anchor)..at.max(anchor);
        } else {
            // (a quote's hidden "> ": the caret never in it)
            let caret = text::char_at(&self.content, at);
            let to = text::quote_caret(&self.content, caret, self.caret_was)
                .map_or(at, |c| text::byte_at(&self.content, c));
            self.caret_was = Some(text::char_at(&self.content, to));
            self.selected = to..to;
            self.reversed = false;
        }
        cx.emit(EditorEvent::Moved);
        cx.notify();
    }

    fn prev_char(&self, at: usize) -> usize {
        self.content[..at].char_indices().next_back().map_or(0, |(i, _)| i)
    }

    fn next_char(&self, at: usize) -> usize {
        self.content[at..].chars().next().map_or(at, |c| at + c.len_utf8())
    }

    fn line_bounds(&self, at: usize) -> (usize, usize) {
        let start = self.content[..at].rfind('\n').map_or(0, |i| i + 1);
        let end = self.content[at..].find('\n').map_or(self.content.len(), |i| at + i);
        (start, end)
    }

    /// The caret a line up or down, at about the same x.
    fn vertical(&self, at: usize, down: bool) -> usize {
        let Some(here) = self.position_for(at) else { return at };
        let lh = self
            .paras
            .iter()
            .find(|p| p.src.start <= at && at <= p.src.end)
            .map_or(px(18.), |p| p.line_height);
        let target = point(here.x, if down { here.y + lh * 1.5 } else { here.y - lh * 0.5 });
        if target.y < px(0.) {
            return 0;
        }
        self.index_for(target).unwrap_or(if down { self.content.len() } else { 0 })
    }

    fn position_for(&self, at: usize) -> Option<Point<Pixels>> {
        let para = self.paras.iter().find(|p| p.src.start <= at && at <= p.src.end)?;
        let shown = para.to_shown(at);
        let p = para
            .lines
            .as_ref()
            .and_then(|l| l.position_for_index(shown, para.line_height))
            .unwrap_or(point(px(0.), px(0.)));
        Some(point(para.left + p.x, para.top + p.y))
    }

    /// The text index at a point in the editor's own space (scroll included).
    fn index_for(&self, at: Point<Pixels>) -> Option<usize> {
        let para = self
            .paras
            .iter()
            .find(|p| at.y < p.top + p.height)
            .or(self.paras.last())?;
        let local = point(at.x - para.left, (at.y - para.top).max(px(0.)));
        let shown = match para.lines.as_ref() {
            Some(lines) => match lines.closest_index_for_position(local, para.line_height) {
                Ok(i) | Err(i) => i,
            },
            None => 0,
        };
        Some(para.to_src(shown))
    }

    fn mouse_index(&self, position: Point<Pixels>) -> usize {
        let Some(bounds) = self.bounds else { return 0 };
        let local = point(position.x - bounds.left(), position.y - bounds.top() + self.scroll);
        self.index_for(local).unwrap_or(self.content.len())
    }

    /// A key down in the box. The owner's keys go to it first (Key event); then movement, deleting, the clipboard,
    /// undo, and Enter / Tab / Alt+↑↓ / wrapping a selection by client-core's edits.
    pub fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let k = &event.keystroke;
        let m = &k.modifiers;
        let cmd = m.platform || m.control;
        let key = k.key.as_str();
        let at = self.caret_byte();
        let select = m.shift;
        let word = if cfg!(target_os = "macos") { m.alt } else { m.control };
        // (just formatted, and Left or Right: outside its marks)
        if let Some((wa, wb)) = self.wrapped.take()
            && matches!(key, "left" | "right")
            && !select
        {
            let (a, b) = self.selection();
            if (a.min(b), a.max(b)) == (wa, wb) {
                let to = text::leave_wrapped(&self.content, wa, wb, key == "right");
                self.select_chars(to, to);
                cx.notify();
                return true;
            }
        }
        match key {
            "left" => {
                let to = if !select && !self.selected.is_empty() {
                    self.selected.start
                } else if word {
                    word_start(&self.content, at)
                } else if m.platform {
                    self.line_bounds(at).0
                } else {
                    self.prev_char(at)
                };
                self.move_to(to, select, cx);
            }
            "right" => {
                let to = if !select && !self.selected.is_empty() {
                    self.selected.end
                } else if word {
                    word_end(&self.content, at)
                } else if m.platform {
                    self.line_bounds(at).1
                } else {
                    self.next_char(at)
                };
                self.move_to(to, select, cx);
            }
            "up" | "down" if m.alt && !cmd && !m.shift => {
                if let Some(Some(change)) =
                    text::move_item(&self.content, self.caret(), if key == "up" { -1 } else { 1 })
                {
                    self.apply(&change, cx);
                }
            }
            "up" => {
                let to = self.vertical(at, false);
                self.move_to(to, select, cx);
            }
            "down" => {
                let to = self.vertical(at, true);
                self.move_to(to, select, cx);
            }
            "home" => self.move_to(self.line_bounds(at).0, select, cx),
            "end" => self.move_to(self.line_bounds(at).1, select, cx),
            "backspace" => {
                if self.selected.is_empty()
                    && let Some(change) = text::quote_backspace(&self.content, self.caret())
                {
                    self.apply(&change, cx);
                    return true;
                }
                let range = if self.selected.is_empty() {
                    let from = if word { word_start(&self.content, at) } else { self.prev_char(at) };
                    from..at
                } else {
                    self.selected.clone()
                };
                if !range.is_empty() {
                    self.replace(range, "", cx);
                }
            }
            "delete" => {
                let range = if self.selected.is_empty() { at..self.next_char(at) } else { self.selected.clone() };
                if !range.is_empty() {
                    self.replace(range, "", cx);
                }
            }
            "enter" if !cmd => {
                if m.shift {
                    self.replace(self.selected.clone(), "\n", cx);
                } else {
                    match text::newline(&self.content, self.caret()) {
                        Some(change) => self.apply(&change, cx),
                        None => self.replace(self.selected.clone(), "\n", cx),
                    }
                }
            }
            "tab" if !cmd && !m.alt => {
                let (a, b) = self.selection();
                let step = if m.shift { -1 } else { 1 };
                if let Some(change) = text::indent(&self.content, a.min(b), a.max(b), step) {
                    self.apply(&change, cx);
                } else {
                    return false;
                }
            }
            "a" if cmd => {
                self.selected = 0..self.content.len();
                self.reversed = false;
                cx.notify();
            }
            "c" | "x" if cmd => {
                if !self.selected.is_empty() {
                    let text = text::to_markdown(&self.content[self.selected.clone()]);
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    if key == "x" {
                        self.replace(self.selected.clone(), "", cx);
                    }
                }
            }
            "v" if cmd => self.paste(window, cx),
            "z" if cmd => {
                let (from, to) = if m.shift { (&mut self.redo, &mut self.undo) } else { (&mut self.undo, &mut self.redo) };
                if let Some((text, sel)) = from.pop() {
                    to.push((std::mem::replace(&mut self.content, text), self.selected.clone()));
                    self.selected = sel;
                    cx.emit(EditorEvent::Typed);
                    cx.notify();
                }
            }
            _ => {
                // * ` / around a selection: bold, code, italic (wrap_selection)
                if !cmd
                    && !self.selected.is_empty()
                    && let Some(ch) = k.key_char.as_deref().and_then(|s| s.chars().next())
                    && matches!(ch, '*' | '`' | '/')
                {
                    let (a, b) = self.selection();
                    if let Some(change) = text::wrap_selection(&self.content, a.min(b), a.max(b), ch) {
                        self.apply(&change, cx);
                        self.wrapped = change.select.map(|(x, y)| (x.min(y), x.max(y)));
                        return true;
                    }
                }
                return false;
            }
        }
        true
    }

    fn paste(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else { return };
        for entry in item.entries() {
            if let gpui::ClipboardEntry::Image(image) = entry {
                let mime = match image.format {
                    gpui::ImageFormat::Png => "image/png",
                    gpui::ImageFormat::Jpeg => "image/jpeg",
                    gpui::ImageFormat::Gif => "image/gif",
                    gpui::ImageFormat::Webp => "image/webp",
                    _ => "image/png",
                };
                cx.emit(EditorEvent::PastedImage(image.bytes.clone(), mime.to_owned()));
                return;
            }
        }
        if let Some(text) = item.text() {
            self.replace(self.selected.clone(), &text, cx);
        }
    }

    fn range_to_utf16(&self, r: &Range<usize>) -> Range<usize> {
        utf16(&self.content, r.start)..utf16(&self.content, r.end)
    }

    fn range_from_utf16(&self, r: &Range<usize>) -> Range<usize> {
        from_utf16(&self.content, r.start)..from_utf16(&self.content, r.end)
    }

    /// The paragraphs shaped for a width, the marks hidden off the caret's line.
    fn layout(&mut self, width: Pixels, window: &mut Window) {
        let caret = self.caret();
        let styled = text::style(&self.content, caret);
        self.code_blocks = styled.code_blocks.clone();
        self.quotes = styled.quotes.clone();
        let look = self.look.clone();
        let base = look.size;
        let wrap = (width - self.pad - self.right).max(px(40.));
        let mut paras = Vec::new();
        let mut top = self.pad;
        let mut start = 0usize;
        let lines: Vec<&str> = self.content.split('\n').collect();
        // the spans in bytes
        let spans: Vec<(Range<usize>, Tag)> = styled
            .spans
            .iter()
            .map(|s| (text::byte_at(&self.content, s.start)..text::byte_at(&self.content, s.end), s.tag))
            .collect();
        for (i, line) in lines.iter().enumerate() {
            let src = start..start + line.len();
            let kind = styled.lines.get(i).copied().unwrap_or(LineKind::Plain);
            let (size, weight) = match kind {
                LineKind::Heading(level) => (
                    base * text::HEADING_SCALE[(level as usize).clamp(1, 3) - 1] as f32,
                    FontWeight::BOLD,
                ),
                LineKind::Code | LineKind::Fence => (base * 0.9, FontWeight::NORMAL),
                _ => (base, FontWeight::NORMAL),
            };
            let mono = matches!(kind, LineKind::Code | LineKind::Fence);
            let left = match kind {
                LineKind::Quote => px((client_core::composer::PAD + 3 + 8) as f32),
                LineKind::Code | LineKind::Fence => px((client_core::composer::PAD + 8) as f32),
                // (ComposerMarkdown's item tag: its margin, the first line not outdented by its -18 indent; Pango's
                // negative indent hangs the lines after it)
                LineKind::Item(depth) => px((client_core::composer::PAD + 6 + text::INDENT_STEP * depth as i32 + 18) as f32),
                _ => self.pad,
            };
            // what's shown of the line, piece by piece, each with its look
            let mut shown = String::new();
            let mut map = Vec::new();
            let mut runs: Vec<TextRun> = Vec::new();
            let mut at = src.start;
            let mut boundaries: Vec<usize> = vec![src.start, src.end];
            for (r, _) in &spans {
                if r.end > src.start && r.start < src.end {
                    boundaries.push(r.start.max(src.start));
                    boundaries.push(r.end.min(src.end));
                }
            }
            boundaries.sort_unstable();
            boundaries.dedup();
            for w in boundaries.windows(2) {
                let (a, b) = (w[0], w[1]);
                if b <= a || a < at {
                    continue;
                }
                let tags: Vec<Tag> = spans.iter().filter(|(r, _)| r.start <= a && b <= r.end).map(|(_, t)| *t).collect();
                if tags.contains(&Tag::Hidden) {
                    at = b;
                    continue;
                }
                let piece = &self.content[a..b];
                map.push((shown.len(), a, piece.len()));
                shown.push_str(piece);
                let mut font = gpui::font(if mono || tags.contains(&Tag::Inline) { look.mono.clone() } else { look.font.clone() });
                font.weight = if tags.contains(&Tag::Bold) || tags.contains(&Tag::Marker) { FontWeight::BOLD } else { weight };
                if tags.contains(&Tag::Italic) {
                    font.style = FontStyle::Italic;
                }
                let color = if tags.contains(&Tag::Ref) {
                    look.accent
                } else if tags.contains(&Tag::Syntax) || kind == LineKind::Fence {
                    look.text.opacity(0.4)
                } else if kind == LineKind::Quote {
                    look.text.opacity(0.85)
                } else {
                    look.text
                };
                runs.push(TextRun {
                    len: piece.len(),
                    font,
                    color,
                    background_color: tags.contains(&Tag::Inline).then(|| look.text.opacity(0.10)),
                    underline: None,
                    strikethrough: None,
                });
                at = b;
            }
            // (the IME's text underlined while it's being composed)
            if let Some(marked) = &self.marked {
                let mut offset = 0;
                for run in &mut runs {
                    let run_src = map.iter().find(|(d, _, _)| *d == offset).map(|(_, s, _)| *s).unwrap_or(0);
                    if run_src < marked.end && run_src + run.len > marked.start {
                        run.underline = Some(UnderlineStyle { color: Some(look.text), thickness: px(1.), wavy: false });
                    }
                    offset += run.len;
                }
            }
            let line_height = size * look.line;
            let shown_len = shown.len();
            let lines = if shown.is_empty() {
                None
            } else {
                window
                    .text_system()
                    .shape_text(shown.into(), size, &runs, Some(wrap - (left - self.pad)), None)
                    .ok()
                    .and_then(|mut l| (!l.is_empty()).then(|| l.remove(0)))
            };
            let height = lines.as_ref().map_or(line_height, |l| l.size(line_height).height.max(line_height));
            paras.push(Para { src, map, shown_len, lines, top, height, line_height, left });
            top += height;
            start += line.len() + 1;
        }
        self.content_height = top + self.pad;
        self.paras = paras;
    }

    /// The editor's height for its width: its text's, one line at least, its most at most.
    pub fn height(&self) -> Pixels {
        self.content_height.min(self.most)
    }

    /// Where the last line's middle is, from the editor's top (the buttons sit on it).
    pub fn last_line_middle(&self) -> Pixels {
        self.paras
            .last()
            .map_or(self.pad + px(10.), |p| p.top + p.height - p.line_height / 2.0 - self.scroll)
    }

    fn keep_caret_in_sight(&mut self) {
        let Some(p) = self.position_for(self.caret_byte()) else { return };
        let lh = self.look.size * self.look.line;
        let view = self.most;
        if p.y - self.scroll < px(0.) {
            self.scroll = p.y;
        } else if p.y + lh - self.scroll > view {
            self.scroll = p.y + lh - view;
        }
        let most_scroll = (self.content_height - view).max(px(0.));
        self.scroll = self.scroll.clamp(px(0.), most_scroll);
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus);
        self.selecting = true;
        let at = self.mouse_index(event.position);
        if event.click_count >= 2 {
            let (a, b) = (word_start(&self.content, at), word_end(&self.content, at));
            self.selected = a..b;
            self.reversed = false;
            cx.notify();
            return;
        }
        self.move_to(at, event.modifiers.shift, cx);
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting && event.pressed_button == Some(MouseButton::Left) {
            let at = self.mouse_index(event.position);
            self.move_to(at, true, cx);
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
    }

    fn on_scroll(&mut self, event: &gpui::ScrollWheelEvent, window: &mut Window, cx: &mut Context<Self>) {
        let dy = event.delta.pixel_delta(window.line_height()).y;
        let most_scroll = (self.content_height - self.most).max(px(0.));
        self.scroll = (self.scroll - dy).clamp(px(0.), most_scroll);
        cx.notify();
    }
}

fn utf16(text: &str, byte: usize) -> usize {
    text[..byte.min(text.len())].encode_utf16().count()
}

fn from_utf16(text: &str, units: usize) -> usize {
    let mut count = 0;
    for (i, c) in text.char_indices() {
        if count >= units {
            return i;
        }
        count += c.len_utf16();
    }
    text.len()
}

fn word_start(text: &str, at: usize) -> usize {
    let before = &text[..at];
    let trimmed = before.trim_end_matches(|c: char| !c.is_alphanumeric());
    trimmed.rfind(|c: char| !c.is_alphanumeric()).map_or(0, |i| i + trimmed[i..].chars().next().map_or(1, char::len_utf8))
}

fn word_end(text: &str, at: usize) -> usize {
    let after = &text[at..];
    let skip = after.len() - after.trim_start_matches(|c: char| !c.is_alphanumeric()).len();
    let rest = &after[skip..];
    at + skip + rest.find(|c: char| !c.is_alphanumeric()).unwrap_or(rest.len())
}

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let r = self.range_from_utf16(&range);
        actual.replace(self.range_to_utf16(&r));
        Some(self.content[r].to_owned())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.range_to_utf16(&self.selected), reversed: self.reversed })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.range_to_utf16(r))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, new: &str, _: &mut Window, cx: &mut Context<Self>) {
        let range = range
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked.clone())
            .unwrap_or(self.selected.clone());
        cx.emit(EditorEvent::Inserted(new.to_owned(), text::char_at(&self.content, range.start)));
        self.replace(range, new, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new: &str,
        new_selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked.clone())
            .unwrap_or(self.selected.clone());
        self.content.replace_range(range.clone(), new);
        self.marked = (!new.is_empty()).then(|| range.start..range.start + new.len());
        self.selected = new_selected
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .map(|r| r.start + range.start..r.end + range.start)
            .unwrap_or(range.start + new.len()..range.start + new.len());
        cx.notify();
    }

    fn bounds_for_range(&mut self, range: Range<usize>, bounds: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let r = self.range_from_utf16(&range);
        let a = self.position_for(r.start)?;
        let lh = self.look.size * self.look.line;
        Some(Bounds::new(point(bounds.left() + a.x, bounds.top() + a.y - self.scroll), size(px(2.), lh)))
    }

    fn character_index_for_point(&mut self, p: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        let i = self.mouse_index(p);
        Some(utf16(&self.content, i))
    }
}

impl Render for Editor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        div()
            .id("composer-editor")
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .w_full()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_scroll_wheel(cx.listener(Self::on_scroll))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.key_down(event, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(EditorElement { editor: entity })
    }
}

struct EditorElement {
    editor: Entity<Editor>,
}

impl IntoElement for EditorElement {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        // (the height as last laid out: one frame behind a width change, as text views are)
        let editor = self.editor.read(cx);
        let line = editor.look.size * editor.look.line;
        let height = editor.height().max(line + editor.pad * 2.0);
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = height.into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let before = self.editor.read(cx).height();
        self.editor.update(cx, |editor, _| {
            editor.layout(bounds.size.width, window);
            editor.keep_caret_in_sight();
            editor.bounds = Some(bounds);
        });
        if self.editor.read(cx).height() != before {
            window.refresh();
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.editor.read(cx).focus.clone();
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.editor.clone()), cx);
        let source = self.editor.read(cx);
        let look = source.look.clone();
        let scroll = source.scroll;
        let editor = Drawn {
            paras: source.paras.clone(),
            code_blocks: source.code_blocks.clone(),
            quotes: source.quotes.clone(),
            selected: source.selected.clone(),
            content_empty: source.content.is_empty(),
            placeholder: source.placeholder.clone(),
            pad: source.pad,
            right: source.right,
            caret: source.caret_byte(),
            caret_at: source.position_for(source.caret_byte()),
        };
        let origin = point(bounds.left(), bounds.top() - scroll);
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            // code blocks' one rounded shade, quotes' bars
            let span = |first: usize, last: usize| -> Option<(Pixels, Pixels)> {
                let a = editor.paras.get(first)?;
                let b = editor.paras.get(last)?;
                Some((a.top, b.top + b.height - a.top))
            };
            for &(first, last) in &editor.code_blocks {
                if let Some((y, h)) = span(first, last) {
                    let rect = Bounds::new(
                        point(origin.x + editor.pad + px(2.), origin.y + y),
                        size(bounds.size.width - editor.pad - editor.right + px(8.), h),
                    );
                    window.paint_quad(fill(rect, look.text.opacity(0.07)).corner_radii(px(6.)));
                }
            }
            for &(first, last) in &editor.quotes {
                if let Some((y, h)) = span(first, last) {
                    let rect = Bounds::new(point(origin.x + editor.pad, origin.y + y), size(px(3.), h));
                    window.paint_quad(fill(rect, look.text.opacity(0.25)));
                }
            }
            // the selection
            let (a, b) = (editor.selected.start, editor.selected.end);
            if a != b {
                for para in &editor.paras {
                    if para.src.end < a || para.src.start > b {
                        continue;
                    }
                    let (sa, sb) = (para.to_shown(a.max(para.src.start)), para.to_shown(b.min(para.src.end)));
                    let lh = para.line_height;
                    let at = |i: usize| {
                        para.lines.as_ref().and_then(|l| l.position_for_index(i, lh)).unwrap_or(point(px(0.), px(0.)))
                    };
                    let (pa, pb) = (at(sa), at(sb));
                    let right = bounds.size.width - editor.right;
                    let mut y = pa.y;
                    while y <= pb.y {
                        let x0 = if y == pa.y { pa.x } else { px(0.) };
                        let x1 = if y == pb.y {
                            pb.x + if b > para.src.end { px(6.) } else { px(0.) }
                        } else {
                            right - para.left
                        };
                        if x1 > x0 {
                            window.paint_quad(fill(
                                Bounds::new(point(origin.x + para.left + x0, origin.y + para.top + y), size(x1 - x0, lh)),
                                look.selection,
                            ));
                        }
                        y += lh;
                    }
                }
            }
            // the text
            if editor.content_empty && !editor.placeholder.is_empty() {
                let run = TextRun {
                    len: editor.placeholder.len(),
                    font: gpui::font(look.font.clone()),
                    color: look.dim,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                if let Ok(line) = window.text_system().shape_text(editor.placeholder.clone(), look.size, &[run], None, None)
                    && let Some(line) = line.first()
                {
                    let _ = line.paint(point(origin.x + editor.pad, origin.y + editor.pad), look.size * look.line, TextAlign::Left, None, window, cx);
                }
            }
            for para in &editor.paras {
                if let Some(lines) = &para.lines {
                    let _ = lines.paint(
                        point(origin.x + para.left, origin.y + para.top),
                        para.line_height,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                }
            }
            // the caret
            if focus.is_focused(window)
                && editor.selected.is_empty()
                && let Some(p) = editor.caret_at
            {
                let lh = editor
                    .paras
                    .iter()
                    .find(|q| q.src.start <= editor.caret && editor.caret <= q.src.end)
                    .map_or(look.size * look.line, |q| q.line_height);
                window.paint_quad(fill(
                    Bounds::new(point(origin.x + p.x, origin.y + p.y), size(px(1.5), lh)),
                    look.text,
                ));
            }
        });
    }
}
