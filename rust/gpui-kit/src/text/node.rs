use std::{
    collections::HashMap,
    ops::Range,
    sync::{Arc, Mutex},
};

use gpui::{
    AnyElement, App, DefiniteLength, Div, Element, ElementId, FontStyle, FontWeight, Half,
    HighlightStyle, InteractiveElement as _, IntoElement, ListState, ObjectFit,
    ParentElement, SharedString, SharedUri, StatefulInteractiveElement, Styled, StyledImage as _,
    Window, div, prelude::FluentBuilder as _, px, relative, rems,
};
use markdown::mdast;
use ropey::Rope;

use crate::{
    ActiveTheme as _, Icon, IconName, StyledExt, h_flex,
    highlighter::{HighlightTheme, SyntaxHighlighter},
    text::{
        CodeBlockActionsFn,
        inline::{Inline, InlineState},
    },
    tooltip::Tooltip,
    v_flex,
};

use super::{TextViewStyle, utils::list_item_prefix};

#[allow(unused)]
#[derive(Debug, Default, Clone, PartialEq)]
pub struct LinkMark {
    pub url: SharedString,
    /// Optional identifier for footnotes.
    pub identifier: Option<SharedString>,
    pub title: Option<SharedString>,
    /// (Baude) One of the view's names (TextView::names), not an address.
    pub named: bool,
}

impl LinkMark {
    /// Where it goes: one named ([words][name]) as the reply says further on.
    pub(crate) fn found<'a>(&'a self, node_cx: &'a NodeContext) -> &'a LinkMark {
        self.identifier.as_ref().and_then(|name| node_cx.link_refs.get(name)).unwrap_or(self)
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct TextMark {
    pub bold: bool,
    pub italic: bool,
    pub strikethrough: bool,
    pub code: bool,
    pub link: Option<LinkMark>,
}

impl TextMark {
    pub fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    pub fn strikethrough(mut self) -> Self {
        self.strikethrough = true;
        self
    }

    pub fn code(mut self) -> Self {
        self.code = true;
        self
    }

    pub fn link(mut self, link: impl Into<LinkMark>) -> Self {
        self.link = Some(link.into());
        self
    }
}

#[derive(Debug, Default, Copy, Clone, PartialEq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl From<Span> for ElementId {
    fn from(value: Span) -> Self {
        ElementId::Name(format!("md-{}:{}", value.start, value.end).into())
    }
}

#[allow(unused)]
#[derive(Debug, Default, Clone)]
pub struct ImageNode {
    pub url: SharedUri,
    pub link: Option<LinkMark>,
    pub title: Option<SharedString>,
    pub alt: Option<SharedString>,
    pub width: Option<DefiniteLength>,
    pub height: Option<DefiniteLength>,
}

impl ImageNode {
    pub fn title(&self) -> String {
        self.title
            .clone()
            .unwrap_or_else(|| self.alt.clone().unwrap_or_default())
            .to_string()
    }
}

impl PartialEq for ImageNode {
    fn eq(&self, other: &Self) -> bool {
        self.url == other.url
            && self.link == other.link
            && self.title == other.title
            && self.alt == other.alt
            && self.width == other.width
            && self.height == other.height
    }
}

#[derive(Default, Clone, Debug)]
pub(crate) struct InlineNode {
    /// The text content.
    pub(crate) text: SharedString,
    pub(crate) image: Option<ImageNode>,
    /// The text styles, each tuple contains the range of the text and the style.
    pub(crate) marks: Vec<(Range<usize>, TextMark)>,
    /// (Baude) Where in the source it's written, if it's words or a span of code (its backticks too): where names are.
    pub(crate) source: Option<Range<usize>>,

    state: Arc<Mutex<InlineState>>,
}

impl PartialEq for InlineNode {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text && self.image == other.image && self.marks == other.marks
    }
}

impl InlineNode {
    pub(crate) fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            image: None,
            marks: vec![],
            source: None,
            state: Arc::new(Mutex::new(InlineState::default())),
        }
    }

    pub(crate) fn image(image: ImageNode) -> Self {
        let mut this = Self::new("");
        this.image = Some(image);
        this
    }

    pub(crate) fn marks(mut self, marks: Vec<(Range<usize>, TextMark)>) -> Self {
        self.marks = marks;
        self
    }

    pub(crate) fn source(mut self, at: Option<Span>) -> Self {
        self.source = at.map(|at| at.start..at.end);
        self
    }

    /// The view's names in it, where each is in its text: not in a link.
    fn names<'a>(&'a self, node_cx: &'a NodeContext) -> impl Iterator<Item = (Range<usize>, &'a super::Name)> {
        let found = node_cx.names.as_ref().zip(self.source.as_ref());
        let linked = |at: &Range<usize>| self.marks.iter().any(|(r, mark)| mark.link.is_some() && r.start < at.end && at.start < r.end);
        found.into_iter().flat_map(|(names, from)| names.within(from, &self.text)).filter(move |(at, _)| !linked(at))
    }
}

/// The paragraph element, contains multiple text nodes.
///
/// Unlike other Element, this is cloneable, because it is used in the Node AST.
/// We are keep the selection state inside this AST Nodes.
#[derive(Debug, Clone, Default)]
pub(crate) struct Paragraph {
    pub(super) span: Option<Span>,
    pub(super) children: Vec<InlineNode>,
    /// The link references in this paragraph, used for reference links.
    ///
    /// The key is the identifier, the value is the url.
    pub(super) link_refs: HashMap<SharedString, SharedString>,

    pub(crate) state: Arc<Mutex<InlineState>>,
}

impl Paragraph {
    pub(crate) fn fresh_states(&mut self) {
        self.state = super::inline::InlineState::fresh(&self.state);
        for child in &mut self.children {
            child.state = super::inline::InlineState::fresh(&child.state);
        }
    }
}

impl PartialEq for Paragraph {
    fn eq(&self, other: &Self) -> bool {
        self.span == other.span
            && self.children == other.children
            && self.link_refs == other.link_refs
    }
}

impl Paragraph {
    pub(crate) fn new(text: String) -> Self {
        Self {
            span: None,
            children: vec![InlineNode::new(&text)],
            link_refs: HashMap::new(),
            state: Arc::new(Mutex::new(InlineState::default())),
        }
    }

