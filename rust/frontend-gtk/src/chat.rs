use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    fmt::Write as _,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
};

use client_core::{
    copy::say,
    history::{ChatBlock, ToolCall, input_word, tool_label},
};
use gtk::{gio, glib, prelude::*, subclass::prelude::ObjectSubclassIsExt};
use gtk4 as gtk;
use libadwaita as adw;

use crate::widgets::*;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

/// Expanded tool-card disclosures remembered across `gtk::ListView` row recycling: `(tool_id, is_output)`.
type Disclosed = Rc<RefCell<HashSet<(String, bool)>>>;

mod item {
    use std::{
        cell::{Cell, RefCell},
        sync::Arc,
    };

    use client_core::history::ChatBlock;
    use gtk::{glib, subclass::prelude::*};
    use gtk4 as gtk;

    #[derive(Default)]
    pub struct TranscriptItem {
        pub index: Cell<u32>,
        pub block: RefCell<Option<Arc<ChatBlock>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TranscriptItem {
        const NAME: &'static str = "BaudeTranscriptItem";
        type Type = super::TranscriptItem;
    }

    impl ObjectImpl for TranscriptItem {}
}

glib::wrapper! {
    pub struct TranscriptItem(ObjectSubclass<item::TranscriptItem>);
}

impl TranscriptItem {
    pub fn new(index: u32, block: Arc<ChatBlock>) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp().index.set(index);
        *obj.imp().block.borrow_mut() = Some(block);
        obj
    }

    pub fn index(&self) -> u32 {
        self.imp().index.get()
    }

    pub fn block(&self) -> Option<Arc<ChatBlock>> {
        self.imp().block.borrow().clone()
    }
}

struct BoundRow {
    /// Its block's index in the whole chat (find's shading).
    index: usize,
    slot: glib::WeakRef<gtk::Box>,
    clamp: glib::WeakRef<adw::Clamp>,
    block: Arc<ChatBlock>,
    linked: Option<String>,
}

/// How many trailing blocks to load into `gtk::ListView` on initial chat open (2–3 screenfuls).
/// GTK4's `ListView` eagerly binds up to ~200 rows per tile, so opening straight into a 40-row tail window
/// avoids binding hundreds of off-screen rows at swap time while still loading older history seamlessly on scroll-up.
const INITIAL_TAIL: usize = 40;
/// How many older blocks to prepend each time the user scrolls near the top of the loaded window.
const PAGE_UP_BATCH: usize = 60;

/// Virtualised transcript view backed by `gtk::ListView`: opens on the newest tail window so initial chat swaps
/// stay fast regardless of total history length, prepends older pages seamlessly on scroll-up, preserves opened
/// tool-card disclosures across recycling, and updates only visible replies on Signal relinks.
pub struct TranscriptView {
    pub list: gtk::ListView,
    model: gio::ListStore,
    /// Full history of the open chat (shared via Arc, parsed off the GTK main thread).
    all_blocks: Rc<RefCell<Vec<Arc<ChatBlock>>>>,
    /// Start index in `all_blocks` currently exposed in `model` (`all_blocks[window_start..]`).
    window_start: Rc<Cell<usize>>,
    /// Guard against re-entrant page-up loads while adjusting scroll position.
    paging: Rc<Cell<bool>>,
    full_width: Rc<Cell<bool>>,
    disclosed: Disclosed,
    bound: Rc<RefCell<Vec<BoundRow>>>,
    /// What find looks for and its current match (block, nth in it), shaded in the rows drawn.
    find: Finding,
}

/// Find's words and its current match, as the transcript shades them.
type Finding = Rc<RefCell<Option<(String, Option<(usize, usize)>)>>>;

fn clamp_sizes(full: bool) -> (i32, i32) {
    if full {
        (100_000, 100_000)
    } else {
        (px("gap.chat-max"), px("gap.chat-tighten"))
    }
}

