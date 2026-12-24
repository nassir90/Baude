//! Markdown as a notification says it: its words, none of its marks. Desktop notifications (macOS's, notify-send's)
//! show plain text, so a reply's emphasis, code, links, headings, lists and tables are read as the transcript reads
//! them (the same parser, the same options) and written out on one line.

use std::sync::LazyLock;

use markdown::{ParseOptions, mdast::Node, to_mdast};
use regex::Regex;

/// The most of a text that's read for its notification: many times what one shows, however much of it is marks.
const READ: usize = 16 * 1024;
/// The most characters a notification's text has.
const SHOWN: usize = 160;

static BREAK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>").unwrap());

/// What a notification says for a Markdown text: its words on one line, cut at SHOWN. Clean a text once: what's
/// code or escaped in it may itself look like Markdown.
pub fn from_markdown(source: &str) -> String {
    let source = source.trim_start();
    let source = &source[..source.floor_char_boundary(READ)];
    // (one tilde is "about", 5~10, not struck through)
    let options = ParseOptions { gfm_strikethrough_single_tilde: false, ..ParseOptions::gfm() };
    let Ok(tree) = to_mdast(source, &options) else { return one_line(source) };
    let mut out = String::new();
    write(&tree, source, &mut out);
    one_line(&out)
}

/// A plain text as a notification shows it: one line, cut between words where it's too long.
pub fn one_line(text: &str) -> String {
    let mut line = String::new();
    // (a word more than is shown is enough to know it's cut)
    for word in text.split_whitespace() {
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
        if line.len() > SHOWN * 4 {
            break;
        }
    }
    if line.chars().count() <= SHOWN {
        return line;
    }
    let most = line.char_indices().nth(SHOWN - 3).map_or(line.len(), |(at, _)| at);
    let cut = match line[..most].rfind(' ') {
        _ if line[most..].starts_with(' ') => most,
        // (one long word, a path or a URL: cut inside it rather than say next to nothing)
        Some(at) if at > most / 2 => at,
        _ => most,
    };
    line[..cut].trim_end_matches([' ', ',', ';', ':', '-', '–', '—']).to_owned() + "…"
}

fn write(node: &Node, source: &str, out: &mut String) {
    match node {
        Node::Text(text) => out.push_str(&text.value),
        Node::InlineCode(code) => out.push_str(&code.value),
        Node::Code(code) => block(out, |out| out.push_str(&code.value)),
        Node::Image(image) => out.push_str(&image.alt),
        Node::ImageReference(image) => out.push_str(&image.alt),
        // (a tag typed in a reply is what it says, not formatting)
        Node::Html(html) => out.push_str(&BREAK.replace_all(&html.value, " ")),
        Node::Break(_) => out.push(' '),
        Node::ThematicBreak(_) | Node::Definition(_) | Node::FootnoteReference(_) => out.push(' '),
        Node::Strong(_) | Node::Emphasis(_) => {
            let mark = literal_mark(node, source).unwrap_or_default();
            out.push_str(mark);
            children(node, source, out);
            out.push_str(mark);
        }
        Node::List(list) => {
            for (n, item) in list.children.iter().enumerate() {
                block(out, |out| {
                    match list.start {
                        Some(first) if list.ordered => {
                            let marker = item.position().and_then(|at| source.get(at.start.offset..)).unwrap_or_default();
                            let after = marker.trim_start_matches(|c: char| c.is_ascii_digit());
                            out.push_str(&format!("{}{} ", first as usize + n, if after.starts_with(')') { ')' } else { '.' }));
                        }
                        _ => out.push_str("- "),
                    }
                    if let Node::ListItem(item) = item
                        && let Some(done) = item.checked
                    {
                        out.push_str(if done { "☑ " } else { "☐ " });
                    }
                    children(item, source, out);
                });
            }
        }
        Node::Paragraph(_) | Node::Heading(_) | Node::Blockquote(_) | Node::TableCell(_) | Node::FootnoteDefinition(_) => {
            block(out, |out| children(node, source, out))
        }
        _ => children(node, source, out),
    }
}