    pub(super) fn selected_text(&self) -> String {
        let mut text = String::new();

        for c in self.children.iter() {
            let state = c.state.lock().unwrap();
            text.push_str(&state.selected().unwrap_or_default());
        }

        let state = self.state.lock().unwrap();
        text.push_str(&state.selected().unwrap_or_default());

        text
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Table {
    pub children: Vec<TableRow>,
    pub column_aligns: Vec<ColumnumnAlign>,
}

impl Table {
    pub(crate) fn column_align(&self, index: usize) -> ColumnumnAlign {
        self.column_aligns.get(index).copied().unwrap_or_default()
    }
}

#[derive(Debug, Default, Copy, Clone, PartialEq)]
pub(crate) enum ColumnumnAlign {
    #[default]
    Left,
    Center,
    Right,
}

impl From<mdast::AlignKind> for ColumnumnAlign {
    fn from(value: mdast::AlignKind) -> Self {
        match value {
            mdast::AlignKind::None => ColumnumnAlign::Left,
            mdast::AlignKind::Left => ColumnumnAlign::Left,
            mdast::AlignKind::Center => ColumnumnAlign::Center,
            mdast::AlignKind::Right => ColumnumnAlign::Right,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct TableRow {
    pub children: Vec<TableCell>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct TableCell {
    pub source: Range<usize>,
    pub children: Paragraph,
    pub width: Option<DefiniteLength>,
}

impl Paragraph {
    pub(crate) fn take(&mut self) -> Paragraph {
        std::mem::replace(
            self,
            Paragraph {
                span: None,
                children: vec![],
                link_refs: Default::default(),
                state: Arc::new(Mutex::new(InlineState::default())),
            },
        )
    }

    pub(crate) fn is_image(&self) -> bool {
        false
    }

    pub(crate) fn set_span(&mut self, span: Span) {
        self.span = Some(span);
    }

    pub(crate) fn push_str(&mut self, text: &str) {
        self.children.push(
            InlineNode::new(text.to_string()).marks(vec![(0..text.len(), TextMark::default())]),
        );
    }

    pub(crate) fn push(&mut self, text: InlineNode) {
        self.children.push(text);
    }

    /// mark added to the looks each part has (what's inside bold, or a link), so a link, code or bold in italic stays one. A
    /// link's picture opens it, and an address written inside it opens it too, not itself.
    pub(crate) fn mark(&mut self, mark: &TextMark) {
        for child in &mut self.children {
            if mark.link.is_some() {
                if let Some(image) = child.image.as_mut() {
                    image.link = mark.link.clone();
                }
                child.marks.iter_mut().for_each(|(_, inner)| inner.link = None);
            }
            if !child.text.is_empty() {
                child.marks.push((0..child.text.len(), mark.clone()));
            }
        }
    }

    pub(crate) fn push_image(&mut self, image: ImageNode) {
        self.children.push(InlineNode::image(image));
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.children.is_empty()
            || self
                .children
                .iter()
                .all(|node| node.text.is_empty() && node.image.is_none())
    }

    /// Return length of children text.
    pub(crate) fn text_len(&self) -> usize {
        self.children
            .iter()
            .map(|node| node.text.len())
            .sum::<usize>()
    }

    /// About how many letters wide it's drawn: text_len, its links that are pills as short as they read.
    fn drawn_len(&self, node_cx: &NodeContext, cx: &App) -> usize {
        // (a logo and the room round it, in letters)
        const LOGO: usize = 4;
        let drawn = |len: usize, pill: &super::Pill| {
            let cut: usize = pill.edits.iter().map(|(cut, to)| cut.len().saturating_sub(to.len())).sum();
            len.saturating_sub(cut) + pill.after.len() + if pill.logo.is_some() { LOGO } else { 0 }
        };
        let shorter = |node: &InlineNode| {
            let (taken, named): (Vec<_>, Vec<_>) = node.names(node_cx).map(|(at, name)| (at, &name.pill)).unzip();
            let written = node.marks.iter().filter_map(|(range, style)| {
                let link = style.link.as_ref()?;
                let link = link.found(node_cx);
                Some((range.clone(), link.url.to_string(), false))
            });
            let mut links: Vec<_> = written.collect();
            for (range, url) in node_cx.find_links(&node.text) {
                let over = |taken: &Range<usize>| taken.start < range.end && range.start < taken.end;
                if !taken.iter().any(over) && !node.marks.iter().any(|(r, style)| (style.code || style.link.is_some()) && over(r)) {
                    links.push((range, url, true));
                }
            }
            let len = named.into_iter().fold(node.text.len(), drawn);
            links.into_iter().fold(len, |len, (range, url, found)| {
                let pill = node.text.get(range).and_then(|said| super::hooks::link_pill(&url, said, found, cx));
                pill.map_or(len, |pill| drawn(len, &pill))
            })
        };
        self.children.iter().map(shorter).sum()
    }

    pub(crate) fn merge(&mut self, other: Self) {
        self.children.extend(other.children);
    }
}

thread_local! {
    /// Each code block's scroll, by its number, so a block keeps where it's scrolled to as the page redraws.
    static CODE_SCROLLS: std::cell::RefCell<HashMap<usize, gpui::ScrollHandle>> = std::cell::RefCell::default();
}

#[derive(Debug, Clone)]
pub struct CodeBlock {
    lang: Option<SharedString>,
    styles: Vec<(Range<usize>, HighlightStyle)>,
    state: Arc<Mutex<InlineState>>,
    /// Its scroll's number (CODE_SCROLLS).
    scroll: usize,
}

impl PartialEq for CodeBlock {
    fn eq(&self, other: &Self) -> bool {
        self.lang == other.lang && self.styles == other.styles
    }
}

impl CodeBlock {
    /// Get the language of the code block.
    pub fn lang(&self) -> Option<SharedString> {
        self.lang.clone()
    }

    /// Get the code content of the code block.
    pub fn code(&self) -> SharedString {
        self.state.lock().unwrap().text.clone()
    }

    pub(crate) fn new(
        code: SharedString,
        lang: Option<SharedString>,
        style: &TextViewStyle,
        highlight_theme: &HighlightTheme,
    ) -> Self {
        let mut styles = vec![];
        if let Some(lang) = &lang {
            // (the app's colours where it gives them (Baude: client-core's, as its other heads'), else gpui-kit's)
            match super::hooks::code_colours(code.as_str(), lang, style.is_dark) {
                Some(spans) => {
                    styles = spans
                        .into_iter()
                        .map(|(range, color)| (range, HighlightStyle { color: Some(color), ..Default::default() }))
                        .collect();
                }
                None => {
                    let mut highlighter = SyntaxHighlighter::new(&lang);
                    highlighter.update(None, &Rope::from_str(code.as_str()));
                    styles = highlighter.styles(&(0..code.len()), highlight_theme);
                }
            }
        };

        let state = Arc::new(Mutex::new(InlineState::default()));
        state.lock().unwrap().set_text(code);

        Self {
            lang,
            styles,
            state,
            scroll: Self::next_scroll(),
        }
    }

    fn next_scroll() -> usize {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }

    pub(super) fn selected_text(&self) -> String {
        let mut text = String::new();
        let state = self.state.lock().unwrap();
        if let Some(selection) = &state.selection {
            let part_text = state.text.clone();
            text.push_str(&part_text[selection.start..selection.end]);
        }
        text
    }

    fn render(
        &self,
        options: &NodeRenderOptions,
        node_cx: &NodeContext,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let style = &node_cx.style;

        // (its own scroll state, by the block: one id for every block shared one; the handle kept across frames)
        let key = self.scroll;
        let handle = CODE_SCROLLS.with_borrow_mut(|all| {
            if all.len() > 512 {
                all.clear();
            }
            all.entry(key).or_insert_with(gpui::ScrollHandle::new).clone()
        });
        let block = div()
            .id(("codeblock", key))
            .p_3()
            .rounded(cx.theme().radius)
            .bg(super::style::code_shade(cx))
            .font_family(cx.theme().mono_font_family.clone())
            // (against the text around it, so it follows the text's zoom)
            .text_size(
                window.text_style().font_size.to_pixels(window.rem_size())
                    * (cx.theme().mono_font_size / cx.theme().font_size),
            )
            .refine_style(&style.code_block);
        let lines = Inline::new("code", self.state.clone(), vec![], self.styles.clone()).measure_first_line();
        div()
            .when(!options.is_last, |this| this.pb(style.paragraph_gap))
            .child(
                crate::inner_scroll::code_scroll(block, &handle, lines, window, cx)
                    // (Copy over the block's corner, not scrolled away with its lines)
                    .when_some(node_cx.code_block_actions.clone(), |this, actions| {
                        this.child(
                            super::corner::CodeCorner::new(
                                style.over.map_or(cx.theme().list, |fill| cx.theme().list.blend(fill)),
                                cx.theme().radius,
                                div().pt_2().pr_2().pl(px(4.)).pb(px(3.)).child(actions(&self, window, cx)),
                            )
                            .over(self.state.clone()),
                        )
                    }),
            )
            .into_any_element()
    }
}

/// A context for rendering nodes, contains link references.
#[derive(Default, Clone)]
pub(crate) struct NodeContext {
    pub(crate) link_refs: HashMap<SharedString, LinkMark>,
    pub(crate) style: TextViewStyle,
    pub(crate) code_block_actions: Option<Arc<CodeBlockActionsFn>>,
    /// (Baude) TextView::red_words of the view drawing it now: not part of what was parsed.
    pub(crate) red_words: Option<super::hooks::WordFinder>,
    /// (Baude) TextView::links_from of the view drawing it now.
    pub(crate) links_from: Option<LinksFrom>,
    /// (Baude) TextView::names of the view drawing it now.
    pub(crate) names: Option<super::Names>,
    /// (Baude) TextView::picture_lines of the view drawing it now.
    pub(crate) picture_lines: bool,
}

#[derive(Clone)]
pub(crate) struct LinksFrom(pub super::hooks::LinkFinder);

impl std::fmt::Debug for LinksFrom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LinksFrom")
    }
}

impl NodeContext {
    /// The links in plain text, as the view drawing it finds them, else as the app does.
    fn find_links(&self, text: &str) -> Vec<(Range<usize>, String)> {
        self.links_from.as_ref().map_or_else(|| super::hooks::find_links(text), |find| find.0(text))
    }

    pub(super) fn add_ref(&mut self, identifier: SharedString, link: LinkMark) {
        self.link_refs.insert(identifier, link);
    }
}

impl PartialEq for NodeContext {
    fn eq(&self, other: &Self) -> bool {
        self.link_refs == other.link_refs && self.style == other.style
        // Note: code_block_buttons is intentionally not compared (closures can't be compared)
    }
}

/// The AST Node of the rich text.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Node {
    Root {
        children: Vec<Node>,
    },
    Paragraph(Paragraph),
    Heading {
        level: u8,
        children: Paragraph,
    },
    Blockquote {
        children: Vec<Node>,
    },
    List {
        /// Only contains ListItem, others will be ignored
        children: Vec<Node>,
        ordered: bool,
        /// Its first item's number.
        start: usize,
    },
    ListItem {
        children: Vec<Node>,
        spread: bool,
        /// Whether the list item is checked, if None, it's not a checkbox
        checked: Option<bool>,
    },
    CodeBlock(CodeBlock),
    Table(Table),
    Break {
        html: bool,
    },
    Divider,
    /// Use for to_markdown get raw definition
    Definition {
        identifier: SharedString,
        url: SharedString,
        title: Option<SharedString>,
    },
    Unknown,
}

impl Node {
    /// Every paragraph's, run's and code block's state made its own (the same text, nothing selected): a parse kept
    /// and handed to another view shares none with the views it came from.
    pub(crate) fn fresh_states(&mut self) {
        match self {
            Node::Root { children } | Node::Blockquote { children } | Node::List { children, .. } | Node::ListItem { children, .. } => {
                children.iter_mut().for_each(Node::fresh_states)
            }
            Node::Paragraph(p) | Node::Heading { children: p, .. } => p.fresh_states(),
            Node::CodeBlock(c) => {
                c.state = super::inline::InlineState::fresh(&c.state);
                c.scroll = CodeBlock::next_scroll();
            }
            Node::Table(t) => t.children.iter_mut().flat_map(|r| r.children.iter_mut()).for_each(|c| c.children.fresh_states()),
            _ => {}
        }
    }

    /// Every code block in it, in the order written.
    fn each_code(&mut self, f: &mut impl FnMut(&mut CodeBlock)) {
        match self {
            Node::Root { children } | Node::Blockquote { children } | Node::List { children, .. } | Node::ListItem { children, .. } => {
                children.iter_mut().for_each(|c| c.each_code(f))
            }
            Node::CodeBlock(c) => f(c),
            _ => {}
        }
    }

    /// Parsed again from text that's grown (a reply still coming): each code block scrolled where was's was.
    pub(crate) fn keep_scrolls(&mut self, was: &mut Node) {
        let mut scrolls = Vec::new();
        was.each_code(&mut |c| scrolls.push(c.scroll));
        let mut scrolls = scrolls.into_iter();
        self.each_code(&mut |c| if let Some(scroll) = scrolls.next() { c.scroll = scroll });
    }

    pub(super) fn is_list_item(&self) -> bool {
        matches!(self, Self::ListItem { .. })
    }

    pub(super) fn is_break(&self) -> bool {
        matches!(self, Self::Break { .. })
    }

    /// Combine all children, omitting the empt parent nodes.
    pub(super) fn compact(self) -> Node {
        match self {
            Self::Root { mut children } if children.len() == 1 => children.remove(0).compact(),
            _ => self,
        }
    }

    pub(super) fn selected_text(&self) -> String {
        let mut text = String::new();
        match self {
            Node::Root { children } => {
                let mut block_text = String::new();
                for c in children.iter() {
                    block_text.push_str(&c.selected_text());
                }
                if !block_text.is_empty() {
                    text.push_str(&block_text);
                    text.push('\n');
                }
            }
            Node::Paragraph(paragraph) => {
                let mut block_text = String::new();
                block_text.push_str(&paragraph.selected_text());
                if !block_text.is_empty() {
                    text.push_str(&block_text);
                    text.push('\n');
                }
            }
            Node::Heading { children, .. } => {
                let mut block_text = String::new();
                block_text.push_str(&children.selected_text());
                if !block_text.is_empty() {
                    text.push_str(&block_text);
                    text.push('\n');
                }
            }
            Node::List { children, .. } => {
                for c in children.iter() {
                    text.push_str(&c.selected_text());
                }
            }
            Node::ListItem { children, .. } => {
                for c in children.iter() {
                    text.push_str(&c.selected_text());
                }
            }
            Node::Blockquote { children } => {
                let mut block_text = String::new();
                for c in children.iter() {
                    block_text.push_str(&c.selected_text());
                }

                if !block_text.is_empty() {
                    text.push_str(&block_text);
                    text.push('\n');
                }
            }
            Node::Table(table) => {
                let mut block_text = String::new();
                for row in table.children.iter() {
                    let mut row_texts = vec![];
                    for cell in row.children.iter() {
                        row_texts.push(cell.children.selected_text());
                    }
                    if !row_texts.is_empty() {
                        block_text.push_str(&row_texts.join(" "));
                        block_text.push('\n');
                    }
                }

                if !block_text.is_empty() {
                    text.push_str(&block_text);
                    text.push('\n');
                }
            }
            Node::CodeBlock(code_block) => {
                let block_text = code_block.selected_text();
                if !block_text.is_empty() {
                    text.push_str(&block_text);
                    text.push('\n');
                }
            }
            Node::Definition { .. } | Node::Break { .. } | Node::Divider | Node::Unknown => {}
        }

        text
    }
}

impl Paragraph {
    fn render(
        &self,
        node_cx: &NodeContext,
        in_table: bool,
        cell: Option<super::CellAt>,
        _window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let span = self.span;
        let children = &self.children;
        // (Baude) a picture on its own line, or with others: where it's from over it (TextView::picture_lines)
        let lines = node_cx.picture_lines && !in_table && children.iter().all(|c| c.image.is_some() || c.text.trim().is_empty());

        let mut child_nodes: Vec<AnyElement> = vec![];
        let mut probes = Vec::new();

        let mut text = String::new();
        let mut highlights: Vec<(Range<usize>, HighlightStyle)> = vec![];
        let mut links: Vec<(Range<usize>, LinkMark)> = vec![];
        // (Baude) the ranges of inline code, drawn in the code font
        let mut monos: Vec<Range<usize>> = vec![];
        // (and the links the app found in plain text)
        let mut found: Vec<Range<usize>> = vec![];
        // (and the app's names, each with what's drawn round it)
        let mut named: Vec<(Range<usize>, super::Pill)> = vec![];
        let mut offset = 0;

        let mut ix = 0;
        for inline_node in children {
            let text_len = inline_node.text.len();
            text.push_str(&inline_node.text);

            if let Some(image) = &inline_node.image {
                // (Baude: a source fetched only if it's the web's; a local file read from disk; anything else, a
                // relative path or a name, drawn as its alt text, not asked of the web as an address)
                let url = image.url.to_string();
                let link = image.link.as_ref().map(|link| link.found(node_cx).clone());
                let mut pending = None;
                let mut local = None;
                let source: Option<gpui::ImageSource> = if url.starts_with("https://") || url.starts_with("http://") {
                    // (only what the app allows asked of the web: set_web_image_filter)
                    WEB_IMAGE_OK.get().is_none_or(|ok| ok(&url)).then(|| image.url.clone().into())
                } else {
                    // (file:///a%20b.png and file://localhost/… as the paths they are)
                    let path = url.strip_prefix("file://").map_or_else(|| url.clone(), |p| {
                        percent_decoded(p.strip_prefix("localhost").unwrap_or(p))
                    });
                    // (one that isn't there drawn as its alt text, not logged as a failed load)
                    // (and only one the app allows read: set_local_image_filter)
                    pending = PENDING.with_borrow(|all| all.get(std::path::Path::new(&path)).cloned());
                    local = path.starts_with('/').then(|| std::path::PathBuf::from(path));
                    local.clone().map(Into::into)
                };
                let key = picture_key(&url);
                let visit_key = (_window.window_handle().window_id(), key);
                let known = PICTURE_STATUS.with_borrow(|all| all.get(&visit_key).map(|(_, ok)| *ok));
                // Keep unknown local paths inline until their off-thread check succeeds.
                let inline = pending.is_some() || source.is_none() || known == Some(false)
                    || (local.is_some() && known.is_none());
                #[cfg(test)]
                picture_tests::PRESENTATIONS.with_borrow_mut(|log| log.push((key, inline)));
                if inline {
                    let alt = image.alt.clone().unwrap_or_default();
                    if let Some(source) = source {
                        probes.push(super::inline::PictureProbe {
                            range: text.len()..text.len() + alt.len(), key,
                            show: Box::new(move |visit, window, cx| {
                                if let Some(ask) = pending {
                                    ask(cx);
                                } else {
                                    // Recheck behind the inline text, never replacing it
                                    // with a block unless the decode actually succeeds.
                                    let _ = resolve_picture(key, source, local, visit, window, cx);
                                }
                            }),
                        });
                    }
                    // (its alt text in the line's own text, in italics: the paragraph not broken for it)
                    let start = text.len();
                    text.push_str(&alt);
                    if !alt.is_empty() {
                        highlights.push((
                            start..text.len(),
                            HighlightStyle { font_style: Some(gpui::FontStyle::Italic), ..Default::default() },
                        ));
                        // (an image that's a link: its alt text the link, as a link's text is)
                        if let Some(link) = link {
                            links.push((start..text.len(), link));
                        }
                    }
                    offset = text.len();
                    ix += 1;
                    continue;
                };
                if text.len() > 0 {
                    highlights = red_words(&text, highlights, &monos, &links, node_cx, cx);
                    inline_node
                        .state
                        .lock()
                        .unwrap()
                        .set_text(text.clone().into());
                    child_nodes.push(
                        Inline::new(
                            ix,
                            inline_node.state.clone(),
                            links.clone(),
                            highlights.clone(),
                        )
                        .probes(std::mem::take(&mut probes)).table_cell(in_table).mono(monos.clone())
                        .pills(pills_in(&text, &links, &found, std::mem::take(&mut named), cx)).names(node_cx.names.clone())
                        .into_any_element(),
                    );
                }
                flush_empty_probes(&mut child_nodes, &mut probes);
                let src = url.clone();
                let known = remembered_size(&src);
                let line = (lines && link.is_none()).then(|| super::hooks::picture_line(&url, cx)).flatten();
                let menu = node_cx.picture_lines && link.is_none();
                let corner = if node_cx.picture_lines { 6. } else { 0. };
                // (such a view's pictures are at most this on their longer side)
                const LONGEST: f32 = 480.;
                let shrink = |size: gpui::Size<gpui::Pixels>| {
                    let long = f32::from(size.width.max(size.height));
                    if node_cx.picture_lines && long > LONGEST { LONGEST / long } else { 1. }
                };
                let picture = div()
                        .id(ix)
                        .when_some(known, |d, size| d.w(size.width * shrink(size)).aspect_ratio(size.width / size.height))
                        .when(known.is_none(), |d| d.w_full().h(px(20.)))
                        .max_w(relative(1.))
                        .when_some(image.width, |this, width| this.w(width))
                        .child(
                            crate::thumbnail::visible(picture_key(&src), move |visit, window, cx| {
                                let Some(source) = source else { return div().into_any_element() };
                                match resolve_picture(key, source, local, visit, window, cx) {
                                    None => {
                                        #[cfg(test)]
                                        picture_tests::LOADING.with_borrow_mut(|n| *n += 1);
                                        crate::thumbnail::loading(cx)()
                                    },
                                    Some(Err(_)) => div().into_any_element(),
                                    Some(Ok(data)) => {
                                        let mut probe = gpui::img(data.clone()).into_any_element();
                                        let size = probe.layout_as_root(gpui::size(gpui::AvailableSpace::MaxContent,gpui::AvailableSpace::MaxContent),window,cx);
                                        if known != Some(size) && size.height > px(0.) {
                                            remember_size(src, size);
                                            let view = window.current_view();
                                            cx.defer(move |cx| cx.notify(view));
                                        }
                                        gpui::img(data).id("markdown-thumbnail").size_full().object_fit(ObjectFit::Contain).rounded(px(corner)).into_any_element()
                                    }
                                }
                            }).size_full(),
                        )
                        // (not a link: one the app opens itself, large (set_picture_opener), clickable)
                        .when(link.is_none() && super::hooks::picture_wanted(&url), |this| {
                            let url = url.clone();
                            this.cursor(super::hooks::PICTURE_CURSOR).on_click(move |_, window, cx| {
                                if super::hooks::open_picture(&url, window, cx) {
                                    cx.stop_propagation();
                                }
                            })
                        })
                        .when_some(link.clone(), |this, link| {
                            let title = image.title();
                            this.cursor_pointer()
                                .tooltip(move |window, cx| {
                                    Tooltip::new(title.clone()).build(window, cx)
                                })
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    cx.open_url(&link.url);
                                })
                        })
                        // (a link's too where pictures have no menu of their own: as any other link's)
                        .when(menu || link.is_some(), |this| {
                            let (url, link) = (url.clone(), link.map(|l| l.url));
                            this.on_mouse_down(gpui::MouseButton::Right, move |event, window, cx| {
                                let shown = match &link {
                                    Some(link) if !menu => super::hooks::link_menu(link, event.position, window, cx),
                                    link => super::hooks::picture_menu(&url, link.as_deref(), event.position, window, cx),
                                };
                                if shown {
                                    cx.stop_propagation();
                                }
                            })
                        });
                child_nodes.push(match line {
                    // (an id of its own: with two in a paragraph, each line is told from the other)
                    Some(line) => div().id(("picture-with-line", ix as usize)).child(div().flex().w_full().pb(px(4.)).child(line)).child(picture).into_any_element(),
                    None => picture.into_any_element(),
                });

                text.clear();
                links.clear();
                highlights.clear();
                monos.clear();
                found.clear();
                offset = 0;
            } else {
                let mut node_highlights = vec![];
                for (range, style) in &inline_node.marks {
                    let inner_range = (offset + range.start)..(offset + range.end);

                    let mut highlight = HighlightStyle::default();
                    if style.bold {
                        highlight.font_weight = Some(FontWeight::BOLD);
                    }
                    if style.italic {
                        highlight.font_style = Some(FontStyle::Italic);
                    }
                    if style.strikethrough {
                        highlight.strikethrough = Some(gpui::StrikethroughStyle {
                            thickness: gpui::px(1.),
                            ..Default::default()
                        });
                    }
                    if style.code {
                        highlight.background_color = Some(super::style::code_shade(cx));
                        monos.push(inner_range.clone());
                    }

                    if let Some(link) = &style.link {
                        highlight.color = Some(cx.theme().link);
                        highlight.underline = Some(gpui::UnderlineStyle {
                            thickness: gpui::px(1.),
                            ..Default::default()
                        });

                        links.push((inner_range.clone(), link.found(node_cx).clone()));
                    }

                    node_highlights.push((inner_range, highlight));
                }

                // (Baude) paths and addresses in plain text linked, as the app finds them: not in code, not in a link
                let mut taken: Vec<Range<usize>> = inline_node
                    .marks
                    .iter()
                    .filter(|(_, style)| style.code || style.link.is_some())
                    .map(|(range, _)| range.clone())
                    .collect();
                for (range, name) in inline_node.names(node_cx) {
                    let inner = (offset + range.start)..(offset + range.end);
                    node_highlights.push((inner.clone(), name.look));
                    named.push((inner.clone(), name.pill.clone()));
                    links.push((inner, LinkMark { url: name.url.clone(), named: true, ..Default::default() }));
                    taken.push(range);
                }
                for (range, url) in node_cx.find_links(&inline_node.text) {
                    if taken.iter().any(|t| t.start < range.end && range.start < t.end) {
                        continue;
                    }
                    let inner = (offset + range.start)..(offset + range.end);
                    node_highlights.push((
                        inner.clone(),
                        HighlightStyle {
                            color: Some(cx.theme().link),
                            underline: Some(gpui::UnderlineStyle { thickness: gpui::px(1.), ..Default::default() }),
                            ..Default::default()
                        },
                    ));
                    found.push(inner.clone());
                    links.push((inner, LinkMark { url: url.into(), ..Default::default() }));
                }
                node_highlights.sort_by_key(|(r, _)| r.start);
                highlights = gpui::combine_highlights(highlights, node_highlights).collect();
                offset += text_len;
            }
            ix += 1;
        }

        // Add the last text node
        if text.len() > 0 {
            highlights = red_words(&text, highlights, &monos, &links, node_cx, cx);
            // (not in a table edited in place: a click there is found in its source by what's shown)
            let pills = if cell.is_none() { pills_in(&text, &links, &found, named, cx) } else { Vec::new() };
            // (a page's own links: their brackets not drawn, and what's marked kept to its words)
            let (mut cuts, mut copies) = (Vec::new(), Vec::new());
            if let Some(find) = cell.as_ref().and_then(|c| c.words.as_ref()) {
                let mut words = find(&text, cx);
                let over = |r: &Range<usize>, t: &Range<usize>| t.start < r.end && r.start < t.end;
                words.retain(|w| !monos.iter().chain(links.iter().map(|(r, _)| r)).any(|t| over(&w.range, t)));
                highlights = gpui::combine_highlights(highlights, words.iter().map(|w| (w.shown.clone(), w.look))).collect();
                cuts = words.iter().flat_map(|w| [w.range.start..w.shown.start, w.shown.end..w.range.end]).filter(|r| !r.is_empty()).collect();
                let drawn = |at: usize| at - cuts.iter().map(|c| at.clamp(c.start, c.end) - c.start).sum::<usize>();
                let moved = |r: &Range<usize>| drawn(r.start)..drawn(r.end);
                highlights = highlights.into_iter().map(|(r, h)| (moved(&r), h)).filter(|(r, _)| !r.is_empty()).collect();
                links.iter_mut().for_each(|(r, _)| *r = moved(r));
                monos.iter_mut().for_each(|r| *r = moved(r));
                probes.iter_mut().for_each(|p| p.range = moved(&p.range));
                copies = words.iter().filter(|w| w.range != w.shown).map(|w| super::pills::Copies::of(moved(&w.shown), &text[w.range.clone()])).collect();
                for cut in cuts.iter().rev() {
                    text.replace_range(cut.clone(), "");
                }
            }
            self.state.lock().unwrap().set_text(text.into());
            child_nodes
                .push(Inline::new(ix, self.state.clone(), links, highlights).cell_layout(cell, cuts, copies).probes(std::mem::take(&mut probes)).table_cell(in_table).mono(monos).pills(pills).names(node_cx.names.clone()).into_any_element());
        }

        let empty = child_nodes.is_empty() && !probes.is_empty();
        flush_empty_probes(&mut child_nodes, &mut probes);
        div().id(span.unwrap_or_default()).when(empty, |d| d.min_h(px(1.)).min_w(px(1.))).children(child_nodes)
    }
}

/// (Baude) Which of a paragraph's links are drawn as pills (hooks::set_link_pills), in order: one written in several
/// styles (its words part bold) is one link. named: the app's names', as it draws them.
fn pills_in(text: &str, links: &[(Range<usize>, LinkMark)], found: &[Range<usize>], named: Vec<(Range<usize>, super::Pill)>, cx: &App) -> Vec<(Range<usize>, super::Pill)> {
    let mut whole: Vec<(Range<usize>, &LinkMark)> = Vec::new();
    for (range, link) in links.iter().filter(|(_, link)| !link.named) {
        match whole.last_mut() {
            Some((last, was)) if last.end == range.start && was.url == link.url => last.end = range.end,
            _ => whole.push((range.clone(), link)),
        }
    }
    let mut pills: Vec<_> = whole
        .into_iter()
        .filter_map(|(range, link)| {
            let pill = super::hooks::link_pill(&link.url, text.get(range.clone())?, found.contains(&range), cx)?;
            Some((range, pill))
        })
        .chain(named)
        .collect();
    pills.sort_by_key(|(r, _)| r.start);
    pills
}

/// (Baude) A paragraph's highlights with the view's red words in them (TextView::red_words): not over code or a link.
fn red_words(
    text: &str,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    code: &[Range<usize>],
    links: &[(Range<usize>, LinkMark)],
    node_cx: &NodeContext,
    cx: &App,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let Some(find) = &node_cx.red_words else { return highlights };
    let over = |a: &Range<usize>, b: &Range<usize>| a.start < b.end && b.start < a.end;
    let red = HighlightStyle { color: Some(cx.theme().danger), ..Default::default() };
    let found: Vec<_> = find(text)
        .into_iter()
        .filter(|r| !code.iter().chain(links.iter().map(|(l, _)| l)).any(|taken| over(taken, r)))
        .map(|r| (r, red))
        .collect();
    if found.is_empty() { highlights } else { gpui::combine_highlights(highlights, found).collect() }
}

#[cfg(test)]
mod red_word_tests {
    use super::*;

