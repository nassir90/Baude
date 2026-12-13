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
    let cocoa = html.contains("CocoaVersion") || html.contains("class=\"p1\"");
    let html = &marked(html, cocoa);
    let converter = htmd::HtmlToMarkdown::builder()
        .options(htmd::options::Options {
            bullet_list_marker: htmd::options::BulletListMarker::Dash,
            heading_style: htmd::options::HeadingStyle::Atx,
            code_block_style: htmd::options::CodeBlockStyle::Fenced,
            ul_bullet_spacing: 1,
            ol_number_spacing: 1,
            ..Default::default()
        })
        .skip_tags(vec!["head", "script", "style", "title", "meta"])
        .build();
    let text = tidy(&converter.convert(html).ok()?);
    (!text.trim().is_empty()).then_some(text)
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

/// The copy's HTML with its marks said as tags htmd reads: a span styled bold or italic (Google Docs') as <strong>
/// or <em>, a <b> styled not bold (Docs' wrapper round everything) as a plain span; a Cocoa copy's paragraphs (one a
/// line) as lines.
fn marked(html: &str, cocoa: bool) -> String {
    static TAG: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r#"(?is)<(/?)(b|span|p)(\s[^>]*)?>"#).expect("a regex"));
    let mut out = String::with_capacity(html.len());
    // (each span or b open: its kind, and what closes what it was put as ("" : itself))
    let mut open: Vec<(&'static str, String)> = Vec::new();
    let mut last = 0;
    for m in TAG.captures_iter(html) {
        let whole = m.get(0).expect("a match");
        out.push_str(&html[last..whole.start()]);
        last = whole.end();
        let closing = !m[1].is_empty();
        let name = m[2].to_ascii_lowercase();
        let style = m.get(3).map(|a| a.as_str().to_ascii_lowercase().replace(' ', "")).unwrap_or_default();
        if name == "p" {
            match (cocoa, closing) {
                (true, true) => out.push_str("<br>"),
                (true, false) => {}
                (false, _) => out.push_str(whole.as_str()),
            }
            continue;
        }
        let kind: &'static str = if name == "b" { "b" } else { "span" };
        if closing {
            match open.iter().rposition(|(k, _)| *k == kind).map(|i| open.remove(i)) {
                Some((_, close)) if !close.is_empty() => out.push_str(&close),
                _ => out.push_str(whole.as_str()),
            }
            continue;
        }
        let unbold = style.contains("font-weight:normal") || style.contains("font-weight:400");
        let bold = style.contains("font-weight:700") || style.contains("font-weight:bold");
        let italic = style.contains("font-style:italic");
        let (put, close) = match kind {
            "b" if unbold => ("<span>".to_owned(), "</span>".to_owned()),
            "span" if bold && italic => ("<strong><em>".to_owned(), "</em></strong>".to_owned()),
            "span" if bold => ("<strong>".to_owned(), "</strong>".to_owned()),
            "span" if italic => ("<em>".to_owned(), "</em>".to_owned()),
            _ => (whole.as_str().to_owned(), String::new()),
        };
        out.push_str(&put);
        open.push((kind, close));
    }
    out.push_str(&html[last..]);
    out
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
        assert!(html_to_markdown("<b>T</b><table><tr><th>a</th><th>b</th></tr><tr><td></td><td>x</td></tr></table>").unwrap().contains('x'));
    }

    #[test]
    fn a_docs_span_both_bold_and_italic_keeps_both() {
        let html = "<ul><li><span style=\"font-weight:700;font-style:italic\">x</span></li></ul>";
        assert_eq!(html_to_markdown(html).unwrap(), "- ***x***");
    }

    #[test]
    fn code_blocks_keep_their_spaces() {
        let html = "<p>see</p><pre><code>fn f() {\n    1\n}</code></pre>";
        assert_eq!(html_to_markdown(html).unwrap(), "see\n\n```\nfn f() {\n    1\n}\n```");
    }
}