fn children(node: &Node, source: &str, out: &mut String) {
    for child in node.children().into_iter().flatten() {
        write(child, source, out);
    }
}

/// Its words apart from what's before and after it.
fn block(out: &mut String, write: impl FnOnce(&mut String)) {
    out.push(' ');
    write(out);
    out.push(' ');
}

/// The marks of what reads as emphasis but isn't meant as any, to be kept: `__init__.py`'s and `obj.__dict__`'s
/// underscores, the stars of `src/*.rs and lib/*.rs`, `2*3*4` and `count(*)`.
fn literal_mark<'a>(node: &Node, source: &'a str) -> Option<&'a str> {
    let at = node.position()?;
    let (start, end) = (at.start.offset, at.end.offset);
    let marks = if matches!(node, Node::Strong(_)) { 2 } else { 1 };
    let mark = source.get(start..start + marks)?;
    let inner = source.get(start + marks..end.checked_sub(marks)?)?;
    let before = source.get(..start)?.chars().next_back();
    let after = source.get(end..)?;
    let literal = if mark.starts_with('_') {
        let name = inner.chars().all(|c| c.is_alphanumeric() || c == '_');
        name && (after.starts_with(['(', '/']) || extension(after) || matches!(before, Some('.' | '/')))
    } else {
        literal_stars(marks, before, inner, after)
    };
    literal.then_some(mark)
}

/// Whether a pair of stars (marks: one or two each) is a glob's, a sum's or a call's (Markdown.kt's literalStars).
fn literal_stars(marks: usize, before: Option<char>, inner: &str, after: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric();
    let (left, right) = (before.is_some_and(word), after.starts_with(word));
    // 2*3*4, 5*x + 3*y; x**2 + y**2 (but **Note**s)
    (if marks == 1 { left || right } else { left && right })
        // count(*) and sum(*); src/*, lib/*
        || inner.starts_with([')', ',', ';'])
        // src/*.rs and lib/*.rs; rust/**/*.rs and docs/**/*.md
        || (before == Some('/') && (inner.starts_with(['.', '/']) || inner.ends_with('/')))
        || inner.starts_with("/*")
        // *.rs and lib/*.kt (but **docs/**)
        || (inner.ends_with('/') && (inner.starts_with('.') || after.starts_with('/') || extension(after)))
}

/// Whether a text goes on as a name does, .py: not a sentence's full stop.
fn extension(after: &str) -> bool {
    after.strip_prefix('.').is_some_and(|rest| rest.starts_with(char::is_alphanumeric))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The inputs and what each reads as, the same on the phone (NotificationTextTest.kt reads this table too).
    #[test]
    fn markdown_reads_as_its_words() {
        let table: Vec<(String, String)> =
            serde_json::from_str(include_str!("../../../schema/notification_text.json")).unwrap();
        assert!(table.len() > 30);
        for (markdown, said) in table {
            assert_eq!(from_markdown(&markdown), said, "{markdown:?}");
        }
    }

    #[test]
    fn cut_after_the_marks_are_gone_and_between_words() {
        let said = from_markdown(&"**word** ".repeat(60));
        assert!(said.ends_with("word…") && !said.contains('*'), "{said}");
        assert!(said.chars().count() <= SHOWN);
        // (marks don't count: what fits once they're gone is whole)
        let fits = ["`ab`"; 40].join(" ");
        assert_eq!(from_markdown(&fits), ["ab"; 40].join(" "));
        let link = format!("See [the PR](https://example.com/{}) now", "x".repeat(300));
        assert_eq!(from_markdown(&link), "See the PR now");
        assert_eq!(one_line(&"é".repeat(200)), "é".repeat(157) + "…");
        assert_eq!(one_line(&"x".repeat(160)), "x".repeat(160));
        // (cleaned already: the same again)
        assert_eq!(one_line(&said), said);
        assert!(from_markdown(&"é **b** ".repeat(9000)).ends_with('…'));
    }

    #[test]
    fn only_marks_says_nothing() {
        assert_eq!(from_markdown("---\n"), "");
        assert_eq!(from_markdown(" \n"), "");
    }
}