impl TranscriptView {
    pub fn new() -> Self {
        let model = gio::ListStore::new::<TranscriptItem>();
        let selection = gtk::NoSelection::new(Some(model.clone()));
        let full_width = Rc::new(Cell::new(false));
        let disclosed: Disclosed = Rc::default();
        let bound: Rc<RefCell<Vec<BoundRow>>> = Rc::default();
        let find: Finding = Rc::default();

        let factory = gtk::SignalListItemFactory::new();
        {
            let full_width = Rc::clone(&full_width);
            factory.connect_setup(move |_, obj| {
                let Some(list_item) = obj.downcast_ref::<gtk::ListItem>() else {
                    return;
                };
                list_item.set_activatable(false);
                list_item.set_selectable(false);
                let slot = gtk::Box::builder()
                    .orientation(gtk::Orientation::Vertical)
                    .margin_start(px("gap.chat-h"))
                    .margin_end(px("gap.chat-h"))
                    .margin_top(5)
                    .margin_bottom(5)
                    .build();
                let (most, tighten) = clamp_sizes(full_width.get());
                let clamp = adw::Clamp::builder()
                    .child(&slot)
                    .maximum_size(most)
                    .tightening_threshold(tighten)
                    .build();
                list_item.set_child(Some(&clamp));
            });
        }
        {
            let full_width = Rc::clone(&full_width);
            let disclosed = Rc::clone(&disclosed);
            let bound = Rc::clone(&bound);
            let find = Rc::clone(&find);
            factory.connect_bind(move |_, obj| {
                let Some(list_item) = obj.downcast_ref::<gtk::ListItem>() else {
                    return;
                };
                let Some(item) = list_item.item().and_downcast::<TranscriptItem>() else {
                    return;
                };
                let Some(block) = item.block() else { return };
                let Some(clamp) = list_item.child().and_downcast::<adw::Clamp>() else {
                    return;
                };
                let Some(slot) = clamp.child().and_downcast::<gtk::Box>() else {
                    return;
                };
                let (most, tighten) = clamp_sizes(full_width.get());
                if clamp.maximum_size() != most {
                    clamp.set_maximum_size(most);
                    clamp.set_tightening_threshold(tighten);
                }
                while let Some(child) = slot.first_child() {
                    slot.remove(&child);
                }
                let linked_text = linked(&block);
                let widget = render_linked_with(&block, linked_text.as_deref(), &disclosed);
                slot.append(&widget);
                let index = item.index() as usize;
                if let Some((query, current)) = find.borrow().as_ref() {
                    shade(slot.upcast_ref(), query, current.filter(|(b, _)| *b == index).map(|(_, n)| n));
                }
                let mut rows = bound.borrow_mut();
                rows.retain(|r| r.slot.upgrade().is_some_and(|s| s != slot));
                rows.push(BoundRow {
                    index,
                    slot: slot.downgrade(),
                    clamp: clamp.downgrade(),
                    block,
                    linked: linked_text,
                });
            });
        }
        {
            let bound = Rc::clone(&bound);
            factory.connect_unbind(move |_, obj| {
                let Some(list_item) = obj.downcast_ref::<gtk::ListItem>() else {
                    return;
                };
                let Some(clamp) = list_item.child().and_downcast::<adw::Clamp>() else {
                    return;
                };
                let Some(slot) = clamp.child().and_downcast::<gtk::Box>() else {
                    return;
                };
                while let Some(child) = slot.first_child() {
                    slot.remove(&child);
                }
                bound
                    .borrow_mut()
                    .retain(|r| r.slot.upgrade().is_some_and(|s| s != slot));
            });
        }

        let list = gtk::ListView::builder()
            .model(&selection)
            .factory(&factory)
            .css_classes(["transcript-list", "zoomable"])
            .build();
        Self {
            list,
            model,
            all_blocks: Rc::default(),
            window_start: Rc::new(Cell::new(0)),
            paging: Rc::new(Cell::new(false)),
            full_width,
            disclosed,
            bound,
            find,
        }
    }

    /// The line of what's selected in the chat drawn, if anything is (find's words as it's opened).
    pub fn selected_line(&self) -> Option<String> {
        for row in self.bound.borrow().iter() {
            let Some(slot) = row.slot.upgrade() else { continue };
            let mut stack: Vec<gtk::Widget> = vec![slot.upcast()];
            while let Some(w) = stack.pop() {
                if let Some(label) = w.downcast_ref::<gtk::Label>()
                    && let Some((a, b)) = label.selection_bounds()
                    && a != b
                {
                    let text: String = label.text().chars().skip(a.min(b) as usize).take((a - b).unsigned_abs() as usize).collect();
                    return text.lines().find(|l| !l.trim().is_empty()).map(|l| l.trim().to_owned());
                }
                let mut child = w.first_child();
                while let Some(c) = child {
                    child = c.next_sibling();
                    stack.push(c);
                }
            }
        }
        None
    }

