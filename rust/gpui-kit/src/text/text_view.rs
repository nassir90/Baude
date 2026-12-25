use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, BackgroundExecutor, Bounds, ClipboardItem, Context, Element, ElementId, Entity,
    EntityId, FocusHandle, GlobalElementId, InspectorElementId, InteractiveElement, IntoElement,
    KeyBinding, LayoutId, ListState, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement,
    Pixels, Point, RenderOnce, SharedString, Size, StyleRefinement, Styled, Task, Window, div, px,
};
use smol::stream::StreamExt;

use crate::highlighter::HighlightTheme;
use crate::inner_scroll::Aside;
use crate::scroll::ScrollableElement;
use crate::text::node::CodeBlock;
use crate::{ActiveTheme, StyledExt, v_flex};
use crate::{
    global_state::GlobalState,
    input::{self},
    text::{
        TextViewStyle,
        node::{self, NodeContext},
    },
};

const CONTEXT: &'static str = "TextView";

pub(crate) fn init(cx: &mut App) {
    cx.bind_keys(vec![
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-c", input::Copy, Some(CONTEXT)),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-c", input::Copy, Some(CONTEXT)),
    ]);
}

#[derive(IntoElement, Clone)]
struct TextViewElement {
    table_click: Option<TableClick>,
    red_words: Option<super::hooks::WordFinder>,
    links_from: Option<super::hooks::LinkFinder>,
    names: Option<super::Names>,
    picture_lines: bool,
    list_state: Option<ListState>,
    state: Entity<TextViewState>,
}

impl RenderOnce for TextViewElement {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.state.update(cx, |state, cx| {
            v_flex()
                .size_full()
                .map(|this| match &mut state.parsed_result {
                    Some(Ok(content)) => {
                        content.node_cx.red_words = self.red_words.clone();
                        content.node_cx.links_from = self.links_from.clone().map(super::node::LinksFrom);
                        content.node_cx.names = self.names.clone();
                        content.node_cx.picture_lines = self.picture_lines;
                        this.child(content.root_node.render_root(
                            self.list_state.clone(),
                            self.table_click.clone(),
                            &content.node_cx,
                            window,
                            cx,
                        ))
                    }
                    Some(Err(err)) => this.child(
                        v_flex()
                            .gap_1()
                            .child("Failed to parse content")
                            .child(err.to_string()),
                    ),
                    None => this,
                })
        })
    }
}

/// Type for code block actions generator function.
pub(crate) type CodeBlockActionsFn =
    dyn Fn(&CodeBlock, &mut Window, &mut App) -> AnyElement + Send + Sync;

/// A text view that can render Markdown or HTML.
///
/// ## Goals
///
/// - Provide a rich text rendering component for such as Markdown or HTML,
/// used to display rich text in GPUI application (e.g., Help messages, Release notes)
/// - Support Markdown GFM and HTML (Simple HTML like Safari Reader Mode) for showing most common used markups.
/// - Support Heading, Paragraph, Bold, Italic, StrikeThrough, Code, Link, Image, Blockquote, List, Table, HorizontalRule, CodeBlock ...
///
/// ## Not Goals
///
/// - Customization of the complex style (some simple styles will be supported)
/// - As a Markdown editor or viewer (If you want to like this, you must fork your version).
/// - As a HTML viewer, we not support CSS, we only support basic HTML tags for used to as a content reader.
///
/// See also [`MarkdownElement`], [`HtmlElement`]
#[derive(Clone)]
pub struct TextView {
    table_click: Option<TableClick>,
    id: ElementId,
    init_state: Option<InitState>,
    raw: SharedString,
    state: Entity<TextViewState>,
    style: StyleRefinement,
    selectable: bool,
    /// Selected by the shared selection (hooks::set_shared_selection), across views, not by a drag of its own.
    shared: bool,
    selection_height: Option<Pixels>,
    passages: Option<super::PassageMarks>,
    red_words: Option<super::hooks::WordFinder>,
    links_from: Option<super::hooks::LinkFinder>,
    names: Option<super::Names>,
    picture_lines: bool,
    scrollable: bool,
    code_block_actions: Option<Arc<CodeBlockActionsFn>>,
    look: Box<TextViewStyle>,
}

#[derive(PartialEq)]
pub(crate) struct ParsedContent {
    pub(crate) root_node: node::Node,
    pub(crate) node_cx: node::NodeContext,
}

/// The type of the text view.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TextViewType {
    /// Markdown view
    Markdown,
    /// HTML view
    Html,
}

enum Update {
    Text(SharedString),
    Style(Box<TextViewStyle>),
}

