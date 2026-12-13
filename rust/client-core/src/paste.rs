//! What's pasted into a message box from a copy that has HTML (a web page's, a chat app's, a document's): its lists,
//! headings, bold, italic, code and links as the box's Markdown, which the plain text the copy also carries drops
//! (its bullets gone: owner, 2026-12-13). A copy with nothing of that (an editor's code, styled spans only) is pasted
//! as its plain text, so its indentation stays as it was.

use std::cell::RefCell;

use html5ever::{ParseOpts, parse_document, tendril::TendrilSink};
use markup5ever_rcdom::{Handle, NodeData, RcDom};

/// The copy's HTML as Markdown, if it has something the plain text loses (a list, a heading, bold or italic, code,
/// a link, a quote); None to paste the plain text.
pub fn html_to_markdown(html: &str) -> Option<String> {
    // (Windows' CF_HTML: a "Version:0.9 StartHTML:…" header before the markup: dropped)
    let html = if html.trim_start().starts_with("Version:") { &html[html.find('<')?..] } else { html };
    // (an editor's or a terminal's copy (its lines kept as they are, white-space: pre): its plain text, never marks)
    let squeezed = html.replace(' ', "");
    if squeezed.contains("white-space:pre") {
        return None;
    }
    let dom = parse_document(RcDom::default(), ParseOpts::default()).from_utf8().read_from(&mut html.as_bytes()).ok()?;
    if !has_structure(&dom.document) {
        return None;
    }
    let mut out = Out::default();
    // (Cocoa's copies (Notes, TextEdit, Mail): a <p> for each line, not each paragraph)
    let ctx = Ctx { cocoa: html.contains("CocoaVersion") || html.contains("class=\"p1\""), ..Ctx::default() };
    walk(&dom.document, &mut out, &ctx);
    let text = tidy(&out.text);
    (!text.trim().is_empty()).then_some(text)
}

/// Where a node is: inside a <pre> (its spaces kept), how deep in lists, in a link, bold or italic already.
#[derive(Clone, Default)]
struct Ctx {
    pre: bool,
    bold: bool,
    italic: bool,
    link: bool,
    /// Inside a list item: a list in it follows its line, no blank line between.
    in_item: bool,
    /// A Cocoa copy: its <p>s are lines.
    cocoa: bool,
}

#[derive(Default)]
struct Out {
    text: String,
}

impl Out {
    /// At least n line breaks at its end (none at its start).
    fn breaks(&mut self, n: usize) {
        if self.text.is_empty() {
            return;
        }
        let have = self.text.chars().rev().take_while(|c| *c == '\n').count();
        for _ in have..n {
            self.text.push('\n');
        }
    }

    fn push(&mut self, s: &str) {
        self.text.push_str(s);
    }

    fn at_line_start(&self) -> bool {
        self.text.is_empty() || self.text.ends_with('\n')
    }
}

fn tag(node: &Handle) -> Option<String> {
    match &node.data {
        NodeData::Element { name, .. } => Some(name.local.to_string()),
        _ => None,
    }
}

fn attr(node: &Handle, key: &str) -> Option<String> {
    match &node.data {
        NodeData::Element { attrs, .. } => {
            attrs.borrow().iter().find(|a| a.name.local.as_ref() == key).map(|a| a.value.to_string())
        }
        _ => None,
    }
}