    /// Red across a word that's bold, which stays bold; none over code or a link.
    #[gpui::test]
    fn prose_alone_is_red(cx: &mut gpui::TestAppContext) {
        cx.update(crate::init);
        cx.update(|cx| {
            let text = "the job the job the job";
            let find: super::super::hooks::WordFinder = Arc::new(|text| text.match_indices("the job").map(|(at, s)| at..at + s.len()).collect());
            let node_cx = NodeContext { red_words: Some(find), ..Default::default() };
            let bold = HighlightStyle { font_weight: Some(FontWeight::BOLD), ..Default::default() };
            let link = (16..23, LinkMark { url: "https://example.org".into(), ..Default::default() });
            let got = red_words(text, vec![(4..7, bold)], &[8..15], &[link], &node_cx, cx);
            let red = Some(cx.theme().danger);
            assert_eq!(got.iter().map(|(r, h)| (r.clone(), h.color, h.font_weight)).collect::<Vec<_>>(), [(0..4, red, None), (4..7, red, Some(FontWeight::BOLD))]);
            assert_eq!(red_words(text, vec![(4..7, bold)], &[], &[], &NodeContext::default(), cx), [(4..7, bold)]);
        });
    }
}

// Empty alternatives have no glyph. Keep their place before the next block,
// with a single zero-height measuring element regardless of their count.
fn flush_empty_probes(children: &mut Vec<AnyElement>, probes: &mut Vec<super::inline::PictureProbe>) {
    if probes.is_empty() { return; }
    let pending = std::mem::take(probes);
    children.push(gpui::canvas(move |bounds, window, cx| {
        let area = gpui::Bounds::new(bounds.origin, gpui::size(px(1.), px(1.)));
        for probe in pending {
            if let Some(ticket) = crate::thumbnail::visit(probe.key, area, window) {
                (probe.show)(ticket, window, cx);
            }
        }
    }, |_, _, _, _| {}).w_full().h(px(0.)).into_any_element());
}

#[derive(Default, Clone, Copy)]
struct NodeRenderOptions {
    in_list: bool,
    ordered: bool,
    depth: usize,
    is_last: bool,
    /// A nested list with something under the item it ends: a box at its own end keeps clear of that.
    followed: bool,
}

impl NodeRenderOptions {
    fn is_last(mut self, is_last: bool) -> Self {
        self.is_last = is_last;
        self
    }
}

impl Paragraph {
    fn to_markdown(&self) -> String {
        let mut text = self
            .children
            .iter()
            .map(|text_node| {
                let mut text = text_node.text.to_string();
                for (range, style) in &text_node.marks {
                    if style.bold {
                        text = format!("**{}**", &text_node.text[range.clone()]);
                    }
                    if style.italic {
                        text = format!("*{}*", &text_node.text[range.clone()]);
                    }
                    if style.strikethrough {
                        text = format!("~~{}~~", &text_node.text[range.clone()]);
                    }
                    if style.code {
                        text = format!("`{}`", &text_node.text[range.clone()]);
                    }
                    if let Some(link) = &style.link {
                        text = format!("[{}]({})", &text_node.text[range.clone()], link.url);
                    }
                }

                if let Some(image) = &text_node.image {
                    let alt = image.alt.clone().unwrap_or_default();
                    let title = image
                        .title
                        .clone()
                        .map_or(String::new(), |t| format!(" \"{}\"", t));
                    text.push_str(&format!("![{}]({}{})", alt, image.url, title))
                }

                text
            })
            .collect::<Vec<_>>()
            .join("");

        text.push_str("\n\n");
        text
    }
}

impl Node {
    /// Converts the node to markdown format.
    ///
    /// This is used to generate markdown for test.
    #[allow(dead_code)]
    pub(crate) fn to_markdown(&self) -> String {
        match self {
            Node::Root { children } => children
                .iter()
                .map(|child| child.to_markdown())
                .collect::<Vec<_>>()
                .join("\n\n"),
            Node::Paragraph(paragraph) => paragraph.to_markdown(),
            Node::Heading { level, children } => {
                let hashes = "#".repeat(*level as usize);
                format!("{} {}", hashes, children.to_markdown())
            }
            Node::Blockquote { children } => {
                let content = children
                    .iter()
                    .map(|child| child.to_markdown())
                    .collect::<Vec<_>>()
                    .join("\n\n");

                content
                    .lines()
                    .map(|line| format!("> {}", line))
                    .collect::<Vec<_>>()
                    .join("\n")
            }
            Node::List { children, ordered, start } => children
                .iter()
                .enumerate()
                .map(|(i, child)| {
                    let prefix = if *ordered {
                        format!("{}. ", start + i)
                    } else {
                        "- ".to_string()
                    };
                    format!("{}{}", prefix, child.to_markdown())
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Node::ListItem {
                children, checked, ..
            } => {
                let checkbox = if let Some(checked) = checked {
                    if *checked { "[x] " } else { "[ ] " }
                } else {
                    ""
                };
                format!(
                    "{}{}",
                    checkbox,
                    children
                        .iter()
                        .map(|child| child.to_markdown())
                        .collect::<Vec<_>>()
                        .join("\n")
                )
            }
            Node::CodeBlock(code_block) => {
                format!(
                    "```{}\n{}\n```",
                    code_block.lang.clone().unwrap_or_default(),
                    code_block.code()
                )
            }
            Node::Table(table) => {
                let header = table
                    .children
                    .first()
                    .map(|row| {
                        row.children
                            .iter()
                            .map(|cell| cell.children.to_markdown())
                            .collect::<Vec<_>>()
                            .join(" | ")
                    })
                    .unwrap_or_default();
                let alignments = table
                    .column_aligns
                    .iter()
                    .map(|align| {
                        match align {
                            ColumnumnAlign::Left => ":--",
                            ColumnumnAlign::Center => ":-:",
                            ColumnumnAlign::Right => "--:",
                        }
                        .to_string()
                    })
                    .collect::<Vec<_>>()
                    .join(" | ");
                let rows = table
                    .children
                    .iter()
                    .skip(1)
                    .map(|row| {
                        row.children
                            .iter()
                            .map(|cell| cell.children.to_markdown())
                            .collect::<Vec<_>>()
                            .join(" | ")
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                format!("{}\n{}\n{}", header, alignments, rows)
            }
            Node::Break { html } => {
                if *html {
                    "<br>".to_string()
                } else {
                    "\n".to_string()
                }
            }
            Node::Divider => "---".to_string(),
            Node::Definition {
                identifier,
                url,
                title,
            } => {
                if let Some(title) = title {
                    format!("[{}]: {} \"{}\"", identifier, url, title)
                } else {
                    format!("[{}]: {}", identifier, url)
                }
            }
            Node::Unknown => "".to_string(),
        }
        .trim()
        .to_string()
    }
}

impl Node {
    fn draws_nothing(&self) -> bool {
        match self {
            Node::Definition { .. } | Node::Unknown => true,
            Node::Root { children } => children.iter().all(Node::draws_nothing),
            _ => false,
        }
    }

    fn render_list_item(
        item: &Node,
        ix: usize,
        options: NodeRenderOptions,
        node_cx: &NodeContext,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        match item {
            Node::ListItem {
                children,
                spread,
                checked,
            } => {
                // (what it says is beside its marker, one thing under another; a nested list and what's after it, under
                // the item, a little in)
                let mut rows: Vec<Div> = Vec::with_capacity(1);
                let mut said: Vec<AnyElement> = Vec::with_capacity(children.len());
                let mut marked = false;
                // (a link's address written under it, a comment: nothing to see, and no gap for it)
                let children: Vec<&Node> = children.iter().filter(|child| !child.draws_nothing()).collect();
                for (at, child) in children.iter().copied().enumerate() {
                    let next = children.get(at + 1).copied();
                    let drawn = child.render_block(
                        NodeRenderOptions {
                            depth: options.depth + 1,
                            is_last: match child {
                                // (its items as close as ever, whatever's written with a blank line between)
                                Node::List { .. } => next.is_none(),
                                Node::Paragraph(_) => next.is_none_or(|next| matches!(next, Node::List { .. })),
                                // (a box keeps clear of the item after it)
                                _ => next.is_none() && options.is_last && !options.followed,
                            },
                            followed: matches!(child, Node::List { .. }) && next.is_none() && (!options.is_last || options.followed),
                            ..options
                        },
                        node_cx,
                        window,
                        cx,
                    );
                    if matches!(child, Node::List { .. }) {
                        rows.push(div().ml(rems(1.)).child(drawn));
                        continue;
                    }
                    said.push(drawn);
                    if next.is_some_and(|next| !matches!(next, Node::List { .. })) {
                        continue;
                    }
                    let said = v_flex().flex_auto().min_w_0().overflow_hidden().children(said.drain(..));
                    if std::mem::replace(&mut marked, true) {
                        rows.push(div().ml(rems(1.)).child(said));
                        continue;
                    }
                    rows.push(
                        h_flex()
                            .flex_1()
                            .relative()
                            .items_start()
                            .content_start()
                            .when(checked.is_none(), |this| {
                                let prefix = list_item_prefix(ix, options.ordered, options.depth);
                                let ink = window.text_style().color.opacity(cx.theme().marker_opacity);
                                this.child(div().flex_none().child(prefix).when(!options.ordered, |mark| {
                                    mark.font_weight(FontWeight::BOLD).text_color(ink)
                                }))
                            })
                            .when_some(*checked, |this, checked| {
                                // Todo list checkbox
                                this.child(
                                    div()
                                        .flex()
                                        .flex_none()
                                        .mt(rems(0.4))
                                        .mr_1p5()
                                        .size(rems(0.875))
                                        .items_center()
                                        .justify_center()
                                        .rounded(cx.theme().radius.half())
                                        .border_1()
                                        .border_color(cx.theme().primary)
                                        .text_color(cx.theme().primary_foreground)
                                        .when(checked, |this| {
                                            this.bg(cx.theme().primary)
                                                .child(Icon::new(IconName::Check).size_2().text_xs())
                                        }),
                                )
                            })
                            .child(said),
                    );
                }
                v_flex().id("li").when(*spread, |this| this.child(div())).children(rows).into_any_element()
            }
            _ => div().into_any_element(),
        }
    }

    fn render_table(
        item: &Node,
        click: Option<super::TableClick>,
        node_cx: &NodeContext,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        // (as Baude's tables are: each column as wide as its longest cell, up to
        // MOST characters, a longer cell's words wrapping inside that, never running into the next column; the table as
        // wide as its columns from the left, not stretched; wider than the chat, scrolled sideways inside its box with a
        // scrollbar (BaudeInternal#700))
        const LEAST: usize = 3;
        const MOST: usize = 40;
        // (a column squeezed to let the table fit the chat goes no narrower than this, in characters (its own width if
        // that's less): past that, the table scrolls sideways instead)
        const SQUEEZED: usize = 20;
        // (a character's width, about, in rems: a little over the body font's average, so a cell that fits isn't
        // wrapped for want of a pixel; one that doesn't wraps, which is always safe)
        const CHAR_REM: f32 = 0.6;
        // (a cell's padding, both sides, in rems: px_2)
        const PAD_REM: f32 = 1.0;
        let Node::Table(table) = item else {
            return div().into_any_element();
        };
        // (wrapped, its own: the button at its top right keeps each cell on one line instead, its columns as wide as
        // their text, the table scrolled sideways (BaudeInternal#700))
        let wrap_key = ElementId::Name(SharedString::from(format!("md-table-wrap-{:p}", table as *const Table)));
        let wrap_state = window.use_keyed_state(wrap_key, cx, |_, _| !super::hooks::tables_unwrapped());
        let wrapped = *wrap_state.read(cx);
        // (unwrapped: a cell's whole text its width, never squeezed)
        let most = if wrapped { MOST } else { 400 };
        // (each column's longest cell, in characters: its width up to MOST, and, up to a few lines' worth, how much of
        // the room left over it takes as the table fills the chat (a long column most of it))
        let mut cols: Vec<usize> = vec![];
        let mut longest: Vec<usize> = vec![];
        for row in table.children.iter() {
            for (ix, cell) in row.children.iter().enumerate() {
                if cols.len() <= ix {
                    cols.push(LEAST);
                    longest.push(LEAST);
                }
                // (one edited in place keeps its text)
                let len = if let Some(click) = &click {
                    // (but its page links' brackets)
                    let mut text = String::new();
                    let mut kept = Vec::new();
                    for node in &cell.children.children {
                        let at = text.len();
                        kept.extend(node.marks.iter().filter(|(_, m)| m.code || m.link.is_some()).map(|(r, _)| at + r.start..at + r.end));
                        text.push_str(&node.text);
                    }
                    let cut: usize = click.words.as_ref().map_or(0, |find| {
                        let words = find(&text, cx).into_iter().filter(|w| !kept.iter().any(|k| k.start < w.range.end && w.range.start < k.end));
                        words.map(|w| w.range.len() - w.shown.len()).sum()
                    });
                    text.len().saturating_sub(cut)
                } else { cell.children.drawn_len(node_cx, cx) };
                cols[ix] = cols[ix].max(len.min(most));
                longest[ix] = longest[ix].max(len.min(MOST * 3));
            }
        }
        let mut widths: Vec<f32> = cols.iter().map(|&n| n as f32 * CHAR_REM + PAD_REM).collect();
        let mut least: Vec<f32> = if wrapped {
            cols.iter().map(|&n| n.min(SQUEEZED) as f32 * CHAR_REM + PAD_REM).collect()
        } else {
            widths.clone()
        };
        if click.is_some() && let (Some(width), Some(min)) = (widths.last_mut(), least.last_mut()) {
            let button = 34. / f32::from(window.rem_size());
            *width += button;
            *min += button;
        }
        let total_least: f32 = least.iter().sum();
        // (each table its own scroll, kept by where it is in its document: never another table's)
        let key = ElementId::Name(SharedString::from(format!("md-table-{:p}", table as *const Table)));
        let scroll = window
            .use_keyed_state(key.clone(), cx, |_, _| gpui::ScrollHandle::default())
            .read(cx)
            .clone();
        let overflows = scroll.max_offset().x > px(0.);
        let theme = cx.theme().clone();
        if let Some(c) = &click { c.cells.borrow_mut().clear(); c.wrapped.set(wrapped); }
        let last = table.children.len().saturating_sub(1);
        let mut rows = Vec::with_capacity(table.children.len());
        for (row_ix, row) in table.children.iter().enumerate() {
            // (the header row bold on a raised fill with a rule under it, faint rules between the rest, as the chat's
            // tables are in Baude)
            let header = row_ix == 0;
            let mut cells = Vec::with_capacity(widths.len());
            for (ix, width) in widths.iter().enumerate() {
                let align = table.column_align(ix);
                let body = row.children.get(ix).map(|cell| cell.children.render(node_cx, true, click.as_ref().map(|c| super::CellAt { range: cell.source.clone(), cells: c.cells.clone(), words: c.words.clone() }), window, cx));
                // (its own width, given up in proportion to it where the chat's narrower, down to its least; where it's
                // wider, the room left shared out by how long the column's text is: the table always the chat's width)
                let mut cell = div().flex_basis(rems(*width)).flex_shrink(1.).min_w(rems(least[ix]));
                cell.style().flex_grow = Some(longest[ix] as f32);
                cells.push(
                    cell
                        .overflow_hidden()
                        .px_2()
                        .py_1()
                        .when(header && ix + 1 == widths.len() && click.is_some(), |c| c.pr(px(34.)))
                        .when(align == ColumnumnAlign::Center, |this| this.text_center())
                        .when(align == ColumnumnAlign::Right, |this| this.text_right())
                        .children(body.map(|b| {
                            div().w_full().min_w_0().when(!wrapped, |this| this.whitespace_nowrap()).child(b)
                        })),
                );
            }
            rows.push(
                div()
                    .flex()
                    .flex_row()
                    .w_full()
                    .when(header, |this| {
                        this.bg(theme.foreground.opacity(0.05)).font_weight(gpui::FontWeight::BOLD)
                    })
                    .when(row_ix < last, |this| this.border_b_1())
                    .border_color(if header { theme.border } else { theme.border.opacity(0.5) })
                    .children(cells)
                    .map(|row| match click.clone() {
                        None => row.into_any_element(),
                        Some(edit) => row.id(("edit-row", row_ix)).on_click(move |ev, window, cx| {
                            if let gpui::ClickEvent::Mouse(m) = ev
                                && m.up.button == gpui::MouseButton::Left && !m.up.modifiers.platform && !m.up.modifiers.control
                                && (m.up.position - m.down.position).magnitude() < 3.0
                            {
                                (edit.edit)(row_ix, window, cx);
                            }
                        }).into_any_element(),
                    }),
            );
        }
        let boxed = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w(rems(total_least + 0.125))
            .border_1()
            .border_color(theme.border)
            .rounded(theme.radius)
            .overflow_hidden()
            .children(rows);
        let (wrap_words, unwrap_words) = super::hooks::table_words();
        let tip = SharedString::from(if wrapped { unwrap_words } else { wrap_words });
        let group = SharedString::from(format!("md-table-group-{:p}", table as *const Table));
        let toggle = wrap_state.clone();
        // (24 px round, its icon 12 px, as the chat's revert and queued buttons; seen with the pointer over the table,
        // and while it's unwrapped)
        let wrap_button = div()
            .id(ElementId::Name(SharedString::from(format!("md-table-wrap-button-{:p}", table as *const Table))))
            .absolute()
            .top(px(5.))
            .right(px(5.))
            .size(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .bg(theme.background.opacity(0.92))
            .border_1()
            .border_color(theme.border)
            .when(wrapped, |this| this.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.)))
            .hover(|s| s.bg(theme.foreground.opacity(0.12)))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .child(
                gpui::svg()
                    .path("baude/baude-wrap-symbolic.svg")
                    .size(px(12.))
                    .text_color(if wrapped { theme.foreground.opacity(0.6) } else { theme.primary }),
            )
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                toggle.update(cx, |w, _| *w = !*w);
                window.refresh();
            });
        div()
            .when(click.is_none(), |el| el.pb(rems(1.)))
            .w_full()
            .relative()
            .group(group)
            .child(
                div()
                    .id(key)
                    .w_full()
                    .overflow_x_scroll()
                    .track_scroll(&scroll)
                    // (room under it for the scrollbar, drawn over its foot: only where it scrolls (as it last measured))
                    .when(overflows, |this| this.pb(px(10.)))
                    .child(boxed),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(rems(if click.is_some() { 0. } else { 1. }))
                    .h(px(10.))
                    .child(crate::scroll::Scrollbar::horizontal(&scroll).scrollbar_show(crate::scroll::ScrollbarShow::Always).id(ElementId::Name(SharedString::from(format!("md-table-bar-{:p}", table as *const Table))))),
            )
            .child(wrap_button)
            .into_any_element()
    }

    pub(super) fn render_root(
        &self,
        list_state: Option<ListState>,
        click: Option<super::TableClick>,
        node_cx: &NodeContext,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let options = NodeRenderOptions {
            is_last: true,
            ..Default::default()
        };

        // The editor passes a single table. Keep its click action out of the shared parse cache.
        if click.is_some() && let Node::Root { children } = self
            && let [table @ Node::Table(_)] = children.as_slice()
        {
            return Self::render_table(table, click, node_cx, window, cx).into_any_element();
        }
        let Some(list_state) = list_state else {
            return self
                .render_block(options, node_cx, window, cx)
                .into_any_element();
        };

        let children = match self {
            Node::Root { children } => children,
            _ => return div().into_any_element(),
        };

        let children = children.clone();
        let node_cx = node_cx.clone();

        if list_state.item_count() != children.len() {
            list_state.reset(children.len());
        }

        gpui::list(list_state, move |ix, window, cx| {
            let is_last = ix + 1 == children.len();
            children[ix]
                .render_block(options.is_last(is_last), &node_cx, window, cx)
                .into_any_element()
        })
        .size_full()
        .into_any()
    }

    fn render_block(
        &self,
        options: NodeRenderOptions,
        node_cx: &NodeContext,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let mb = if options.in_list || options.is_last {
            rems(0.)
        } else {
            node_cx.style.paragraph_gap
        };

        match self {
            Node::Root { children } => div()
                .id("div")
                .children({
                    // (each its own last or not: given the root's, every paragraph took itself for the last, and
                    // none had a gap under it)
                    let count = children.len();
                    children.into_iter().enumerate().map(move |(index, node)| {
                        let is_last = options.is_last && index + 1 == count;
                        node.render_block(options.is_last(is_last), node_cx, window, cx)
                    })
                })
                .into_any_element(),
            Node::Paragraph(paragraph) => div()
                .id("p")
                .pb(mb)
                .child(paragraph.render(node_cx, false, None, window, cx))
                .into_any_element(),
            Node::Heading { level, children } => {
                let around = window.text_style().font_size.to_pixels(window.rem_size());
                let font_weight = super::style::heading(*level).1;
                let text_size = match node_cx.style.heading_font_size.as_ref() {
                    Some(f) => f(*level, around),
                    None => around * super::style::heading_scale(*level, cx),
                };

                h_flex()
                    .id(("h", *level as usize))
                    .pb(rems(0.3))
                    .whitespace_normal()
                    .text_size(text_size)
                    .font_weight(font_weight)
                    .child(children.render(node_cx, false, None, window, cx))
                    .into_any_element()
            }
            Node::Blockquote { children } => div()
                .w_full()
                .pb(mb)
                .child(
                    div()
                        .id("blockquote")
                        .w_full()
                        // (its bar and words of the text's own colour: a message waiting is grey, and so is its quote)
                        .map(|block| super::style::quoted(block, window.text_style().color, cx))
                        .children({
                            let children_len = children.len();
                            children.into_iter().enumerate().map(move |(index, c)| {
                                let is_last = index == children_len - 1;
                                c.render_block(options.is_last(is_last), node_cx, window, cx)
                            })
                        }),
                )
                .into_any_element(),
            Node::List { children, ordered, start } => v_flex()
                .id(if *ordered { "ol" } else { "ul" })
                .pb(mb)
                .children({
                    let mut items = Vec::with_capacity(children.len());
                    let mut ix = *start;
                    let last = children.len().saturating_sub(1);
                    for (at, item) in children.iter().enumerate() {
                        let is_item = item.is_list_item();

                        items.push(Self::render_list_item(
                            item,
                            ix,
                            NodeRenderOptions {
                                ordered: *ordered,
                                is_last: at == last,
                                ..options
                            },
                            node_cx,
                            window,
                            cx,
                        ));

                        if is_item {
                            ix += 1;
                        }
                    }
                    items
                })
                .into_any_element(),
            Node::CodeBlock(code_block) => code_block.render(&options, node_cx, window, cx),
            Node::Table { .. } => Self::render_table(self, None, node_cx, window, cx).into_any_element(),
            Node::Divider => div()
                .pb(mb)
                .child(div().id("divider").bg(cx.theme().border).h(px(2.)))
                .into_any_element(),
            Node::Break { .. } => div().id("break").into_any_element(),
            Node::Unknown | Node::Definition { .. } => div().into_any_element(),
            _ => {
                if cfg!(debug_assertions) {
                    tracing::warn!("unknown implementation: {:?}", self);
                }

                div().into_any_element()
            }
        }
    }
}

/// A path's %XX escapes as the bytes they stand for (a file:// address's).
fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = ((bytes[i + 1] as char).to_digit(16), (bytes[i + 2] as char).to_digit(16))
        {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

static WEB_IMAGE_OK: std::sync::OnceLock<fn(&str) -> bool> = std::sync::OnceLock::new();

/// Which web addresses a Markdown image may be fetched from (Baude: client_core::links::web_image_ok); one refused is
/// drawn as its alt text. Unset: any.
pub fn set_web_image_filter(ok: fn(&str) -> bool) {
    let _ = WEB_IMAGE_OK.set(ok);
}

static LOCAL_IMAGE_OK: std::sync::OnceLock<fn(&std::path::Path) -> bool> = std::sync::OnceLock::new();

/// Whether a Markdown picture may read path, the answer kept per path (asked as every frame's drawn).
thread_local!(static IMAGE_SIZES: std::cell::RefCell<HashMap<String,gpui::Size<gpui::Pixels>>> = Default::default());
fn picture_key(src: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    ("markdown-picture", src).hash(&mut hash);
    hash.finish()
}

fn remembered_size(src: &str) -> Option<gpui::Size<gpui::Pixels>> {
    IMAGE_SIZES.with_borrow(|sizes| sizes.get(src).copied())
}
fn remember_size(src: String, size: gpui::Size<gpui::Pixels>) {
    IMAGE_SIZES.with_borrow_mut(|sizes| {
        if sizes.len() >= 4096 { sizes.clear(); }
        sizes.insert(src, size);
    });
}

#[test]
fn markdown_badges_keep_their_own_intrinsic_size_on_revisit() {
    for w in [44., 74.] {
        remember_size(format!("badge-{w}"), gpui::size(px(w), px(20.)));
    }
    assert_eq!(remembered_size("badge-44"), Some(gpui::size(px(44.), px(20.))));
    assert_eq!(remembered_size("badge-74"), Some(gpui::size(px(74.), px(20.))));
}

// Remember a failed presentation across visits. Revalidate it only while visible.
// Successful local files also need a fresh permission/existence check on re-entry.
type PictureKey = (gpui::WindowId, u64);
thread_local!(static PICTURE_STATUS: std::cell::RefCell<HashMap<PictureKey, (crate::thumbnail::Visit, bool)>> = Default::default());
// The local pictures allowed on this visit whose pixels are still coming. The next visit asks again.
thread_local!(static ALLOWED: std::cell::RefCell<HashMap<PictureKey, crate::thumbnail::Visit>> = Default::default());

fn resolve_picture(key: u64, source: gpui::ImageSource, local: Option<std::path::PathBuf>,
    visit: crate::thumbnail::Visit, window: &mut Window, cx: &mut App) -> crate::thumbnail::PixelsReady {
    let key = (window.window_handle().window_id(), key);
    let known = PICTURE_STATUS.with_borrow(|all| all.get(&key).map(|(ticket, ok)| (ticket.same(&visit), *ok)));
    if known == Some((true, false)) {
        return None;
    }
    let fresh = !known.is_some_and(|(same, _)| same);
    let checked = ALLOWED.with_borrow(|all| all.get(&key).is_some_and(|ticket| ticket.same(&visit)));
    let allowed = if fresh && !checked && let Some(path) = &local {
        match window.use_asset::<AllowedPicture>(path, cx) {
            Some(ok) => ok,
            // A recheck must not hide a decoded picture or mark the new visit checked.
            None if known == Some((false, true)) => return crate::thumbnail::resolve(source, window, cx),
            None => return None,
        }
    } else { true };
    let first_local = known.is_none() && local.is_some();
    let result = if allowed && !first_local {
        let Some(result) = crate::thumbnail::resolve(source, window, cx) else {
            if fresh && !checked && let Some(path) = local {
                ALLOWED.with_borrow_mut(|all| {
                    if all.len() >= 4096 { all.retain(|_, ticket| ticket.current()); }
                    all.insert(key, visit);
                });
                cx.defer(move |cx| { cx.remove_asset::<AllowedPicture>(&path); });
            }
            return None;
        };
        Some(result)
    } else { None };
    let ok = allowed && (first_local || result.as_ref().is_some_and(Result::is_ok));
    if fresh || !ok {
        ALLOWED.with_borrow_mut(|all| all.remove(&key));
        PICTURE_STATUS.with_borrow_mut(|all| {
            if all.len() >= 4096 { all.retain(|_, (ticket, _)| ticket.current()); }
            all.insert(key, (visit, ok));
        });
        let view = window.current_view();
        cx.defer(move |cx| {
            if let Some(path) = local {
                cx.remove_asset::<AllowedPicture>(&path);
                if !ok { cx.remove_asset::<gpui::ImgResourceLoader>(&gpui::Resource::Path(path.into())); }
            }
            if known.map_or(!first_local, |(_, old)| old) != ok { cx.notify(view); }
        });
    }
    result
}

struct AllowedPicture;
impl gpui::Asset for AllowedPicture {
    type Source = std::path::PathBuf;
    type Output = bool;
    fn load(path: Self::Source, _: &mut App) -> impl std::future::Future<Output=bool> + Send + 'static {
        async move { LOCAL_IMAGE_OK.get().is_none_or(|ok| ok(&path)) && path.is_file() }
    }
}

/// Which files on this machine a Markdown picture may read (Baude: only an Inbox ask's kept picture, whoever's text
/// names it: client_core::inboxask::is_kept_picture). Unset: any.
pub fn set_local_image_filter(ok: fn(&std::path::Path) -> bool) {
    let _ = LOCAL_IMAGE_OK.set(ok);
}

type Pending = std::rc::Rc<dyn Fn(&mut App)>;
thread_local!(static PENDING:std::cell::RefCell<HashMap<std::path::PathBuf,Pending>>=Default::default());
/// A listed Inbox attachment that is not local yet. Only the visible slot
/// requests it. This never grants access to the eventual local file.
pub fn pending_picture(path: std::path::PathBuf, ask: impl Fn(&mut App) + 'static, cx: &mut App) {
    PENDING.with_borrow_mut(|all| all.insert(path.clone(), std::rc::Rc::new(ask)));
    cx.defer(move |_| {
        PENDING.with_borrow_mut(|all| all.remove(&path));
    });
}

#[cfg(test)]
mod picture_tests {
    use super::*;
    use gpui::{Context, Render, TestAppContext};
    use std::{cell::RefCell, collections::BTreeSet, rc::Rc};