struct UpdateFuture {
    type_: TextViewType,
    current_style: TextViewStyle,
    current_text: SharedString,
    executor: BackgroundExecutor,
    /// The wait since the last change, while there is one.
    timer: Option<Task<()>>,
    rx: Pin<Box<smol::channel::Receiver<Update>>>,
    tx_result: smol::channel::Sender<Result<ParsedContent, SharedString>>,
    delay: Duration,
    code_block_actions: Option<Arc<CodeBlockActionsFn>>,
}

impl UpdateFuture {
    #[allow(clippy::too_many_arguments)]
    fn new(
        executor: BackgroundExecutor,
        type_: TextViewType,
        style: TextViewStyle,
        text: SharedString,
        rx: smol::channel::Receiver<Update>,
        tx_result: smol::channel::Sender<Result<ParsedContent, SharedString>>,
        delay: Duration,
        code_block_actions: Option<Arc<CodeBlockActionsFn>>,
    ) -> Self {
        Self {
            type_,
            current_style: style,
            current_text: text,
            executor,
            timer: None,
            rx: Box::pin(rx),
            tx_result,
            delay,
            code_block_actions,
        }
    }
}

impl Future for UpdateFuture {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> Poll<Self::Output> {
        loop {
            match self.rx.poll_next(cx) {
                Poll::Ready(Some(update)) => {
                    let changed = match update {
                        Update::Text(text) if self.current_text != text => {
                            self.current_text = text;
                            true
                        }
                        Update::Style(style) if self.current_style != *style => {
                            self.current_style = *style;
                            true
                        }
                        _ => false,
                    };
                    if changed {
                        self.timer = Some(self.executor.timer(self.delay));
                    }
                    continue;
                }
                Poll::Ready(None) => return Poll::Ready(()),
                Poll::Pending => {}
            }

            let Some(timer) = self.timer.as_mut() else {
                return Poll::Pending;
            };
            match Pin::new(timer).poll(cx) {
                Poll::Ready(()) => {
                    self.timer = None;
                    let res = parse_content(
                        self.type_,
                        &self.current_text,
                        self.current_style.clone(),
                        &self.current_style.highlight_theme,
                        &self.code_block_actions.clone(),
                    );
                    _ = self.tx_result.try_send(res);
                    continue;
                }
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

#[derive(Clone)]
enum InitState {
    Initializing {
        type_: TextViewType,
        text: SharedString,
        highlight_theme: Arc<HighlightTheme>,
    },
    Initialized {
        tx: smol::channel::Sender<Update>,
    },
}

pub(crate) struct TextViewState {
    parent_entity: Option<EntityId>,
    tx: Option<smol::channel::Sender<Update>>,
    parsed_result: Option<Result<ParsedContent, SharedString>>,
    /// The look it was last asked for in.
    look: Option<TextViewStyle>,
    focus_handle: Option<FocusHandle>,
    /// The bounds of the text view
    pub(super) bounds: Bounds<Pixels>,
    /// The local (in TextView) position of the selection.
    selection_positions: (Option<Point<Pixels>>, Option<Point<Pixels>>),
    /// What its ends move by, in boxes of code scrolled sideways since.
    selection_asides: (Aside, Aside),
    /// Is current in selection.
    is_selecting: bool,
    is_selectable: bool,
    pub(crate) is_shared: bool,
    pub(super) reading: Option<super::passages::Reading>,
    pub(super) selection_bounds: Option<Bounds<Pixels>>,
    list_state: ListState,
}

impl TextViewState {
    /// (Baude) Under the shared selection, laid out in bounds, in view entity's (SharedText's).
    pub(super) fn set_shared(&mut self, entity: gpui::EntityId, bounds: Bounds<Pixels>) {
        self.parent_entity = Some(entity);
        self.update_bounds(bounds);
        self.is_selectable = false;
        self.is_shared = true;
        self.selection_bounds = None;
    }

    pub(super) fn new(cx: &mut Context<TextViewState>) -> Self {
        let focus_handle = cx.focus_handle();
        Self {
            parent_entity: None,
            tx: None,
            parsed_result: None,
            look: None,
            focus_handle: Some(focus_handle),
            bounds: Bounds::default(),
            selection_positions: (None, None),
            selection_asides: Default::default(),
            is_selecting: false,
            is_selectable: false,
            is_shared: false,
            reading: None,
            selection_bounds: None,
            list_state: ListState::new(0, gpui::ListAlignment::Top, px(1000.)),
        }
    }
}

impl TextViewState {
    /// Save bounds and unselect if bounds changed.
    fn update_bounds(&mut self, bounds: Bounds<Pixels>) {
        if self.bounds.size != bounds.size {
            self.clear_selection();
        }
        self.bounds = bounds;
    }

    fn clear_selection(&mut self) {
        self.selection_positions = (None, None);
        self.is_selecting = false;
    }

    fn start_selection(&mut self, pos: Point<Pixels>, window: gpui::WindowId) {
        let aside = Aside::at(window, pos);
        self.selection_asides = (aside.clone(), aside);
        let pos = pos - self.bounds.origin;
        self.selection_positions = (Some(pos), Some(pos));
        self.is_selecting = true;
    }

    fn update_selection(&mut self, pos: Point<Pixels>, window: gpui::WindowId) {
        self.selection_asides.1 = Aside::at(window, pos);
        let pos = pos - self.bounds.origin;
        if let (Some(start), Some(_)) = self.selection_positions {
            self.selection_positions = (Some(start), Some(pos))
        }
    }

    fn end_selection(&mut self) {
        self.is_selecting = false;
    }

    pub(crate) fn has_selection(&self) -> bool {
        if let (Some(start), Some(end)) = self.selection_positions {
            start != end
        } else {
            false
        }
    }

    pub(crate) fn is_selectable(&self) -> bool {
        self.is_selectable
    }

    /// Return the bounds of the selection in window coordinates.
    pub(crate) fn selection_bounds(&self) -> Bounds<Pixels> {
        let on = |end: Option<Point<Pixels>>, aside: &Aside| end.map(|p| gpui::point(p.x + aside.moved(), p.y));
        selection_bounds(
            on(self.selection_positions.0, &self.selection_asides.0),
            on(self.selection_positions.1, &self.selection_asides.1),
            self.bounds,
        )
    }

    fn selection_text(&self) -> Option<String> {
        Some(
            self.parsed_result
                .as_ref()?
                .as_ref()
                .ok()?
                .root_node
                .selected_text(),
        )
    }
}

#[derive(IntoElement, Clone)]
pub enum Text {
    String(SharedString),
    TextView(Box<TextView>),
}

impl From<SharedString> for Text {
    fn from(s: SharedString) -> Self {
        Self::String(s)
    }
}

impl From<&str> for Text {
    fn from(s: &str) -> Self {
        Self::String(SharedString::from(s.to_string()))
    }
}

impl From<String> for Text {
    fn from(s: String) -> Self {
        Self::String(s.into())
    }
}

impl From<TextView> for Text {
    fn from(e: TextView) -> Self {
        Self::TextView(Box::new(e))
    }
}

impl Text {
    /// Set the style for [`TextView`].
    ///
    /// Do nothing if this is `String`.
    pub fn style(self, style: TextViewStyle) -> Self {
        match self {
            Self::String(s) => Self::String(s),
            Self::TextView(e) => Self::TextView(Box::new(e.style(style))),
        }
    }

    /// Get the str
    pub fn as_str(&self) -> &str {
        match self {
            Self::String(s) => s.as_str(),
            Self::TextView(view) => view.raw.as_str(),
        }
    }
}

impl RenderOnce for Text {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        match self {
            Self::String(s) => s.into_any_element(),
            Self::TextView(e) => e.into_any_element(),
        }
    }
}

impl Styled for TextView {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl TextView {
    fn create_init_state(
        type_: TextViewType,
        text: &SharedString,
        highlight_theme: &Arc<HighlightTheme>,
        state: &Entity<TextViewState>,
        cx: &mut App,
    ) -> InitState {
        let state = state.read(cx);
        if let Some(tx) = &state.tx {
            InitState::Initialized { tx: tx.clone() }
        } else {
            InitState::Initializing {
                type_,
                text: text.clone(),
                highlight_theme: highlight_theme.clone(),
            }
        }
    }

    /// Create a new markdown text view.
    pub fn markdown(
        id: impl Into<ElementId>,
        markdown: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let id: ElementId = id.into();
        let markdown = markdown.into();
        let highlight_theme = cx.theme().highlight_theme.clone();
        let state =
            window.use_keyed_state(SharedString::from(format!("{}/state", id)), cx, |_, cx| {
                TextViewState::new(cx)
            });
        let init_state = Self::create_init_state(
            TextViewType::Markdown,
            &markdown,
            &highlight_theme,
            &state,
            cx,
        );
        if let Some(tx) = &state.read(cx).tx {
            let _ = tx.try_send(Update::Text(markdown.clone()));
        }
        Self {
            id,
            init_state: Some(init_state),
            raw: markdown.clone(),
            style: StyleRefinement::default(),
            state,
            selectable: false,
            shared: false,
            selection_height: None,
            passages: None,
            red_words: None,
            links_from: None,
            names: None,
            picture_lines: false,
            table_click: None,
            scrollable: false,
            code_block_actions: None,
            look: Default::default(),
        }
    }

    /// Create a new html text view.
    pub fn html(
        id: impl Into<ElementId>,
        html: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let id: ElementId = id.into();
        let html = html.into();
        let highlight_theme = cx.theme().highlight_theme.clone();
        let state =
            window.use_keyed_state(SharedString::from(format!("{}/state", id)), cx, |_, cx| {
                TextViewState::new(cx)
            });
        let init_state =
            Self::create_init_state(TextViewType::Html, &html, &highlight_theme, &state, cx);
        if let Some(tx) = &state.read(cx).tx {
            let _ = tx.try_send(Update::Text(html.clone()));
        }
        Self {
            id,
            init_state: Some(init_state),
            style: StyleRefinement::default(),
            state,
            raw: html,
            selectable: false,
            shared: false,
            selection_height: None,
            passages: None,
            red_words: None,
            links_from: None,
            names: None,
            picture_lines: false,
            table_click: None,
            scrollable: false,
            code_block_actions: None,
            look: Default::default(),
        }
    }

    /// Set the source text of the text view.
    pub fn text(mut self, raw: impl Into<SharedString>) -> Self {
        let raw: SharedString = raw.into();
        if let Some(init_state) = &mut self.init_state {
            match init_state {
                InitState::Initializing { text, .. } => *text = raw.clone(),
                InitState::Initialized { tx } => {
                    let _ = tx.try_send(Update::Text(raw.clone()));
                }
            }
        }
        self.raw = raw;
        self
    }

    pub(crate) fn edit_table(mut self, click: TableClick) -> Self {
        self.table_click = Some(click);
        self
    }

    /// Set [`TextViewStyle`].
    pub fn style(mut self, style: TextViewStyle) -> Self {
        self.look = Box::new(style);
        self
    }

    /// Selected by the shared selection across views (hooks::set_shared_selection) rather than by a drag of its own.
    pub fn shared_selection(mut self, shared: bool) -> Self {
        self.shared = shared;
        self
    }

    /// Include scrolled-away paragraphs of a fully laid-out document when
    /// copying, up to the view's own disclosure limit. Painting stays clipped.
    pub fn select_across_scroll(mut self, height: Pixels) -> Self {
        self.shared = true;
        self.selection_height = Some(height);
        self
    }

    /// Display retained passage ranges without taking over live selection.
    pub fn passage_marks(mut self, marks: Option<super::PassageMarks>) -> Self {
        self.passages = marks;
        self
    }

    /// Links found in its plain text by find, in place of the app's own finder (hooks::set_link_finder).
    pub fn links_from(mut self, find: impl Fn(&str) -> Vec<(std::ops::Range<usize>, String)> + Send + Sync + 'static) -> Self {
        self.links_from = Some(std::sync::Arc::new(find));
        self
    }

    /// Names the app knows in its Markdown, by where they are in it, each drawn as a link of its own look; none are links
    /// already.
    pub fn names(mut self, names: Option<super::Names>) -> Self {
        self.names = names;
        self
    }

    /// Its pictures as a chat shows them: at most 480 on their longer side, where each is from over it
    /// (hooks::set_picture_line), and their right-click menu (hooks::set_picture_menu).
    pub fn picture_lines(mut self, lines: bool) -> Self {
        self.picture_lines = lines;
        self
    }

    /// Words of its prose in red (not code, not a link's), where they are found in each paragraph's text. Only their colour
    /// changes: the text, its selection and what's copied stay as they were.
    pub fn red_words(mut self, find: Option<super::hooks::WordFinder>) -> Self {
        self.red_words = find;
        self
    }

    /// Set the text view to be selectable, default is false.
    pub fn selectable(mut self, selectable: bool) -> Self {
        self.selectable = selectable;
        self
    }

    /// Set the text view to be scrollable, default is false.
    ///
    /// ## If true for `scrollable`
    ///
    /// The `scrollable` mode used for large content,
    /// will show scrollbar, but requires the parent to have a fixed height,
    /// and use [`gpui::list`] to render the content in a virtualized way.
    ///
    /// ## If false to fit content
    ///
    /// The TextView will expand to fit all content, no scrollbar.
    /// This mode is suitable for small content, such as a few lines of text, a label, etc.
    pub fn scrollable(mut self, scrollable: bool) -> Self {
        self.scrollable = scrollable;
        self
    }

    fn on_action_copy(state: &Entity<TextViewState>, cx: &mut App) {
        let Some(selected_text) = state.read(cx).selection_text() else {
            return;
        };

        cx.write_to_clipboard(ClipboardItem::new_string(selected_text.trim().to_string()));
    }

    /// Set custom block actions for code blocks.
    ///
    /// The closure receives the [`CodeBlock`],
    /// and returns an element to display.
    pub fn code_block_actions<F, E>(mut self, f: F) -> Self
    where
        F: Fn(&CodeBlock, &mut Window, &mut App) -> E + Send + Sync + 'static,
        E: IntoElement,
    {
        self.code_block_actions = Some(Arc::new(move |code_block, window, cx| {
            f(&code_block, window, cx).into_any_element()
        }));
        self
    }
}

impl Element for TextView {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = (*self.look).clone();
        style.is_dark = cx.theme().mode.is_dark();
        style.highlight_theme = cx.theme().highlight_theme.clone();
        // (parsed in another look than this one: a code block's colours are made as it's parsed)
        if let Some(InitState::Initialized { tx }) = &self.init_state
            && self.state.read(cx).look.as_ref() != Some(&style)
        {
            let _ = tx.try_send(Update::Style(Box::new(style.clone())));
            self.state.update(cx, |state, _| state.look = Some(style.clone()));
        }
        if let Some(InitState::Initializing {
            type_,
            text,
            highlight_theme,
        }) = self.init_state.take()
        {
            let highlight_theme = highlight_theme.clone();
            let code_block_actions = self.code_block_actions.clone();
            let (tx, rx) = smol::channel::unbounded::<Update>();
            let (tx_result, rx_result) =
                smol::channel::unbounded::<Result<ParsedContent, SharedString>>();
            // (Baude: a view made again for text parsed a moment ago (a block scrolled back into sight, whose view's
            // state went with it) takes that parse, not parsed once more: at fling speeds that was a frame's work)
            let parsed_result = parsed_before(type_, &text, &style).unwrap_or_else(|| {
                let parsed = parse_content(type_, &text, style.clone(), &highlight_theme, &code_block_actions);
                keep_parsed(type_, &text, &style, &parsed);
                parsed
            });

            self.state.update(cx, {
                let tx = tx.clone();
                let look = style.clone();
                |state, _| {
                    state.parsed_result = Some(parsed_result);
                    state.look = Some(look);
                    state.tx = Some(tx);
                }
            });

            cx.spawn({
                let state = self.state.downgrade();
                async move |cx| {
                    while let Ok(parsed_result) = rx_result.recv().await {
                        if let Some(state) = state.upgrade() {
                            _ = state.update(cx, |state, cx| {
                                let mut parsed_result = parsed_result;
                                if let (Ok(now), Some(Ok(was))) = (&mut parsed_result, &mut state.parsed_result) {
                                    now.root_node.keep_scrolls(&mut was.root_node);
                                }
                                state.parsed_result = Some(parsed_result);
                                if let Some(parent_entity) = state.parent_entity {
                                    let app = &mut **cx;
                                    app.notify(parent_entity);
                                }
                                state.clear_selection();
                            });
                        } else {
                            // state released, stopping processing
                            break;
                        }
                    }
                }
            })
            .detach();

            cx.background_spawn(UpdateFuture::new(
                cx.background_executor().clone(),
                type_,
                style,
                text,
                rx,
                tx_result,
                Duration::from_millis(200),
                code_block_actions,
            ))
            .detach();

            self.init_state = Some(InitState::Initialized { tx });
        }

        let list_state = &self.state.read(cx).list_state;

        let focus_handle = self
            .state
            .read(cx)
            .focus_handle
            .as_ref()
            .expect("focus_handle should init by TextViewState::new");

        let mut el = div()
            .key_context(CONTEXT)
            .track_focus(focus_handle)
            .size_full()
            .relative()
            // (each line by its own size, a heading's too, whatever the list or panel it's in is set in)
            .line_height(gpui::phi())
            .on_action({
                let state = self.state.clone();
                move |_: &input::Copy, _, cx| {
                    Self::on_action_copy(&state, cx);
                }
            })
            .child(TextViewElement {
                table_click: self.table_click.clone(),
                red_words: self.red_words.clone(),
                links_from: self.links_from.clone(),
                names: self.names.clone(),
                picture_lines: self.picture_lines,
                list_state: if self.scrollable {
                    Some(list_state.clone())
                } else {
                    None
                },
                state: self.state.clone(),
            })
            .refine_style(&self.style)
            .vertical_scrollbar(list_state)
            .into_any_element();
        let layout_id = el.request_layout(window, cx);
        (layout_id, el)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        request_layout.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let entity_id = window.current_view();
        let is_selectable = self.selectable && !self.shared;
        let is_shared = self.shared;
        // (Baude) a selectable view with a selection in it: kept as its window's, for what's selected to be asked for
        // by id (Record's citation copy)
        if is_selectable && self.state.read(cx).has_selection() {
            let id = self.id.to_string();
            let state = self.state.clone();
            SELECTED.with_borrow_mut(|s| s.insert(window.window_handle().window_id(), (id, state)));
        } else {
            // (its selection gone: no longer the window's selected view)
            let window_id = window.window_handle().window_id();
            SELECTED.with_borrow_mut(|s| {
                if s.get(&window_id).is_some_and(|(_, st)| st.entity_id() == self.state.entity_id()) {
                    s.remove(&window_id);
                }
            });
        }

        self.state.update(cx, |state, _| {
            state.parent_entity = Some(entity_id);
            state.update_bounds(bounds);
            state.is_selectable = is_selectable;
            state.is_shared = is_shared;
            state.reading = self.passages.as_ref().map(|marks| marks.reading(self.id.to_string()));
            state.selection_bounds = self.selection_height.map(|limit| {
                let mut clip = bounds;
                clip.size.height = clip.size.height.min(limit);
                clip
            });
        });

        GlobalState::global_mut(cx)
            .text_view_state_stack
            .push(self.state.clone());
        request_layout.paint(window, cx);
        GlobalState::global_mut(cx).text_view_state_stack.pop();

        if is_selectable {
            // (what's in sight of it: a press over lines a box has scrolled past isn't on them)
            let seen = bounds.intersect(&window.content_mask().bounds);
            let is_selecting = self.state.read(cx).is_selecting;
            let has_selection = self.state.read(cx).has_selection();

            window.on_mouse_event({
                let state = self.state.clone();
                move |event: &MouseDownEvent, phase, window, cx| {
                    // (another button's leaves what's selected: a menu may copy it)
                    if event.button != gpui::MouseButton::Left || !seen.contains(&event.position) || !phase.bubble() {
                        return;
                    }

                    state.update(cx, |state, _| {
                        state.start_selection(event.position, window.window_handle().window_id());
                    });
                    cx.notify(entity_id);
                }
            });

            if is_selecting {
                // move to update end position.
                window.on_mouse_event({
                    let state = self.state.clone();
                    move |event: &MouseMoveEvent, phase, window, cx| {
                        if !phase.bubble() || !event.dragging() || !state.read(cx).is_selecting {
                            return;
                        }

                        state.update(cx, |state, _| {
                            state.update_selection(event.position, window.window_handle().window_id());
                        });
                        cx.notify(entity_id);
                    }
                });

                // up to end selection
                window.on_mouse_event({
                    let state = self.state.clone();
                    move |_: &MouseUpEvent, phase, _, cx| {
                        if !phase.bubble() {
                            return;
                        }

                        state.update(cx, |state, _| {
                            state.end_selection();
                        });
                        cx.notify(entity_id);
                    }
                });
            }

            if has_selection {
                // down outside to clear selection
                window.on_mouse_event({
                    let state = self.state.clone();
                    move |event: &MouseDownEvent, _, _, cx| {
                        if event.button != gpui::MouseButton::Left || seen.contains(&event.position) {
                            return;
                        }

                        state.update(cx, |state, _| {
                            state.clear_selection();
                        });
                        cx.notify(entity_id);
                    }
                });
            }
        }
    }
}

/// Parses kept, the latest last: (kind, text, style, what came of it).
type Parsed = (TextViewType, SharedString, TextViewStyle, Result<ParsedContent, SharedString>);
const PARSES_KEPT: usize = 256;
const PARSES_BYTES: usize = 4 * 1024 * 1024;

/// A parse's copy sharing no state with the one it's of.
fn fresh_copy(p: &ParsedContent) -> ParsedContent {
    let mut root_node = p.root_node.clone();
    root_node.fresh_states();
    ParsedContent { root_node, node_cx: p.node_cx.clone() }
}

/// What a parse kept is of: the theme too (its syntax colours, made as it's parsed), cleared when that changes.
pub fn forget_parses() {
    PARSES.with_borrow_mut(Vec::clear);
}

thread_local! {
    static PARSES: std::cell::RefCell<Vec<Parsed>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn parsed_before(type_: TextViewType, text: &str, style: &TextViewStyle) -> Option<Result<ParsedContent, SharedString>> {
    PARSES.with_borrow(|all| {
        all.iter()
            .rev()
            .find(|(t, x, st, _)| *t == type_ && x.as_ref() == text && same_style(st, style))
            .map(|(_, _, _, parsed)| match parsed {
                Ok(p) => Ok(fresh_copy(p)),
                Err(e) => Err(e.clone()),
            })
    })
}

/// The same look: TextViewStyle's own == leaves out its code blocks' (the chat's zoom, the code's height at most) and
/// dark, which a parse keeps.
fn same_style(a: &TextViewStyle, b: &TextViewStyle) -> bool {
    a == b && a.heading_font_size.is_some() == b.heading_font_size.is_some() && format!("{:?}", a.code_block) == format!("{:?}", b.code_block)
}

fn keep_parsed(type_: TextViewType, text: &str, style: &TextViewStyle, parsed: &Result<ParsedContent, SharedString>) {
    let kept = match parsed {
        Ok(p) => Ok(fresh_copy(p)),
        Err(e) => Err(e.clone()),
    };
    PARSES.with_borrow_mut(|all| {
        // (a count and a size at most: long code kept 256 times was tens of megabytes)
        while all.len() >= PARSES_KEPT || (!all.is_empty() && all.iter().map(|p| p.1.len()).sum::<usize>() + text.len() > PARSES_BYTES) {
            all.remove(0);
        }
        all.push((type_, SharedString::from(text.to_owned()), style.clone(), kept));
    });
}

fn parse_content(
    type_: TextViewType,
    text: &str,
    style: TextViewStyle,
    highlight_theme: &HighlightTheme,
    code_block_actions: &Option<Arc<CodeBlockActionsFn>>,
) -> Result<ParsedContent, SharedString> {
    let mut node_cx = NodeContext {
        style: style.clone(),
        code_block_actions: code_block_actions.clone(),
        ..NodeContext::default()
    };

    let res = match type_ {
        TextViewType::Markdown => {
            super::format::markdown::parse(text, &style, &mut node_cx, highlight_theme)
        }
        TextViewType::Html => super::format::html::parse(text, &mut node_cx),
    };
    res.map(move |root_node| ParsedContent { root_node, node_cx })
}

fn selection_bounds(
    start: Option<Point<Pixels>>,
    end: Option<Point<Pixels>>,
    bounds: Bounds<Pixels>,
) -> Bounds<Pixels> {
    if let (Some(start), Some(end)) = (start, end) {
        let start = start + bounds.origin;
        let end = end + bounds.origin;

        let origin = Point {
            x: start.x.min(end.x),
            y: start.y.min(end.y),
        };
        let size = Size {
            width: (start.x - end.x).abs(),
            height: (start.y - end.y).abs(),
        };

        return Bounds { origin, size };
    }

    Bounds::default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Bounds, TestAppContext, point, px, size};

    struct Page(bool);

    impl gpui::Render for Page {
        fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
            let find: crate::text::WordFinder = Arc::new(|text| text.match_indices("the platform").map(|(at, s)| at..at + s.len()).collect());
            let md = "Then the **platform** and `the platform` and [the platform](https://example.org) ran.";
            div().w(px(900.)).child(
                div().debug_selector(|| "view".into()).child(TextView::markdown("page", md, window, cx).selectable(true).red_words(self.0.then_some(find))),
            )
        }
    }

    /// Red words are only coloured: the text's size, what's selected by a drag and what's copied are the same without them.
    #[gpui::test]
    fn red_words_change_only_the_colour(cx: &mut TestAppContext) {
        let mut dragged = |red: bool| {
            cx.update(crate::init);
            let (_, cx) = cx.add_window_view(|window, cx| {
                let page = cx.new(|_| Page(red));
                crate::Root::new(page, window, cx)
            });
            cx.run_until_parked();
            let bounds = cx.debug_bounds("view").expect("drawn");
            let (from, to) = (bounds.origin + point(px(1.), px(8.)), bounds.origin + point(px(300.), px(8.)));
            cx.simulate_mouse_down(from, gpui::MouseButton::Left, Default::default());
            cx.simulate_mouse_move(to, gpui::MouseButton::Left, Default::default());
            cx.simulate_mouse_up(to, gpui::MouseButton::Left, Default::default());
            cx.run_until_parked();
            let picked = cx.update(|window, cx| crate::text::selected_text_view(window.window_handle().window_id(), cx));
            (bounds.size, picked.expect("selected").1)
        };
        let (plain, red) = (dragged(false), dragged(true));
        assert!(plain.1.contains("the platform"), "{plain:?}");
        assert_eq!(plain, red);
    }

    struct Changing(&'static str);

    impl gpui::Render for Changing {
        fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
            div().w(px(900.)).child(div().debug_selector(|| "view".into()).child(TextView::markdown("page", self.0, window, cx)))
        }
    }

    /// Text that changes is read again a moment after its last change, on the app's own clock.
    #[gpui::test]
    fn changed_text_is_drawn_after_the_wait(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let mut page = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let made = cx.new(|_| Changing("one"));
            page = Some(made.clone());
            crate::Root::new(made, window, cx)
        });
        let page = page.unwrap();
        let mut height = |wait: u64, text: Option<&'static str>| {
            if let Some(text) = text {
                page.update(cx, |page, cx| {
                    page.0 = text;
                    cx.notify();
                });
            }
            cx.run_until_parked();
            cx.executor().advance_clock(Duration::from_millis(wait));
            cx.run_until_parked();
            cx.debug_bounds("view").expect("drawn").size.height
        };
        let one = height(0, None);
        assert_eq!(height(150, Some("one\n\ntwo")), one);
        // (changed again before the wait's over: it starts over)
        assert_eq!(height(150, Some("one\n\ntwo\n\nthree")), one);
        let three = height(100, None);
        assert!(three > one * 2., "{one:?} {three:?}");
        assert!(height(250, Some("one\n\ntwo")) < three);
    }

    #[test]
    fn test_text_view_state_selection_bounds() {
        assert_eq!(
            selection_bounds(None, None, Default::default()),
            Bounds::default()
        );
        assert_eq!(
            selection_bounds(None, Some(point(px(10.), px(20.))), Default::default()),
            Bounds::default()
        );
        assert_eq!(
            selection_bounds(Some(point(px(10.), px(20.))), None, Default::default()),
            Bounds::default()
        );

        // 10,10 start
        //   |------|
        //   |      |
        //   |------|
        //         50,50
        assert_eq!(
            selection_bounds(
                Some(point(px(10.), px(10.))),
                Some(point(px(50.), px(50.))),
                Default::default()
            ),
            Bounds {
                origin: point(px(10.), px(10.)),
                size: size(px(40.), px(40.))
            }
        );
        // 10,10
        //   |------|
        //   |      |
        //   |------|
        //         50,50 start
        assert_eq!(
            selection_bounds(
                Some(point(px(50.), px(50.))),
                Some(point(px(10.), px(10.))),
                Default::default()
            ),
            Bounds {
                origin: point(px(10.), px(10.)),
                size: size(px(40.), px(40.))
            }
        );
        //        50,10 start
        //   |------|
        //   |      |
        //   |------|
        // 10,50
        assert_eq!(
            selection_bounds(
                Some(point(px(50.), px(10.))),
                Some(point(px(10.), px(50.))),
                Default::default()
            ),
            Bounds {
                origin: point(px(10.), px(10.)),
                size: size(px(40.), px(40.))
            }
        );
        //        50,10
        //   |------|
        //   |      |
        //   |------|
        // 10,50 start
        assert_eq!(
            selection_bounds(
                Some(point(px(10.), px(50.))),
                Some(point(px(50.), px(10.))),
                Default::default()
            ),
            Bounds {
                origin: point(px(10.), px(10.)),
                size: size(px(40.), px(40.))
            }
        );
    }
}

