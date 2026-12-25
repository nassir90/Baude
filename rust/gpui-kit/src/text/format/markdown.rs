use gpui::SharedString;
use markdown::{
    mdast::{self, Node},
    ParseOptions,
};

use crate::{
    highlighter::HighlightTheme,
    text::{
        node::{
            self, CodeBlock, ImageNode, InlineNode, LinkMark, NodeContext, Paragraph, Span, Table,
            TableRow, TextMark,
        },
        TextViewStyle,
    },
};

/// Parse Markdown into a tree of nodes.
pub(crate) fn parse(
    raw: &str,
    style: &TextViewStyle,
    cx: &mut NodeContext,
    highlight_theme: &HighlightTheme,
) -> Result<node::Node, SharedString> {
    markdown::to_mdast(&raw, &ParseOptions::gfm())
        .map(|n| ast_to_node(n, style, cx, highlight_theme))
        .map_err(|e| e.to_string().into())
}

fn parse_table_row(table: &mut Table, node: &mdast::TableRow, cx: &mut NodeContext) {
    let mut row = TableRow::default();
    node.children.iter().for_each(|c| {
        match c {
            Node::TableCell(cell) => {
                parse_table_cell(&mut row, cell, cx);
            }
            _ => {}
        };
    });
    table.children.push(row);
}

fn parse_table_cell(row: &mut node::TableRow, node: &mdast::TableCell, cx: &mut NodeContext) {
    let mut paragraph = Paragraph::default();
    parse_children(&mut paragraph, &node.children, cx);
    let table_cell = node::TableCell {
        source: node.position.as_ref().map(|pos| pos.start.offset..pos.end.offset).unwrap_or_default(),
        children: paragraph,
        ..Default::default()
    };
    row.children.push(table_cell);
}

/// What starts with an element of HTML's (or a comment): anything else in <>s is something written, a <path> or a type's
/// <String>, which has to be seen.
pub fn is_html(raw: &str) -> bool {
    const ELEMENTS: &[&str] = &[
        "a", "abbr", "address", "area", "article", "aside", "audio", "b", "base", "bdi", "bdo", "blockquote", "body", "br",
        "button", "canvas", "caption", "center", "cite", "code", "col", "colgroup", "data", "datalist", "dd", "del",
        "details", "dfn", "dialog", "div", "dl", "dt", "em", "embed", "fieldset", "figcaption", "figure", "font", "footer",
        "form", "h1", "h2", "h3", "h4", "h5", "h6", "head", "header", "hgroup", "hr", "html", "i", "iframe", "img", "input",
        "ins", "kbd", "label", "legend", "li", "link", "main", "map", "mark", "menu", "meta", "meter", "nav", "noscript",
        "object", "ol", "optgroup", "option", "output", "p", "param", "picture", "pre", "progress", "q", "rp", "rt", "ruby",
        "s", "samp", "script", "search", "section", "select", "slot", "small", "source", "span", "strike", "strong",
        "style", "sub", "summary", "sup", "svg", "table", "tbody", "td", "template", "textarea", "tfoot", "th", "thead",
        "time", "title", "tr", "track", "tt", "u", "ul", "var", "video", "wbr",
    ];
    let tag = raw.trim_start().trim_start_matches('<');
    if tag.starts_with(['!', '?']) {
        return true;
    }
    let tag = tag.trim_start_matches('/');
    let name = &tag[..tag.find(|c: char| !c.is_ascii_alphanumeric() && c != '-').unwrap_or(tag.len())];
    ELEMENTS.contains(&name.to_ascii_lowercase().as_str())
}

/// What's inside bold, italic or struck words, or a link, with mark added to the looks it has. Its text.
fn styled(paragraph: &mut Paragraph, children: &[mdast::Node], mark: TextMark, cx: &mut NodeContext) -> String {
    let mut inner = Paragraph::default();
    let text = parse_children(&mut inner, children, cx);
    inner.mark(&mark);
    paragraph.merge(inner);
    text
}

/// A line's parts one after another, those between an HTML tag and its end (<b>, </b>) with that tag's look. Their text.
fn parse_children(paragraph: &mut Paragraph, children: &[mdast::Node], cx: &mut NodeContext) -> String {
    let mut text = String::new();
    let tags: Vec<_> = children.iter().map(|child| match child {
        Node::Html(html) => super::html::tag(&html.value),
        _ => None,
    }).collect();
    let is_tag: Vec<bool> = tags.iter().map(Option::is_some).collect();
    let looks = super::html::looks_between(tags.into_iter().enumerate().filter_map(|(at, tag)| Some((at, tag?))));
    for (at, child) in children.iter().enumerate() {
        // (known by its last part, a tag too: a line all inside one is still told from the next)
        if let Some(pos) = child.position() {
            paragraph.set_span(Span { start: pos.start.offset, end: pos.end.offset });
        }
        if is_tag[at] {
            continue;
        }
        let mut part = Paragraph::default();
        text.push_str(&parse_paragraph(&mut part, child, cx));
        // (the innermost first, as Markdown's own are)
        for (_, mark) in looks.iter().rev().filter(|(range, _)| range.contains(&at)) {
            part.mark(mark);
        }
        paragraph.merge(part);
    }
    text
}