    thread_local!(pub(super) static LOADING: RefCell<usize> = RefCell::new(0));
    thread_local!(pub(super) static PRESENTATIONS: RefCell<Vec<(u64,bool)>> = RefCell::default());

    #[gpui::test]
    fn failed_web_and_corrupt_local_images_stay_inline_when_revisited(cx: &mut TestAppContext) {
        // TestAppContext supplies GPUI's fake HTTP client with a 404 response.
        cx.update(crate::init);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("broken.png");
        std::fs::write(&path, b"not a PNG").unwrap();
        let url = "https://example.invalid/map.png";
        let keys = [picture_key(url), picture_key(path.to_str().unwrap())];
        let text = format!("Before ![web]({url}) and ![local]({}) after", path.display());
        let (body, cx) = cx.add_window_view(|_, _| Body {
            text, pending: vec![], calls: Default::default(), visible: true, scroll: Default::default(),
        });
        cx.run_until_parked();
        let states = |key| PRESENTATIONS.with_borrow(|log| log.iter()
            .filter_map(|&(id, inline)| (key == id).then_some(inline)).collect::<Vec<_>>());
        for key in keys {
            let seen = states(key);
            assert_eq!(seen.first(), Some(&(key == keys[1])), "only the web image starts as a block");
            assert_eq!(seen.last(), Some(&true), "failed image must settle inline");
        }
        PRESENTATIONS.with_borrow_mut(Vec::clear);
        for visible in [false, true] {
            body.update(cx, |body, cx| { body.visible = visible; cx.notify(); });
            cx.run_until_parked();
        }
        for key in keys {
            let seen = states(key);
            assert!(!seen.is_empty() && seen.iter().all(|inline| *inline), "{seen:?}");
        }
    }