    /// The whole chat's blocks, as find looks in them.
    pub fn blocks(&self) -> Vec<Arc<ChatBlock>> {
        self.all_blocks.borrow().clone()
    }

    /// What find looks for (None: nothing, its shading taken off) and its current match: shaded in every row drawn,
    /// and in each as it's drawn.
    pub fn set_find(&self, found: Option<(String, Option<(usize, usize)>)>) {
        *self.find.borrow_mut() = found.clone();
        for row in self.bound.borrow().iter() {
            if let Some(slot) = row.slot.upgrade() {
                match &found {
                    Some((query, current)) => shade(
                        slot.upcast_ref(),
                        query,
                        current.filter(|(b, _)| *b == row.index).map(|(_, n)| n),
                    ),
                    None => shade(slot.upcast_ref(), "", None),
                }
            }
        }
    }

    /// Watch `scroller`'s vertical adjustment to prepend older history batches seamlessly when scrolled near the top.
    pub fn attach_scroller(&self, scroller: &gtk::ScrolledWindow) {
        let model = self.model.clone();
        let all_blocks = Rc::clone(&self.all_blocks);
        let window_start = Rc::clone(&self.window_start);
        let paging = Rc::clone(&self.paging);
        let list = self.list.clone();
        scroller.vadjustment().connect_value_changed(move |adj| {
            let start = window_start.get();
            if start == 0 || paging.get() || adj.value() > 400.0 || adj.upper() <= adj.page_size() {
                return;
            }
            let new_start = start.saturating_sub(PAGE_UP_BATCH);
            let added_count = start - new_start;
            let added: Vec<TranscriptItem> = {
                let blocks = all_blocks.borrow();
                if start > blocks.len() {
                    return;
                }
                blocks[new_start..start]
                    .iter()
                    .enumerate()
                    .map(|(off, block)| {
                        TranscriptItem::new((new_start + off) as u32, Arc::clone(block))
                    })
                    .collect()
            };
            paging.set(true);
            window_start.set(new_start);
            model.splice(0, 0, &added);
            // Keep the previously visible top item anchored in place after prepending older items.
            list.scroll_to(added_count as u32, gtk::ListScrollFlags::NONE, None);
            let paging_done = Rc::clone(&paging);
            glib::idle_add_local_once(move || paging_done.set(false));
        });
    }

    pub fn clear_disclosed(&self) {
        self.disclosed.borrow_mut().clear();
    }

    pub fn set_full_width(&self, full: bool) {
        self.full_width.set(full);
        let (most, tighten) = clamp_sizes(full);
        let mut bound = self.bound.borrow_mut();
        bound.retain(|row| {
            let Some(clamp) = row.clamp.upgrade() else {
                return false;
            };
            clamp.set_maximum_size(most);
            clamp.set_tightening_threshold(tighten);
            true
        });
    }

    pub fn sync(
        &self,
        blocks: &[Arc<ChatBlock>],
        reset: bool,
        stick: &Cell<bool>,
        scroller: &gtk::ScrolledWindow,
    ) {
        let mut all = self.all_blocks.borrow_mut();
        let old_start = self.window_start.get().min(all.len());
        let new_start = if reset {
            blocks.len().saturating_sub(INITIAL_TAIL)
        } else {
            old_start.min(blocks.len())
        };
        let old_slice = &all[old_start..];
        let new_slice = &blocks[new_start..];
        let keep = if reset || old_start != new_start {
            0
        } else {
            old_slice
                .iter()
                .zip(new_slice)
                .take_while(|(a, b)| Arc::ptr_eq(a, b) || a == b)
                .count()
        };
        if keep == old_slice.len()
            && keep == new_slice.len()
            && old_start == new_start
            && all.len() == blocks.len()
            && !reset
        {
            return;
        }
        let adjustment = scroller.vadjustment();
        let follow =
            reset || adjustment.upper() - adjustment.value() - adjustment.page_size() < 36.0;
        let removed = (old_slice.len() - keep) as u32;
        let added: Vec<TranscriptItem> = new_slice[keep..]
            .iter()
            .enumerate()
            .map(|(off, block)| {
                TranscriptItem::new((new_start + keep + off) as u32, Arc::clone(block))
            })
            .collect();
        self.paging.set(true);
        self.window_start.set(new_start);
        self.model.splice(keep as u32, removed, &added);
        *all = blocks.to_vec();
        let shown_len = new_slice.len();
        drop(all);
        if follow {
            stick.set(true);
            if shown_len > 0 {
                let last = (shown_len - 1) as u32;
                self.list.scroll_to(last, gtk::ListScrollFlags::NONE, None);
                if reset {
                    let list = self.list.clone();
                    let stick_adj = scroller.vadjustment();
                    let paging_done = Rc::clone(&self.paging);
                    glib::idle_add_local_once(move || {
                        if list.model().is_some_and(|m| m.n_items() > last) {
                            list.scroll_to(last, gtk::ListScrollFlags::NONE, None);
                            stick_adj
                                .set_value((stick_adj.upper() - stick_adj.page_size()).max(0.0));
                        }
                        paging_done.set(false);
                    });
                    return;
                }
            }
        }
        self.paging.set(false);
    }

