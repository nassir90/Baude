//! The chat's turn elements drawn with GPUI, as the GTK window and Baude's Python one draw them (markdownview,
//! toolcards, chatparts): every client_core transcript Item and Row, its markdown from the shared parse, its code
//! coloured from the shared spans, its words in Baude's copy. A paragraph's text is selectable on its own and its links
//! open as they're for (a file, a pull request, the browser), right-click offering their target; gpui-component's
//! TextView isn't used for this, as it opens every link in the browser itself.

use std::{
    cell::RefCell,
    collections::HashSet,
    ops::Range,
    rc::Rc,
    sync::Arc,
};

use client_core::{
    copy::say,
    format::{ByteStyle, bytes},
    transcript::{
        self as model, Attachment, Compaction, History, InputPart, Item, Link, Paths, Picture, Row,
        Summary, ToolCall, ToolState, Turn,
        highlight::{self, Tok},
        links::{PrState, pr_state},
        markdown::{self, Block, Span},
        selection::Joint,
        tool,
    },
};
use gpui::{
    AnyElement, App, Bounds, CursorStyle, Div, Element, ElementId, FocusHandle, FontStyle,
    FontWeight, GlobalElementId, HighlightStyle, Hitbox, HitboxBehavior, Hsla, InspectorElementId,
    InteractiveElement, IntoElement, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, Pixels, Point, SharedString, StatefulInteractiveElement,
    StrikethroughStyle, Styled, StyledImage, StyledText, TextLayout, Window, div, img, point,
    prelude::FluentBuilder, px, quad, relative, svg,
};
use gpui_component::{Disableable, Sizable};

mod ask_card;
mod ask_media;
mod select;
pub(crate) use select::{CODE_ROWS, begin_frame as begin_selection_frame, forget as forget_selection};
mod code_view;
pub(crate) use code_view::closed as code_closed;
#[allow(unused_imports)]
pub use ask_card::{reply_bar, replying, set_replying};

// ------------------------------------------------------------------------------------------------ look

/// What the transcript's drawn with: the theme's colours (GTK's named ones, as baude.css uses them) and sizes
/// (schema/tokens).
#[derive(Clone)]
pub struct Look {
    pub fg: Hsla,
    pub dim: Hsla,
    pub rule: Hsla,
    pub raised: Hsla,
    pub accent_bg: Hsla,
    pub link: Hsla,
    pub error: Hsla,
    pub success: Hsla,
    pub warning: Hsla,
    pub del: Hsla,
    pub add: Hsla,
    pub selection: Hsla,
    pub mono: SharedString,
    pub body: f32,
    pub mono_size: f32,
    pub bubble_radius: f32,
    pub card_radius: f32,
    pub code_radius: f32,
    pub dark: bool,
    /// What a code block's at most (2/3 of the chat's height, at least 160).
    pub code_max: f32,
    /// The accent palette (schema/tokens accent.*: an ask's buttons' colours).
    pub palette: Vec<(&'static str, Hsla)>,
    /// What the transcript's drawn on (a cut ask's body fades into it).
    pub bg: Hsla,
    /// The window's bars' grey (a code tab's bar).
    pub frame: Hsla,
}

impl Look {
    pub fn of(
        package: &baude_theme::Theme,
        theme: &gpui_component::Theme,
        chat_height: f32,
    ) -> Self {
        let dark = theme.mode.is_dark();
        let mode = if dark {
            baude_theme::Mode::Dark
        } else {
            baude_theme::Mode::Light
        };
        let color = |path: &str, fallback: Hsla| {
            package
                .color(mode, path)
                .map(super::skin::hsla)
                .unwrap_or(fallback)
        };
        let n = |path: &str, fallback: f32| package.number(mode, path).unwrap_or(fallback);
        Self {
            fg: theme.foreground,
            dim: theme.muted_foreground,
            rule: color("baude.rule", theme.input),
            raised: color("baude.raised", theme.accent),
            accent_bg: theme.primary,
            link: theme.link,
            error: color("libadwaita.error_color", theme.danger),
            success: color("libadwaita.success_color", theme.success),
            warning: theme.warning,
            del: color("diff.removed-line", theme.danger.opacity(0.16)),
            add: color("diff.added-line", theme.success.opacity(0.18)),
            selection: theme.selection,
            mono: theme.mono_font_family.clone(),
            body: n("font.body", 15.),
            mono_size: n("font.body", 15.) * n("font.mono-scale", 0.9),
            bubble_radius: n("radius.bubble", 12.),
            card_radius: n("radius.card", 8.),
            code_radius: n("radius.code", 6.),
            dark,
            code_max: (chat_height * 2. / 3.).max(160.),
            palette: ["blue", "teal", "green", "yellow", "orange", "red", "pink", "purple", "slate"]
                .into_iter()
                .map(|c| (c, color(&format!("accent.{c}"), theme.primary)))
                .collect(),
            bg: color("baude.inside", theme.background),
            frame: color("baude.frame", theme.title_bar),
        }
    }
}

// ------------------------------------------------------------------------------------------------ what it asks

/// What a click in the transcript asks of the window.
pub enum Act {
    Open(Link),
    /// A link's right-click menu (Copy Link / Copy Path / Copy Name: P763).
    LinkMenu {
        items: Vec<(String, String)>,
        at: Point<Pixels>,
    },
    /// A link's target copied (its right-click menu), or a code block's text.
    Copy(String),
    /// A toggle's open state flipped (a card's Input/Output, a group, thoughts, a summary): its key, its row.
    Toggle(String, usize),
    Revert(String),
    Allow(String, &'static str),
    Answer(String, serde_json::Value),
    Background(String),
    Continue,
    SignIn,
    /// The code the sign-in page showed, as it's in the card's box: passed on.
    LoginCode,
    /// The sign-in going on stopped (Cancel).
    LoginCancel,
    View(Vec<Picture>, usize),
    #[allow(dead_code)]
    Subagent(String),
    /// Show more on another's message, its key.
    More(String, usize),
    /// A chat opened as the sidebar opens one (a mesh card's line).
    OpenChat(client_core::state::HostItem),
    /// A passing word at the window's foot (a mesh card whose chat isn't listed here).
    Toast(String),
    /// Something done to an Inbox ask from its card, on its host (its host and id).
    Ask(String, String, client_core::ask_card::Act),
    /// The same, from a menu of its card, which closes (its key in the open state).
    AskThen(String, String, client_core::ask_card::Act, String),
    /// An ask's button pressed, with its form's values.
    AskPress(String, String, usize),
    /// Forward…'s Forward: the Bot picked and the message (its menu's key).
    Forward(String, String, String),
    /// An ask answered in words from the chat's box (its card's Reply).
    Reply(client_core::ask_card::Replying),
    /// An ask opened as the Inbox opens it (its card's title).
    OpenAsk(String, String),
}

/// How the transcript draws: where its paths are, the chat's repository, what's open, what it asks.
#[derive(Clone)]
pub struct Ctx {
    pub paths: Paths,
    pub repo: Option<String>,
    pub open: Rc<RefCell<HashSet<String>>>,
    pub act: Rc<dyn Fn(Act, &mut Window, &mut App)>,
    pub look: Look,
    pub claude: bool,
    pub artifacts: Rc<std::collections::BTreeMap<String, String>>,
    pub focus: FocusHandle,
    pub can_revert: bool,
    /// The row being drawn (a toggle's redrawn with it).
    pub row: usize,
    /// Active find query, and the row holding the current match (for shading matched words: B-126).
    pub find_query: Option<String>,
    pub find_current_row: Option<usize>,
    /// The chat column's max width in pixels (for table column fitting: B-118).
    pub chat_max: f32,
}

impl Ctx {
    fn is_open(&self, key: &str) -> bool {
        self.open.borrow().contains(key)
    }