    struct Body {
        text: String,
        pending: Vec<std::path::PathBuf>,
        calls: Rc<RefCell<BTreeSet<usize>>>,
        visible: bool,
        scroll: gpui::ScrollHandle,
    }

    impl Render for Body {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let id = window.window_handle().window_id();
            crate::thumbnail::frame(id, &[id], cx);
            for (i, path) in self.pending.iter().enumerate() {
                let calls = self.calls.clone();
                pending_picture(path.clone(), move |_| { calls.borrow_mut().insert(i); }, cx);
            }
            div().flex().flex_col().id("test-scroll").w(px(380.)).h(px(100.)).overflow_y_scroll().track_scroll(&self.scroll).when(self.visible, |el| {
                el.child(div().w_full().flex_shrink_0().child(crate::text::TextView::markdown("body", self.text.clone(), window, cx)))
            })
        }
    }

    #[gpui::test]
    fn picture_lines_only_ask_for_nearby_attachments(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let calls = Rc::new(RefCell::new(BTreeSet::new()));
        let pending: Vec<_> = (0..60).map(|i| std::path::PathBuf::from(format!("/fixture/{i}.png"))).collect();
        let text = pending.iter().map(|p| format!("![Station map of the north trail after the storm, with footbridges and water levels marked. ]({})", p.display())).collect::<Vec<_>>().join("  \n");
        let scroll = gpui::ScrollHandle::new();
        let (body, cx) = cx.add_window_view(|_, _| Body { text, pending, calls: calls.clone(), visible: true, scroll: scroll.clone() });
        cx.run_until_parked();
        let first = calls.take();
        assert!(first.contains(&0) && first.len() <= 12 && !first.contains(&59), "{first:?}");
        scroll.set_offset(gpui::point(px(0.), px(-450.)));
        body.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        let next = calls.take();
        assert!(!next.is_empty() && next.is_disjoint(&first) && !next.contains(&59), "{next:?}");
    }