    /// Re-render only currently bound visible replies whose Signal links changed (zero off-screen work or scroll jump).
    pub fn relink(&self) {
        let mut bound = self.bound.borrow_mut();
        bound.retain_mut(|row| {
            let Some(slot) = row.slot.upgrade() else {
                return false;
            };
            let Some(now) = linked(&row.block) else {
                return true;
            };
            if row.linked.as_deref() == Some(now.as_str()) {
                return true;
            }
            while let Some(child) = slot.first_child() {
                slot.remove(&child);
            }
            slot.append(&render_linked_with(&row.block, Some(&now), &self.disclosed));
            row.linked = Some(now);
            true
        });
    }

    /// Scroll to an arbitrary block index in the full history, expanding the loaded window upward if needed.
    pub fn jump_to(&self, index: usize) -> bool {
        let all = self.all_blocks.borrow();
        if index >= all.len() {
            return false;
        }
        let cur_start = self.window_start.get();
        if index < cur_start {
            let new_start = index.saturating_sub(10);
            let added: Vec<TranscriptItem> = all[new_start..cur_start]
                .iter()
                .enumerate()
                .map(|(off, block)| {
                    TranscriptItem::new((new_start + off) as u32, Arc::clone(block))
                })
                .collect();
            self.paging.set(true);
            self.window_start.set(new_start);
            self.model.splice(0, 0, &added);
            self.paging.set(false);
        }
        let pos = (index - self.window_start.get()) as u32;
        drop(all);
        self.list.scroll_to(pos, gtk::ListScrollFlags::NONE, None);
        true
    }
}

pub fn render(block: &ChatBlock) -> gtk::Widget {
    render_linked(block, linked(block).as_deref())
}

/// What a reply's drawn from: its text with Signal's links in it (signal::linked). None for any other block, which
/// Signal's links don't change.
pub fn linked(block: &ChatBlock) -> Option<String> {
    match block {
        ChatBlock::Reply(text) => Some(crate::side_panel::signal::linked(text)),
        _ => None,
    }
}

/// A block drawn, a reply from its linked text (linked).
pub fn render_linked(block: &ChatBlock, linked: Option<&str>) -> gtk::Widget {
    let empty: Disclosed = Rc::default();
    render_linked_with(block, linked, &empty)
}

fn render_linked_with(
    block: &ChatBlock,
    linked: Option<&str>,
    disclosed: &Disclosed,
) -> gtk::Widget {
    match block {
        ChatBlock::User(text) => {
            let bubble = markdown(text);
            bubble.set_halign(gtk::Align::End);
            bubble.add_css_class("user-bubble");
            bubble.upcast()
        }
        ChatBlock::Reply(text) => markdown(linked.unwrap_or(text)).upcast(),
        // (Claude's summarized narration between steps, in the conversation, dimmed: toolcards.ThinkingView)
        ChatBlock::Thinking(text) => {
            let view = markdown(text);
            view.add_css_class("thinking");
            view.upcast()
        }
        ChatBlock::Tool(tool) => tool_card(tool, disclosed).upcast(),
    }
}

