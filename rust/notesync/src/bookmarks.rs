//! Bookmarks (BaudeInternal#621): what the person picked out to keep (a passage highlighted in a chat, a page, a web
//! page), each with a note, kept as one Markdown page, Bookmarks, in a notebook: a Bot's docs (docs/Bookmarks.md, so
//! the Bot and its children read it as they read the rest of its docs) or one of Record's notebooks. The page is the
//! store: Record shows and edits it like any page, and what's read back from it is whatever it says now.
//!
//! The page as written:
//!
//! ```markdown
//! # Bookmarks
//!
//! ## Backstudy cuts the review time
//!
//! > Backstudy cuts the review time by half
//! > once the cards are spaced.
//!
//! Check this against the March numbers.
//!
//! *From [Backstudy Optimisation Research](chat:3bd74631-bded-430f-9ddb-c78c8765e783), 2026-12-16 10:17*
//! ```
//!
//! The newest bookmark goes first, under the page's heading; each is a `##` heading, its quote, its note, and the line
//! saying where it came from and when. Anything else on the page is kept as it is.

/// The page bookmarks are kept on.
pub const PAGE: &str = "Bookmarks";
/// The page's file in a Bot's docs.
pub const DOC: &str = "Bookmarks.md";
/// How a chat is linked from a bookmark's source line: chat:SESSION.
pub const CHAT_LINK: &str = "chat:";
/// The most words of the quote (or note) a bookmark's title is made of when none is given.
const TITLE_WORDS: usize = 8;

/// Where a bookmark came from: what it's called, and a link to it if there is one (a URL, chat:SESSION for a chat, or
/// a Record page as [[Page]]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Source {
    pub label: String,
    pub link: Option<String>,
}

impl Source {
    /// A chat as a source: its title, linked by its session.
    pub fn chat(title: &str, session: &str) -> Self {
        Self { label: title.to_owned(), link: Some(format!("{CHAT_LINK}{session}")) }
    }

    /// The chat's session, if it's a chat.
    pub fn session(&self) -> Option<&str> {
        self.link.as_deref()?.strip_prefix(CHAT_LINK).filter(|s| !s.is_empty())
    }

    fn written(&self) -> String {
        let label = one_line(&self.label);
        let link = self.link.as_deref().map(one_line);
        match link.as_deref().filter(|l| !l.is_empty()) {
            Some(link) if link.starts_with("[[") => link.to_owned(),
            Some(link) => format!("[{}]({link})", if label.is_empty() { link } else { &label }),
            None => label,
        }
    }

    fn read(text: &str) -> Self {
        let text = text.trim();
        if text.starts_with("[[") && text.ends_with("]]") {
            let inner = &text[2..text.len() - 2];
            let label = inner.split_once('|').map_or(inner, |(_, l)| l);
            return Self { label: label.to_owned(), link: Some(text.to_owned()) };
        }
        if let Some(rest) = text.strip_prefix('[')
            && let Some((label, link)) = rest.split_once("](")
            && let Some(link) = link.strip_suffix(')')
        {
            return Self { label: label.to_owned(), link: Some(link.to_owned()) };
        }
        Self { label: text.to_owned(), link: None }
    }
}

/// One bookmark: its title, the passage kept, the person's note on it, where it's from and when (as written: local
/// time, YYYY-MM-DD HH:MM).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bookmark {
    pub title: String,
    pub quote: String,
    pub note: String,
    pub source: Option<Source>,
    pub at: String,
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A title made of a text's first words, … where it's cut.
fn title_of(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut title = words.iter().take(TITLE_WORDS).copied().collect::<Vec<_>>().join(" ");
    let title_trimmed = title.trim_end_matches(['.', ',', ';', ':']).len();
    title.truncate(title_trimmed);
    if words.len() > TITLE_WORDS {
        title.push('…');
    }
    title
}

/// Now, as a bookmark says when it was made: local time, YYYY-MM-DD HH:MM.
pub fn now() -> String {
    jiff::Zoned::now().strftime("%Y-%m-%d %H:%M").to_string()
}

