//! Markdown as plain text: its words on one line, none of its marks. What can't be formatted says it this way: a
//! desktop notification, a chat's title. Emphasis, code, links, headings, lists and tables are read as the transcript
//! reads them (the same parser, the same options).

use std::sync::LazyLock;

use markdown::{Constructs, ParseOptions, mdast::Node, to_mdast};
use regex::Regex;

/// The bytes read of a text for each character shown: many times what's shown, however much of it is marks.
const READ: usize = 100;
/// The most quotes and list items one line opens inside each other. Past it a text isn't Markdown anyone wrote, and
/// reading it as such takes seconds and a stack deeper than a thread has.
const NESTED: usize = 100;
/// The most characters a chat's title has.
const TITLE: usize = 90;

static BREAK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>").unwrap());

/// A Markdown text's words on one line, at most this many characters of them. Clean a text once: what's code or
/// escaped in it may itself look like Markdown.
pub fn line(source: &str, most: usize) -> String {
    words(source, most, Constructs::gfm())
}

fn words(source: &str, most: usize, constructs: Constructs) -> String {
    let source = source.trim_start();
    let source = &source[..source.floor_char_boundary(most * READ)];
    if too_nested(source) {
        return cut(source, most);
    }
    // (one tilde is "about", 5~10, not struck through)
    let options = ParseOptions { constructs, gfm_strikethrough_single_tilde: false, ..ParseOptions::gfm() };
    let Ok(tree) = to_mdast(source, &options) else { return cut(source, most) };
    let mut out = String::new();
    write(&tree, source, &mut out);
    cut(&out, most)
}

/// Whether a text opens more quotes and list items inside each other than can be read as Markdown.
pub fn too_nested(source: &str) -> bool {
    source.lines().any(|line| opens(line) > NESTED)
}

/// At most how many quotes and list items a line opens: `> - 1. a` three.
fn opens(line: &str) -> usize {
    let marks = line.trim_start_matches(|c: char| c.is_whitespace() || c.is_ascii_digit() || ">-*+.)".contains(c));
    let marks = &line[..line.len() - marks.len()];
    marks.matches('>').count() + marks.split_whitespace().count()
}

/// A chat's title from what was typed in it ("" nothing yet): its words, or what was typed if it's marks only.
pub fn title(typed: &str) -> String {
    // (typed by hand, not written as Markdown: C:\_work, &nbsp;, <br/> and >100 are what they say)
    let constructs = Constructs {
        block_quote: false,
        character_escape: false,
        character_reference: false,
        definition: false,
        html_flow: false,
        html_text: false,
        ..Constructs::gfm()
    };
    let words = words(typed, TITLE, constructs);
    if words.is_empty() { cut(typed, TITLE) } else { words }
}

/// A plain text on one line, at most this many characters of it, cut between words where it's longer.
pub fn cut(text: &str, most: usize) -> String {
    let mut line = String::new();
    // (a word more than is shown is enough to know it's cut)
    for word in text.split_whitespace() {
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
        if line.len() > most * 4 {
            break;
        }
    }
    if line.chars().count() <= most {
        return line;
    }
    let end = line.char_indices().nth(most.saturating_sub(3)).map_or(line.len(), |(at, _)| at);
    let end = match line[..end].rfind(' ') {
        _ if line[end..].starts_with(' ') => end,
        // (one long word, a path or a URL: cut inside it rather than say next to nothing)
        Some(at) if at > end / 2 => at,
        _ => end,
    };
    line[..end].trim_end_matches([' ', ',', ';', ':', '-', '–', '—']).to_owned() + "…"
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
        // (__name__ alone is Python's far more often than it's bold)
        let dunder = marks == 2 && before != Some('_') && !inner.contains(|c: char| c.is_uppercase());
        name && (dunder || after.starts_with(['(', '/']) || extension(after) || matches!(before, Some('.' | '/')))
    } else {
        literal_stars(marks, before, inner, after)
    };
    literal.then_some(mark)
}