/// A paragraph's label (markdownview.sel_label): wrapped, selectable, its web links opened.
fn sel_label(markup: &str) -> gtk::Label {
    let text = paragraph("");
    text.set_markup(markup);
    text.connect_activate_link(|label, uri| {
        if uri.starts_with("https://") || uri.starts_with("http://") || uri.starts_with("mailto:") {
            return gtk::glib::Propagation::Proceed;
        }
        crate::side_panel::signal::activate(label, uri);
        gtk::glib::Propagation::Stop
    });
    if markup.contains("baude-ref:") {
        crate::side_panel::signal::follow(&text);
    }
    text
}

/// What a block being read is, till its end (markdownview.markdown_blocks' kinds).
enum Block {
    Para,
    Heading(u8),
    Item { depth: usize, marker: String },
    Quote,
}

/// Markdown drawn as markdownview.MarkdownView draws it: a widget a block (a paragraph, a heading, a list item with
/// its marker, a quote, a rule, a code block, a table), 6px apart.
pub fn markdown(source: &str) -> gtk::Box {
    let container = column(6);
    let mut markup = String::new();
    let mut code = None::<String>;
    let mut language = String::new();
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut blocks: Vec<Block> = Vec::new();
    let mut quotes = 0usize;
    let mut table: Option<Vec<Vec<String>>> = None;
    let mut link_ends: Vec<String> = Vec::new();
    let escape = gtk::glib::markup_escape_text;
    let options =
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS;
    // (what's been read so far drawn as the block it's in: called as a block ends, or another starts inside it)
    let flush = |container: &gtk::Box, markup: &mut String, block: Option<&Block>, quoted: bool| {
        let text = markup.trim().to_owned();
        markup.clear();
        if text.is_empty() {
            return;
        }
        let widget: gtk::Widget = match block {
            Some(Block::Heading(level)) => {
                let label = sel_label(&format!("<b>{text}</b>"));
                label.add_css_class(&format!("md-h{}", (*level).min(3)));
                crate::side_panel::signal::with_logos(&label)
            }
            Some(Block::Item { depth, marker }) => {
                let row = gtk::Box::builder()
                    .spacing(6)
                    .margin_start(6 + 18 * *depth as i32)
                    .build();
                let mark = gtk::Label::builder()
                    .label(marker.as_str())
                    .yalign(0.0)
                    .xalign(1.0)
                    .width_chars(2)
                    .css_classes(["md-marker"])
                    .build();
                let body = sel_label(&text);
                body.set_hexpand(true);
                row.append(&mark);
                row.append(&crate::side_panel::signal::with_logos(&body));
                row.upcast()
            }
            _ => {
                let label = sel_label(&text);
                if quoted {
                    label.add_css_class("md-quote");
                }
                crate::side_panel::signal::with_logos(&label)
            }
        };
        container.append(&widget);
    };
    for event in Parser::new_ext(source, options) {
        if let Some(rows) = table.as_mut() {
            match event {
                Event::End(TagEnd::Table) => {
                    container.append(&markdown_table(&table.take().unwrap_or_default()));
                }
                Event::Start(Tag::TableHead | Tag::TableRow) => rows.push(Vec::new()),
                Event::Start(Tag::TableCell) => markup.clear(),
                Event::End(TagEnd::TableCell) => {
                    if let Some(row) = rows.last_mut() {
                        row.push(std::mem::take(&mut markup));
                    }
                }
                Event::Text(text) => markup.push_str(&escape(&text)),
                Event::Code(text) => markup.push_str(&inline_code(&text)),
                Event::Start(Tag::Strong) => markup.push_str("<b>"),
                Event::End(TagEnd::Strong) => markup.push_str("</b>"),
                Event::Start(Tag::Emphasis) => markup.push_str("<i>"),
                Event::End(TagEnd::Emphasis) => markup.push_str("</i>"),
                _ => {}
            }
            continue;
        }
        match event {
            Event::Start(Tag::Table(_)) => {
                flush(&container, &mut markup, blocks.last(), quotes > 0);
                table = Some(Vec::new());
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                flush(&container, &mut markup, blocks.last(), quotes > 0);
                language = match kind {
                    pulldown_cmark::CodeBlockKind::Fenced(lang) => lang.into_string(),
                    pulldown_cmark::CodeBlockKind::Indented => String::new(),
                };
                code = Some(String::new());
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some(code) = code.take() {
                    container.append(&code_block(
                        language.split_whitespace().next().unwrap_or(""),
                        &code,
                    ));
                }
            }
            Event::Text(text) if code.is_some() => code.as_mut().unwrap().push_str(&text),
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
                markup.push_str(&escape(&text));
            }
            Event::Code(text) => markup.push_str(&inline_code(&text)),
            Event::Start(Tag::Strong) => markup.push_str("<b>"),
            Event::End(TagEnd::Strong) => markup.push_str("</b>"),
            Event::Start(Tag::Emphasis) => markup.push_str("<i>"),
            Event::End(TagEnd::Emphasis) => markup.push_str("</i>"),
            Event::Start(Tag::Strikethrough) => markup.push_str("<s>"),
            Event::End(TagEnd::Strikethrough) => markup.push_str("</s>"),
            Event::Start(Tag::Link { dest_url, .. }) => {
                match crate::side_panel::signal::link_tags(&dest_url) {
                    Some((open, close)) => {
                        markup.push_str(&open);
                        link_ends.push(close);
                    }
                    None => {
                        let _ = write!(markup, "<a href=\"{}\">", escape(&dest_url));
                        link_ends.push("</a>".into());
                    }
                }
            }
            Event::End(TagEnd::Link) => {
                markup.push_str(&link_ends.pop().unwrap_or_else(|| "</a>".into()))
            }
            Event::Start(Tag::Heading { level, .. }) => {
                flush(&container, &mut markup, blocks.last(), quotes > 0);
                blocks.push(Block::Heading(level as u8));
            }
            Event::Start(Tag::Paragraph) => {
                if !matches!(blocks.last(), Some(Block::Item { .. })) {
                    flush(&container, &mut markup, blocks.last(), quotes > 0);
                    blocks.push(Block::Para);
                }
            }
            Event::End(TagEnd::Paragraph) => {
                if matches!(blocks.last(), Some(Block::Para)) {
                    flush(&container, &mut markup, blocks.last(), quotes > 0);
                    blocks.pop();
                }
            }
            Event::End(TagEnd::Heading(_)) => {
                flush(&container, &mut markup, blocks.last(), quotes > 0);
                blocks.pop();
            }
            Event::Start(Tag::List(start)) => {
                flush(&container, &mut markup, blocks.last(), quotes > 0);
                lists.push(start);
            }
            Event::End(TagEnd::List(_)) => {
                lists.pop();
            }
            Event::Start(Tag::Item) => {
                flush(&container, &mut markup, blocks.last(), quotes > 0);
                let depth = lists.len().saturating_sub(1);
                let marker = match lists.last_mut() {
                    Some(Some(number)) => {
                        *number += 1;
                        format!("{}.", *number - 1)
                    }
                    _ => (if depth % 2 == 0 { "•" } else { "◦" }).to_owned(),
                };
                blocks.push(Block::Item { depth, marker });
            }
            Event::End(TagEnd::Item) => {
                flush(&container, &mut markup, blocks.last(), quotes > 0);
                blocks.pop();
            }
            Event::Start(Tag::BlockQuote(_)) => {
                flush(&container, &mut markup, blocks.last(), quotes > 0);
                quotes += 1;
                blocks.push(Block::Quote);
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                flush(&container, &mut markup, blocks.last(), true);
                quotes -= 1;
                blocks.pop();
            }
            Event::SoftBreak => markup.push(' '),
            Event::HardBreak => markup.push('\n'),
            Event::Rule => {
                flush(&container, &mut markup, blocks.last(), quotes > 0);
                container.append(
                    &gtk::Separator::builder()
                        .margin_top(4)
                        .margin_bottom(4)
                        .build(),
                );
            }
            Event::TaskListMarker(true) => markup.push_str("☑ "),
            Event::TaskListMarker(false) => markup.push_str("☐ "),
            _ => {}
        }
    }
    flush(&container, &mut markup, blocks.last(), quotes > 0);
    container
}

