use std::{
    fmt::Write as _,
    sync::atomic::{AtomicI32, Ordering},
};

use client_core::{
    copy::say,
    history::{ChatBlock, ToolCall, input_word, tool_label},
    meshcard::{Mark, MeshCard},
};
use gtk::prelude::*;
use gtk4 as gtk;

use crate::widgets::*;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

/// What opens a mesh card's chat (its card handed back: its chat, or that it isn't listed here yet, said).
pub type OpenMesh = std::rc::Rc<dyn Fn(&MeshCard)>;

pub fn render(block: &ChatBlock, mesh: Option<&MeshCard>, open: &OpenMesh) -> gtk::Widget {
    if let (ChatBlock::Tool(tool), Some(card)) = (block, mesh) {
        return mesh_card(tool, card, open).upcast();
    }
    match block {
        ChatBlock::User(text) => {
            let bubble = markdown(text);
            bubble.set_halign(gtk::Align::End);
            bubble.add_css_class("user-bubble");
            bubble.upcast()
        }
        ChatBlock::Reply(text) => markdown(text).upcast(),
        // (Claude's summarized narration between steps, in the conversation, dimmed: toolcards.ThinkingView)
        ChatBlock::Thinking(text) => {
            let view = markdown(text);
            view.add_css_class("thinking");
            view.upcast()
        }
        ChatBlock::Tool(tool) => tool_card(tool).upcast(),
    }
}

/// A paragraph's label (markdownview.sel_label): wrapped, selectable, its web links opened.
fn sel_label(markup: &str) -> gtk::Label {
    let text = paragraph("");
    text.set_markup(markup);
    text.connect_activate_link(|_, uri| {
        if uri.starts_with("https://") || uri.starts_with("http://") || uri.starts_with("mailto:") {
            return gtk::glib::Propagation::Proceed;
        }
        gtk::glib::Propagation::Stop
    });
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
    markdown_with(source, None)
}

/// What draws a Markdown picture (alt, src, in a table's cell): its widget, or None for its words.
pub type PictureHook<'a> = &'a dyn Fn(&str, &str, bool) -> Option<gtk::Widget>;

