use std::fmt::Write as _;

use client_core::{copy::say, desktop::ChatPart};
use gtk::prelude::*;
use gtk4 as gtk;

use crate::widgets::*;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use serde_json::Value;

pub fn render(part: &ChatPart) -> gtk::Widget {
    match part {
        ChatPart::User(text) => {
            let bubble = markdown(text);
            bubble.set_halign(gtk::Align::End);
            bubble.add_css_class("user-bubble");
            bubble.upcast()
        }
        ChatPart::Markdown(text) => markdown(text).upcast(),
        // (Claude's summarized narration between steps, in the conversation, dimmed: toolcards.ThinkingView)
        ChatPart::Thinking(text) => {
            let view = markdown(text);
            view.add_css_class("thinking");
            view.upcast()
        }
        ChatPart::Tool { name, input, output, failed, .. } => {
            tool_card(name, input, output.as_deref(), *failed).upcast()
        }
    }
}

fn flush(container: &gtk::Box, markup: &mut String) {
    if !markup.trim().is_empty() {
        let text = paragraph("");
        text.set_markup(markup.trim_end());
        text.connect_activate_link(|_, uri| {
            if uri.starts_with("https://") || uri.starts_with("http://") || uri.starts_with("mailto:") {
                return gtk::glib::Propagation::Proceed;
            }
            gtk::glib::Propagation::Stop
        });
        container.append(&text);
    }
    markup.clear();
}

pub fn markdown(source: &str) -> gtk::Box {
    let container = column(8);
    let mut markup = String::new();
    let mut code = None::<String>;
    let mut language = String::new();
    let mut numbers = Vec::new();
    let escape = gtk::glib::markup_escape_text;
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS;
    for event in Parser::new_ext(source, options) {
        match event {
            Event::Start(Tag::CodeBlock(kind)) => {
                if numbers.is_empty() {
                    flush(&container, &mut markup);
                }
                language = match kind {
                    pulldown_cmark::CodeBlockKind::Fenced(lang) => lang.into_string(),
                    pulldown_cmark::CodeBlockKind::Indented => String::new(),
                };
                code = Some(String::new());
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some(code) = code.take() {
                    container.append(&code_block(language.split_whitespace().next().unwrap_or(""), &code));
                }
            }
            Event::Text(text) if code.is_some() => code.as_mut().unwrap().push_str(&text),
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
                markup.push_str(&escape(&text));
            }
            Event::Code(text) => { let _ = write!(markup, "<tt>{}</tt>", escape(&text)); }
            Event::Start(Tag::Strong) => markup.push_str("<b>"),
            Event::End(TagEnd::Strong) => markup.push_str("</b>"),
            Event::Start(Tag::Emphasis) => markup.push_str("<i>"),
            Event::End(TagEnd::Emphasis) => markup.push_str("</i>"),
            Event::Start(Tag::Strikethrough) => markup.push_str("<s>"),
            Event::End(TagEnd::Strikethrough) => markup.push_str("</s>"),
            Event::Start(Tag::Heading { .. }) => markup.push_str("<big><b>"),
            Event::End(TagEnd::Heading(_)) => markup.push_str("</b></big>\n\n"),
            Event::Start(Tag::Link { dest_url, .. }) => {
                let _ = write!(markup, "<a href=\"{}\">", escape(&dest_url));
            }
            Event::End(TagEnd::Link) => markup.push_str("</a>"),
            Event::Start(Tag::List(start)) => numbers.push(start),
            Event::End(TagEnd::List(_)) => { numbers.pop(); markup.push('\n'); }
            Event::Start(Tag::Item) => {
                markup.push_str(&"  ".repeat(numbers.len().saturating_sub(1)));
                if let Some(Some(number)) = numbers.last_mut() {
                    let _ = write!(markup, "{number}. ");
                    *number += 1;
                } else {
                    markup.push_str("• ");
                }
            }
            Event::End(TagEnd::Item) => markup.push('\n'),
            Event::End(TagEnd::Paragraph) if numbers.is_empty() => markup.push_str("\n\n"),
            Event::Start(Tag::BlockQuote(_)) => markup.push_str("<i>"),
            Event::End(TagEnd::BlockQuote(_)) => markup.push_str("</i>\n"),
            Event::End(TagEnd::TableCell) => markup.push_str("    "),
            Event::End(TagEnd::TableHead | TagEnd::TableRow) => markup.push('\n'),
            Event::SoftBreak => markup.push(' '),
            Event::HardBreak => markup.push('\n'),
            Event::Rule => markup.push_str("────────\n"),
            Event::TaskListMarker(true) => markup.push_str("☑ "),
            Event::TaskListMarker(false) => markup.push_str("☐ "),
            _ => {}
        }
    }
    flush(&container, &mut markup);
    container
}