    #[gpui::test]
    fn wrapped_alternative_is_requested_when_only_its_last_lines_show(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let calls = Rc::new(RefCell::new(BTreeSet::new()));
        let scroll = gpui::ScrollHandle::new();
        let (body, cx) = cx.add_window_view(|_, _| Body {
            text: format!("![{}](/fixture/wrapped.png)", "Station map ".repeat(120)),
            pending: vec!["/fixture/wrapped.png".into()],
            calls: calls.clone(), visible: true, scroll: scroll.clone(),
        });
        cx.run_until_parked();
        assert!(calls.take().contains(&0));
        assert!(scroll.max_offset().y > px(200.));
        scroll.set_offset(gpui::point(px(0.), -scroll.max_offset().y));
        body.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        assert!(calls.take().contains(&0));
    }

    #[gpui::test]
    fn empty_alternatives_do_not_stack_or_move_past_a_block(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let calls = Rc::new(RefCell::new(BTreeSet::new()));
        let scroll = gpui::ScrollHandle::new();
        let (body, cx) = cx.add_window_view(|_, _| Body {
            text: "![](/fixture/empty.png)".repeat(160),
            pending: vec!["/fixture/empty.png".into()],
            calls: calls.clone(), visible: true, scroll: scroll.clone(),
        });
        cx.run_until_parked();
        assert!(calls.take().contains(&0));
        assert_eq!(scroll.max_offset().y, px(0.));
        // Reserve a tall block so any probe wrongly attached to the following
        // text would be outside the viewport.
        let url = "https://example.invalid/tall.png";
        remember_size(url.to_owned(), gpui::size(px(300.), px(900.)));
        body.update(cx, |b, cx| {
            b.text = format!("![](/fixture/empty.png)![tall]({url}) words");
            cx.notify();
        });
        cx.run_until_parked();
        assert!(calls.take().contains(&0));
    }