    fn on(
        &self,
        act: impl Fn() -> Act + 'static,
    ) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
        let f = Rc::clone(&self.act);
        move |_, window, cx| f(act(), window, cx)
    }
}

fn column() -> Div {
    div().flex().flex_col().min_w_0()
}

/// A bubble's column or row: as wide as its words (its min-width auto). A min-width of 0 has the bubble, sized to what's
/// in it, take it as no width at all, its words a letter a line.
fn by_words(mut el: Div) -> Div {
    el.style().min_size.width = None;
    el
}

/// At its column's start, not stretched across it (CSS align-self: flex-start).
fn self_start(mut el: Div) -> Div {
    el.style().align_self = Some(gpui::AlignSelf::FlexStart);
    el
}

fn row_box() -> Div {
    div().flex().flex_row().items_center().min_w_0()
}

fn icon(path: &'static str) -> gpui::Svg {
    svg().path(path).size(px(16.)).flex_shrink_0()
}

/// A short id for a piece of text.
fn hash(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

// ------------------------------------------------------------------------------------------------ selectable text

/// A link's place in a paragraph, and whether it's a pull request's pill (its logo drawn in the slot at its start).
#[derive(Clone)]
struct Mark {
    range: Range<usize>,
    link: Link,
    pill: Option<Hsla>,
}

thread_local! {
    /// The sign-in going on from the chat's card (letting go of it stops it on the chat's host), and its code box.
    static SIGNING: RefCell<Option<model::login::Signing>> = const { RefCell::new(None) };
    static LOGIN_INPUT: RefCell<Option<gpui::Entity<gpui_component::input::InputState>>> = const { RefCell::new(None) };
    /// Everything that opens drawn open (a scene's: every toggle, group and summary, as GTK's --open).
    static OPEN_ALL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The text selected in the transcript, if any (⌘C / Ctrl+C copies it): across its paragraphs, in reading order.
pub fn selected_text() -> Option<String> {
    select::text()
}

/// The slot a pill's logo is drawn in (two en spaces' width).
const PILL_SLOT: &str = "\u{2002}\u{2002}";

/// A paragraph (markdownview.sel_label): wrapped, selectable on its own, its links opened as they're for, right-click
/// on one offering its target, pull requests' pills drawn with their logo on their patch.
pub struct SelText {
    id: ElementId,
    text: SharedString,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    mono_ranges: Vec<Range<usize>>,
    marks: Rc<Vec<Mark>>,
    styled: StyledText,
    ctx: Ctx,
    /// What it is among the paragraphs around it, for what's put between them as they're copied.
    joint: Joint,
}

impl SelText {
    fn new(
        id: impl Into<ElementId>,
        text: String,
        highlights: Vec<(Range<usize>, HighlightStyle)>,
        mono_ranges: Vec<Range<usize>>,
        marks: Vec<Mark>,
        ctx: &Ctx,
    ) -> Self {
        let text: SharedString = text.into();
        Self {
            id: id.into(),
            styled: StyledText::new(text.clone()),
            text,
            highlights,
            mono_ranges,
            marks: Rc::new(marks),
            ctx: ctx.clone(),
            joint: Joint::Para,
        }
    }

    /// A list item's (its marker), a table cell's or a diff line's.
    fn joint(mut self, joint: Joint) -> Self {
        self.joint = joint;
        self
    }

    fn mark_at(layout: &TextLayout, marks: &[Mark], at: Point<Pixels>) -> Option<Mark> {
        let i = layout.index_for_position(at).ok()?;
        marks.iter().find(|m| m.range.contains(&i)).cloned()
    }
}

impl IntoElement for SelText {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for SelText {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        self.styled = if self.mono_ranges.is_empty() {
            StyledText::new(self.text.clone()).with_highlights(self.highlights.clone())
        } else {
            let base = window.text_style();
            let mut cuts: Vec<usize> = vec![0, self.text.len()];
            for (r, _) in &self.highlights {
                if r.start <= self.text.len() && self.text.is_char_boundary(r.start) {
                    cuts.push(r.start);
                }
                if r.end <= self.text.len() && self.text.is_char_boundary(r.end) {
                    cuts.push(r.end);
                }
            }
            for r in &self.mono_ranges {
                if r.start <= self.text.len() && self.text.is_char_boundary(r.start) {
                    cuts.push(r.start);
                }
                if r.end <= self.text.len() && self.text.is_char_boundary(r.end) {
                    cuts.push(r.end);
                }
            }
            cuts.sort_unstable();
            cuts.dedup();
            let mut runs = Vec::with_capacity(cuts.len());
            for w in cuts.windows(2) {
                let (a, b) = (w[0], w[1]);
                if b <= a {
                    continue;
                }
                let mut style = base.clone();
                if self.mono_ranges.iter().any(|r| r.start <= a && b <= r.end) {
                    style.font_family = self.ctx.look.mono.clone();
                }
                for (r, hl) in &self.highlights {
                    if r.start <= a && b <= r.end {
                        style = style.highlight(*hl);
                    }
                }
                runs.push(style.to_run(b - a));
            }
            StyledText::new(self.text.clone()).with_runs(runs)
        };
        let (layout, _) = self.styled.request_layout(id, inspector, window, cx);
        (layout, ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        self.styled
            .prepaint(id, inspector, bounds, &mut (), window, cx);
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let layout = self.styled.layout().clone();
        let line = layout.line_height();
        let _ = id;
        let subst: Vec<(Range<usize>, String)> = self
            .marks
            .iter()
            .filter_map(|m| match &m.link {
                Link::Pr { url, .. } => Some((m.range.clone(), url.clone())),
                _ => None,
            })
            .collect();
        let key = select::painted(
            self.ctx.row,
            &self.id,
            &self.text,
            &self.joint,
            subst,
            bounds,
            &layout,
        );
        // (find matches shaded behind the text, current row stronger: B-126)
        if let Some(query) = &self.ctx.find_query
            && !query.is_empty()
        {
            let matches = client_core::find::find_all([self.text.as_ref()], query);
            let strong = self.ctx.find_current_row == Some(self.ctx.row);
            let fill = if strong {
                gpui::hsla(42. / 360., 0.95, 0.50, 0.55)
            } else {
                gpui::hsla(48. / 360., 0.95, 0.55, 0.28)
            };
            for m in matches {
                if let (Some(a), Some(b)) = (
                    layout.position_for_index(m.start),
                    layout.position_for_index(m.end),
                ) {
                    if a.y == b.y {
                        window.paint_quad(quad(
                            Bounds::from_corners(a, point(b.x, b.y + line)),
                            px(2.),
                            fill,
                            gpui::Edges::default(),
                            gpui::transparent_black(),
                            gpui::BorderStyle::default(),
                        ));
                    } else {
                        window.paint_quad(quad(
                            Bounds::from_corners(a, point(bounds.right(), a.y + line)),
                            px(2.),
                            fill,
                            gpui::Edges::default(),
                            gpui::transparent_black(),
                            gpui::BorderStyle::default(),
                        ));
                        window.paint_quad(quad(
                            Bounds::from_corners(point(bounds.left(), b.y), point(b.x, b.y + line)),
                            px(2.),
                            fill,
                            gpui::Edges::default(),
                            gpui::transparent_black(),
                            gpui::BorderStyle::default(),
                        ));
                    }
                }
            }
        }
        // (pills' patches under their text, their logos in their slots, scaled to inline code's size: P260)
        for mark in self.marks.iter() {
            let Some(color) = mark.pill else { continue };
            let (Some(a), Some(b)) = (
                layout.position_for_index(mark.range.start),
                layout.position_for_index(mark.range.end),
            ) else {
                continue;
            };
            if a.y != b.y {
                continue;
            }
            window.paint_quad(quad(
                Bounds::from_corners(point(a.x, a.y + line * 0.14), point(b.x, a.y + line * 0.88)),
                px(4.),
                color.opacity(0.16),
                gpui::Edges::default(),
                gpui::transparent_black(),
                gpui::BorderStyle::default(),
            ));
            let logo = line * 0.54;
            let _ = window.paint_svg(
                Bounds::new(
                    point(a.x + px(4.), a.y + (line - logo) / 2.),
                    gpui::size(logo, logo),
                ),
                "links/merge.svg".into(),
                gpui::TransformationMatrix::unit(),
                color,
                cx,
            );
            // (PR number drawn at 90% prose size inside the pill patch, matching inline code: P260)
            let pill_text = self.text[mark.range.clone()].trim_matches('\u{2002}');
            if !pill_text.is_empty() {
                let closed = matches!(
                    &mark.link,
                    Link::Pr { repo, number, .. } if pr_state(repo, *number) == Some(PrState::Closed)
                );
                let run = gpui::TextRun {
                    len: pill_text.len(),
                    font: window.text_style().font(),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: closed.then(|| StrikethroughStyle {
                        thickness: px(1.),
                        color: Some(color),
                    }),
                };
                let pill_size = window.text_style().font_size.to_pixels(window.rem_size()) * 0.9;
                let shaped = window.text_system().shape_line(
                    SharedString::from(pill_text.to_owned()),
                    pill_size,
                    &[run],
                    None,
                );
                let _ = shaped.paint(
                    point(a.x + px(4.) + logo + px(3.), a.y + (line - pill_size) * 0.35),
                    line,
                    window,
                    cx,
                );
            }
        }
        // (the selection behind the text)
        if let Some(sel) = select::range_of(key, self.text.len())
            && let (Some(a), Some(b)) = (
                layout.position_for_index(sel.start),
                layout.position_for_index(sel.end),
            )
        {
            let fill = self.ctx.look.selection;
            let mut band = |from: Point<Pixels>, to: Point<Pixels>| {
                window.paint_quad(quad(
                    Bounds::from_corners(from, to),
                    px(0.),
                    fill,
                    gpui::Edges::default(),
                    gpui::transparent_black(),
                    gpui::BorderStyle::default(),
                ))
            };
            if a.y == b.y {
                band(a, point(b.x, b.y + line));
            } else {
                band(a, point(bounds.right(), a.y + line));
                if b.y > a.y + line {
                    band(point(bounds.left(), a.y + line), point(bounds.right(), b.y));
                }
                band(point(bounds.left(), b.y), point(b.x, b.y + line));
            }
        }
        self.styled
            .paint(id, None, bounds, &mut (), &mut (), window, cx);
        let over_link = hitbox.is_hovered(window)
            && Self::mark_at(&layout, &self.marks, window.mouse_position()).is_some();
        window.set_cursor_style(
            if over_link {
                CursorStyle::PointingHand
            } else {
                CursorStyle::IBeam
            },
            hitbox,
        );
        let view = window.current_view();
        {
            let (hitbox, layout, focus, text) = (hitbox.clone(), layout.clone(), self.ctx.focus.clone(), self.text.clone());
            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                if !phase.bubble() || !hitbox.is_hovered(window) || e.button != MouseButton::Left {
                    return;
                }
                let i = layout.index_for_position(e.position).unwrap_or_else(|i| i).min(text.len());
                let word = (e.click_count >= 2).then(|| word_at(&text, i));
                // (pressed at the line's left edge: its end, for a drag up to have it whole, P642)
                let edge = (e.position.x <= bounds.left() + px(2.)).then(|| {
                    layout
                        .index_for_position(point(bounds.right() - px(1.), e.position.y))
                        .unwrap_or_else(|i| i)
                        .min(text.len())
                });
                select::press(key, i, word, e.modifiers.shift, edge, e.position);
                window.focus(&focus);
                cx.notify(view);
            });
        }
        if select::first_this_frame() {
            // (a drag held at the chat's top or bottom: scrolled on, frame by frame)
            if select::edge_scroll(window.mouse_position()) {
                window.request_animation_frame();
            }
            // (once a frame: the drag taken on across the paragraphs, off them to the nearest)
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase.bubble() && e.pressed_button == Some(MouseButton::Left) && select::drag_to(e.position) {
                    cx.notify(view);
                }
            });
            window.on_mouse_event(move |e: &MouseUpEvent, phase, _, _| {
                if phase.bubble() && e.button == MouseButton::Left {
                    select::release();
                }
            });
        }
        {
            let (layout, marks, act, hitbox) =
                (layout.clone(), Rc::clone(&self.marks), Rc::clone(&self.ctx.act), hitbox.clone());
            window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
                if phase.bubble()
                    && e.button == MouseButton::Left
                    && hitbox.is_hovered(window)
                    && !select::any()
                    && let Some(mark) = Self::mark_at(&layout, &marks, e.position)
                {
                    cx.stop_propagation();
                    act(Act::Open(mark.link), window, cx);
                }
            });
        }
        // (right-click on a link: context menu offering Copy Link / Copy Path / Copy Name: P763)
        {
            let (layout, marks, act, hitbox) = (
                layout.clone(),
                Rc::clone(&self.marks),
                Rc::clone(&self.ctx.act),
                hitbox.clone(),
            );
            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                if phase.bubble()
                    && e.button == MouseButton::Right
                    && hitbox.is_hovered(window)
                    && let Some(mark) = Self::mark_at(&layout, &marks, e.position)
                {
                    let items = mark.link.menu();
                    if !items.is_empty() {
                        cx.stop_propagation();
                        act(Act::LinkMenu { items, at: e.position }, window, cx);
                    }
                }
            });
        }
    }
}

/// A table's or a diff's id as a number (what its cells' or lines' joints share).
fn block_of(id: &str) -> usize {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    id.hash(&mut h);
    h.finish() as usize
}

fn word_at(text: &str, i: usize) -> Range<usize> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let start = text[..i.min(text.len())]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(i, |(j, _)| j);
    let end = text[i.min(text.len())..]
        .char_indices()
        .find(|(_, c)| !is_word(*c))
        .map_or(text.len(), |(j, _)| i + j);
    start..end
}

/// Spans as a paragraph's text, its highlights, inline-code mono ranges and its links (markup_of).
fn styled(
    spans: &[Span],
    ctx: &Ctx,
    bold: bool,
) -> (
    String,
    Vec<(Range<usize>, HighlightStyle)>,
    Vec<Range<usize>>,
    Vec<Mark>,
) {
    let look = &ctx.look;
    let mut text = String::new();
    let mut highlights = Vec::new();
    let mut mono_ranges = Vec::new();
    let mut marks = Vec::new();
    for span in spans {
        let mut shown = span.text.clone();
        let mut style = HighlightStyle::default();
        let mut pill = None;
        match &span.link {
            Some(Link::Pr { repo, number, .. }) => {
                let state = pr_state(repo, *number);
                let color = pr_color(state).unwrap_or(look.fg);
                pill = Some(color);
                // (drawn at 90% size in SelText::paint; main run stays transparent so selection & layout stay exact: P260)
                style.color = Some(gpui::transparent_black());
                shown = format!("{PILL_SLOT}{shown}\u{2002}");
            }
            Some(Link::Artifact(url)) => {
                if span.text == *url {
                    shown = ctx
                        .artifacts
                        .get(url)
                        .cloned()
                        .unwrap_or_else(|| say("references.claude_artifact", &[]));
                }
                shown.push_str(" ↗");
                style.color = Some(look.link);
                style.underline = Some(gpui::UnderlineStyle {
                    thickness: px(1.),
                    color: Some(look.link),
                    wavy: false,
                });
            }
            Some(_) => {
                style.color = Some(look.link);
                style.underline = Some(gpui::UnderlineStyle {
                    thickness: px(1.),
                    color: Some(look.link),
                    wavy: false,
                });
            }
            None => {}
        }
        if span.style.bold || bold {
            style.font_weight = Some(FontWeight::BOLD);
        }
        if span.style.italic {
            style.font_style = Some(FontStyle::Italic);
        }
        if span.style.strike {
            style.strikethrough = Some(StrikethroughStyle {
                thickness: px(1.),
                color: None,
            });
        }
        if span.style.code {
            style.background_color = Some(gpui::hsla(0., 0., 0.498, 0.22));
        }
        let start = text.len();
        text.push_str(&shown);
        let range = start..text.len();
        if span.style.code && !range.is_empty() {
            mono_ranges.push(range.clone());
        }
        if style != HighlightStyle::default() && !range.is_empty() {
            highlights.push((range.clone(), style));
        }
        if let Some(link) = &span.link {
            marks.push(Mark {
                range,
                link: link.clone(),
                pill,
            });
        }
    }
    (text, highlights, mono_ranges, marks)
}

/// A pull request's pill's colour by where it stands (widgets.PR_COLORS).
fn pr_color(state: Option<PrState>) -> Option<Hsla> {
    let hex = match state? {
        PrState::Open => 0x2da44e,
        PrState::Draft | PrState::Closed => 0x8a8f98,
        PrState::Merged => 0x8957e5,
    };
    Some(gpui::rgb(hex).into())
}

fn paragraph(id: impl Into<ElementId>, spans: &[Span], ctx: &Ctx, bold: bool) -> SelText {
    let (text, highlights, mono, marks) = styled(spans, ctx, bold);
    SelText::new(id, text, highlights, mono, marks, ctx)
}

fn plain_text(id: impl Into<ElementId>, text: &str, ctx: &Ctx) -> SelText {
    SelText::new(id, text.to_owned(), Vec::new(), Vec::new(), Vec::new(), ctx)
}

fn simple(text: &str) -> Vec<Span> {
    vec![Span {
        text: text.to_owned(),
        style: Default::default(),
        link: None,
    }]
}

// ------------------------------------------------------------------------------------------------ markdown

/// Markdown drawn as markdownview.MarkdownView draws it: a block each, 6px apart. key: its place, for ids.
pub fn markdown(key: &str, source: &str, ctx: &Ctx) -> Div {
    let blocks = markdown::parse(source, &ctx.paths, ctx.repo.as_deref());
    blocks_view(key, &blocks, ctx)
}