/// Inline code (markdownview._inline): in the code's letters, a little smaller, on a faint grey.
fn inline_code(text: &str) -> String {
    format!(
        "<span font_family=\"monospace\" size=\"90%\" bgcolor=\"#7f7f7f\" bgalpha=\"22%\">{}</span>",
        gtk::glib::markup_escape_text(text)
    )
}

/// A table (markdownview.markdown_table): a grid, its header shaded, its rows ruled; wider than the chat, it scrolls.
fn markdown_table(rows: &[Vec<String>]) -> gtk::ScrolledWindow {
    let grid = gtk::Grid::builder()
        .halign(gtk::Align::Start)
        .css_classes(["md-table"])
        .build();
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    for (r, cells) in rows.iter().enumerate() {
        for c in 0..width {
            let cell = cells.get(c).map(String::as_str).unwrap_or("");
            let label = sel_label(&if r == 0 {
                format!("<b>{cell}</b>")
            } else {
                cell.to_owned()
            });
            label.set_wrap(cell.chars().count() > 40);
            if cell.chars().count() > 40 {
                label.set_width_chars(40);
                label.set_max_width_chars(40);
            }
            label.set_valign(gtk::Align::Fill);
            label.set_yalign(0.0);
            label.add_css_class(if r == 0 { "md-head" } else { "md-cell" });
            grid.attach(&label, c as i32, r as i32, 1, 1);
        }
    }
    gtk::ScrolledWindow::builder()
        .child(&grid)
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .css_classes(["md-table-scroll"])
        .build()
}