/// Whether a pair of stars (marks: one or two each) is a glob's, a sum's or a call's (Markdown.kt's literalStars).
fn literal_stars(marks: usize, before: Option<char>, inner: &str, after: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric();
    let dot = inner.starts_with('.');
    let (left, right) = (before.is_some_and(word), after.starts_with(word));
    // 2*3*4, 5*x + 3*y; x**2 + y**2 (but **Note**s)
    (if marks == 1 { left || right } else { left && right })
        // count(*) and sum(*); src/*, lib/*
        || inner.starts_with([')', ',', ';'])
        // *.rs,*.kt; test_*.py and conf_*.py
        || (dot && (extension(after) || matches!(before, Some('_' | '-'))))
        // src/*.rs and lib/*.rs; rust/**/*.rs and docs/**/*.md
        || (before == Some('/') && (inner.starts_with(['.', '/']) || inner.ends_with('/')))
        || inner.starts_with("/*")
        // *.rs and lib/*.kt (but **docs/**)
        || (inner.ends_with('/') && (dot || after.starts_with('/') || extension(after)))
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
            assert_eq!(line(&markdown, 160), said, "{markdown:?}");
        }
    }

    #[test]
    fn cut_after_the_marks_are_gone_and_between_words() {
        let said = line(&"**word** ".repeat(60), 160);
        assert!(said.ends_with("word…") && !said.contains('*'), "{said}");
        assert!(said.chars().count() <= 160);
        // (marks don't count: what fits once they're gone is whole)
        let fits = ["`ab`"; 40].join(" ");
        assert_eq!(line(&fits, 160), ["ab"; 40].join(" "));
        let link = format!("See [the PR](https://example.com/{}) now", "x".repeat(300));
        assert_eq!(line(&link, 160), "See the PR now");
        assert_eq!(cut(&"é".repeat(200), 160), "é".repeat(157) + "…");
        assert_eq!(cut(&"x".repeat(160), 160), "x".repeat(160));
        // (cleaned already: the same again)
        assert_eq!(cut(&said, 160), said);
        assert!(line(&"é **b** ".repeat(9000), 160).ends_with('…'));
    }

    #[test]
    fn only_marks_says_nothing() {
        assert_eq!(line("---\n", 160), "");
        assert_eq!(line(" \n", 160), "");
    }

    #[test]
    fn a_title_keeps_what_was_typed() {
        for (typed, titled) in [
            ("list the **files**", "list the files"),
            ("## **list**   the files\nand more", "list the files and more"),
            ("Fix `__init__.py` and __init__.py", "Fix __init__.py and __init__.py"),
            ("rename snake_case in src/*.rs, 2 * 3", "rename snake_case in src/*.rs, 2 * 3"),
            ("#733 is still open", "#733 is still open"),
            ("/foo x", "/foo x"),
            ("---", "---"),
            ("What does __init__ do, and __name__ == \"__main__\"?", "What does __init__ do, and __name__ == \"__main__\"?"),
            ("Run test_*.py and conf_*.py", "Run test_*.py and conf_*.py"),
            ("Open C:\\_work\\app\\.env, \\d+\\.\\d+", "Open C:\\_work\\app\\.env, \\d+\\.\\d+"),
            ("Why does <br/> render &nbsp; twice?", "Why does <br/> render &nbsp; twice?"),
            (">100 files are slow", ">100 files are slow"),
            ("[bug]: https://example.com\nthis page crashes", "[bug]: https://example.com this page crashes"),
            ("[note]: https://example.com", "[note]: https://example.com"),
            (" \n", ""),
        ] {
            assert_eq!(title(typed), titled, "{typed:?}");
        }
        assert_eq!(title(&"é".repeat(90)), "é".repeat(90));
        let long = title(&"word ".repeat(60));
        assert!(long.ends_with("word…") && long.chars().count() <= 90, "{long}");
    }

    /// The most nested text that fits what's read, on a thread with the stack the daemon's have.
    #[test]
    fn deep_nesting_is_read() {
        for piece in [">", "> ", "- ", "*", "**a ", "[", "![", "1. ", "_a ", "~~a ", "<b>", "| "] {
            let text = piece.repeat(16_000 / piece.len()) + "x";
            std::thread::Builder::new()
                .stack_size(2 << 20)
                .spawn(move || (line(&text, 160), title(&text)))
                .unwrap()
                .join()
                .unwrap();
        }
    }
}