/// Whether the copy has anything plain text loses (a styled span alone isn't: an editor's code is all spans).
fn has_structure(node: &Handle) -> bool {
    let found = RefCell::new(false);
    fn look(node: &Handle, found: &RefCell<bool>) {
        if *found.borrow() {
            return;
        }
        if let Some(t) = tag(node) {
            let style = attr(node, "style").unwrap_or_default().replace(' ', "");
            // (Google Docs' wrapper <b style="font-weight:normal">: not bold)
            let unbold = style.contains("font-weight:normal") || style.contains("font-weight:400");
            // (a table isn't: a sheet's copy is better as its tab-separated plain text; nor a styled span alone)
            if matches!(t.as_str(), "ul" | "ol" | "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "em" | "i" | "code" | "blockquote" | "a")
                || matches!(t.as_str(), "strong" | "b") && !unbold
            {
                *found.borrow_mut() = true;
                return;
            }
        }
        for child in node.children.borrow().iter() {
            look(child, found);
        }
    }
    look(node, &found);
    found.into_inner()
}

fn walk(node: &Handle, out: &mut Out, ctx: &Ctx) {
    match &node.data {
        NodeData::Document => children(node, out, ctx),
        NodeData::Text { contents } => text(&contents.borrow(), out, ctx),
        NodeData::Element { .. } => element(node, out, ctx),
        _ => {}
    }
}

fn children(node: &Handle, out: &mut Out, ctx: &Ctx) {
    for child in node.children.borrow().iter() {
        walk(child, out, ctx);
    }
}

fn text(s: &str, out: &mut Out, ctx: &Ctx) {
    if ctx.pre {
        out.push(&s.replace('\u{a0}', " "));
        return;
    }
    // (runs of space and line breaks one space, as a browser shows them; none at a line's start)
    let mut collapsed = String::new();
    let mut space = false;
    for c in s.chars() {
        if c.is_whitespace() && c != '\u{a0}' {
            space = true;
        } else {
            if space && !(collapsed.is_empty() && out.at_line_start()) {
                collapsed.push(' ');
            }
            space = false;
            collapsed.push(if c == '\u{a0}' { ' ' } else { c });
        }
    }
    if space && !collapsed.is_empty() {
        collapsed.push(' ');
    } else if space && collapsed.is_empty() && !out.at_line_start() && !out.text.ends_with(' ') {
        collapsed.push(' ');
    }
    out.push(&collapsed);
}

/// What's under node rendered on its own (a list item's, a quote's), trimmed.
fn inner(node: &Handle, ctx: &Ctx) -> String {
    let mut sub = Out::default();
    children(node, &mut sub, ctx);
    tidy(&sub.text)
}

fn element(node: &Handle, out: &mut Out, ctx: &Ctx) {
    let t = tag(node).unwrap_or_default();
    let style = attr(node, "style").unwrap_or_default().replace(' ', "");
    match t.as_str() {
        "head" | "script" | "style" | "title" | "meta" | "link" => {}
        "br" => out.push("\n"),
        "hr" => {
            out.breaks(2);
            out.push("---");
            out.breaks(2);
        }
        "tr" => {
            // (its cells, empty ones too, one row: "a | | c")
            out.breaks(1);
            let cells: Vec<String> = node
                .children
                .borrow()
                .iter()
                .filter(|c| matches!(tag(c).as_deref(), Some("td" | "th")))
                .map(|c| inner(c, ctx).replace('\n', " "))
                .collect();
            out.push(&cells.join(" | "));
            out.breaks(1);
        }
        "p" | "div" | "section" | "article" | "header" | "footer" => {
            let block = t == "p" && !ctx.cocoa;
            out.breaks(if block { 2 } else { 1 });
            let pre = ctx.pre || style.contains("white-space:pre");
            children(node, out, &Ctx { pre, ..ctx.clone() });
            out.breaks(if block { 2 } else { 1 });
        }
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            let level = t[1..].parse::<usize>().unwrap_or(1).min(3);
            out.breaks(2);
            let words = inner(node, &Ctx { bold: true, ..ctx.clone() });
            out.push(&format!("{} {}", "#".repeat(level), words.replace('\n', " ")));
            out.breaks(2);
        }
        "ul" | "ol" => {
            let gap = if ctx.in_item || out.at_line_start() { 1 } else { 2 };
            out.breaks(gap);
            let ordered = t == "ol";
            let start = attr(node, "start").and_then(|s| s.parse::<usize>().ok()).unwrap_or(1);
            let mut n = start;
            for child in node.children.borrow().iter() {
                if tag(child).as_deref() == Some("li") {
                    let marker = if ordered { format!("{n}. ") } else { "- ".to_owned() };
                    n += 1;
                    let body = inner(child, &Ctx { in_item: true, ..ctx.clone() });
                    let pad = " ".repeat(marker.len());
                    for (i, line) in body.lines().enumerate() {
                        if i == 0 {
                            out.push(&marker);
                            out.push(line);
                        } else if line.is_empty() {
                            out.push("");
                        } else {
                            out.push(&pad);
                            out.push(line);
                        }
                        out.push("\n");
                    }
                    if body.is_empty() {
                        out.push(marker.trim_end());
                        out.push("\n");
                    }
                } else {
                    walk(child, out, ctx);
                }
            }
            out.breaks(if ctx.in_item { 1 } else { 2 });
        }
        "li" => {
            // (an item outside a list: a list of one)
            out.breaks(1);
            out.push("- ");
            out.push(&inner(node, ctx));
            out.breaks(1);
        }
        "blockquote" => {
            out.breaks(2);
            for line in inner(node, ctx).lines() {
                out.push(if line.is_empty() { ">" } else { "> " });
                out.push(line);
                out.push("\n");
            }
            out.breaks(2);
        }
        "pre" => {
            out.breaks(2);
            let mut sub = Out::default();
            children(node, &mut sub, &Ctx { pre: true, ..ctx.clone() });
            out.push("```\n");
            out.push(sub.text.trim_end_matches('\n'));
            out.push("\n```");
            out.breaks(2);
        }
        "code" | "kbd" | "samp" if !ctx.pre => {
            let mut sub = Out::default();
            children(node, &mut sub, &Ctx { pre: true, ..ctx.clone() });
            let code = sub.text.replace('\n', " ");
            if !code.trim().is_empty() {
                out.push(&format!("`{code}`"));
            }
        }
        "strong" | "b" if !ctx.bold && !style.contains("font-weight:normal") && !style.contains("font-weight:400") => {
            wrap(node, out, &Ctx { bold: true, ..ctx.clone() }, "**")
        }
        "em" | "i" if !ctx.italic => wrap(node, out, &Ctx { italic: true, ..ctx.clone() }, "*"),
        "span" if !ctx.bold && (style.contains("font-weight:700") || style.contains("font-weight:bold")) => {
            wrap(node, out, &Ctx { bold: true, ..ctx.clone() }, "**")
        }
        "span" if !ctx.italic && style.contains("font-style:italic") => {
            wrap(node, out, &Ctx { italic: true, ..ctx.clone() }, "*")
        }
        "a" if !ctx.link => {
            let href = attr(node, "href").filter(|h| h.starts_with("http://") || h.starts_with("https://"));
            let mut sub = Out::default();
            children(node, &mut sub, &Ctx { link: true, ..ctx.clone() });
            let words = sub.text.trim().to_owned();
            match href {
                Some(h) if !words.is_empty() && words != h => out.push(&format!("[{words}]({h})")),
                Some(h) if words.is_empty() => out.push(&h),
                _ => out.push(&sub.text),
            }
        }
        "td" | "th" => out.push(&inner(node, ctx).replace('\n', " ")),
        "img" => {
            if let Some(alt) = attr(node, "alt").filter(|a| !a.trim().is_empty()) {
                out.push(&alt);
            }
        }
        _ => children(node, out, ctx),
    }
}