fn parse_paragraph(paragraph: &mut Paragraph, node: &mdast::Node, cx: &mut NodeContext) -> String {
    let span = node.position().map(|pos| Span {
        start: pos.start.offset,
        end: pos.end.offset,
    });
    if let Some(span) = span {
        paragraph.set_span(span);
    }

    let mut text = String::new();

    match node {
        Node::Paragraph(val) => {
            text = parse_children(paragraph, &val.children, cx);
        }
        Node::Text(val) => {
            text = val.value.clone();
            paragraph.push(InlineNode::new(&text).marks(vec![(0..text.len(), TextMark::default())]).source(span));
        }
        Node::Emphasis(val) => {
            text = styled(paragraph, &val.children, TextMark::default().italic(), cx);
        }
        Node::Strong(val) => {
            text = styled(paragraph, &val.children, TextMark::default().bold(), cx);
        }
        Node::Delete(val) => {
            text = styled(paragraph, &val.children, TextMark::default().strikethrough(), cx);
        }
        Node::InlineCode(val) => {
            text = val.value.clone();
            paragraph.push(
                InlineNode::new(&text).marks(vec![(0..text.len(), TextMark::default().code())]).source(span),
            );
        }
        Node::Link(val) => {
            let link_mark = Some(LinkMark {
                url: val.url.clone().into(),
                title: val.title.clone().map(|s| s.into()),
                ..Default::default()
            });

            text = styled(paragraph, &val.children, TextMark { link: link_mark, ..Default::default() }, cx);
        }
        Node::Image(raw) => {
            paragraph.push_image(ImageNode {
                url: raw.url.clone().into(),
                title: raw.title.clone().map(|t| t.into()),
                alt: Some(raw.alt.clone().into()),
                ..Default::default()
            });
        }
        Node::InlineMath(raw) => {
            text = raw.value.clone();
            paragraph.push(
                InlineNode::new(&text).marks(vec![(0..text.len(), TextMark::default().code())]),
            );
        }
        Node::MdxTextExpression(raw) => {
            text = raw.value.clone();
            paragraph
                .push(InlineNode::new(&text).marks(vec![(0..text.len(), TextMark::default())]));
        }
        // (a line ended with two spaces or a \\)
        Node::Break(_) => {
            text = "\n".to_owned();
            paragraph.push(InlineNode::new(&text));
        }
        // (<module>, Vec<String>: words, not a tag of HTML's)
        Node::Html(val) if !is_html(&val.value) => {
            text = val.value.clone();
            paragraph.push(InlineNode::new(&text));
        }
        Node::Html(val) => match super::html::parse(&val.value, cx) {
            Ok(el) => {
                if el.is_break() {
                    text = "\n".to_owned();
                    paragraph.push(InlineNode::new(&text));
                } else {
                    if cfg!(debug_assertions) {
                        tracing::warn!("unsupported inline html tag: {:#?}", el);
                    }
                }
            }
            Err(err) => {
                if cfg!(debug_assertions) {
                    tracing::warn!("failed parsing html: {:#?}", err);
                }

                text.push_str(&val.value);
            }
        },
        Node::FootnoteReference(foot) => {
            let prefix = format!("[{}]", foot.identifier);
            paragraph.push(InlineNode::new(&prefix).marks(vec![(
                0..prefix.len(),
                TextMark {
                    italic: true,
                    ..Default::default()
                },
            )]));
        }
        Node::LinkReference(link) => {
            let link_mark = LinkMark {
                url: "".into(),
                title: link.label.clone().map(Into::into),
                identifier: Some(link.identifier.clone().into()),
                ..Default::default()
            };

            text = styled(paragraph, &link.children, TextMark { link: Some(link_mark), ..Default::default() }, cx);
        }
        _ => {
            if cfg!(debug_assertions) {
                tracing::warn!("unsupported inline node: {:#?}", node);
            }
        }
    }

    text
}

