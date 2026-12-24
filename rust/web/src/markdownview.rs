//! Markdown as the chat shows it (markdownview.py): paragraphs, headings, lists, quotes, tables, code, links and
//! emphasis, built as DOM elements, never as HTML text, so a transcript can't put markup or script on the page.
//! Raw HTML in the source is shown as the text it is.

use client_core::copy::say;
use leptos::prelude::*;
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use crate::{
    imageviews::{AskPicture, PictureSource},
    widgets::IconButton,
};

enum Node {
    Text(String),
    Code(String),
    Break,
    Rule,
    Element(Element, Vec<Node>),
}

enum Element {
    Paragraph,
    Heading(HeadingLevel),
    Quote,
    CodeBlock(String),
    List(Option<u64>),
    Item,
    Emphasis,
    Strong,
    Strike,
    Link(String),
    Image(String),
    Table,
    Head,
    Row,
    Cell,
    Other,
}

fn element(tag: Tag) -> Element {
    match tag {
        Tag::Paragraph => Element::Paragraph,
        Tag::Heading { level, .. } => Element::Heading(level),
        Tag::BlockQuote(_) => Element::Quote,
        Tag::CodeBlock(CodeBlockKind::Fenced(lang)) => Element::CodeBlock(lang.to_string()),
        Tag::CodeBlock(CodeBlockKind::Indented) => Element::CodeBlock(String::new()),
        Tag::List(start) => Element::List(start),
        Tag::Item => Element::Item,
        Tag::Emphasis => Element::Emphasis,
        Tag::Strong => Element::Strong,
        Tag::Strikethrough => Element::Strike,
        Tag::Link { dest_url, .. } => Element::Link(dest_url.to_string()),
        Tag::Image { dest_url, .. } => Element::Image(dest_url.to_string()),
        Tag::Table(_) => Element::Table,
        Tag::TableHead => Element::Head,
        Tag::TableRow => Element::Row,
        Tag::TableCell => Element::Cell,
        _ => Element::Other,
    }
}

fn parse(source: &str) -> Vec<Node> {
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut stack: Vec<(Element, Vec<Node>)> = vec![(Element::Other, Vec::new())];
    for event in Parser::new_ext(source, options) {
        let top = &mut stack.last_mut().expect("the root").1;
        match event {
            Event::Start(tag) => stack.push((element(tag), Vec::new())),
            Event::End(TagEnd::Image) | Event::End(_) => {
                if stack.len() > 1 {
                    let (element, children) = stack.pop().expect("an open element");
                    stack
                        .last_mut()
                        .expect("the root")
                        .1
                        .push(Node::Element(element, children));
                }
            }
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
                match top.last_mut() {
                    Some(Node::Text(last)) => last.push_str(&text),
                    _ => top.push(Node::Text(text.to_string())),
                }
            }
            Event::Code(code) => top.push(Node::Code(code.to_string())),
            // (a line break inside a paragraph kept, as Python's paragraphs joined their lines with one)
            Event::SoftBreak => top.push(Node::Break),
            Event::HardBreak => top.push(Node::Break),
            Event::Rule => top.push(Node::Rule),
            Event::TaskListMarker(done) => {
                top.push(Node::Text(if done { "☑ " } else { "☐ " }.into()))
            }
            _ => {}
        }
    }
    while stack.len() > 1 {
        let (element, children) = stack.pop().expect("an open element");
        stack
            .last_mut()
            .expect("the root")
            .1
            .push(Node::Element(element, children));
    }
    stack.pop().map(|(_, nodes)| nodes).unwrap_or_default()
}

/// Only web and mail links are followed; anything else (javascript:, data:) is left as text.
pub fn safe_link(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:")
}

fn text_of(nodes: &[Node]) -> String {
    nodes
        .iter()
        .map(|node| match node {
            Node::Text(text) | Node::Code(text) => text.clone(),
            Node::Element(_, children) => text_of(children),
            Node::Break => "\n".into(),
            Node::Rule => String::new(),
        })
        .collect()
}

/// The highest heading level a message uses, drawn as h2 under the window's h1, the rest below it in turn, so
/// a reply that starts at ## doesn't skip a level for screen readers.
fn top_level(nodes: &[Node]) -> Option<usize> {
    nodes
        .iter()
        .filter_map(|node| match node {
            Node::Element(Element::Heading(level), _) => Some(*level as usize),
            Node::Element(_, children) => top_level(children),
            _ => None,
        })
        .min()
}