    #[gpui::test]
    fn a_picture_on_its_own_says_where_its_from_and_has_the_apps_menu(cx: &mut TestAppContext) {
        struct Page { text: String, lines: bool }
        impl Render for Page {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let id = window.window_handle().window_id();
                crate::thumbnail::frame(id, &[id], cx);
                div().w(px(700.)).child(crate::text::TextView::markdown(SharedString::from(self.text.clone()), self.text.clone(), window, cx).picture_lines(self.lines))
            }
        }
        cx.update(crate::init);
        crate::text::set_picture_line(|_, _| Some(div().debug_selector(|| "from".into()).w(px(50.)).h(px(10.)).into_any_element()));
        let asked = Rc::new(RefCell::new(Vec::new()));
        let heard = asked.clone();
        crate::text::set_picture_menu(move |url, link, _, _, _| { heard.borrow_mut().push(link.unwrap_or(url).to_owned()); true });
        let linked = Rc::new(RefCell::new(Vec::new()));
        let heard = linked.clone();
        crate::text::set_link_menu(move |url, _, _, _| { heard.borrow_mut().push(url.to_owned()); true });
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wide.ppm");
        std::fs::write(&path, [b"P6 960 480 255\n".as_slice(), &[90; 960 * 480 * 3]].concat()).unwrap();
        let url = path.to_str().unwrap();
        let (page, cx) = cx.add_window_view(|_, _| Page { text: String::new(), lines: true });
        let show = |text: String, lines: bool, cx: &mut gpui::VisualTestContext| {
            page.update(cx, |page, cx| { (page.text, page.lines) = (text, lines); cx.notify(); });
            cx.run_until_parked();
        };
        show(format!("![wide]({url})"), true, cx);
        let line = cx.debug_bounds("from").expect("a line over it");
        // (under its line, 480 wide and half as tall: a right-click just inside its far corner is on it, one past it isn't)
        let at = |x: f32, y: f32| gpui::point(line.left() + px(x), line.bottom() + px(4. + y));
        for (x, y) in [(470., 230.), (490., 230.), (470., 250.)] {
            cx.simulate_mouse_down(at(x, y), gpui::MouseButton::Right, gpui::Modifiers::default());
        }
        assert_eq!(asked.take(), [url]);
        // (two in one paragraph: each line's click its own)
        thread_local!(static CLICKS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) });
        crate::text::set_picture_line(|url, _| {
            let (url, name) = (url.to_owned(), if url.ends_with("wide.ppm") { "first" } else { "second" });
            Some(div().id("line").debug_selector(move || name.into()).w(px(50.)).h(px(10.)).on_click(move |_, _, _| CLICKS.with_borrow_mut(|c| c.push(url.clone()))).into_any_element())
        });
        let other = dir.path().join("other.ppm");
        std::fs::copy(&path, &other).unwrap();
        show(format!("![wide]({url})\n![other]({})", other.display()), true, cx);
        for line in ["first", "second"] {
            let at = cx.debug_bounds(line).expect("its line").center();
            cx.simulate_click(at, gpui::Modifiers::default());
        }
        assert_eq!(CLICKS.take(), [url, other.to_str().unwrap()]);
        crate::text::set_picture_line(|_, _| Some(div().debug_selector(|| "from".into()).w(px(50.)).h(px(10.)).into_any_element()));
        // (one that's a link: its picture's menu is told where it goes; in a view with no such menu, the link's own)
        let where_to = "https://example.com/where";
        show(format!("[![wide]({url})]({where_to})"), true, cx);
        let line = cx.debug_bounds("from").expect("a line over it");
        cx.simulate_mouse_down(gpui::point(line.left() + px(100.), line.bottom() + px(60.)), gpui::MouseButton::Right, gpui::Modifiers::default());
        assert_eq!((asked.take(), linked.take()), (vec![where_to.to_owned()], vec![]));
        show(format!("[![wide]({url})]({where_to})"), false, cx);
        cx.simulate_mouse_down(gpui::point(px(100.), px(60.)), gpui::MouseButton::Right, gpui::Modifiers::default());
        assert_eq!((asked.take(), linked.take()), (vec![], vec![where_to.to_owned()]));
        // (among words, or in a view that isn't a chat: none)
        for (text, lines) in [(format!("See ![wide]({url}) there"), true), (format!("![wide]({url})"), false)] {
            show(text, lines, cx);
            assert!(cx.debug_bounds("from").is_none());
        }
    }

    #[gpui::test]
    fn everything_in_a_list_item_is_drawn_one_thing_under_another(cx: &mut TestAppContext) {
        struct Page { text: String }
        impl Render for Page {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                div().w(px(400.)).child(div().debug_selector(|| "page".into()).child(
                    crate::text::TextView::markdown(SharedString::from(self.text.clone()), self.text.clone(), window, cx)
                        .code_block_actions(|block, _, _| {
                            let code = block.code().trim().to_owned();
                            div().debug_selector(move || code).size(px(5.))
                        }),
                ))
            }
        }
        cx.update(crate::init);
        let (page, cx) = cx.add_window_view(|_, _| Page { text: String::new() });
        let mut tall = |text: &str, cx: &mut gpui::VisualTestContext| {
            page.update(cx, |page, cx| { page.text = text.into(); cx.notify(); });
            cx.run_until_parked();
            cx.debug_bounds("page").unwrap().size.height
        };
        let (one, two) = (tall("- a", cx), tall("- a\n- b", cx));
        assert!(two > one * 1.5);
        // (a second paragraph under the first, not beside it; a quote, a heading, a table)
        for (what, text) in [("paragraph", "- a\n\n  b"), ("quote", "- a\n\n  > b"), ("heading", "- a\n\n  ## b"), ("table", "- a\n\n  | b | c |\n  |---|---|\n  | d | e |")] {
            assert!(tall(text, cx) > one * 1.5, "{what}");
        }
        // (a comment, a link's address: no taller for them)
        assert_eq!(tall("- a\n  <!-- c -->\n- b", cx), two);
        assert_eq!(tall("- a [b]\n\n  [b]: https://example.invalid\n- b", cx), two);
        // (the next item clear of a box's foot, a nested list's last too)
        for text in ["- a\n\n  ```\n  c\n  ```\n", "- a\n  - b\n\n    ```\n    c\n    ```\n"] {
            let gap = tall(&format!("{text}- d"), cx) - tall(text, cx) - one;
            assert!(gap > px(2.), "{gap}");
        }
        // (code, in a list of either kind, in a list in one, after one)
        tall("- a\n\n  ```\n  first\n  ```\n- b\n  1. c\n\n     ```\n     second\n     ```\n\n  ```\n  third\n  ```\n- ```\n  fourth\n  ```", cx);
        let tops = ["first", "second", "third", "fourth"].map(|code| cx.debug_bounds(code).unwrap_or_else(|| panic!("{code} isn't drawn")).top());
        assert!(tops.is_sorted(), "{tops:?}");
    }

    #[gpui::test]
    fn missing_created_and_deleted_picture_rechecks_on_visit(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("map.png");
        let key = picture_key(path.to_str().unwrap());
        let text = format!("Before ![Station map of the north trail after the storm, with footbridges and water levels marked. ]({}) after", path.display());
        let (body, cx) = cx.add_window_view(|_, _| Body {
            text, pending: vec![], calls: Default::default(), visible: true, scroll: Default::default(),
        });
        let id = cx.update(|w, _| w.window_handle().window_id());
        let status = || PICTURE_STATUS.with_borrow(|all| all.get(&(id, key)).cloned().unwrap());
        let visit = |visible, cx: &mut gpui::VisualTestContext| {
            body.update(cx, |body, cx| {
                body.visible = visible;
                cx.notify();
            });
            cx.run_until_parked();
        };
        cx.run_until_parked();
        assert!(!status().1);
        PRESENTATIONS.with_borrow(|log| assert!(log.iter().filter(|(k,_)| *k == key).all(|(_,inline)| *inline)));
        visit(false, cx);
        assert!(!status().0.current());
        std::fs::write(&path, [137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 96, 96, 96, 0, 0, 0, 4, 0, 1, 246, 23, 56, 85, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130]).unwrap();
        visit(true, cx);
        assert!(status().1);
        visit(false, cx);
        LOADING.with_borrow_mut(|n| *n = 0);
        visit(true, cx);
        assert!(status().1);
        assert_eq!(LOADING.with_borrow(|n| *n), 0, "a decoded local picture flashed a loading slot");
        visit(false, cx);
        std::fs::remove_file(&path).unwrap();
        visit(true, cx);
        assert!(!status().1);
    }

    /// Its pixels are still coming as it's scrolled away, and then its file goes: the next visit asks again.
    #[gpui::test]
    fn picture_left_before_its_pixels_came_is_asked_about_again(cx: &mut TestAppContext) {
        struct Slot { path: std::path::PathBuf, visit: crate::thumbnail::Visit }
        thread_local!(static ASKED: RefCell<usize> = RefCell::new(0));
        impl Render for Slot {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let pending = gpui::ImageSource::Custom(std::sync::Arc::new(|_, _| {
                    ASKED.with_borrow_mut(|n| *n += 1);
                    None
                }));
                assert!(resolve_picture(1, pending, Some(self.path.clone()), self.visit.clone(), window, cx).is_none());
                div()
            }
        }
        cx.update(crate::init);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("map.png");
        std::fs::write(&path, "a picture").unwrap();
        let (slot, cx) = cx.add_window_view(|_, _| Slot { path: path.clone(), visit: Default::default() });
        let id = cx.update(|w, _| w.window_handle().window_id());
        let mut visit = |cx: &mut gpui::VisualTestContext| {
            let asked = ASKED.with_borrow(|n| *n);
            slot.update(cx, |slot, cx| { slot.visit = Default::default(); cx.notify(); });
            cx.run_until_parked();
            ASKED.with_borrow(|n| *n) > asked
        };
        // (first seen: it's there; then its pixels are asked for, and don't come)
        cx.run_until_parked();
        assert!(visit(cx), "allowed, its pixels are asked for");
        std::fs::remove_file(&path).unwrap();
        visit(cx);
        cx.run_until_parked();
        assert_eq!(PICTURE_STATUS.with_borrow(|all| all.get(&(id, 1)).map(|(_, ok)| *ok)), Some(false), "it's gone");
    }
}