fn ast_to_node(
    value: mdast::Node,
    style: &TextViewStyle,
    cx: &mut NodeContext,
    highlight_theme: &HighlightTheme,
) -> node::Node {
    match value {
        Node::Root(val) => {
            let children = val
                .children
                .into_iter()
                .map(|c| ast_to_node(c, style, cx, highlight_theme))
                .collect();
            node::Node::Root { children }
        }
        Node::Paragraph(val) => {
            let mut paragraph = Paragraph::default();
            parse_children(&mut paragraph, &val.children, cx);

            node::Node::Paragraph(paragraph)
        }
        Node::Blockquote(val) => {
            let children = val
                .children
                .into_iter()
                .map(|c| ast_to_node(c, style, cx, highlight_theme))
                .collect();
            node::Node::Blockquote { children }
        }
        Node::List(list) => {
            let children = list
                .children
                .into_iter()
                .map(|c| ast_to_node(c, style, cx, highlight_theme))
                .collect();
            node::Node::List {
                ordered: list.ordered,
                start: list.start.unwrap_or(1) as usize,
                children,
            }
        }
        Node::ListItem(val) => {
            let children = val
                .children
                .into_iter()
                .map(|c| ast_to_node(c, style, cx, highlight_theme))
                .collect();
            node::Node::ListItem {
                children,
                spread: val.spread,
                checked: val.checked,
            }
        }
        Node::Break(_) => node::Node::Break { html: false },
        Node::Code(raw) => node::Node::CodeBlock(CodeBlock::new(
            raw.value.into(),
            raw.lang.map(|s| s.into()),
            style,
            highlight_theme,
        )),
        Node::Heading(val) => {
            let mut paragraph = Paragraph::default();
            parse_children(&mut paragraph, &val.children, cx);

            node::Node::Heading {
                level: val.depth,
                children: paragraph,
            }
        }
        Node::Math(val) => node::Node::CodeBlock(CodeBlock::new(
            val.value.into(),
            None,
            style,
            highlight_theme,
        )),
        Node::Html(val) if !is_html(&val.value) => node::Node::Paragraph(Paragraph::new(val.value)),
        Node::Html(val) => match super::html::parse(&val.value, cx) {
            Ok(el) => el,
            Err(err) => {
                if cfg!(debug_assertions) {
                    tracing::warn!("error parsing html: {:#?}", err);
                }

                node::Node::Paragraph(Paragraph::new(val.value))
            }
        },
        Node::MdxFlowExpression(val) => node::Node::CodeBlock(CodeBlock::new(
            val.value.into(),
            Some("mdx".into()),
            style,
            highlight_theme,
        )),
        Node::Yaml(val) => node::Node::CodeBlock(CodeBlock::new(
            val.value.into(),
            Some("yml".into()),
            style,
            highlight_theme,
        )),
        Node::Toml(val) => node::Node::CodeBlock(CodeBlock::new(
            val.value.into(),
            Some("toml".into()),
            style,
            highlight_theme,
        )),
        Node::MdxJsxTextElement(val) => {
            let mut paragraph = Paragraph::default();
            parse_children(&mut paragraph, &val.children, cx);
            node::Node::Paragraph(paragraph)
        }
        Node::MdxJsxFlowElement(val) => {
            let mut paragraph = Paragraph::default();
            parse_children(&mut paragraph, &val.children, cx);
            node::Node::Paragraph(paragraph)
        }
        Node::ThematicBreak(_) => node::Node::Divider,
        Node::Table(val) => {
            let mut table = Table::default();
            table.column_aligns = val
                .align
                .clone()
                .into_iter()
                .map(|align| align.into())
                .collect();
            val.children.iter().for_each(|c| {
                if let Node::TableRow(row) = c {
                    parse_table_row(&mut table, row, cx);
                }
            });

            node::Node::Table(table)
        }
        Node::FootnoteDefinition(def) => {
            let mut paragraph = Paragraph::default();
            let prefix = format!("[{}]: ", def.identifier);
            paragraph.push(InlineNode::new(&prefix).marks(vec![(
                0..prefix.len(),
                TextMark {
                    italic: true,
                    ..Default::default()
                },
            )]));

            parse_children(&mut paragraph, &def.children, cx);
            node::Node::Paragraph(paragraph)
        }
        Node::Definition(def) => {
            cx.add_ref(
                def.identifier.clone().into(),
                LinkMark {
                    url: def.url.clone().into(),
                    identifier: Some(def.identifier.clone().into()),
                    title: def.title.clone().map(Into::into),
                    ..Default::default()
                },
            );

            node::Node::Definition {
                identifier: def.identifier.clone().into(),
                url: def.url.clone().into(),
                title: def.title.clone().map(|s| s.into()),
            }
        }
        _ => {
            if cfg!(debug_assertions) {
                tracing::warn!("unsupported node: {:#?}", value);
            }
            node::Node::Unknown
        }
    }
}

#[cfg(test)]
mod written_tests {
    use super::*;