/// Markdown as markdown() draws it, its pictures drawn by pictures (inboxview.AskMarkdown's): one on a line of its own
/// as a block of its own, one alone in a table's cell in that cell.
pub fn markdown_with(source: &str, pictures: Option<PictureHook>) -> gtk::Box {
    let container = column(6);
    let mut markup = String::new();
    let mut code = None::<String>;
    let mut language = String::new();
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut blocks: Vec<Block> = Vec::new();
    let mut quotes = 0usize;
    let mut table: Option<Vec<Vec<String>>> = None;
    // (a table's cells that are a picture alone: (row, column, alt, src))
    let mut cell_pictures: Vec<(usize, usize, String, String)> = Vec::new();
    // (a picture being read: where its words start in markup, its src, and its words)
    let mut picture: Option<(usize, String, String)> = None;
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
                label.upcast()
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
                row.append(&body);
                row.upcast()
            }
            _ => {
                let label = sel_label(&text);
                if quoted {
                    label.add_css_class("md-quote");
                }
                label.upcast()
            }
        };
        container.append(&widget);
    };
    for event in Parser::new_ext(source, options) {
        if let Some(rows) = table.as_mut() {
            match event {
                Event::End(TagEnd::Table) => {
                    let rows = table.take().unwrap_or_default();
                    let cells: Vec<_> = std::mem::take(&mut cell_pictures);
                    let cell = |r: usize, c: usize| {
                        let (_, _, alt, src) = cells.iter().find(|(cr, cc, _, _)| *cr == r && *cc == c)?;
                        pictures.and_then(|hook| hook(alt, src, true))
                    };
                    container.append(&markdown_table_with(&rows, &cell));
                }
                Event::Start(Tag::TableHead | Tag::TableRow) => rows.push(Vec::new()),
                Event::Start(Tag::TableCell) => markup.clear(),
                Event::Start(Tag::Image { dest_url, .. }) => {
                    picture = Some((markup.len(), dest_url.into_string(), String::new()));
                }
                Event::End(TagEnd::Image) => {
                    if let Some((start, src, alt)) = picture.take()
                        && markup[..start].trim().is_empty()
                    {
                        let r = rows.len().saturating_sub(1);
                        let c = rows.last().map_or(0, Vec::len);
                        cell_pictures.push((r, c, alt, src));
                    }
                }
                Event::End(TagEnd::TableCell) => {
                    if let Some(row) = rows.last_mut() {
                        row.push(std::mem::take(&mut markup));
                    }
                }
                Event::Text(text) => {
                    if let Some((_, _, alt)) = picture.as_mut() {
                        alt.push_str(&text);
                    }
                    markup.push_str(&escape(&text));
                }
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
            Event::Start(Tag::Image { dest_url, .. }) if pictures.is_some() => {
                picture = Some((markup.len(), dest_url.into_string(), String::new()));
            }
            Event::End(TagEnd::Image) if picture.is_some() => {
                let (start, src, alt) = picture.take().unwrap_or_default();
                if let Some(widget) = pictures.and_then(|hook| hook(&alt, &src, false)) {
                    markup.truncate(start);
                    flush(&container, &mut markup, blocks.last(), quotes > 0);
                    container.append(&widget);
                }
            }
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
                if let Some((_, _, alt)) = picture.as_mut() {
                    alt.push_str(&text);
                }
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
                let _ = write!(markup, "<a href=\"{}\">", escape(&dest_url));
            }
            Event::End(TagEnd::Link) => markup.push_str("</a>"),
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
fn markdown_table_with(
    rows: &[Vec<String>],
    cell_widget: &dyn Fn(usize, usize) -> Option<gtk::Widget>,
) -> gtk::ScrolledWindow {
    let grid = gtk::Grid::builder()
        .halign(gtk::Align::Start)
        .css_classes(["md-table"])
        .build();
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    for (r, cells) in rows.iter().enumerate() {
        for c in 0..width {
            if let Some(widget) = cell_widget(r, c) {
                let holder = gtk::Box::builder()
                    .css_classes([if r == 0 { "md-head" } else { "md-cell" }])
                    .valign(gtk::Align::Fill)
                    .build();
                holder.append(&widget);
                grid.attach(&holder, c as i32, r as i32, 1, 1);
                continue;
            }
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
fn tool_card(tool: &ToolCall) -> gtk::Box {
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
    disclosure(
        &toggles,
        &grid,
        1,
        &input_word(name),
        code_block(lang, &tool.body).upcast(),
    );
    if let Some(text) = tool.output.as_deref() {
        let word = say(if failed { "meta.error" } else { "meta.output" }, &[]);
        disclosure(&toggles, &grid, 2, &word, code_block("", text).upcast());
    } else {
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

/// A call of the mesh's tools (windowremote.MeshCard): start_session's line as a subagent's row, [mark] its title over
/// its host and model, ›, the whole line opening that chat; message_chat's a bubble "to" that chat, at the left. What
/// the chat said back under it, in a bubble of its own.
fn mesh_card(tool: &ToolCall, card: &MeshCard, open: &OpenMesh) -> gtk::Box {
    let outer = column(0);
    outer.add_css_class("mesh-card");
    if card.mark == Mark::Error {
        outer.add_css_class("error");
    }
    let frame = column(0);
    let grid = gtk::Grid::builder().column_homogeneous(true).margin_start(10).margin_end(10).build();
    let toggles = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    let clickable = |widget: &gtk::Widget| {
        let (open, card) = (open.clone(), card.clone());
        let click = gtk::GestureClick::new();
        click.connect_released(move |g, _, x, y| {
            if g.widget().is_some_and(|w| w.contains(x, y)) {
                open(&card);
            }
        });
        widget.add_controller(click);
    };
    if card.starts {
        frame.add_css_class("tool-card");
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        head.add_css_class("mesh-head");
        let mark: gtk::Widget = match card.mark {
            Mark::Running => gtk::Spinner::builder().spinning(true).width_request(16).height_request(16).build().upcast(),
            Mark::Done => gtk::Image::from_icon_name("object-select-symbolic").upcast(),
            Mark::Error => {
                let i = gtk::Image::from_icon_name("window-close-symbolic");
                i.add_css_class("error");
                i.upcast()
            }
        };
        mark.set_valign(gtk::Align::Center);
        head.append(&mark);
        let texts = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).valign(gtk::Align::Center).build();
        let title = gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build();
        title.set_markup(&format!("<b>{}</b>", gtk::glib::markup_escape_text(&card.title)));
        let line = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .label(card.line.as_str())
            .css_classes(["dim-label", "caption"])
            .build();
        line.set_tooltip_text(card.model_id.as_deref());
        texts.append(&title);
        texts.append(&line);
        head.append(&texts);
        head.append(&toggles);
        let chevron = gtk::Image::from_icon_name("go-next-symbolic");
        chevron.add_css_class("soft-icon");
        chevron.set_visible(card.openable);
        head.append(&chevron);
        if card.openable {
            head.add_css_class("openable");
            head.set_cursor_from_name(Some("pointer"));
            head.set_tooltip_text(card.tip.as_deref());
            clickable(head.upcast_ref());
        }
        frame.append(&head);
        disclosure(&toggles, &grid, 1, "Prompt", markdown(tool.input["prompt"].as_str().unwrap_or("")).upcast());
    } else {
        // (a message to another chat: drawn as that chat draws one, "to" it at its top, at the left)
        let bubble = column(6);
        bubble.set_halign(gtk::Align::Start);
        for class in ["user-bubble", "sender-bubble", "agent-bubble"] {
            bubble.add_css_class(class);
        }
        let who = gtk::Label::builder().xalign(0.0).wrap(true).css_classes(["sender-from"]).build();
        let escape = |t: &str| gtk::glib::markup_escape_text(t).to_string();
        let to = escape(&card.to).replacen(
            &escape(&card.title),
            &format!("<a href=\"chat\">{}</a>", escape(&card.title)),
            1,
        );
        who.set_markup(&to);
        let (o, c) = (open.clone(), card.clone());
        who.connect_activate_link(move |_, _| {
            o(&c);
            gtk::glib::Propagation::Stop
        });
        bubble.append(&who);
        bubble.append(&markdown(&card.said));
        frame.append(&bubble);
        if let Some(why) = &card.failure {
            let label = gtk::Label::builder()
                .label(why.as_str())
                .xalign(0.0)
                .wrap(true)
                .selectable(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .css_classes(["error", "caption"])
                .margin_start(4)
                .build();
            frame.append(&label);
        }
    }
    if card.starts && card.answer.is_none() && let Some(text) = tool.output.as_deref().filter(|_| card.mark == Mark::Error) {
        let word = say("meta.output", &[]);
        disclosure(&toggles, &grid, 2, &word, code_block("", text).upcast());
    }
    frame.append(&grid);
    outer.append(&frame);
    if let Some(said) = &card.answer {
        let box_ = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).margin_top(6).build();
        box_.add_css_class("mesh-answer");
        if card.partial {
            box_.append(&sel_label("<span alpha='60%'>What it had said so far</span>"));
        }
        box_.append(&markdown(said));
        outer.append(&box_);
    }
    outer
}

/// A toggle button in a card's line (widgets.Disclosure, button=True) opening child in the grid's row under it.
fn disclosure(toggles: &gtk::Box, grid: &gtk::Grid, row: i32, word: &str, child: gtk::Widget) {
    let text = gtk::Label::builder().label(word).xalign(0.5).build();
    let button = gtk::ToggleButton::builder()
        .child(&text)
        .valign(gtk::Align::Center)
        .focus_on_click(false)
        .build();
    button.add_css_class("tool-toggle");
    toggles.append(&button);
    let reveal = gtk::Revealer::builder()
        .child(&child)
        .reveal_child(false)
        .build();
    grid.attach(&reveal, 0, row, 1, 1);
    button.connect_toggled(move |button| reveal.set_reveal_child(button.is_active()));
}
