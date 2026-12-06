use std::fmt::Write as _;

use client_core::desktop::ChatPart;
use gtk::prelude::*;
use gtk4 as gtk;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use serde_json::Value;

pub fn column(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, spacing)
}

pub fn label(text: &str) -> gtk::Label {
    gtk::Label::builder().label(text).xalign(0.0).build()
}

pub fn line(text: &str) -> gtk::Label {
    let label = label(text);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label
}

pub fn paragraph(text: &str) -> gtk::Label {
    let label = label(text);
    label.set_wrap(true);
    label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    label.set_selectable(true);
    label.set_focusable(false);
    label
}

pub fn margins(widget: &impl IsA<gtk::Widget>, horizontal: i32, vertical: i32) {
    widget.set_margin_start(horizontal);
    widget.set_margin_end(horizontal);
    widget.set_margin_top(vertical);
    widget.set_margin_bottom(vertical);
}

pub fn clear(parent: &gtk::Box) {
    while let Some(child) = parent.first_child() {
        parent.remove(&child);
    }
}

pub fn icon(name: &str, tip: &str) -> gtk::Button {
    gtk::Button::builder()
        .icon_name(name)
        .tooltip_text(tip)
        .css_classes(["flat"])
        .build()
}

pub fn render(part: &ChatPart) -> gtk::Widget {
    match part {
        ChatPart::User(text) => {
            let bubble = markdown(text);
            bubble.set_halign(gtk::Align::End);
            bubble.add_css_class("user-bubble");
            bubble.upcast()
        }
        ChatPart::Markdown(text) => markdown(text).upcast(),
        ChatPart::Thinking(text) => {
            let fold = gtk::Expander::new(Some("Thinking"));
            fold.add_css_class("thinking");
            fold.set_child(Some(&markdown(text)));
            fold.upcast()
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
                language = kind.into_fenced().unwrap_or_default().into_string();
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

fn code_block(language: &str, code: &str) -> gtk::Box {
    let card = column(2);
    card.add_css_class("codeblock");
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 3);
    header.add_css_class("code-head");
    let lang = line(language);
    lang.add_css_class("dim-label");
    lang.set_hexpand(true);
    header.append(&lang);
    let copy = icon("edit-copy-symbolic", "Copy code");
    let clipboard = code.trim_end_matches('\n').to_owned();
    copy.connect_clicked(move |button| button.clipboard().set_text(&clipboard));
    copy.add_css_class("code-copy");
    header.append(&copy);
    card.append(&header);
    let body = paragraph(code.trim_end_matches('\n'));
    body.add_css_class("mono");
    margins(&body, 10, 7);
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(420)
        .child(&body)
        .build();
    card.append(&scroll);
    card
}

fn tool_card(name: &str, input: &Value, output: Option<&str>, failed: bool) -> gtk::Box {
    let card = column(4);
    card.add_css_class("tool-card");
    if failed {
        card.add_css_class("error");
    }
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    head.append(&label(name));
    let input_button = gtk::ToggleButton::with_label(if name == "Bash" { "Command" } else { "Input" });
    input_button.add_css_class("tool-toggle");
    head.append(&input_button);
    let body = input["command"].as_str().map(str::to_owned)
        .unwrap_or_else(|| serde_json::to_string_pretty(input).unwrap_or_default());
    let reveal_input = gtk::Revealer::builder().child(&code_block("", &body)).build();
    input_button.connect_toggled({
        let reveal = reveal_input.clone();
        move |button| reveal.set_reveal_child(button.is_active())
    });
    let reveal_output = output.map(|text| {
        let button = gtk::ToggleButton::with_label("Output");
        button.add_css_class("tool-toggle");
        head.append(&button);
        let reveal = gtk::Revealer::builder().child(&code_block("", text)).build();
        button.connect_toggled({
            let reveal = reveal.clone();
            move |button| reveal.set_reveal_child(button.is_active())
        });
        reveal
    });
    let summary = ["description", "file_path", "pattern", "command", "query"]
        .into_iter().find_map(|key| input[key].as_str()).unwrap_or("");
    let summary = line(summary);
    summary.add_css_class("dim-label");
    summary.set_hexpand(true);
    head.append(&summary);
    if output.is_some() {
        head.append(&gtk::Image::from_icon_name(if failed { "dialog-error-symbolic" } else { "object-select-symbolic" }));
    }
    card.append(&head);
    card.append(&reveal_input);
    if let Some(reveal) = reveal_output {
        card.append(&reveal);
    }
    card
}