fn blocks_view(key: &str, blocks: &[Block], ctx: &Ctx) -> Div {
    let look = &ctx.look;
    let mut col = column().gap(px(6.));
    for (n, block) in blocks.iter().enumerate() {
        let id = SharedString::from(format!("{key}/{n}"));
        let el: AnyElement = match block {
            Block::Para(spans) => paragraph(id, spans, ctx, false).into_any_element(),
            Block::Heading(level, spans) => div()
                .text_size(px(look.body
                    * match level {
                        1 => 1.44,
                        2 => 1.2,
                        _ => 1.,
                    }))
                .child(paragraph(id, spans, ctx, true))
                .into_any_element(),
            Block::Item {
                depth,
                marker,
                spans,
            } => row_box()
                .items_start()
                .gap(px(6.))
                .ml(px(6. + 18. * *depth as f32))
                .child(
                    div()
                        .min_w(px(look.body * 1.1))
                        .flex()
                        .justify_end()
                        .opacity(0.7)
                        .font_weight(FontWeight::BOLD)
                        .child(marker.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(paragraph(id, spans, ctx, false).joint(Joint::Item(format!(
                            "{}{marker} ",
                            "  ".repeat(*depth)
                        )))),
                )
                .into_any_element(),
            Block::Quote(spans) => div()
                .border_l(px(3.))
                .border_color(look.fg.opacity(0.25))
                .pl(px(10.))
                .opacity(0.85)
                .child(paragraph(id, spans, ctx, false))
                .into_any_element(),
            Block::Rule => div().my(px(4.)).h(px(1.)).bg(look.rule).into_any_element(),
            Block::Code { lang, text } => {
                code_block(&id, text, lang, lang, "", false, ctx).into_any_element()
            }
            Block::Table(rows) => table(&id, rows, ctx).into_any_element(),
            Block::Image { alt, src } => md_image(&id, alt, src, ctx),
        };
        col = col.child(el);
    }
    col
}

/// A table (markdownview.markdown_table): its header bold on the raised fill, faint rules between rows, columns over
/// 40 characters sharing the chat's remaining width and wrapping, sideways scrolling when it still can't fit.
fn table(id: &str, rows: &[Vec<Vec<Span>>], ctx: &Ctx) -> impl IntoElement {
    let look = &ctx.look;
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    let char_w = look.body * 0.55;
    let max_chars: Vec<usize> = (0..width)
        .map(|c| {
            rows.iter()
                .map(|r| {
                    r.get(c)
                        .map_or(0, |cell| markdown::plain(cell).chars().count())
                })
                .max()
                .unwrap_or(0)
        })
        .collect();
    let short_sum: f32 = max_chars
        .iter()
        .filter(|&&n| n <= 40)
        .map(|&n| n.max(1) as f32 * char_w + 26.)
        .sum();
    let long_count = max_chars.iter().filter(|&&n| n > 40).count();
    let long_w = if long_count > 0 {
        ((ctx.chat_max - 4. - short_sum) / long_count as f32).max(40. * char_w + 26.)
    } else {
        0.
    };
    let widths: Vec<f32> = max_chars
        .iter()
        .map(|&n| {
            if n > 40 {
                long_w.min(n as f32 * char_w + 26.)
            } else {
                n.max(1) as f32 * char_w + 26.
            }
        })
        .collect();
    let total_w: f32 = widths.iter().sum::<f32>() + 2.;
    let mut grid = column()
        .w(px(total_w))
        .border_1()
        .border_color(look.rule)
        .rounded(px(8.))
        .overflow_hidden()
        .flex_none();
    for (r, cells) in rows.iter().enumerate() {
        let mut line = div().flex().flex_row();
        if r == 0 {
            line = line.bg(look.raised);
        } else if r + 1 < rows.len() {
            line = line.border_b_1().border_color(look.rule.opacity(0.5));
        }
        for c in 0..width {
            let cell = cells.get(c).cloned().unwrap_or_default();
            line = line.child(
                div()
                    .w(px(widths[c]))
                    .flex_none()
                    .px(px(12.))
                    .py(px(if r == 0 { 5. } else { 4. }))
                    .child(
                        paragraph(SharedString::from(format!("{id}/{r}/{c}")), &cell, ctx, r == 0)
                            .joint(Joint::Cell { table: block_of(id), row: r as i32 }),
                    ),
            );
        }
        grid = grid.child(line);
    }
    div()
        .id(SharedString::from(format!("{id}/table")))
        .my(px(2.))
        .overflow_x_scroll()
        .child(grid)
}

/// A still decoded once, shared and scaled to at most STILL_MAX (#742, #947).
pub(super) fn still_image(key: &str, data: &[u8]) -> Option<Arc<gpui::RenderImage>> {
    use std::sync::{Mutex, OnceLock};
    static STILLS: OnceLock<client_core::chat_chrome::Stills> = OnceLock::new();
    static RENDERED: OnceLock<Mutex<std::collections::HashMap<String, Arc<gpui::RenderImage>>>> =
        OnceLock::new();
    let cache = RENDERED.get_or_init(Default::default);
    if let Some(img) = cache.lock().ok()?.get(key).cloned() {
        return Some(img);
    }
    let still = STILLS
        .get_or_init(Default::default)
        .get(key, || Some(data.to_vec()))?;
    let rgba = image::RgbaImage::from_raw(still.width, still.height, still.rgba.clone())?;
    let rendered = super::skin::render_image(rgba);
    if let Ok(mut map) = cache.lock() {
        if map.len() > 256 {
            map.clear();
        }
        map.insert(key.to_owned(), Arc::clone(&rendered));
    }
    Some(rendered)
}

fn image_format(data: &[u8], media_type: Option<&str>) -> gpui::ImageFormat {
    use gpui::ImageFormat as F;
    match media_type.and_then(|m| m.strip_prefix("image/")) {
        Some("jpeg" | "jpg") => F::Jpeg,
        Some("gif") => F::Gif,
        Some("webp") => F::Webp,
        Some("svg+xml") => F::Svg,
        Some("bmp") => F::Bmp,
        Some("tiff") => F::Tiff,
        Some("png") => F::Png,
        _ => match data {
            [0xff, 0xd8, ..] => F::Jpeg,
            [b'G', b'I', b'F', ..] => F::Gif,
            [
                b'R',
                b'I',
                b'F',
                b'F',
                _,
                _,
                _,
                _,
                b'W',
                b'E',
                b'B',
                b'P',
                ..,
            ] => F::Webp,
            [b'B', b'M', ..] => F::Bmp,
            _ => F::Png,
        },
    }
}

fn image_source(data: &[u8], media_type: Option<&str>) -> gpui::ImageSource {
    use gpui::ImageFormat as F;
    let format = image_format(data, media_type);
    if !matches!(format, F::Gif | F::Svg) {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        data.hash(&mut h);
        let key = format!("still:{:x}", h.finish());
        if let Some(rendered) = still_image(&key, data) {
            return gpui::ImageSource::Render(rendered);
        }
    }
    gpui::ImageSource::Image(Arc::new(gpui::Image::from_bytes(format, data.to_vec())))
}

/// A picture's size as drawn: at most 480px on its longest side.
fn picture_size(data: &[u8]) -> (f32, f32) {
    let (w, h) = image_size(data).unwrap_or((480, 320));
    let k = (480. / w.max(h).max(1) as f32).min(1.);
    (w as f32 * k, h as f32 * k)
}

/// A PNG's, JPEG's or GIF's size from its header, without decoding it.
pub fn image_size(data: &[u8]) -> Option<(u32, u32)> {
    match data {
        [
            0x89,
            b'P',
            b'N',
            b'G',
            _,
            _,
            _,
            _,
            _,
            _,
            _,
            _,
            b'I',
            b'H',
            b'D',
            b'R',
            w0,
            w1,
            w2,
            w3,
            h0,
            h1,
            h2,
            h3,
            ..,
        ] => Some((
            u32::from_be_bytes([*w0, *w1, *w2, *w3]),
            u32::from_be_bytes([*h0, *h1, *h2, *h3]),
        )),
        [b'G', b'I', b'F', _, _, _, w0, w1, h0, h1, ..] => Some((
            u16::from_le_bytes([*w0, *w1]) as u32,
            u16::from_le_bytes([*h0, *h1]) as u32,
        )),
        [0xff, 0xd8, rest @ ..] => {
            let mut i = 0;
            while i + 9 < rest.len() {
                if rest[i] != 0xff {
                    i += 1;
                    continue;
                }
                let marker = rest[i + 1];
                let len = u16::from_be_bytes([rest[i + 2], rest[i + 3]]) as usize;
                if matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
                    let h = u16::from_be_bytes([rest[i + 5], rest[i + 6]]) as u32;
                    let w = u16::from_be_bytes([rest[i + 7], rest[i + 8]]) as u32;
                    return Some((w, h));
                }
                i += 2 + len;
            }
            None
        }
        _ => None,
    }
}

/// A picture, 6px corners, clicked to the large view (imageviews.image_widget).
fn picture_view(
    id: &str,
    picture: &Picture,
    all: Vec<Picture>,
    at: usize,
    ctx: &Ctx,
    name: &str,
) -> impl IntoElement {
    let (w, h) = picture_size(&picture.data);
    let name = if name.is_empty() {
        say("images.unnamed", &[])
    } else {
        name.to_owned()
    };
    let tip = say("images.click_tip", &[("name", name.into())]);
    div()
        .id(SharedString::from(format!("{id}/pic")))
        .w(px(w))
        .h(px(h))
        .rounded(px(6.))
        .overflow_hidden()
        .cursor(CursorStyle::PointingHand)
        .child(img(image_source(&picture.data, picture.media_type.as_deref())).size_full())
        .tooltip(move |window, cx| {
            gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
        })
        .on_click(ctx.on(move || Act::View(all.clone(), at)))
}

/// An image a reply embeds alone on its line: its path as the link that opens it, the picture under it; a web image,
/// or one that can't be read, "Image: <alt>".
fn md_image(id: &str, alt: &str, src: &str, ctx: &Ctx) -> AnyElement {
    if let Some((path, _)) = ctx.paths.resolve_link(src)
        && let Ok(data) = std::fs::read(&path)
        && image_size(&data).is_some()
    {
        let link = Link::File {
            path: path.clone(),
            line: None,
        };
        let spans = vec![Span {
            text: src.to_owned(),
            style: Default::default(),
            link: Some(link),
        }];
        let picture = Picture {
            data: data.into(),
            path: Some(path),
            media_type: None,
        };
        return column()
            .gap(px(4.))
            .child(div().overflow_x_hidden().child(paragraph(
                SharedString::from(format!("{id}/path")),
                &spans,
                ctx,
                false,
            )))
            .child(picture_view(
                id,
                &picture,
                vec![picture.clone()],
                0,
                ctx,
                alt,
            ))
            .into_any_element();
    }
    let link = model::links::classify(src, &ctx.paths).unwrap_or(Link::Web(src.to_owned()));
    let words = say(
        "images.link",
        &[("link", if alt.is_empty() { src } else { alt }.into())],
    );
    paragraph(
        SharedString::from(id.to_owned()),
        &[Span {
            text: words,
            style: Default::default(),
            link: Some(link),
        }],
        ctx,
        false,
    )
    .into_any_element()
}

// ------------------------------------------------------------------------------------------------ code

fn code_highlights(
    text: &str,
    spans: &[(Range<usize>, Tok)],
    dark: bool,
) -> Vec<(Range<usize>, HighlightStyle)> {
    spans
        .iter()
        .filter(|(r, _)| {
            r.end <= text.len() && text.is_char_boundary(r.start) && text.is_char_boundary(r.end)
        })
        .map(|(r, tok)| {
            let look = tok.look(dark);
            let mut style = HighlightStyle::default();
            if let Some(rgb) = look.rgb {
                style.color = Some(gpui::rgb(rgb).into());
            }
            if look.bold {
                style.font_weight = Some(FontWeight::BOLD);
            }
            if look.italic {
                style.font_style = Some(FontStyle::Italic);
            }
            if look.alpha < 1.0 {
                style.fade_out = Some(1.0 - look.alpha);
            }
            (r.clone(), style)
        })
        .collect()
}