fn draw(nodes: Vec<Node>, top: usize) -> Vec<AnyView> {
    nodes.into_iter().map(|node| draw_one(node, top)).collect()
}

fn draw_one(node: Node, top: usize) -> AnyView {
    match node {
        Node::Text(text) => text.into_any(),
        Node::Code(code) => view! { <code class="inline-code">{code}</code> }.into_any(),
        Node::Break => view! { <br/> }.into_any(),
        Node::Rule => view! { <hr/> }.into_any(),
        Node::Element(element, children) => match element {
            Element::Paragraph => view! { <p>{draw(children, top)}</p> }.into_any(),
            Element::Heading(level) => {
                let inner = draw(children, top);
                let size = format!("md-h{}", (level as usize).min(3));
                match (level as usize).saturating_sub(top) {
                    0 => view! { <h2 class=size>{inner}</h2> }.into_any(),
                    1 => view! { <h3 class=size>{inner}</h3> }.into_any(),
                    _ => view! { <h4 class=size>{inner}</h4> }.into_any(),
                }
            }
            Element::Quote => view! { <blockquote>{draw(children, top)}</blockquote> }.into_any(),
            Element::CodeBlock(lang) => code_block(&lang, text_of(&children)).into_any(),
            Element::List(Some(start)) => {
                view! { <ol start=start>{draw(children, top)}</ol> }.into_any()
            }
            Element::List(None) => view! { <ul>{draw(children, top)}</ul> }.into_any(),
            Element::Item => view! { <li>{draw(children, top)}</li> }.into_any(),
            Element::Emphasis => view! { <em>{draw(children, top)}</em> }.into_any(),
            Element::Strong => view! { <strong>{draw(children, top)}</strong> }.into_any(),
            Element::Strike => view! { <s>{draw(children, top)}</s> }.into_any(),
            Element::Link(url) if safe_link(&url) => view! {
                <a href=url target="_blank" rel="noopener noreferrer">{draw(children, top)}</a>
            }
            .into_any(),
            Element::Link(_) => draw(children, top).into_any(),
            // (an ask's picture, by the name its pictures list; anything else stays its words)
            Element::Image(name) => {
                let alt = text_of(&children);
                match use_context::<PictureSource>().filter(|source| source.meta(&name).is_some()) {
                    Some(source) => {
                        view! { <AskPicture source=source name=name alt=alt/> }.into_any()
                    }
                    None => alt.into_any(),
                }
            }
            Element::Table => {
                view! { <div class="md-table"><table>{draw(children, top)}</table></div> }
                    .into_any()
            }
            Element::Head => view! { <thead><tr>{draw(children, top)}</tr></thead> }.into_any(),
            Element::Row => view! { <tr>{draw(children, top)}</tr> }.into_any(),
            Element::Cell => view! { <td>{draw(children, top)}</td> }.into_any(),
            Element::Other => draw(children, top).into_any(),
        },
    }
}

/// A block of code (widgets.CodeBlock): monospace, scrolling sideways, its language and a copy button in its
/// corner.
pub fn code_block(language: &str, code: String) -> impl IntoView {
    let language = (!language.is_empty()).then(|| language.to_owned());
    let label = language.clone();
    let text = code.clone();
    let copy = move || {
        if let Some(window) = web_sys::window() {
            let written = window.navigator().clipboard().write_text(&text);
            // (refused when the page isn't focused: nothing to say, as on the desktop)
            leptos::task::spawn_local(async move {
                let _ = wasm_bindgen_futures::JsFuture::from(written).await;
            });
        }
    };
    view! {
        <div class="code-wrap">
            <pre class="code-block" aria-label=label tabindex="0"><code>{code}</code></pre>
            <div class="code-tools">
                {language.map(|language| view! { <span class="code-language" aria-hidden="true">{language}</span> })}
                <IconButton icon="edit-copy-symbolic" tip=say("common.copy", &[]) on_click=copy/>
            </div>
        </div>
    }
}

/// Markdown drawn as the chat's text.
#[component]
pub fn Markdown(source: String, #[prop(optional)] class: &'static str) -> impl IntoView {
    let nodes = parse(&source);
    let top = top_level(&nodes).unwrap_or(1);
    let body = draw(nodes, top);
    view! { <div class=format!("markdown {class}")>{body}</div> }
}