impl Bookmark {
    /// A bookmark of a passage, made now; its title the passage's first words (else the note's).
    pub fn new(quote: &str, note: &str, source: Option<Source>) -> Self {
        let mut made = Self {
            title: String::new(),
            quote: quote.trim().to_owned(),
            note: note.trim().to_owned(),
            source,
            at: now(),
        };
        made.title = made.made_title();
        made
    }

    fn made_title(&self) -> String {
        let given = one_line(&self.title);
        if !given.is_empty() {
            return given;
        }
        let from = if self.quote.trim().is_empty() { &self.note } else { &self.quote };
        let made = title_of(from);
        if made.is_empty() {
            self.source.as_ref().map(|s| one_line(&s.label)).unwrap_or_default()
        } else {
            made
        }
    }

    /// Whether there's anything to keep: a passage or a note.
    pub fn is_empty(&self) -> bool {
        self.quote.trim().is_empty() && self.note.trim().is_empty()
    }

    /// The bookmark as the page has it: its heading, quote, note and source line.
    pub fn markdown(&self) -> String {
        let mut out = format!("## {}\n", self.made_title());
        let quote = self.quote.trim();
        if !quote.is_empty() {
            out.push('\n');
            for line in quote.lines() {
                let line = line.trim_end();
                out.push_str(if line.is_empty() { ">" } else { "> " });
                out.push_str(line);
                out.push('\n');
            }
        }
        let note = self.note.trim();
        if !note.is_empty() {
            out.push('\n');
            out.push_str(&escaped_note(note));
            out.push('\n');
        }
        let source = self.source.as_ref().map(Source::written).filter(|s| !s.is_empty());
        let at = self.at.trim();
        let line = match (source, at.is_empty()) {
            (Some(s), false) => Some(format!("*From {s}, {at}*")),
            (Some(s), true) => Some(format!("*From {s}*")),
            (None, false) => Some(format!("*{at}*")),
            (None, true) => None,
        };
        if let Some(line) = line {
            out.push('\n');
            out.push_str(&line);
            out.push('\n');
        }
        out
    }
}

/// A note as the page has it: a line that would read as the page's own (a heading, which starts a bookmark; a quote's
/// > first; a line like a source line last) written with a \ before it, as Markdown shows it as it is; a ``` fence left
/// open (which would take every bookmark under it into this one) closed.
fn escaped_note(note: &str) -> String {
    let lines: Vec<&str> = note.lines().collect();
    let last = lines.len().saturating_sub(1);
    let mut fenced = false;
    let mut out: Vec<String> = lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            if line.trim_start().starts_with("```") {
                fenced = !fenced;
                return (*line).to_owned();
            }
            let reads_as_page = !fenced
                && (line.starts_with('#')
                    || i == 0 && line.trim_start().starts_with('>')
                    || i == last && source_line(line).is_some()
                    || line.starts_with('\\'));
            if reads_as_page { format!("\\{line}") } else { (*line).to_owned() }
        })
        .collect();
    if fenced {
        out.push("```".into());
    }
    out.join("\n")
}