fn corner(id: &str, shown: &str, copied: String, ctx: &Ctx) -> impl IntoElement {
    let look = &ctx.look;
    row_box()
        .absolute()
        .top_0()
        .right_0()
        .gap(px(4.))
        .pl(px(18.))
        .pr(px(4.))
        .py(px(3.))
        .rounded_tr(px(look.code_radius))
        .bg(gpui::linear_gradient(
            90.,
            gpui::linear_color_stop(look.raised.opacity(0.), 0.),
            gpui::linear_color_stop(look.raised, 0.35),
        ))
        .when(!shown.is_empty(), |el| {
            el.child(
                div()
                    .text_size(px(look.mono_size * 0.8))
                    .opacity(0.5)
                    .child(shown.to_owned()),
            )
        })
        .child(
            div()
                .id(SharedString::from(format!("{id}/copy")))
                .size(px(22.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .opacity(0.75)
                .cursor(CursorStyle::PointingHand)
                .hover(|el| el.bg(look.fg.opacity(0.08)))
                .child(icon("adwaita/edit-copy-symbolic.svg").text_color(look.fg))
                .on_click(ctx.on(move || Act::Copy(copied.clone()))),
        )
}

/// A block of code (markdownview.CodeBlock): coloured as its language or file, in a scroller at most 2/3 of the chat
/// tall, its tag and Copy over its top right corner; numbered: a Read's output.
pub fn code_block(
    id: &str,
    code: &str,
    shown: &str,
    syntax: &str,
    path: &str,
    numbered: bool,
    ctx: &Ctx,
) -> impl IntoElement {
    let look = &ctx.look;
    let code = code.trim_end_matches('\n').to_owned();
    let spans = if numbered {
        highlight::numbered_spans(&code, path)
    } else {
        highlight::spans(&code, syntax, path)
    };
    let highlights = code_highlights(&code, &spans, look.dark);
    div()
        .relative()
        .rounded(px(look.code_radius))
        .bg(look.raised)
        .child(
            div()
                .id(SharedString::from(format!("{id}/scroll")))
                .max_h(px(look.code_max))
                .overflow_scroll()
                .child(
                    div()
                        .px(px(8.))
                        .py(px(6.))
                        .font_family(look.mono.clone())
                        .text_size(px(look.mono_size))
                        .line_height(relative(1.25))
                        .whitespace_nowrap()
                        .child(SelText::new(
                            SharedString::from(format!("{id}/text")),
                            code.clone(),
                            highlights,
                            Vec::new(),
                            Vec::new(),
                            ctx,
                        )),
                ),
        )
        .child(corner(id, shown, code, ctx))
}

/// An edit's change (markdownview.diff_block): the old lines on red, the new on green, coloured as the file's code.
pub fn diff_block(id: &str, old: &str, new: &str, path: &str, ctx: &Ctx) -> impl IntoElement {
    let look = &ctx.look;
    let mut lines: Vec<(Option<Hsla>, &str)> = old.lines().map(|l| (Some(look.del), l)).collect();
    lines.extend(new.lines().map(|l| (Some(look.add), l)));
    if lines.is_empty() {
        lines.push((None, ""));
    }
    let mut col = column()
        .py(px(6.))
        .font_family(look.mono.clone())
        .text_size(px(look.mono_size));
    for (n, (bg, line)) in lines.iter().enumerate() {
        let highlights = code_highlights(line, &highlight::spans(line, "", path), look.dark);
        col = col.child(
            div()
                .px(px(8.))
                .whitespace_nowrap()
                .when_some(*bg, |el, bg| el.bg(bg))
                .child(
                    SelText::new(SharedString::from(format!("{id}/{n}")), (*line).to_owned(), highlights, Vec::new(), Vec::new(), ctx)
                        .joint(Joint::Diff { block: block_of(id) }),
                ),
        );
    }
    div()
        .relative()
        .rounded(px(look.code_radius))
        .bg(look.raised)
        .overflow_hidden()
        .child(
            div()
                .id(SharedString::from(format!("{id}/scroll")))
                .max_h(px(look.code_max))
                .overflow_scroll()
                .child(col),
        )
        .child(corner(id, "", format!("{old}\n{new}"), ctx))
}

// ------------------------------------------------------------------------------------------------ tool cards

fn toggle(
    id: String,
    word: String,
    open: bool,
    ctx: &Ctx,
    act: impl Fn() -> Act + 'static,
) -> impl IntoElement {
    let look = &ctx.look;
    div()
        .id(SharedString::from(id))
        .px(px(7.))
        .py(px(1.))
        .rounded(px(4.))
        .text_size(px(look.body * 0.85))
        .cursor(CursorStyle::PointingHand)
        .bg(look.fg.opacity(if open { 0.16 } else { 0.08 }))
        .hover(|el| el.bg(look.fg.opacity(if open { 0.2 } else { 0.12 })))
        .child(word)
        .on_click(ctx.on(act))
}

fn spinner(look: &Look) -> impl IntoElement {
    gpui_component::spinner::Spinner::new()
        .with_size(gpui_component::Size::Small)
        .color(look.fg)
}

fn input_part(id: &str, part: &InputPart, ctx: &Ctx) -> AnyElement {
    let look = &ctx.look;
    let dimmed = |text: &str| div().opacity(0.6).child(text.to_owned());
    match part {
        InputPart::Code { text, lang, path } => code_block(
            id,
            text,
            lang,
            if lang == "glob" { "" } else { lang },
            path,
            false,
            ctx,
        )
        .into_any_element(),
        InputPart::Diff { old, new, path } => {
            diff_block(id, old, new, path, ctx).into_any_element()
        }
        InputPart::Path { path, extra } => row_box()
            .gap(px(8.))
            .opacity(0.85)
            .child(
                div()
                    .font_family(look.mono.clone())
                    .text_size(px(look.mono_size))
                    .child(plain_text(SharedString::from(id.to_owned()), path, ctx)),
            )
            .when(!extra.is_empty(), |el| el.child(dimmed(extra)))
            .into_any_element(),
        InputPart::Text(text) => {
            plain_text(SharedString::from(id.to_owned()), text, ctx).into_any_element()
        }
        InputPart::Strong { text, dim } => row_box()
            .gap(px(8.))
            .child(paragraph(
                SharedString::from(id.to_owned()),
                &simple(text),
                ctx,
                !text.starts_with("  "),
            ))
            .when(!dim.is_empty(), |el| el.child(dimmed(dim)))
            .into_any_element(),
        InputPart::Markdown(text) => markdown(id, text, ctx).into_any_element(),
        InputPart::Link(url) => paragraph(
            SharedString::from(id.to_owned()),
            &[Span {
                text: url.clone(),
                style: Default::default(),
                link: Some(Link::Web(url.clone())),
            }],
            ctx,
            false,
        )
        .into_any_element(),
        InputPart::Todo { mark, text, done } => paragraph(
            SharedString::from(id.to_owned()),
            &[
                Span {
                    text: format!("{mark}  "),
                    style: Default::default(),
                    link: None,
                },
                Span {
                    text: text.clone(),
                    style: markdown::Style {
                        strike: *done,
                        ..Default::default()
                    },
                    link: None,
                },
            ],
            ctx,
            false,
        )
        .into_any_element(),
        InputPart::Rows(rows) => kv_rows(id, rows, ctx, 0).into_any_element(),
    }
}

fn kv_rows(id: &str, rows: &[(String, serde_json::Value)], ctx: &Ctx, depth: usize) -> Div {
    let look = &ctx.look;
    let mut col = column().gap(px(4.));
    for (r, (key, value)) in rows.iter().enumerate() {
        let id = format!("{id}/{r}");
        let v: AnyElement = match tool::value_text(value) {
            Some(text) => plain_text(SharedString::from(id.clone()), &text, ctx).into_any_element(),
            None => match value {
                serde_json::Value::String(text) => {
                    code_block(&id, text, "", "", "", false, ctx).into_any_element()
                }
                serde_json::Value::Object(map) if depth < 3 => kv_rows(
                    &id,
                    &map.iter()
                        .filter(|(_, v)| !v.is_null())
                        .map(|(k, v)| (tool::humanize(k), v.clone()))
                        .collect::<Vec<_>>(),
                    ctx,
                    depth + 1,
                )
                .into_any_element(),
                serde_json::Value::Array(items) if depth < 3 => {
                    let mut c = column().gap(px(6.));
                    for (n, item) in items.iter().enumerate() {
                        c = c.child(kv_rows(
                            &format!("{id}/{n}"),
                            &[(String::new(), item.clone())],
                            ctx,
                            depth + 1,
                        ));
                    }
                    c.into_any_element()
                }
                other => div()
                    .font_family(look.mono.clone())
                    .child(plain_text(
                        SharedString::from(id.clone()),
                        &other.to_string(),
                        ctx,
                    ))
                    .into_any_element(),
            },
        };
        col = col.child(
            row_box()
                .items_start()
                .gap(px(12.))
                .when(!key.is_empty(), |el| {
                    el.child(div().flex_none().text_color(look.dim).child(key.clone()))
                })
                .child(div().flex_1().min_w_0().child(v)),
        );
    }
    col
}

/// A tool call as toolcards.ToolCard draws it: one line (its name in bold, the toggles, a line on what it's for, a
/// spinner while it runs), and under it what the toggles open, its pictures and its artifact's line. A failed or
/// interrupted one is red, one asking you amber with its input opened and the buttons under it.
pub fn tool_card(call: &ToolCall, ctx: &Ctx) -> AnyElement {
    let look = &ctx.look;
    let id = call.id.clone();
    let border = if call.state.red() {
        look.error
    } else if call.asking.is_some() {
        look.warning
    } else {
        look.rule
    };
    let mut line = row_box().gap(px(8.)).child(
        div()
            .font_weight(FontWeight::BOLD)
            .flex_none()
            .when(call.title_cut(), |el| {
                el.max_w(px(look.body * 0.55 * 40.)).truncate()
            })
            .child(call.title()),
    );
    let mut toggles = row_box().gap(px(4.)).flex_none();
    let input_key = format!("{id}:input");
    let output_key = format!("{id}:output");
    let all = OPEN_ALL.get();
    let input_open = all || ctx.is_open(&input_key) || call.opened_to_ask();
    let output_open = all || ctx.is_open(&output_key);
    if call.has_input() {
        let (key, row) = (input_key.clone(), ctx.row);
        toggles = toggles.child(toggle(
            format!("{id}/in"),
            call.input_word(),
            input_open,
            ctx,
            move || Act::Toggle(key.clone(), row),
        ));
    }
    let output_word = call.output_word();
    if let Some(word) = &output_word {
        let (key, row) = (output_key.clone(), ctx.row);
        toggles = toggles.child(toggle(
            format!("{id}/out"),
            word.clone(),
            output_open,
            ctx,
            move || Act::Toggle(key.clone(), row),
        ));
    }
    if call.is_subagent() && call.state != ToolState::Error {
        let tid = id.clone();
        toggles = toggles.child(toggle(
            format!("{id}/view"),
            say("common.view", &[]),
            false,
            ctx,
            move || Act::Subagent(tid.clone()),
        ));
    }
    if call.offers_background(ctx.claude) {
        let tid = id.clone();
        toggles = toggles.child(toggle(
            format!("{id}/bg"),
            say("tool_calls.to_background", &[]),
            false,
            ctx,
            move || Act::Background(tid.clone()),
        ));
    }
    if call.is_mesh() {
        return mesh_card(call, ctx, toggles, input_open, output_open);
    }
    line = line.child(toggles);
    let summary = call.summary();
    let tail: Vec<String> = call.tail();
    let mut header = row_box().flex_1().min_w_0().gap(px(0.)).overflow_hidden();
    if !summary.is_empty() {
        let el: AnyElement = if let Some(path) = call.summary_image_link() {
            div()
                .id(SharedString::from(format!("{id}/sum")))
                .min_w_0()
                .truncate()
                .cursor(CursorStyle::PointingHand)
                .text_color(look.link)
                .underline()
                .child(summary.clone())
                .on_click(ctx.on(move || {
                    Act::Open(Link::File {
                        path: path.clone(),
                        line: None,
                    })
                }))
                .into_any_element()
        } else if call.summary_mono() {
            div()
                .font_family(look.mono.clone())
                .text_size(px(look.mono_size))
                .truncate()
                .child(summary.clone())
                .into_any_element()
        } else {
            div().truncate().child(summary.clone()).into_any_element()
        };
        header = header.child(div().min_w_0().overflow_hidden().child(el));
    }
    for t in tail {
        header = header.child(
            div()
                .flex_none()
                .ml(px(8.))
                .opacity(0.55)
                .child(format!("· {t}")),
        );
    }
    line = line.child(header);
    if call.state.spins() && call.asking.is_none() {
        line = line.child(spinner(look));
    }
    // (its ask in the call's place while it's in the Inbox, drawn as a call is: inboxview.AskInChat)
    let ask_call = call.ask.as_ref().and(call.inbox.as_ref());
    let mut card = if ask_call.is_some() {
        column()
    } else {
        column()
            .border_1()
            .border_color(border)
            .rounded(px(look.card_radius))
            .px(px(10.))
            .py(px(6.))
            .child(line)
    };
    if input_open && call.has_input() {
        let mut col = column().gap(px(6.)).mt(px(6.)).mb(px(2.));
        for (n, part) in tool::input_view(&call.name, &call.input).iter().enumerate() {
            col = col.child(input_part(&format!("{id}/in/{n}"), part, ctx));
        }
        card = card.child(col);
    }
    if output_open && output_word.is_some() {
        // (under the empty box a subagent's messages go in: toolcards.output_boxes' spacing)
        card = card.child(output_col(call, ctx).mt(px(12.)).mb(px(2.)));
    }
    if call.has_media() {
        let mut media = column().gap(px(6.)).mt(px(6.)).mb(px(2.));
        for (i, picture) in call.pictures.iter().enumerate() {
            media = media.child(picture_view(
                &format!("{id}/pic/{i}"),
                picture,
                call.pictures.clone(),
                i,
                ctx,
                picture.path.as_deref().unwrap_or(""),
            ));
        }
        for _ in 0..call.undecoded {
            media = media.child(div().child(say("tool_calls.image_not_decoded", &[])));
        }
        if let Some(artifact) = &call.artifact {
            media = media.child(artifact_line(
                &format!("{id}/artifact"),
                &artifact.url,
                &artifact.title,
                artifact.version,
                ctx,
                false,
            ));
        }
        card = card.child(media);
    }
    if let Some(shown) = ask_call {
        card = card.child(ask_card::in_chat(shown, ctx));
    } else if call.ask.is_some() && call.inbox_seen {
        card = card.child(ask_card::answered(ctx));
    }
    if call.asking.is_some() {
        card = card.child(ask_buttons(call, ctx));
    }
    card.into_any_element()
}

/// A card's output opened: each of its outputs, as markdown, a Read's numbered code, or code.
fn output_col(call: &ToolCall, ctx: &Ctx) -> Div {
    let id = &call.id;
    let read =
        (call.base() == "Read").then(|| call.input["file_path"].as_str().unwrap_or("").to_owned());
    let mut col = column().gap(px(6.));
    for (n, out) in call.outputs.iter().enumerate() {
        let key = format!("{id}/out/{n}");
        col = col.child(if out.markdown {
            markdown(&key, &out.text, ctx).into_any_element()
        } else if let Some(path) = &read {
            code_block(&key, &out.text, "", "", path, true, ctx).into_any_element()
        } else {
            code_block(&key, &out.text, &out.lang, "", "", false, ctx).into_any_element()
        });
    }
    col
}

/// The 16px status mark tool cards and groups share (widgets._status_icon): a spinner while it runs, ✓, ✗, or a
/// dim stop for one its turn ended before.
fn status_icon(state: ToolState, look: &Look) -> AnyElement {
    let slot = div()
        .size(px(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center();
    match state {
        ToolState::Running | ToolState::Background => slot.child(spinner(look)).into_any_element(),
        ToolState::Interrupted => slot
            .child(icon("adwaita/process-stop-symbolic.svg").text_color(look.fg.opacity(0.55)))
            .into_any_element(),
        ToolState::Error => slot
            .child(icon("adwaita/window-close-symbolic.svg").text_color(look.error))
            .into_any_element(),
        ToolState::Done => slot
            .child(icon("adwaita/object-select-symbolic.svg").text_color(look.success))
            .into_any_element(),
    }
}

/// A mesh chat call's card (windowremote.MeshCard): [mark] its chat's title over its host, model and how the call
/// went, its toggle (Prompt / Message), ›; the whole line opening that chat. A message is the bubble it went in
/// instead ("to" its chat at its top, at the left), its line and frame back only while it's asked about; under it all,
/// what the chat said back.
fn mesh_card(
    call: &ToolCall,
    ctx: &Ctx,
    toggles: Div,
    input_open: bool,
    output_open: bool,
) -> AnyElement {
    let look = &ctx.look;
    let id = call.id.clone();
    let found = call.listed.clone();
    let head = call.mesh_head(found.as_ref().map(|(_, l)| l));
    let message = call.base() == "message_chat";
    let plain = message && call.asking.is_none();
    let border = if call.state.red() && call.failure.is_none() {
        look.error
    } else if call.asking.is_some() {
        look.warning
    } else {
        look.rule
    };
    let open_act = {
        let (found, title, host) = (found.clone(), head.title.clone(), head.host.clone());
        let running = call.state == ToolState::Running;
        move || match &found {
            Some((item, _)) => Act::OpenChat(item.clone()),
            None => Act::Toast(match &host {
                Some(h) if !running => say(
                    "mesh_cards.not_listed_toast_on",
                    &[
                        ("title", title.as_str().into()),
                        ("host", h.as_str().into()),
                    ],
                ),
                _ => say(
                    "mesh_cards.not_listed_toast",
                    &[("title", title.as_str().into())],
                ),
            }),
        }
    };
    let mut frame = column();
    if !plain {
        frame = frame
            .border_1()
            .border_color(border)
            .rounded(px(look.card_radius));
    }
    if message {
        let mut how = head.how.clone();
        if call.failure.is_some() {
            how.push(say("senders.not_sent", &[]));
        }
        if call.state == ToolState::Running {
            how.push(say(
                if call.input["wait"] != serde_json::Value::Bool(false) {
                    "senders.waiting_answer"
                } else {
                    "senders.sending"
                },
                &[],
            ));
        }
        let to = say("senders.to_who", &[("who", head.title.as_str().into())]);
        let mut who = match &head.host {
            Some(host) => say(
                "senders.on",
                &[("who", to.into()), ("where", host.as_str().into())],
            ),
            None => to,
        };
        for bit in how {
            who.push_str(&format!(" · {bit}"));
        }
        let turn = Turn {
            text: call.mesh_said(),
            outgoing: true,
            ..Default::default()
        };
        let face = found
            .as_ref()
            .and_then(|(_, l)| l.bot.as_ref())
            .map(|_| head.title.clone());
        // (an AgentBubble, outgoing: grey as another's message is, at the left, who it went to at its top)
        let bubble = self_start(column())
            .max_w(relative(0.86))
            .rounded(px(look.bubble_radius))
            .px(px(12.))
            .py(px(8.))
            .bg(look.fg.opacity(0.07))
            .gap(px(6.))
            .child(
                row_box()
                    .id(SharedString::from(format!("{id}/to")))
                    .gap(px(6.))
                    .when_some(face, |el, name| {
                        el.child(
                            gpui_component::avatar::Avatar::new()
                                .name(SharedString::from(name))
                                .with_size(px(18.)),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(look.body * 0.85))
                            .text_color(look.fg.opacity(0.6))
                            .cursor(CursorStyle::PointingHand)
                            .child(who),
                    )
                    .on_click(ctx.on(open_act.clone())),
            )
            .child(sender_bubble(&format!("{id}/said"), &turn, ctx));
        frame = frame.child(bubble);
        if let Some(failure) = &call.failure {
            frame = frame.child(
                div()
                    .ml(px(4.))
                    .text_size(px(look.body * 0.85))
                    .text_color(look.error)
                    .child(failure.clone()),
            );
        }
    }
    if !plain {
        let mut texts = column().flex_1().min_w_0().child(
            div()
                .font_weight(FontWeight::BOLD)
                .truncate()
                .child(head.title.clone()),
        );
        texts = texts.child(
            div()
                .text_size(px(look.body * 0.85))
                .text_color(look.fg.opacity(0.55))
                .truncate()
                .child(head.sub.clone()),
        );
        let mut line = row_box()
            .id(SharedString::from(format!("{id}/head")))
            .gap(px(10.))
            .px(px(10.))
            .py(px(7.))
            .rounded(px(7.))
            .child(
                div()
                    .when(call.asking.is_some(), |el| el.opacity(0.))
                    .child(status_icon(head.mark, look)),
            )
            .child(texts)
            .child(if message { div() } else { toggles });
        if head.opens {
            line = line
                .cursor(CursorStyle::PointingHand)
                .hover(|el| el.bg(look.fg.opacity(0.05)))
                .child(icon("adwaita/go-next-symbolic.svg").text_color(look.fg.opacity(0.55)))
                .on_click(ctx.on(open_act));
        }
        if let Some(tip) = head.tip.clone() {
            line = line.tooltip(move |window, cx| {
                gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
            });
        }
        frame = frame.child(line);
        let mut under = column().px(px(10.));
        if input_open && call.has_input() && !message {
            let mut col = column().gap(px(6.)).mb(px(8.));
            for (n, part) in tool::input_view(&call.name, &call.input).iter().enumerate() {
                col = col.child(input_part(&format!("{id}/in/{n}"), part, ctx));
            }
            under = under.child(col);
        }
        if output_open && call.output_word().is_some() {
            under = under.child(output_col(call, ctx).mb(px(8.)));
        }
        if call.asking.is_some() {
            under = under.child(div().mb(px(8.)).child(ask_buttons(call, ctx)));
        }
        frame = frame.child(under);
    }
    let mut card = column().child(frame);
    if let Some((said, whole)) = call.mesh_answer() {
        let mut answer = column()
            .gap(px(4.))
            .mt(px(6.))
            .bg(look.raised)
            .rounded(px(look.bubble_radius))
            .px(px(12.))
            .py(px(8.));
        if !whole {
            answer = answer.child(div().opacity(0.6).child(say("mesh_cards.said_so_far", &[])));
        }
        card = card.child(answer.child(markdown(&format!("{id}/answer"), &said, ctx)));
    }
    card.into_any_element()
}

fn artifact_line(
    id: &str,
    url: &str,
    title: &str,
    version: Option<u64>,
    ctx: &Ctx,
    quiet: bool,
) -> AnyElement {
    let spans = vec![
        Span {
            text: "Published ".into(),
            style: Default::default(),
            link: None,
        },
        Span {
            text: title.to_owned(),
            style: Default::default(),
            link: Some(Link::Artifact(url.to_owned())),
        },
    ];
    row_box()
        .gap(px(8.))
        .when(quiet, |el| {
            el.text_size(px(ctx.look.body * 0.85)).opacity(0.6)
        })
        .child(paragraph(
            SharedString::from(id.to_owned()),
            &spans,
            ctx,
            false,
        ))
        .when_some(version, |el, v| {
            el.child(div().opacity(0.55).child(format!("v{v}")))
        })
        .into_any_element()
}

fn button(id: String, word: String, kind: Option<&'static str>) -> gpui_component::button::Button {
    use gpui_component::button::{Button, ButtonVariants};
    let b = Button::new(SharedString::from(id)).label(word).small();
    match kind {
        Some("suggested") => b.primary(),
        Some("destructive") => b.danger(),
        _ => b,
    }
}

/// Allow / Always allow <tool> / Deny under a card asking (PermissionPrompt), or AskUserQuestion's form.
fn ask_buttons(call: &ToolCall, ctx: &Ctx) -> AnyElement {
    if call.base() == "AskUserQuestion" {
        // (its host's ask of it, as the Inbox shows it, in the form's place once it's there: one form, #477)
        if let Some(shown) = &call.inbox {
            return div().mt(px(8.)).child(ask_card::in_chat(shown, ctx)).into_any_element();
        }
        return question_form(call, ctx);
    }
    let title = tool::describe(&call.name)
        .map(|(_, t)| t)
        .unwrap_or_else(|| call.base().to_owned());
    let mut row = row_box().gap(px(6.)).mt(px(8.));
    for (word, answer, kind) in [
        (say("common.allow", &[]), "allow", Some("suggested")),
        (
            say("asks.always_allow", &[("tool", title.into())]),
            "always",
            None,
        ),
        (say("common.deny", &[]), "deny", Some("destructive")),
    ] {
        let id = call.id.clone();
        row = row.child(
            button(format!("{}/{answer}", call.id), word, kind)
                .on_click(ctx.on(move || Act::Allow(id.clone(), answer))),
        );
    }
    row.into_any_element()
}

/// claude's AskUserQuestion as a form (toolcards.QuestionForm): each question's options (one, or several); Answer once
/// each has one, Skip. (Its picks are kept in the transcript's open state, under the call's id.)
fn question_form(call: &ToolCall, ctx: &Ctx) -> AnyElement {
    let look = &ctx.look;
    let mut form = column().gap(px(10.)).mt(px(8.));
    let mut answers = serde_json::Map::new();
    for (qn, q) in call.input["questions"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let Some(asked) = q["question"].as_str() else {
            continue;
        };
        let multi = q["multiSelect"] == true;
        let mut qbox = column().gap(px(4.)).child(
            row_box()
                .gap(px(8.))
                .when_some(q["header"].as_str().filter(|h| !h.is_empty()), |el, h| {
                    el.child(div().opacity(0.6).child(h.to_owned()))
                })
                .child(div().font_weight(FontWeight::BOLD).child(asked.to_owned())),
        );
        let mut chosen = Vec::new();
        for (on, option) in q["options"].as_array().into_iter().flatten().enumerate() {
            let label = option["label"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| option.to_string());
            let key = format!("{}:pick:{qn}:{on}", call.id);
            let picked = ctx.is_open(&key);
            if picked {
                chosen.push(label.clone());
            }
            let (row, open, k, qkeys) = (
                ctx.row,
                Rc::clone(&ctx.open),
                key.clone(),
                (0..q["options"].as_array().map_or(0, Vec::len))
                    .map(|o| format!("{}:pick:{qn}:{o}", call.id))
                    .collect::<Vec<_>>(),
            );
            let act = Rc::clone(&ctx.act);
            qbox = qbox.child(
                row_box()
                    .id(SharedString::from(key.clone()))
                    .items_start()
                    .gap(px(8.))
                    .cursor(CursorStyle::PointingHand)
                    .child(
                        div()
                            .mt(px(3.))
                            .size(px(14.))
                            .flex_none()
                            .border_1()
                            .border_color(look.fg.opacity(0.5))
                            .when(!multi, |el| el.rounded_full())
                            .when(multi, |el| el.rounded(px(3.)))
                            .when(picked, |el| {
                                el.bg(look.accent_bg).border_color(look.accent_bg)
                            }),
                    )
                    .child(column().child(label.clone()).when_some(
                        option["description"].as_str().filter(|d| !d.is_empty()),
                        |el, d| el.child(div().text_color(look.dim).child(d.to_owned())),
                    ))
                    .on_click(move |_, window, cx| {
                        {
                            let mut open = open.borrow_mut();
                            if multi {
                                if !open.remove(&k) {
                                    open.insert(k.clone());
                                }
                            } else {
                                for other in &qkeys {
                                    open.remove(other);
                                }
                                open.insert(k.clone());
                            }
                        }
                        act(Act::Toggle(String::new(), row), window, cx);
                    }),
            );
        }
        answers.insert(asked.to_owned(), chosen.join(", ").into());
        form = form.child(qbox);
    }
    let ready = answers
        .values()
        .all(|v| v.as_str().is_some_and(|s| !s.is_empty()));
    let (id, id2) = (call.id.clone(), call.id.clone());
    let answers = serde_json::Value::Object(answers);
    form = form.child(
        row_box()
            .gap(px(6.))
            .child(
                button(
                    format!("{id}/answer"),
                    say("asks.answer", &[]),
                    Some("suggested"),
                )
                .disabled(!ready)
                .on_click(ctx.on(move || Act::Answer(id.clone(), answers.clone()))),
            )
            .child(
                button(format!("{id2}/skip"), say("asks.skip", &[]), None)
                    .on_click(ctx.on(move || Act::Allow(id2.clone(), "deny"))),
            ),
    );
    form.into_any_element()
}

/// A fold's line (widgets.Disclosure): an arrow, its label, what it opens under it.
fn fold(
    id: &str,
    label: String,
    key: String,
    opens: bool,
    spin: bool,
    ctx: &Ctx,
    body: impl FnOnce() -> AnyElement,
) -> AnyElement {
    let look = &ctx.look;
    let open = OPEN_ALL.get() || ctx.is_open(&key) != opens;
    let row = ctx.row;
    column()
        .py(px(2.))
        .child(
            row_box()
                .gap(px(8.))
                .child(
                    row_box()
                        .id(SharedString::from(format!("{id}/fold")))
                        .gap(px(2.))
                        .px(px(4.))
                        .py(px(2.))
                        .rounded(px(5.))
                        .cursor(CursorStyle::PointingHand)
                        .hover(|el| el.bg(look.fg.opacity(0.06)))
                        .child(
                            icon(if open {
                                "adwaita/pan-down-symbolic.svg"
                            } else {
                                "adwaita/pan-end-symbolic.svg"
                            })
                            .text_color(look.fg)
                            .opacity(0.75),
                        )
                        .child(div().opacity(0.8).child(label))
                        .on_click(ctx.on(move || Act::Toggle(key.clone(), row))),
                )
                .when(spin, |el| el.child(spinner(look))),
        )
        .when(open, |el| el.child(div().mt(px(4.)).child(body())))
        .into_any_element()
}

// ------------------------------------------------------------------------------------------------ turns

fn bubble_body(id: &str, turn: &Turn, ctx: &Ctx) -> Div {
    let pictures: Vec<Picture> = turn
        .attachments
        .iter()
        .filter_map(|a| match a {
            Attachment::Image(p) => Some(p.clone()),
            _ => None,
        })
        .collect();
    let mut col = by_words(column()).gap(px(6.));
    if !turn.attachments.is_empty() {
        let mut row = by_words(row_box()).gap(px(6.)).flex_wrap();
        let mut i = 0;
        for (n, a) in turn.attachments.iter().enumerate() {
            match a {
                Attachment::Image(p) => {
                    let (all, at) = (pictures.clone(), i);
                    row = row.child(
                        div()
                            .id(SharedString::from(format!("{id}/thumb/{n}")))
                            .size(px(96.))
                            .rounded(px(6.))
                            .overflow_hidden()
                            .cursor(CursorStyle::PointingHand)
                            .child(
                                img(image_source(&p.data, p.media_type.as_deref()))
                                    .size_full()
                                    .object_fit(gpui::ObjectFit::Cover),
                            )
                            .on_click(ctx.on(move || Act::View(all.clone(), at))),
                    );
                    i += 1;
                }
                Attachment::Document(name) => {
                    row = row.child(
                        row_box()
                            .gap(px(4.))
                            .bg(ctx.look.raised)
                            .rounded(px(ctx.look.card_radius))
                            .pl(px(4.))
                            .pr(px(6.))
                            .py(px(2.))
                            .child(
                                icon("adwaita/x-office-document-symbolic.svg")
                                    .text_color(ctx.look.fg),
                            )
                            .child(name.clone()),
                    );
                }
            }
        }
        col = col.child(row);
    }
    if !turn.text.trim().is_empty() {
        col = col.child(by_words(markdown(&format!("{id}/md"), &turn.text, ctx)));
    }
    col
}

/// A message of yours (chatparts.UserTurn): its bubble at the right, the revert button showing just left of it with
/// the pointer on the row.
fn user_turn(id: &str, turn: &Turn, ctx: &Ctx) -> AnyElement {
    let look = &ctx.look;
    let sender = turn.sender.is_some();
    let bubble = if sender {
        sender_bubble(id, turn, ctx)
    } else {
        bubble_body(id, turn, ctx)
    };
    let bubble = div()
        .max_w(relative(0.86))
        .rounded(px(look.bubble_radius))
        .px(px(12.))
        .py(px(8.))
        .bg(if sender {
            look.fg.opacity(0.07)
        } else {
            look.accent_bg.opacity(0.15)
        })
        .child(bubble);
    let group = SharedString::from(format!("{id}/row"));
    let can = turn.uuid.is_some() && ctx.can_revert;
    let uuid = turn.uuid.clone().unwrap_or_default();
    row_box()
        .group(group.clone())
        .w_full()
        .items_end()
        .justify_end()
        .gap(px(6.))
        .when(can, |el| {
            el.child(
                div()
                    .id(SharedString::from(format!("{id}/revert")))
                    .mb(px(8. + 21. / 2. - 12.))
                    .size(px(24.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor(CursorStyle::PointingHand)
                    .opacity(0.)
                    .group_hover(group.clone(), |el| el.opacity(1.))
                    .hover(|el| el.bg(look.fg.opacity(0.08)))
                    .child(
                        icon("adwaita/view-refresh-symbolic.svg")
                            .size(px(12.))
                            .text_color(look.fg.opacity(0.6)),
                    )
                    .tooltip(|window, cx| {
                        gpui_component::tooltip::Tooltip::new(say("chat_turns.revert", &[]))
                            .build(window, cx)
                    })
                    .on_click(ctx.on(move || Act::Revert(uuid.clone()))),
            )
        })
        .child(bubble)
        .into_any_element()
}

/// A message from another than you (SenderTurn): who it's from at its top, its words cut at 160px with Show more.
fn sender_bubble(id: &str, turn: &Turn, ctx: &Ctx) -> Div {
    let look = &ctx.look;
    let key = format!("{id}:more");
    let open = ctx.is_open(&key);
    let mut col = by_words(column()).gap(px(6.));
    if let Some(sender) = &turn.sender {
        let who = sender.who();
        let mut line = if turn.outgoing {
            say("senders.to_who", &[("who", who.into())])
        } else {
            format!("from {who}")
        };
        if turn.not_sent.is_some() {
            line.push_str(&format!(" · {}", say("senders.not_sent", &[])));
        }
        col = col.child(
            by_words(row_box())
                .gap(px(6.))
                .when(!turn.outgoing, |el| el.justify_end())
                .when(sender.has_picture(), |el| {
                    el.child(
                        gpui_component::avatar::Avatar::new()
                            .name(SharedString::from(sender.name.clone().unwrap_or_default()))
                            .with_size(px(18.)),
                    )
                })
                .child(
                    div()
                        .text_size(px(look.body * 0.85))
                        .text_color(look.fg.opacity(0.6))
                        .child(line),
                ),
        );
    }
    let body = bubble_body(
        id,
        &Turn {
            sender: None,
            ..turn.clone()
        },
        ctx,
    );
    let long = turn.text.lines().count() > 7
        || turn.text.len() > 600
        || !turn.attachments.is_empty() && turn.text.len() > 300;
    col = col.child(
        div()
            .when(long && !open, |el| el.max_h(px(160.)).overflow_hidden())
            .child(body),
    );
    if long {
        let row = ctx.row;
        col = col.child(
            div()
                .id(SharedString::from(format!("{id}/more")))
                .cursor(CursorStyle::PointingHand)
                .text_color(look.link)
                .child(say(
                    if open {
                        "inbox.show_less"
                    } else {
                        "git.show_more"
                    },
                    &[],
                ))
                .on_click(ctx.on(move || Act::More(key.clone(), row))),
        );
    }
    if let Some(why) = &turn.not_sent {
        col = col.child(div().text_color(look.error).child(why.clone()));
    }
    col
}

fn start_prompt(id: &str, turn: &Turn, ctx: &Ctx) -> AnyElement {
    let look = &ctx.look;
    column()
        .gap(px(6.))
        .child(
            div()
                .text_size(px(look.body * 0.85))
                .font_weight(FontWeight::BOLD)
                .text_color(look.dim)
                .child(say("chat_turns.started_with_prompt", &[])),
        )
        .child(
            div()
                .id(SharedString::from(format!("{id}/prompt")))
                .max_h(px(260.))
                .overflow_y_scroll()
                .child(bubble_body(id, turn, ctx)),
        )
        .child(div().my(px(6.)).h(px(1.)).bg(look.rule))
        .into_any_element()
}

fn sysnote(look: &Look) -> Div {
    div().text_size(px(look.body * 0.85)).opacity(0.6)
}

fn note(id: &str, text: &str, link: Option<&(Link, String)>, ctx: &Ctx) -> AnyElement {
    let mut spans = simple(text);
    if let Some((target, words)) = link {
        spans.push(Span {
            text: "  ".into(),
            style: Default::default(),
            link: None,
        });
        spans.push(Span {
            text: words.clone(),
            style: Default::default(),
            link: Some(target.clone()),
        });
    }
    sysnote(&ctx.look)
        .child(paragraph(
            SharedString::from(id.to_owned()),
            &spans,
            ctx,
            false,
        ))
        .into_any_element()
}

fn api_error(id: &str, text: &str, ctx: &Ctx) -> AnyElement {
    let spans = match text.strip_prefix("API Error") {
        Some(rest) => vec![
            Span {
                text: "API Error".into(),
                style: markdown::Style {
                    bold: true,
                    ..Default::default()
                },
                link: None,
            },
            Span {
                text: rest.to_owned(),
                style: Default::default(),
                link: None,
            },
        ],
        None => simple(text),
    };
    div()
        .mx(px(11.))
        .text_color(ctx.look.error)
        .child(paragraph(
            SharedString::from(id.to_owned()),
            &spans,
            ctx,
            false,
        ))
        .into_any_element()
}

fn summary_fold(id: &str, summary: &Summary, key: String, ctx: &Ctx) -> AnyElement {
    let (text, c) = (summary.text.clone(), ctx.clone());
    let id2 = id.to_owned();
    let tools = summary.tools.join(", ");
    div()
        .when(!tools.is_empty(), |el| el)
        .child(fold(
            id,
            say("compaction.summary", &[]),
            key,
            false,
            false,
            ctx,
            move || {
                div()
                    .ml(px(18.))
                    .mb(px(6.))
                    .child(markdown(&format!("{id2}/summary"), &text, &c))
                    .into_any_element()
            },
        ))
        .into_any_element()
}

fn compact_mark(
    id: &str,
    state: &Compaction,
    summary: Option<&Summary>,
    key: String,
    ctx: &Ctx,
) -> AnyElement {
    let look = &ctx.look;
    let (text, error, running) = match state {
        Compaction::Running(Some(n)) => (
            say("compaction.running_written", &[("written", (*n).into())]),
            false,
            true,
        ),
        Compaction::Running(None) => (say("compaction.running", &[]), false, true),
        Compaction::Done(text) => (text.clone(), false, false),
        Compaction::Failed(text) => (text.clone(), true, false),
    };
    let rule = || div().flex_1().h(px(1.)).bg(look.rule);
    column()
        .gap(px(2.))
        .my(px(6.))
        .child(
            row_box()
                .gap(px(10.))
                .child(rule())
                .child(
                    div()
                        .text_size(px(look.body * 0.85))
                        .when(!error, |el| el.opacity(0.6))
                        .when(error, |el| el.text_color(look.error))
                        .child(if running { format!("{text}…") } else { text }),
                )
                .child(rule()),
        )
        .when_some(summary, |el, s| el.child(summary_fold(id, s, key, ctx)))
        .into_any_element()
}

fn task_note(id: &str, note: &model::TaskNote, ctx: &Ctx) -> AnyElement {
    let spans = vec![
        Span {
            text: note.what.clone(),
            style: markdown::Style {
                bold: true,
                ..Default::default()
            },
            link: None,
        },
        Span {
            text: format!(" · {} — {}", note.description, note.ending),
            style: Default::default(),
            link: None,
        },
    ];
    div()
        .text_color(if note.failed {
            ctx.look.error
        } else {
            ctx.look.dim
        })
        .child(paragraph(
            SharedString::from(id.to_owned()),
            &spans,
            ctx,
            false,
        ))
        .into_any_element()
}

fn login_card(id: &str, login: &model::Login, ctx: &Ctx) -> AnyElement {
    let look = &ctx.look;
    let line = login.line();
    column()
        .gap(px(6.))
        .border_1()
        .border_color(look.warning)
        .rounded(px(look.card_radius))
        .px(px(12.))
        .py(px(8.))
        .child(div().font_weight(FontWeight::BOLD).child(login.title()))
        .when(!line.is_empty(), |el| {
            el.child(div().text_color(look.dim).child(line))
        })
        .when_some(login.page_line(), |el, (words, link, url)| {
            // (the sign-in page: opened in the browser here, its link to open it again; another machine's, its link)
            let mut spans = Vec::new();
            for (n, part) in words.split('\0').enumerate() {
                if n > 0 {
                    spans.push(Span { text: link.clone(), style: Default::default(), link: Some(Link::Web(url.clone())) });
                }
                if !part.is_empty() {
                    spans.push(Span { text: part.to_owned(), style: Default::default(), link: None });
                }
            }
            el.child(paragraph(SharedString::from(format!("{id}/url")), &spans, ctx, false))
        })
        .when_some(LOGIN_INPUT.with_borrow(Clone::clone).filter(|_| login.code_box()), |el, input| {
            el.child(
                row_box()
                    .gap(px(6.))
                    .child(div().flex_1().child(gpui_component::input::Input::new(&input)))
                    .child(
                        button(format!("{id}/code"), say("common.continue", &[]), Some("suggested"))
                            .on_click(ctx.on(|| Act::LoginCode)),
                    ),
            )
        })
        .when(login.can_cancel(), |el| {
            el.child(div().child(
                button(format!("{id}/cancel"), say("common.cancel", &[]), None).on_click(ctx.on(|| Act::LoginCancel)),
            ))
        })
        .when_some(login.button(), |el, word| {
            el.child(
                button(format!("{id}/sign-in"), word, Some("suggested"))
                    .on_click(ctx.on(|| Act::SignIn)),
            )
        })
        .into_any_element()
}

fn cut_short(id: &str, continuing: bool, ctx: &Ctx) -> AnyElement {
    let look = &ctx.look;
    let row = row_box().gap(px(8.)).mt(px(2.));
    if continuing {
        return row
            .child(spinner(look))
            .child(
                div()
                    .text_color(look.dim)
                    .child(say("cut_short.continuing", &[])),
            )
            .into_any_element();
    }
    row.child(div().text_color(look.dim).child(say("cut_short.line", &[])))
        .child(
            button(format!("{id}/continue"), say("common.continue", &[]), None)
                .on_click(ctx.on(|| Act::Continue)),
        )
        .into_any_element()
}

/// One item drawn.
pub fn item(item: &Item, index: usize, ctx: &Ctx) -> AnyElement {
    let id = format!("item{index}");
    match item {
        Item::User(turn) => user_turn(&id, turn, ctx),
        Item::StartPrompt(turn) => start_prompt(&id, turn, ctx),
        Item::Reply { text, .. } => markdown(&id, text, ctx).into_any_element(),
        Item::Thinking { text, .. } => markdown(&id, text, ctx).opacity(0.62).into_any_element(),
        Item::Tool(call) => tool_card(call, ctx),
        Item::ApiError(text) => api_error(&id, text, ctx),
        Item::Note { text, link } => note(&id, text, link.as_ref(), ctx),
        Item::Compact { state, summary } => compact_mark(
            &id,
            state,
            summary.as_ref(),
            format!("summary:{index}"),
            ctx,
        ),
        Item::LoneSummary(summary) => summary_fold(&id, summary, format!("summary:{index}"), ctx),
        Item::TaskNote(note) => task_note(&id, note, ctx),
        Item::CiEvent { title, text } => {
            let (text, c, id2) = (text.clone(), ctx.clone(), id.clone());
            sysnote(&ctx.look)
                .child(fold(
                    &id,
                    title.clone(),
                    format!("ci:{index}"),
                    false,
                    false,
                    ctx,
                    move || markdown(&format!("{id2}/ci"), &text, &c).into_any_element(),
                ))
                .into_any_element()
        }
        Item::Artifact { url, title } => artifact_line(&id, url, title, None, ctx, true),
        Item::Login(login) => login_card(&id, login, ctx),
        Item::CutShort { continuing } => cut_short(&id, *continuing, ctx),
    }
}

/// One row drawn: an item, a group of calls ("› 5 tool calls, 1 failed"), or folded thoughts.
pub fn row(history: &History, row: &Row, ctx: &Ctx) -> AnyElement {
    match row {
        Row::One(i) => item(&history.items[*i], *i, ctx),
        Row::Group(_) => {
            let calls = history.calls(row);
            let (line, running) = model::group_line(&calls);
            let opens = model::group_opens(&calls);
            let first = calls.first().map_or(String::new(), |c| c.id.clone());
            let cards: Vec<ToolCall> = calls.into_iter().cloned().collect();
            let c = ctx.clone();
            // (a group that opens by itself, opened; a click closes it: the key then marks it closed)
            fold(
                &format!("group/{first}"),
                line,
                format!("group:{first}"),
                opens,
                running,
                ctx,
                move || {
                    let mut col = column().gap(px(4.));
                    for call in &cards {
                        col = col.child(tool_card(call, &c));
                    }
                    col.into_any_element()
                },
            )
        }
        Row::Thoughts(items) => {
            let texts: Vec<String> = items
                .iter()
                .filter_map(|i| match &history.items[*i] {
                    Item::Thinking { text, .. } => Some(text.clone()),
                    _ => None,
                })
                .collect();
            let line = model::thoughts_line(&texts.iter().map(String::as_str).collect::<Vec<_>>());
            let c = ctx.clone();
            let first = items[0];
            fold(
                &format!("thoughts/{first}"),
                line,
                format!("thoughts:{first}"),
                false,
                false,
                ctx,
                move || {
                    let mut col = column().gap(px(6.));
                    for (n, text) in texts.iter().enumerate() {
                        col = col.child(
                            markdown(&format!("thoughts/{first}/{n}"), text, &c).opacity(0.62),
                        );
                    }
                    col.into_any_element()
                },
            )
        }
    }
}

// ------------------------------------------------------------------------------------------------ the large view

/// A chat's pictures opened large over the window (lightbox.Lightbox): what's behind dimmed, fitted, zoomed (wheel,
/// + and −, 0 fits it again) and dragged about, ←/→ through them all, Esc or a click off it closing it. Its bar: the
/// file's name, its size and place, Copy, Show in folder, Open, close.
pub struct Lightbox {
    pub items: Vec<Picture>,
    pub index: usize,
    pub zoom: f32,
    pub pan: (f32, f32),
    pub opened: std::time::Instant,
}

impl Lightbox {
    pub fn new(items: Vec<Picture>, index: usize) -> Self {
        Self {
            index: index.min(items.len().saturating_sub(1)),
            items,
            zoom: 1.,
            pan: (0., 0.),
            opened: std::time::Instant::now(),
        }
    }

    pub fn current(&self) -> Option<&Picture> {
        self.items.get(self.index)
    }

    pub fn step(&mut self, delta: isize) {
        let n = self.items.len() as isize;
        if n > 1 {
            self.index = (self.index as isize + delta).rem_euclid(n) as usize;
            self.zoom = 1.;
            self.pan = (0., 0.);
        }
    }

    pub fn zoomed(&self) -> bool {
        self.zoom > 1.001
    }

    pub fn zoom_by(&mut self, k: f32) {
        self.zoom = (self.zoom * k).clamp(1., 8.);
        if !self.zoomed() {
            self.pan = (0., 0.);
        }
    }

    /// What the bar says beside the name: "1600×900 · 240 KB  ·  2 / 5  ·  200%".
    pub fn info(&self) -> String {
        let Some(p) = self.current() else {
            return String::new();
        };
        let mut parts = Vec::new();
        if let Some((w, h)) = image_size(&p.data) {
            parts.push(format!(
                "{w}×{h} · {}",
                bytes(Some(p.data.len() as i64), ByteStyle::Image, false)
            ));
        }
        if self.items.len() > 1 {
            parts.push(format!("{} / {}", self.index + 1, self.items.len()));
        }
        if self.zoomed() {
            parts.push(format!("{}%", (self.zoom * 100.).round()));
        }
        parts.join("  ·  ")
    }

    pub fn title(&self) -> String {
        self.current()
            .and_then(|p| p.path.as_deref())
            .and_then(|p| std::path::Path::new(p).file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| say("images.untitled", &[]))
    }

    /// The view drawn over the window (size: the window's), its buttons' acts by name ("copy", "folder", "open",
    /// "close", "prev", "next").
    pub fn view(
        &self,
        size: gpui::Size<Pixels>,
        on: Rc<dyn Fn(&'static str, &mut Window, &mut App)>,
    ) -> AnyElement {
        let Some(p) = self.current() else {
            return div().into_any_element();
        };
        let shown = (self.opened.elapsed().as_secs_f32() / 0.24).min(1.);
        let t = 1. - (1. - shown).powi(3);
        let (iw, ih) = image_size(&p.data).map_or((800., 600.), |(w, h)| (w as f32, h as f32));
        let (room_w, room_h) = (
            f32::from(size.width) - 112.,
            f32::from(size.height) - 46. - 48.,
        );
        let mut k = (room_w / iw).min(room_h / ih);
        if iw.max(ih) < 400. {
            k = k.min(1.);
        }
        let k = k * self.zoom * (1. - 0.08 * (1. - t));
        let (w, h) = (iw * k, ih * k);
        let white = gpui::white();
        let button = |name: &'static str, word: String, tip: String| {
            let on = Rc::clone(&on);
            div()
                .id(name)
                .px(px(10.))
                .py(px(4.))
                .rounded(px(6.))
                .bg(white.opacity(0.1))
                .hover(|el| el.bg(white.opacity(0.18)))
                .cursor(CursorStyle::PointingHand)
                .child(word)
                .tooltip(move |window, cx| {
                    gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                })
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    on(name, window, cx)
                })
        };
        let arrow = |name: &'static str, path: &'static str| {
            let on = Rc::clone(&on);
            div()
                .id(name)
                .size(px(44.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::black().opacity(0.55))
                .cursor(CursorStyle::PointingHand)
                .child(icon(path).text_color(white))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    on(name, window, cx)
                })
        };
        let has_folder = p
            .path
            .as_deref()
            .is_some_and(|f| std::path::Path::new(f).exists());
        let several = self.items.len() > 1 && !self.zoomed();
        let close = Rc::clone(&on);
        div()
            .id("lightbox")
            .absolute()
            .inset_0()
            .bg(gpui::black().opacity(0.94 * t))
            .text_color(white)
            .flex()
            .flex_col()
            .on_click(move |_, window, cx| close("close", window, cx))
            .child(
                row_box()
                    .gap(px(8.))
                    .pl(px(16.))
                    .pr(px(12.))
                    .pt(px(10.))
                    .pb(px(6.))
                    .opacity(t * t)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::BOLD)
                            .child(self.title()),
                    )
                    .child(div().text_color(white.opacity(0.7)).child(self.info()))
                    .child(button(
                        "copy",
                        say("common.copy", &[]),
                        say("images.copy_image", &[]),
                    ))
                    .when(has_folder, |el| {
                        el.child(button(
                            "folder",
                            say("images.show_in_folder", &[]),
                            say("images.open_its_folder", &[]),
                        ))
                    })
                    .child(button(
                        "open",
                        say("common.open", &[]),
                        say("images.open_with_the_default_app", &[]),
                    ))
                    .child(button("close", "✕".into(), say("images.close", &[]))),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .overflow_hidden()
                    .child(
                        div()
                            .id("lightbox-picture")
                            .absolute()
                            .left(px((f32::from(size.width) - w) / 2. + self.pan.0))
                            .top(px(
                                (f32::from(size.height) - 46. - h) / 2. + self.pan.1 - 16.
                            ))
                            .w(px(w))
                            .h(px(h))
                            .when(self.zoomed(), |el| el.cursor(CursorStyle::OpenHand))
                            .child(img(image_source(&p.data, p.media_type.as_deref())).size_full())
                            .on_click(|_, _, cx| cx.stop_propagation()),
                    )
                    .when(several, |el| {
                        el.child(
                            div()
                                .absolute()
                                .left(px(10.))
                                .top(relative(0.5))
                                .mt(px(-22.))
                                .child(arrow("prev", "adwaita/go-previous-symbolic.svg")),
                        )
                        .child(
                            div()
                                .absolute()
                                .right(px(10.))
                                .top(relative(0.5))
                                .mt(px(-22.))
                                .child(arrow("next", "adwaita/go-next-symbolic.svg")),
                        )
                    }),
            )
            .into_any_element()
    }
}

// ------------------------------------------------------------------------------------------------ the window's side

impl super::Shell {
    /// What a click in the transcript asked, done.
    pub(super) fn act(&mut self, act: Act, window: &mut Window, cx: &mut gpui::Context<Self>) {
        match act {
            Act::Open(Link::File { path, line }) if self.open_code(&path, line, cx) => {}
            Act::Open(link) => match &link {
                Link::Web(url)
                | Link::Artifact(url)
                | Link::Pr { url, .. }
                | Link::Issue { url, .. } => cx.open_url(url),
                Link::File { path, .. } => cx.open_with_system(std::path::Path::new(path)),
                Link::Git { .. } | Link::Signal(_) => {}
            },
            Act::LinkMenu { items, at } => {
                self.chrome.link_menu = Some((items, at));
                cx.notify();
            }
            Act::Copy(text) => cx.write_to_clipboard(gpui::ClipboardItem::new_string(text)),
            Act::OpenChat(item) => self.open_chat(item, window, cx),
            Act::Toast(text) => {
                self.chrome.toast(text, None, 4);
                cx.notify();
            }
            Act::Toggle(key, row) | Act::More(key, row) => {
                if !key.is_empty() {
                    let mut open = self.opened.borrow_mut();
                    if !open.remove(&key) {
                        open.insert(key);
                    }
                }
                if row < self.rows.len() {
                    self.list.splice(row..row + 1, 1);
                }
            }
            Act::View(pictures, at) => {
                self.lightbox = Some(Lightbox::new(pictures, at));
                // (its flight in: drawn again each frame for its first 240ms)
                let start = std::time::Instant::now();
                cx.spawn(async move |weak, cx| {
                    while start.elapsed() < std::time::Duration::from_millis(260) {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(16))
                            .await;
                        if weak.update(cx, |_, cx| cx.notify()).is_err() {
                            break;
                        }
                    }
                })
                .detach();
                window.focus(&self.transcript_focus);
            }
            Act::Allow(id, answer) => {
                let Some(call) = self.history.tool(&id).cloned() else {
                    return;
                };
                let Some(rid) = call.asking.clone() else {
                    return;
                };
                let response = model::act::permission(answer, &call.input);
                let tool = (answer == "always").then(|| call.name.clone());
                self.to_chat(cx, move |client, session| async move {
                    if let Some(tool) = tool {
                        model::act::always_allow(&client, &session, &tool).await?;
                    }
                    model::act::respond(&client, &session, &rid, response).await
                });
            }
            Act::Answer(id, answers) => {
                let Some(call) = self.history.tool(&id).cloned() else {
                    return;
                };
                let Some(rid) = call.asking.clone() else {
                    return;
                };
                let response = model::act::answers(&call.input, &answers);
                self.to_chat(cx, move |client, session| async move {
                    model::act::respond(&client, &session, &rid, response).await
                });
            }
            Act::Background(id) => {
                self.to_chat(cx, move |client, session| async move {
                    model::act::background(&client, &session, &id)
                        .await
                        .map(|_| ())
                });
            }
            Act::Continue => {
                let message = say("cut_short.message", &[]);
                self.to_chat(cx, move |client, session| async move {
                    client.send_chat(&session, &message).await
                });
            }
            Act::Revert(uuid) => self.revert_to(uuid, window, cx),
            Act::Ask(host, ask, act) => self.ask_act(host, ask, act, cx),
            Act::AskThen(host, ask, act, menu) => {
                self.opened.borrow_mut().remove(&menu);
                self.ask_act(host, ask, act, cx);
                self.redraw_rows();
            }
            Act::AskPress(host, ask, button) => {
                let Some(shown) = self.history.tool_calls().find_map(|c| c.inbox.clone().filter(|s| s.ask.id == ask))
                else {
                    return;
                };
                if !shown.live() {
                    return;
                }
                let values = ask_card::values(&shown);
                let version = shown.version();
                self.ask_act(host, ask, client_core::ask_card::Act::Press { button, values, version }, cx);
            }
            Act::Forward(host, ask, menu) => {
                let Some(shown) = self.history.tool_calls().find_map(|c| c.inbox.clone().filter(|s| s.ask.id == ask))
                else {
                    return;
                };
                self.opened.borrow_mut().remove(&menu);
                if let Some((bot, note)) = ask_card::forward_choice(&shown, &ask_card::bots(), window, cx) {
                    self.ask_act(host, ask, client_core::ask_card::Act::Forward { bot, note }, cx);
                }
                self.redraw_rows();
            }
            Act::Reply(to) => {
                ask_card::set_replying(Some(to));
                self.focus_box(window, cx);
            }
            Act::OpenAsk(host, ask) => {
                self.view.open_ask(client_core::state::HostItem { host, id: ask });
                cx.notify();
            }
            // (sign-in is the chat chrome's, the Subagents page the side panel's: not drawn here yet)
            Act::SignIn => self.sign_in(cx),
            Act::LoginCode => {
                let Some(input) = LOGIN_INPUT.with_borrow(Clone::clone) else { return };
                let code = input.read(cx).value().trim().to_owned();
                if !code.is_empty() && SIGNING.with_borrow(|s| s.as_ref().is_some_and(|s| s.paste(&code))) {
                    input.update(cx, |s, cx| s.set_value("", window, cx));
                    Rc::make_mut(&mut self.history).login_checking();
                    self.retake_rows();
                }
            }
            Act::LoginCancel => {
                if SIGNING.take().is_some() {
                    Rc::make_mut(&mut self.history).login_ended(None, Some(-15), None);
                    self.retake_rows();
                }
            }
            // (the Subagents page is the side panel's: not drawn here yet)
            Act::Subagent(_) => {}
        }
        cx.notify();
    }

    /// The sign-in card's button: Send again (what the failed turn sent, unless a turn's going), else claude auth
    /// login started on the chat's host on a connection of its own (chatinput._HostLogin), its lines taken in as they
    /// come; signed in, the chat's claude started again on it.
    fn sign_in(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(item) = self.view.selected_chat.clone() else { return };
        if self.history.login().is_some_and(|l| l.state == "signed_in") {
            let working = self.current().is_some_and(|c| c.state == Some(client_core::wire::types::SessionState::Working));
            if let Some(text) = self.history.retry_text().filter(|_| !working) {
                Rc::make_mut(&mut self.history).login_resent();
                self.retake_rows();
                self.to_chat(cx, move |client, session| async move { client.send_chat(&session, &text).await });
            }
            return;
        }
        let started = {
            let _in = self.runtime.enter();
            model::login::Signing::start(&self.network, &item.host, Some(&item.id), Vec::new())
        };
        let Some((signing, mut events)) = started else { return };
        SIGNING.replace(Some(signing));
        Rc::make_mut(&mut self.history).login_started();
        self.retake_rows();
        cx.spawn(async move |weak, cx| {
            while let Some(event) = events.recv().await {
                let done = matches!(event, model::login::Event::End { .. });
                let alive = weak
                    .update(cx, |this, cx| {
                        if this.history_key.as_ref() != Some(&item) {
                            return;
                        }
                        match event {
                            model::login::Event::Said(line) => {
                                if let Some(url) = Rc::make_mut(&mut this.history).login_heard(&line) {
                                    // (a host on this machine opens no browser: the page opened from here)
                                    cx.open_url(&url);
                                }
                            }
                            model::login::Event::End { why, code, who } => {
                                SIGNING.take();
                                Rc::make_mut(&mut this.history).login_ended(why, code, who);
                                if code == Some(0)
                                    && let Some(client) = this.network.client(&item.host)
                                {
                                    let session = item.id.clone();
                                    this.runtime
                                        .spawn(async move { model::login::restart(&client, &session).await });
                                }
                            }
                        }
                        this.retake_rows();
                        cx.notify();
                    })
                    .is_ok();
                if done || !alive {
                    return;
                }
            }
        })
        .detach();
    }

    /// Something done to an Inbox ask on its host; its host's refusal said, as the Inbox says it (a toast).
    fn ask_act(&mut self, host: String, ask: String, act: client_core::ask_card::Act, cx: &mut gpui::Context<Self>) {
        let network = self.network.clone();
        let task = self
            .runtime
            .spawn(async move { client_core::ask_card::run(&network, &host, &ask, act).await });
        cx.spawn(async move |weak, cx| {
            if let Ok(Err(why)) = task.await {
                let _ = weak.update(cx, |this, cx| {
                    this.chrome.toast(why, None, 4);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Every row drawn again (a menu of a card opened or closed, zoom changed, find changed).
    pub(super) fn redraw_rows(&mut self) {
        let top = self.list.logical_scroll_top();
        let n = self.list.item_count();
        self.list.splice(0..n, n);
        self.list.scroll_to(top);
    }

    /// The boxes the chat's asks' cards need, made before the rows are drawn (they need the window), a model's answer
    /// put in them, and the Bots there are.
    /// The chat kept at its reading place as its width changes (P823, windowview.note_view_anchor): the row at its top
    /// held, as far into it as it was (a fraction of its height, so a row that's grown or shrunk as it rewraps still
    /// starts where it was read from). Called a frame: once the list's laid out at a new width, put back.
    pub(super) fn hold_reading_place(&self) {
        thread_local! {
            /// The list's width, the row at its top and how far into it the top was, as last laid out.
            static LAST: std::cell::Cell<Option<(f32, usize, f32)>> = const { std::cell::Cell::new(None) };
        }
        let width = f32::from(self.list.viewport_bounds().size.width);
        let top = self.list.logical_scroll_top();
        let Some(height) = self.list.bounds_for_item(top.item_ix).map(|b| f32::from(b.size.height)).filter(|h| *h > 0.)
        else {
            return;
        };
        if let Some((was, row, fraction)) = LAST.get()
            && (was - width).abs() > 0.5
            && was > 0.
            && row == top.item_ix
            && row + 1 < self.list.item_count()
        {
            let offset = px((fraction * height).round());
            if (offset - top.offset_in_item).abs() > px(0.5) {
                self.list.scroll_to(gpui::ListOffset { item_ix: row, offset_in_item: offset });
            }
            LAST.set(Some((width, row, fraction)));
            return;
        }
        LAST.set(Some((width, top.item_ix, f32::from(top.offset_in_item) / height)));
    }

    /// An open compaction summary's heading pinned over the chat while it's read (chatparts.SummaryPin): shown while
    /// the row at the chat's top is an open summary scrolled past its heading; a click folds it, its mark at the top.
    pub(super) fn summary_pin(&self, cx: &mut gpui::Context<Self>) -> Option<AnyElement> {
        use gpui_component::ActiveTheme;
        let top = self.list.logical_scroll_top();
        let row = self.rows.get(top.item_ix)?;
        // (its summary's item, and how far down the row its heading is: under a compaction's mark, or at its top)
        let (index, heading) = row.items().iter().find_map(|&i| match self.history.items.get(i)? {
            Item::Compact { summary: Some(_), .. } => Some((i, 40.)),
            Item::LoneSummary(_) => Some((i, 8.)),
            _ => None,
        })?;
        let key = format!("summary:{index}");
        if !(OPEN_ALL.get() || self.opened.borrow().contains(&key)) || f32::from(top.offset_in_item) < heading {
            return None;
        }
        let theme = cx.theme().clone();
        let row_ix = top.item_ix;
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .px(px(18.))
                .pt(px(2.))
                .pb(px(4.))
                .bg(theme.list)
                .border_b_1()
                .border_color(theme.border)
                .child(
                    row_box()
                        .id("summary-pin")
                        .gap(px(2.))
                        .px(px(4.))
                        .py(px(2.))
                        .rounded(px(5.))
                        .cursor(CursorStyle::PointingHand)
                        .hover(|el| el.bg(theme.foreground.opacity(0.06)))
                        .child(icon("adwaita/pan-down-symbolic.svg").text_color(theme.foreground).opacity(0.75))
                        .child(div().opacity(0.8).child(say("compaction.summary", &[])))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.act(Act::Toggle(key.clone(), row_ix), window, cx);
                            this.list.scroll_to(gpui::ListOffset { item_ix: row_ix, offset_in_item: px(0.) });
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    pub(super) fn prepare_asks(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let shown: Vec<client_core::ask_card::Shown> =
            self.history.tool_calls().filter_map(|c| c.inbox.clone()).collect();
        for s in &shown {
            ask_card::prepare(s, window, cx);
            ask_card::fill(s, window, cx);
        }
        self.fetch_ask_media(&shown, window, cx);
        if self.history.login().is_some() && LOGIN_INPUT.with_borrow(Option::is_none) {
            let input = gpui::AppContext::new(cx, |cx| {
                gpui_component::input::InputState::new(window, cx).placeholder(say("sign_in.code_hint", &[]))
            });
            LOGIN_INPUT.replace(Some(input));
        }
        let bots = if shown.is_empty() { Vec::new() } else { self.network.read(client_core::ask_card::bots) };
        ask_card::prepare_all(bots, cx);
    }

    /// What's written sent to the ask being replied to (windowproc.send_reply), if one is and it's for it (not one of
    /// Baude's /commands): put back, and said, if its host won't take it. Whether it took it (send does nothing more).
    pub(super) fn send_reply(&mut self, text: &str, cx: &mut gpui::Context<Self>) -> bool {
        use client_core::ask_card::{Replying, act};
        let Some(to) = ask_card::replying() else { return false };
        let kept = self.composer.state.atts.clone();
        if !Replying::takes(text, kept.len()) {
            return false;
        }
        let Some(client) = self.network.client(&to.host) else { return false };
        let blocks: Vec<serde_json::Value> = kept.iter().filter_map(|a| a.block()).collect();
        self.put_box("", None, cx);
        self.composer.state.atts.clear();
        ask_card::set_replying(None);
        let (typed, ask) = (text.trim().to_owned(), to.ask.clone());
        let said = typed.clone();
        let task = self.runtime.spawn(async move { act::say(&client, &ask, &said, blocks).await });
        cx.spawn(async move |weak, cx| {
            if let Ok(Err(error)) = task.await {
                let _ = weak.update(cx, |this, cx| {
                    if this.box_text(cx).is_empty() {
                        // (what's been written since is kept)
                        this.put_box(&typed, None, cx);
                    }
                    if this.composer.state.atts.is_empty() {
                        this.composer.state.atts = kept;
                    }
                    this.chrome.toast(error.to_string(), None, 4);
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
        true
    }

    /// Something sent to the open chat's agent through its host; what goes wrong said in the status line.
    /// The chat's host's sender store fetched when it lists a newer one than is here (client.sync_senders): who
    /// messages not from you are from, their bubbles drawn again.
    pub(super) fn sync_senders(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(chat) = self.view.selected_chat.clone() else {
            return;
        };
        let Some(listed) = self
            .current()
            .and_then(|c| c.senders.as_ref())
            .and_then(|n| n.as_i64())
        else {
            return;
        };
        if listed <= 0 || self.history.senders_rev == Some(listed) {
            return;
        }
        Rc::make_mut(&mut self.history).senders_rev = Some(listed);
        let Some(client) = self.network.client(&chat.host) else {
            return;
        };
        let session = chat.id.clone();
        let task = self
            .runtime
            .spawn(async move { model::act::senders(&client, &session).await });
        cx.spawn(async move |weak, cx| {
            if let Ok(Ok((rev, senders))) = task.await {
                let _ = weak.update(cx, |this, cx| {
                    if this.history_key.as_ref() != Some(&chat) {
                        return;
                    }
                    let history = Rc::make_mut(&mut this.history);
                    history.set_senders(senders);
                    history.senders_rev = Some(rev);
                    let before = this.rows.len();
                    let keep = this.take_rows(false);
                    let now = this.rows.len();
                    if keep < before || keep < now {
                        this.list.splice(keep..before, now - keep);
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn to_chat<F>(
        &mut self,
        cx: &mut gpui::Context<Self>,
        call: impl FnOnce(client_core::connection::Client, String) -> F,
    ) where
        F: std::future::Future<Output = Result<(), client_core::connection::Error>>
            + Send
            + 'static,
    {
        let Some(chat) = self.view.selected_chat.clone() else {
            return;
        };
        let Some(client) = self.network.client(&chat.host) else {
            return;
        };
        let task = self.runtime.spawn(call(client, chat.id));
        cx.spawn(async move |weak, cx| {
            if let Ok(Err(error)) = task.await {
                let _ = weak.update(cx, |this, cx| {
                    this.failure = Some(error.to_string());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// A transcript scene's state, once settled (BAUDE_SCENE, as GTK's scenes' --scroll 0 and --open): at the
    /// chat's top (transcript-top, -more), everything open there too (transcript-open); else at its end.
    pub(super) fn transcript_scene(&mut self, name: &str, cx: &mut gpui::Context<Self>) {
        // (a file opened as code: BAUDE_SCENE_CODE's path:line)
        if name == "transcript-code"
            && let Ok(at) = std::env::var("BAUDE_SCENE_CODE")
            && let Some((path, line)) = at.rsplit_once(':')
        {
            self.open_code(path, line.parse().ok(), cx);
        }
        if matches!(name, "transcript-open" | "transcript-more-open" | "transcript-extra-open") {
            OPEN_ALL.set(true);
            self.retake_rows();
            let now = self.rows.len();
            self.list.reset(now);
        }
        if matches!(
            name,
            "transcript-top"
                | "transcript-open"
                | "transcript-more"
                | "transcript-more-open"
                | "transcript-extra"
                | "transcript-extra-open"
        ) {
            self.list.scroll_to(gpui::ListOffset {
                item_ix: 0,
                offset_in_item: px(0.),
            });
        }
        cx.notify();
    }

    /// A message reverted, tentatively (windowdrafts.revert_to): it and all after it hidden, what it said put in the
    /// box (another's: the box left as it is); Esc puts them back (cancel_revert), sending makes it (commit_revert).
    fn revert_to(&mut self, uuid: String, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let draft = self.box_text(cx);
        let Some(put) = Rc::make_mut(&mut self.history).revert_to(&uuid, draft) else {
            return;
        };
        if let Some(text) = put {
            self.put_box(&text, None, cx);
        }
        self.focus_box(window, cx);
        self.retake_rows();
        cx.notify();
    }

    /// The rows taken in again after the history changed here (a revert begun or let go of).
    pub(super) fn retake_rows(&mut self) {
        let before = self.rows.len();
        let keep = self.take_rows(false);
        let now = self.rows.len();
        if keep < before || keep < now {
            self.list.splice(keep..before, now - keep);
        }
        self.list.scroll_to(gpui::ListOffset {
            item_ix: now,
            offset_in_item: px(0.),
        });
    }

    /// Esc on a revert not sent (windowdrafts.cancel_revert): what it hid shown again and the box as it was before.
    /// False: none pending.
    pub(super) fn cancel_revert(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(draft) = Rc::make_mut(&mut self.history).cancel_revert() else {
            return false;
        };
        let _ = window;
        self.put_box(&draft, None, cx);
        self.retake_rows();
        cx.notify();
        true
    }

    /// A send that makes the pending revert (windowproc.on_send, commit_revert): the chat rewound to before its
    /// message by its agent, then sent(this) (nothing for another's message sent with the box empty). False: no
    /// revert pending that this makes; send as ever.
    pub(super) fn commit_revert(
        &mut self,
        typed: &str,
        attachments: bool,
        cx: &mut gpui::Context<Self>,
        sent: impl FnOnce(&mut Self, &mut gpui::Context<Self>) + 'static,
    ) -> bool {
        let Some(revert) = Rc::make_mut(&mut self.history).take_revert(typed, attachments) else {
            return false;
        };
        let Some(chat) = self.view.selected_chat.clone() else {
            return true;
        };
        let Some(client) = self.network.client(&chat.host) else {
            return true;
        };
        let task = self
            .runtime
            .spawn(async move { model::act::rewind(&client, &chat.id, &revert.uuid).await });
        cx.spawn(async move |weak, cx| {
            let done = task.await;
            let _ = weak.update(cx, |this, cx| match done {
                Ok(Ok(_)) => sent(this, cx),
                Ok(Err(error)) => {
                    this.failure = Some(error.to_string());
                    cx.notify();
                }
                Err(_) => {}
            });
        })
        .detach();
        true
    }

    /// The lightbox's buttons and keys.
    pub(super) fn lightbox_act(
        &mut self,
        what: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(lb) = self.lightbox.as_mut() else {
            return;
        };
        match what {
            "close" => self.lightbox = None,
            "prev" => lb.step(-1),
            "next" => lb.step(1),
            "zoom-in" => lb.zoom_by(1.5),
            "zoom-out" => lb.zoom_by(1. / 1.5),
            "fit" => {
                lb.zoom = 1.;
                lb.pan = (0., 0.);
            }
            "copy" => {
                if let Some(p) = lb.current() {
                    let image = gpui::Image::from_bytes(
                        image_format(&p.data, p.media_type.as_deref()),
                        p.data.to_vec(),
                    );
                    cx.write_to_clipboard(gpui::ClipboardItem::new_image(&image));
                }
            }
            "folder" => {
                if let Some(path) = lb.current().and_then(|p| p.path.clone()) {
                    cx.reveal_path(std::path::Path::new(&path));
                }
            }
            "open" => {
                if let Some(p) = lb.current() {
                    let path = match p.path.clone().filter(|f| std::path::Path::new(f).exists()) {
                        Some(path) => std::path::PathBuf::from(path),
                        None => {
                            let path = std::env::temp_dir().join(format!(
                                "baude-image-{:x}.png",
                                hash(&format!("{:?}", &p.data[..p.data.len().min(64)]))
                            ));
                            if std::fs::write(&path, &p.data[..]).is_err() {
                                return;
                            }
                            path
                        }
                    };
                    cx.open_with_system(&path);
                }
            }
            _ => {}
        }
        let _ = window;
        cx.notify();
    }

    /// A key while the transcript has the focus: the lightbox's (Esc, ←/→, + − 0), else ⌘C / Ctrl+C copying the
    /// selection, ⌘A / Ctrl+A selecting the whole chat.
    pub(super) fn transcript_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let command = event.keystroke.modifiers.platform || event.keystroke.modifiers.control;
        if self.lightbox.is_some() {
            let what = match key {
                "escape" => "close",
                "left" => "prev",
                "right" => "next",
                "+" | "=" => "zoom-in",
                "-" => "zoom-out",
                "0" => "fit",
                _ => return,
            };
            self.lightbox_act(what, window, cx);
            cx.stop_propagation();
        } else if command
            && key == "c"
            && let Some(text) = selected_text()
        {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
            cx.stop_propagation();
        } else if command && key == "a" && !event.keystroke.modifiers.shift {
            // (the whole chat selected)
            select::select_all();
            cx.stop_propagation();
            cx.notify();
        }
    }
}