/// A block of code: its text in a scroller at most 420px tall, its language and Copy over its top right corner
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
        .max_content_height(420)
        .css_classes(["code-scroll"])
        .build();
    let block = gtk::Overlay::builder().child(&scroll).css_classes(["codeblock"]).build();
    let corner = gtk::Box::builder()
        .spacing(4)
        .halign(gtk::Align::End)
        .valign(gtk::Align::Start)
        .css_classes(["code-corner"])
        .build();
    if !language.is_empty() {
        corner.append(&gtk::Label::builder().label(language).css_classes(["code-lang"]).build());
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
fn tool_card(name: &str, input: &Value, output: Option<&str>, failed: bool) -> gtk::Box {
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
        .label(summarize_tool(name, input))
        .build();
    line.append(&title);
    line.append(&toggles);
    line.append(&header);
    grid.attach(&line, 0, 0, 1, 1);
    card.append(&grid);
    let body = input["command"].as_str().map(str::to_owned)
        .unwrap_or_else(|| serde_json::to_string_pretty(input).unwrap_or_default());
    let lang = if is_shell(name) { "bash" } else { "json" };
    disclosure(&toggles, &grid, 1, &input_word(name), code_block(lang, &body).upcast());
    if let Some(text) = output {
        let word = say(if failed { "meta.error" } else { "meta.output" }, &[]);
        disclosure(&toggles, &grid, 2, &word, code_block("", text).upcast());
    } else {
        let spinner = gtk::Spinner::builder().spinning(true).width_request(16).height_request(16)
            .valign(gtk::Align::Center).build();
        line.append(&spinner);
    }
    card
}

/// A toggle button in a card's line (widgets.Disclosure, button=True) opening child in the grid's row under it.
fn disclosure(toggles: &gtk::Box, grid: &gtk::Grid, row: i32, word: &str, child: gtk::Widget) {
    let text = gtk::Label::builder().label(word).xalign(0.5).build();
    let button = gtk::ToggleButton::builder().child(&text).valign(gtk::Align::Center).focus_on_click(false).build();
    button.add_css_class("tool-toggle");
    toggles.append(&button);
    let reveal = gtk::Revealer::builder().child(&child).reveal_child(false).build();
    grid.attach(&reveal, 0, row, 1, 1);
    button.connect_toggled(move |button| reveal.set_reveal_child(button.is_active()));
}

fn base(name: &str) -> &str {
    name.rsplit("__").next().unwrap_or(name)
}

fn is_shell(name: &str) -> bool {
    matches!(base(name), "Bash" | "BashOutput" | "PowerShell")
}

/// What a card's input toggle says (toolcards._input_word): Command, Prompt, Diff or Input.
fn input_word(name: &str) -> String {
    let key = match base(name) {
        "Bash" | "BashOutput" | "PowerShell" => "common.command",
        "Task" | "Agent" => "common.prompt",
        "Edit" | "MultiEdit" => "tool_calls.diff",
        _ => "meta.input",
    };
    say(key, &[])
}

/// A tool's name as it's shown (toolnames.label): an MCP server's tool as "Server / Tool".
fn tool_label(name: &str) -> String {
    let Some(rest) = name.strip_prefix("mcp__") else { return name.to_owned() };
    let Some((server, tool)) = rest.split_once("__") else { return name.to_owned() };
    let words = |text: &str| text.replace('_', " ");
    let mut title = words(tool);
    if let Some(first) = title.get(..1) {
        title = first.to_uppercase() + &title[1..];
    }
    let server = words(server).split(' ').map(|word| {
        let mut chars = word.chars();
        chars.next().map(|c| c.to_uppercase().chain(chars).collect::<String>()).unwrap_or_default()
    }).collect::<Vec<_>>().join(" ");
    format!("{server} / {title}")
}

/// One line on what a call is for (toolcards.summarize_tool): Claude's description, or what it touches; a command
/// without a description gets nothing.
fn summarize_tool(_name: &str, input: &Value) -> String {
    let described = input["description"].as_str().is_some_and(|text| !text.trim().is_empty());
    if input["command"].is_string() && !described {
        return String::new();
    }
    ["description", "command", "file_path", "notebook_path", "pattern", "url", "query", "prompt", "path", "skill"]
        .into_iter()
        .filter_map(|key| input[key].as_str())
        .find(|text| !text.trim().is_empty())
        .map(|text| text.trim().lines().next().unwrap_or("").chars().take(120).collect())
        .unwrap_or_default()
}