/// What a code block's at most (CodeBlock.max_height): 2/3 of the chat's visible height, once that's known. (An
/// atomic, not a thread-local: a crate with thread-locals can't be hot patched.)
static CODE_MAX: AtomicI32 = AtomicI32::new(600);

/// Code blocks at most h tall (at least 160), those drawn already in root too (CodeBlock.set_max_height).
pub fn set_code_max_height(root: &gtk::Widget, h: f64) {
    let h = (h as i32).max(160);
    if CODE_MAX.swap(h, Ordering::Relaxed) == h {
        return;
    }
    fn walk(widget: &gtk::Widget, h: i32) {
        if let Some(scroll) = widget.downcast_ref::<gtk::ScrolledWindow>()
            && scroll.has_css_class("code-scroll")
        {
            scroll.set_max_content_height(h);
            return;
        }
        let mut child = widget.first_child();
        while let Some(widget) = child {
            walk(&widget, h);
            child = widget.next_sibling();
        }
    }
    walk(root, h);
}

/// A block of code: its text in a scroller at most 2/3 of the chat tall (set_code_max_height), its language and Copy over its top right corner
/// (markdownview.CodeBlock).
pub fn code_block(language: &str, code: &str) -> gtk::Overlay {
    let code = code.trim_end_matches('\n').to_owned();
    let text = gtk::Label::builder()
        .label(&code)
        .xalign(0.0)
        .yalign(0.0)
        .selectable(true)
        .css_classes(["mono"])
        .build();
    let scroll = gtk::ScrolledWindow::builder()
        .child(&text)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .propagate_natural_height(true)
        .max_content_height(CODE_MAX.load(Ordering::Relaxed))
        .css_classes(["code-scroll"])
        .build();
    let block = gtk::Overlay::builder()
        .child(&scroll)
        .css_classes(["codeblock"])
        .build();
    let corner = gtk::Box::builder()
        .spacing(4)
        .halign(gtk::Align::End)
        .valign(gtk::Align::Start)
        .css_classes(["code-corner"])
        .build();
    if !language.is_empty() {
        corner.append(
            &gtk::Label::builder()
                .label(language)
                .css_classes(["code-lang"])
                .build(),
        );
    }
    let copy = icon_button("edit-copy-symbolic", "Copy");
    copy.add_css_class("code-copy");
    copy.connect_clicked(move |button| button.clipboard().set_text(&code));
    corner.append(&copy);
    block.add_overlay(&corner);
    block
}