/// A note as it was written (escaped_note's \ taken off the lines it put one before).
fn unescaped_note(note: &str) -> String {
    let mut fenced = false;
    note.lines()
        .map(|line| {
            if line.trim_start().starts_with("```") {
                fenced = !fenced;
            }
            match line.strip_prefix('\\') {
                Some(rest) if !fenced && (rest.starts_with(['#', '>', '*', '\\'])) => rest,
                _ => line,
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Is this line a bookmark's source line (*From …* or *YYYY-MM-DD HH:MM*), and what it says: (source, when).
fn source_line(line: &str) -> Option<(Option<Source>, String)> {
    let inner = line.trim().strip_prefix('*')?.strip_suffix('*')?;
    if inner.is_empty() || inner.starts_with('*') {
        return None;
    }
    let looks_like_time = |t: &str| {
        let b = t.as_bytes();
        b.len() == 16 && b[4] == b'-' && b[7] == b'-' && b[10] == b' ' && b[13] == b':'
    };
    if looks_like_time(inner) {
        return Some((None, inner.to_owned()));
    }
    let rest = inner.strip_prefix("From ")?;
    match rest.rsplit_once(", ") {
        Some((source, at)) if looks_like_time(at) => Some((Some(Source::read(source)), at.to_owned())),
        _ => Some((Some(Source::read(rest)), String::new())),
    }
}

/// The page's lines split at its `## ` headings: what comes before the first (its heading, anything else), then each
/// bookmark's lines (from its heading up to the next). A heading inside a ``` fence isn't one.
fn sections(text: &str) -> (Vec<&str>, Vec<Vec<&str>>) {
    let mut head = Vec::new();
    let mut entries: Vec<Vec<&str>> = Vec::new();
    let mut fenced = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        if !fenced && line.starts_with("## ") {
            entries.push(vec![line]);
        } else if let Some(entry) = entries.last_mut() {
            entry.push(line);
        } else {
            head.push(line);
        }
    }
    (head, entries)
}

fn parse_entry(lines: &[&str]) -> Bookmark {
    let title = lines[0].trim_start_matches('#').trim().to_owned();
    let mut body: Vec<&str> = lines[1..].to_vec();
    while body.last().is_some_and(|l| l.trim().is_empty()) {
        body.pop();
    }
    let (source, at) = match body.last().and_then(|l| source_line(l)) {
        Some(found) => {
            body.pop();
            found
        }
        None => (None, String::new()),
    };
    // (the quote: the first run of > lines; the note: the rest)
    let start = body.iter().position(|l| !l.trim().is_empty()).unwrap_or(body.len());
    let mut quote = Vec::new();
    let mut at_line = start;
    while let Some(line) = body.get(at_line) {
        let Some(rest) = line.trim_start().strip_prefix('>') else { break };
        quote.push(rest.strip_prefix(' ').unwrap_or(rest));
        at_line += 1;
    }
    let note = unescaped_note(&body[at_line..].join("\n")).trim().to_owned();
    Bookmark { title, quote: quote.join("\n").trim().to_owned(), note, source, at }
}

/// The bookmarks a page holds, newest first (as it lists them).
pub fn parse(text: &str) -> Vec<Bookmark> {
    sections(text).1.iter().map(|lines| parse_entry(lines)).collect()
}

/// The page with a bookmark added first, under its heading (the page made, `# Bookmarks`, if it was blank).
pub fn add(text: &str, bookmark: &Bookmark) -> String {
    let (head, entries) = sections(text);
    let mut head: Vec<&str> = head;
    while head.last().is_some_and(|l| l.trim().is_empty()) {
        head.pop();
    }
    let heading = format!("# {PAGE}");
    let mut out = if head.iter().all(|l| l.trim().is_empty()) {
        heading
    } else {
        head.join("\n")
    };
    out.push_str("\n\n");
    out.push_str(&bookmark.markdown());
    for entry in entries {
        let mut entry = entry;
        while entry.last().is_some_and(|l| l.trim().is_empty()) {
            entry.pop();
        }
        out.push('\n');
        out.push_str(&entry.join("\n"));
        out.push('\n');
    }
    out
}

/// The page without its bookmark at index (as parse lists them), or None if there's none there.
pub fn remove(text: &str, index: usize) -> Option<String> {
    let (head, entries) = sections(text);
    if index >= entries.len() {
        return None;
    }
    let mut out = head.join("\n");
    let kept: Vec<&Vec<&str>> = entries.iter().enumerate().filter(|(i, _)| *i != index).map(|(_, e)| e).collect();
    for entry in kept {
        let mut entry = entry.clone();
        while entry.last().is_some_and(|l| l.trim().is_empty()) {
            entry.pop();
        }
        if !out.is_empty() && !out.ends_with("\n\n") {
            out.push_str(if out.ends_with('\n') { "\n" } else { "\n\n" });
        }
        out.push_str(&entry.join("\n"));
        out.push('\n');
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(quote: &str, note: &str, source: Option<Source>) -> Bookmark {
        Bookmark { at: "2026-12-16 10:17".into(), ..Bookmark::new(quote, note, source) }
    }

    #[test]
    fn a_bookmark_on_a_blank_page_makes_the_page() {
        let b = kept(
            "Backstudy cuts the review time by half\nonce the cards are spaced.",
            "Check this against the March numbers.",
            Some(Source::chat("Backstudy Optimisation Research", "3bd74631-bded-430f-9ddb-c78c8765e783")),
        );
        let page = add("", &b);
        assert_eq!(
            page,
            "# Bookmarks\n\n## Backstudy cuts the review time by half once…\n\n\
             > Backstudy cuts the review time by half\n> once the cards are spaced.\n\n\
             Check this against the March numbers.\n\n\
             *From [Backstudy Optimisation Research](chat:3bd74631-bded-430f-9ddb-c78c8765e783), 2026-12-16 10:17*\n"
        );
        let read = parse(&page);
        assert_eq!(read, vec![b.clone()]);
        assert_eq!(
            read[0].source.as_ref().and_then(Source::session),
            Some("3bd74631-bded-430f-9ddb-c78c8765e783")
        );
    }

    #[test]
    fn the_newest_goes_first_and_the_rest_is_kept() {
        let page = "# Bookmarks\n\nWhat I keep.\n\n## Old one\n\n> old\n\n*2026-12-01 09:00*\n";
        let page = add(page, &kept("new passage", "", None));
        let read = parse(&page);
        assert_eq!(read.len(), 2);
        assert_eq!(read[0].quote, "new passage");
        assert_eq!(read[1].title, "Old one");
        assert_eq!(read[1].quote, "old");
        assert_eq!(read[1].at, "2026-12-01 09:00");
        assert!(page.starts_with("# Bookmarks\n\nWhat I keep.\n\n## new passage\n"));
    }

    #[test]
    fn a_page_edited_by_hand_reads_back_what_it_says() {
        let page = "# Bookmarks\n\n## A link\n\nJust a note, no quote.\nSecond line.\n\n\
                    *From [Rust book](https://doc.rust-lang.org/book/)*\n\n## Fenced\n\n```\n## not a heading\n```\n";
        let read = parse(page);
        assert_eq!(read.len(), 2);
        assert_eq!(read[0].note, "Just a note, no quote.\nSecond line.");
        assert_eq!(
            read[0].source,
            Some(Source { label: "Rust book".into(), link: Some("https://doc.rust-lang.org/book/".into()) })
        );
        assert_eq!(read[0].at, "");
        assert_eq!(read[1].note, "```\n## not a heading\n```");
    }

    #[test]
    fn record_pages_and_plain_labels_as_sources() {
        let b = kept("x", "", Some(Source { label: "Ideas".into(), link: Some("[[Home:Ideas]]".into()) }));
        assert!(b.markdown().contains("*From [[Home:Ideas]], 2026-12-16 10:17*"));
        assert_eq!(parse(&add("", &b))[0].source.as_ref().map(|s| s.label.as_str()), Some("Home:Ideas"));
        let b = kept("x", "", Some(Source { label: "A talk".into(), link: None }));
        assert_eq!(parse(&add("", &b))[0].source, Some(Source { label: "A talk".into(), link: None }));
    }

    #[test]
    fn titles_from_the_note_when_theres_no_quote() {
        assert_eq!(kept("", "Read this later, please.", None).title, "Read this later, please");
        assert!(kept("", "", None).is_empty());
    }

    #[test]
    fn a_note_that_looks_like_the_page_reads_back_as_it_was() {
        for note in [
            "A\n## Part 2\nB",
            "> not a quote",
            "ends like a source\n*From x*",
            "*2026-12-16 10:17*",
            "an open fence\n```\ncode",
            "\\# already escaped",
            "fenced\n```\n## inside\n```\nafter",
        ] {
            let older = kept("older", "", None);
            let b = kept("", note, Some(Source { label: "S".into(), link: Some("u\nv".into()) }));
            let page = add(&add("", &older), &b);
            let read = parse(&page);
            assert_eq!(read.len(), 2, "{note:?}: {page}");
            let want = if note.ends_with("code") { format!("{note}\n```") } else { note.to_owned() };
            assert_eq!(read[0].note, want, "{page}");
            assert_eq!(read[0].quote, "");
            assert_eq!(read[0].source.as_ref().and_then(|s| s.link.clone()).as_deref(), Some("u v"));
            assert_eq!(read[1].quote, "older");
        }
    }

    #[test]
    fn removed_by_index() {
        let page = add(&add("", &kept("first", "", None)), &kept("second", "", None));
        let left = remove(&page, 0).unwrap();
        let read = parse(&left);
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].quote, "first");
        assert!(left.starts_with("# Bookmarks\n\n## first\n"));
        assert_eq!(remove(&page, 5), None);
    }
}