    fn words(md: &str) -> String {
        let mut cx = NodeContext::default();
        let node = parse(md, &TextViewStyle::default(), &mut cx, &HighlightTheme::default_light()).unwrap();
        let mut out = String::new();
        fn walk(node: &node::Node, out: &mut String) {
            match node {
                node::Node::Root { children } => children.iter().for_each(|c| walk(c, out)),
                node::Node::Paragraph(p) => p.children.iter().for_each(|c| out.push_str(&c.text)),
                other => panic!("{other:?}"),
            }
        }
        walk(&node, &mut out);
        out
    }

    #[test]
    fn what_isnt_a_tag_of_htmls_is_shown_as_its_written() {
        assert_eq!(words("in <module>, a Vec<String> at <path/to>"), "in <module>, a Vec<String> at <path/to>");
        assert_eq!(words("<module>"), "<module>");
        assert_eq!(words("H<sub>2</sub>O<br>next"), "H2O\nnext", "HTML's own as before");
    }

    #[test]
    fn a_hard_break_is_a_new_line() {
        assert_eq!(words("one  \ntwo\\\nthree"), "one\ntwo\nthree");
    }

    #[test]
    fn a_links_picture_and_the_addresses_in_it_open_the_link() {
        let mut cx = NodeContext::default();
        let md = "[![CI](https://x.org/a.png)][ci]\n\n<a href=\"https://x.org\">see https://y.org</a>\n\n[ci]: https://ci.org";
        let node::Node::Root { children } = parse(md, &TextViewStyle::default(), &mut cx, &HighlightTheme::default_light()).unwrap() else { panic!() };
        let node::Node::Paragraph(picture) = &children[0] else { panic!() };
        let link = picture.children[0].image.as_ref().unwrap().link.as_ref().unwrap();
        assert_eq!(link.found(&cx).url, "https://ci.org");
        let node::Node::Paragraph(address) = &children[1] else { panic!() };
        let opened: Vec<_> = address.children.iter().flat_map(|c| &c.marks).filter_map(|(_, m)| Some(m.link.as_ref()?.url.as_str())).collect();
        assert_eq!(opened, ["https://x.org"; 2]);
    }

    #[test]
    fn looks_inside_looks() {
        let read = |md: &str| {
            let mut cx = NodeContext::default();
            let node::Node::Root { children } = parse(md, &TextViewStyle::default(), &mut cx, &HighlightTheme::default_light()).unwrap() else { panic!() };
            let node::Node::Paragraph(p) = &children[0] else { panic!() };
            p.children.iter().map(|c| {
                let mut looks = String::new();
                let any = |has: fn(&TextMark) -> bool| c.marks.iter().any(|(r, m)| *r == (0..c.text.len()) && has(m));
                for (letter, on) in [("b", any(|m| m.bold)), ("i", any(|m| m.italic)), ("s", any(|m| m.strikethrough)), ("c", any(|m| m.code)), ("l", any(|m| m.link.is_some()))] {
                    if on { looks.push_str(letter) }
                }
                format!("{}:{looks}", c.text)
            }).collect::<Vec<_>>().join("|")
        };
        assert_eq!(read("a ***both***"), "a :|both:bi");
        assert_eq!(read("**bold *both* bold**"), "bold :b|both:bi| bold:b");
        assert_eq!(read("**[link](https://x.org) and `code`**"), "link:bl| and :b|code:bc");
        assert_eq!(read("~~gone **and bold**~~"), "gone :s|and bold:bs");
        assert_eq!(read("[a **b**](https://x.org)"), "a :l|b:bl");
        assert_eq!(read("[a **b**][r]\n\n[r]: https://x.org"), "a :l|b:bl");
        // (HTML's own tags in a line, among Markdown's)
        assert_eq!(read("a <b><i>both</i></b>, <em>it</em> z"), "a :|both:bi|, :|it:i| z:");
        assert_eq!(read("**bold <i>both</i>** <s>gone <CODE>c</CODE></s>"), "bold :b|both:bi| :|gone :s|c:sc");
        assert_eq!(read("<a href=\"https://x.org\">a <strong>b</strong></a>, <a name=\"x\">c</a>"), "a :l|b:bl|, :|c:");
        // (closed the wrong way round: each to its own end; never closed, or never opened: only words)
        assert_eq!(read("x <b>a <i>b</b> c</i>"), "x :|a :b|b:bi| c:i");
        assert_eq!(read("a <b>b *c*</i> d"), "a :|b :|c:i| d:");
        assert_eq!(read("<b>use <code> here</b> now"), "use :b| here:b| now:");
        // (a block of them)
        assert_eq!(read("<p><b><i>both</i></b> and <i>it <code>c</code></i></p>"), "both:bi| and :|it :i|c:ic");
    }
}