/// node's words between mark and mark, its spaces outside them (Markdown takes "**a**", not "** a**").
fn wrap(node: &Handle, out: &mut Out, ctx: &Ctx, mark: &str) {
    let mut sub = Out::default();
    // (its text read as it would be where it is: a space at its start kept only off a line's start)
    sub.text = if out.at_line_start() { String::new() } else { "x".into() };
    children(node, &mut sub, ctx);
    let words = if sub.text.starts_with('x') && !out.at_line_start() { sub.text[1..].to_owned() } else { sub.text };
    let lead = words.len() - words.trim_start().len();
    let trail = words.len() - words.trim_end().len();
    let core = words.trim();
    if core.is_empty() {
        out.push(&words);
        return;
    }
    out.push(&words[..lead]);
    out.push(&format!("{mark}{core}{mark}"));
    out.push(&words[words.len() - trail..]);
}

/// Spaces at lines' ends gone, three or more line breaks two, none at the start or end.
fn tidy(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    let mut out = String::new();
    let mut blank = 0;
    for line in lines {
        if line.is_empty() {
            blank += 1;
            continue;
        }
        if !out.is_empty() {
            out.push_str(if blank > 0 { "\n\n" } else { "\n" });
        }
        blank = 0;
        out.push_str(line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_web_pages_list_keeps_its_bullets() {
        let html = "<meta charset='utf-8'><p>Plan:</p><ul><li>one <b>bold</b></li><li>two<ul><li>inner</li></ul></li></ul><p>after</p>";
        assert_eq!(html_to_markdown(html).unwrap(), "Plan:\n\n- one **bold**\n- two\n  - inner\n\nafter");
    }

    #[test]
    fn an_ordered_list_and_a_heading_and_a_link() {
        let html = "<h2>Steps</h2><ol><li>open <a href=\"https://e.com\">the page</a></li><li>run <code>make</code></li></ol>";
        assert_eq!(html_to_markdown(html).unwrap(), "## Steps\n\n1. open [the page](https://e.com)\n2. run `make`");
    }

    #[test]
    fn an_editors_spans_are_pasted_as_plain_text() {
        let html = "<div style=\"white-space: pre;\"><div><span style=\"color:#f00\">fn</span> main() {</div><div>    x</div></div>";
        assert_eq!(html_to_markdown(html), None);
    }

    #[test]
    fn google_docs_wrapper_isnt_bold() {
        let html = "<b style=\"font-weight:normal;\" id=\"docs-internal-guid-1\"><ul><li><span>a</span></li><li><span style=\"font-weight:700\">b</span></li></ul></b>";
        assert_eq!(html_to_markdown(html).unwrap(), "- a\n- **b**");
    }

    #[test]
    fn an_editors_italic_comment_is_still_plain_text() {
        let html = "<div style=\"white-space:pre\"><div><span style=\"font-style:italic\">// note_a_b</span></div><div><span>    x = 2*3*4;</span></div></div>";
        assert_eq!(html_to_markdown(html), None);
    }

    #[test]
    fn windows_header_is_dropped() {
        let html = "Version:0.9\r\nStartHTML:0000000105\r\n<html><body><ul><li><b>hi</b></li></ul></body></html>";
        assert_eq!(html_to_markdown(html).unwrap(), "- **hi**");
    }

    #[test]
    fn a_cocoa_copys_paragraphs_are_lines() {
        let html = "<meta name=\"CocoaVersion\" content=\"2575\"><p class=\"p1\"><b>Plan</b></p><p class=\"p1\">one</p><p class=\"p1\">two</p>";
        assert_eq!(html_to_markdown(html).unwrap(), "**Plan**\none\ntwo");
    }

    #[test]
    fn a_tables_empty_cells_keep_their_place_and_a_table_alone_is_plain() {
        assert_eq!(html_to_markdown("<table><tr><td>a</td><td>b</td></tr></table>"), None);
        assert_eq!(html_to_markdown("<b>T</b><table><tr><td></td><td>x</td></tr></table>").unwrap(), "**T**\n | x");
    }

    #[test]
    fn code_blocks_keep_their_spaces() {
        let html = "<p>see</p><pre><code>fn f() {\n    1\n}</code></pre>";
        assert_eq!(html_to_markdown(html).unwrap(), "see\n\n```\nfn f() {\n    1\n}\n```");
    }
}