thread_local! {
    /// (Baude) Each window's selectable text view that last had a selection drawn: its id, its state.
    static SELECTED: std::cell::RefCell<std::collections::HashMap<gpui::WindowId, (String, Entity<TextViewState>)>> =
        std::cell::RefCell::default();
}

/// (Baude) The selectable text view in window with a selection now: its id (as the ElementId it was made with says
/// itself) and what's selected. None: nothing selected.
pub fn selected_text_view(window: gpui::WindowId, cx: &App) -> Option<(String, String)> {
    let (id, state) = SELECTED.with_borrow(|s| s.get(&window).cloned())?;
    let state = state.read(cx);
    if !state.has_selection() {
        return None;
    }
    let text = state.selection_text()?.trim().to_owned();
    (!text.is_empty()).then_some((id, text))
}

/// The same, its links that are drawn as pills (hooks::set_link_pills) in the words they're written in.
pub fn selected_as_written(window: gpui::WindowId, cx: &App) -> Option<(String, String)> {
    super::pills::as_written(|| selected_text_view(window, cx))
}

#[derive(Clone)]
pub(crate) struct TableClick {
    pub hovered: bool,
    pub edit: std::rc::Rc<dyn Fn(usize, &mut Window, &mut App)>,
    pub cells: TableCells,
    pub wrapped: std::rc::Rc<std::cell::Cell<bool>>,
    pub words: Option<CellWords>,
}

/// A stretch of a page's table's cell that's more than its Markdown says (a [[page]], an @name): where it is in the
/// cell's words, how much of it is seen, and its look.
pub struct CellWord {
    pub range: std::ops::Range<usize>,
    pub shown: std::ops::Range<usize>,
    pub look: gpui::HighlightStyle,
}

/// Finds those in a cell's words, in order (InputState::page_cells).
pub type CellWords = std::rc::Rc<dyn Fn(&str, &App) -> Vec<CellWord>>;

/// A cell as it's drawn: its place in its table's source, where its layout's told, and who finds its words.
#[derive(Clone)]
pub(crate) struct CellAt {
    pub range: std::ops::Range<usize>,
    pub cells: TableCells,
    pub words: Option<CellWords>,
}

pub(crate) type TableCells = std::rc::Rc<std::cell::RefCell<Vec<super::inline::TableCell>>>;