/// A tool call as toolcards.ToolCard draws it: one line, its name in bold, the toggles that open what it was given and
/// what came back (Output once there's some, Error for a failed one), a line on what it's for (summarize_tool), and a
/// spinner while it runs; what the toggles open goes under it. A failed one's border is red.
fn tool_card(tool: &ToolCall, disclosed: &Disclosed) -> gtk::Box {
    let (name, failed) = (tool.name.as_str(), tool.failed);
    let card = column(0);
    card.add_css_class("tool-card");
    if failed {
        card.add_css_class("error");
    }
    let grid = gtk::Grid::new();
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let title = gtk::Label::builder().xalign(0.0).build();
    let shown = tool_label(name);
    if shown.chars().count() > 40 {
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        title.set_max_width_chars(40);
    }
    title.set_markup(&format!("<b>{}</b>", gtk::glib::markup_escape_text(&shown)));
    let toggles = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    let header = gtk::Label::builder()
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .hexpand(true)
        .selectable(true)
        .can_focus(false)
        .label(tool.description.as_str())
        .build();
    line.append(&title);
    line.append(&toggles);
    line.append(&header);
    grid.attach(&line, 0, 0, 1, 1);
    card.append(&grid);
    let lang = if tool.is_shell() { "bash" } else { "json" };
    let body = tool.body.clone();
    disclosure(
        &toggles,
        &grid,
        1,
        &input_word(name),
        (tool.id.clone(), false),
        disclosed,
        move || code_block(lang, &body).upcast(),
    );
    if let Some(text) = tool.output.clone() {
        let word = say(if failed { "meta.error" } else { "meta.output" }, &[]);
        disclosure(
            &toggles,
            &grid,
            2,
            &word,
            (tool.id.clone(), true),
            disclosed,
            move || code_block("", &text).upcast(),
        );
    } else if tool.running() {
        let spinner = gtk::Spinner::builder()
            .spinning(true)
            .width_request(16)
            .height_request(16)
            .valign(gtk::Align::Center)
            .build();
        line.append(&spinner);
    }
    card
}

/// A toggle button in a card's line (widgets.Disclosure, button=True) opening child in the grid's row under it. The
/// child's built the first time it's opened, and open state is remembered across `gtk::ListView` recycling.
fn disclosure(
    toggles: &gtk::Box,
    grid: &gtk::Grid,
    row: i32,
    word: &str,
    key: (String, bool),
    disclosed: &Disclosed,
    child: impl FnOnce() -> gtk::Widget + 'static,
) {
    let was_open = disclosed.borrow().contains(&key);
    let text = gtk::Label::builder().label(word).xalign(0.5).build();
    let button = gtk::ToggleButton::builder()
        .child(&text)
        .valign(gtk::Align::Center)
        .focus_on_click(false)
        .active(was_open)
        .build();
    button.add_css_class("tool-toggle");
    toggles.append(&button);
    let reveal = gtk::Revealer::builder().reveal_child(was_open).build();
    grid.attach(&reveal, 0, row, 1, 1);
    let child = std::cell::Cell::new(Some(child));
    if was_open && let Some(build) = child.take() {
        reveal.set_child(Some(&build()));
    }
    let disclosed = Rc::clone(disclosed);
    button.connect_toggled(move |button| {
        let on = button.is_active();
        if on {
            disclosed.borrow_mut().insert(key.clone());
            if let Some(build) = child.take() {
                reveal.set_child(Some(&build()));
            }
        } else {
            disclosed.borrow_mut().remove(&key);
        }
        reveal.set_reveal_child(on);
    });
}

/// Find's shading in a block's widgets (chatfind.ChatFind.shade): each label's occurrences of query, any case, on a
/// light accent; the current one (current: its nth in the block) stronger. An empty query takes the shading off.
fn shade(widget: &gtk::Widget, query: &str, current: Option<usize>) {
    let mut nth = 0;
    let mut labels = Vec::new();
    let mut stack = vec![widget.clone()];
    while let Some(w) = stack.pop() {
        if let Some(label) = w.downcast_ref::<gtk::Label>() {
            labels.push(label.clone());
        }
        let mut child = w.last_child();
        while let Some(c) = child {
            child = c.prev_sibling();
            stack.push(c);
        }
    }
    for label in labels {
        let found = client_core::find::occurrences(&label.text(), query);
        if found.is_empty() {
            if label.attributes().is_some() && label.widget_name() == "found" {
                label.set_attributes(None);
                label.set_widget_name("");
            }
            continue;
        }
        let attrs = gtk::pango::AttrList::new();
        for (start, end) in found {
            let strong = current == Some(nth);
            nth += 1;
            let mut bg = gtk::pango::AttrColor::new_background(0xf5 * 257, 0xc2 * 257, 0x11 * 257);
            bg.set_start_index(start as u32);
            bg.set_end_index(end as u32);
            attrs.insert(bg);
            let mut alpha = gtk::pango::AttrInt::new_background_alpha(if strong { 65535 } else { 26000 });
            alpha.set_start_index(start as u32);
            alpha.set_end_index(end as u32);
            attrs.insert(alpha);
        }
        label.set_attributes(Some(&attrs));
        label.set_widget_name("found");
    }
}
