//! Markdown as the chat draws it (markdownview.MarkdownView, markdown_parse, _inline_markup), read once here into
//! blocks of styled spans with their links, for both frontends to draw the same: paragraphs keeping their line breaks,
//! headings, list items with their markers, quotes, rules, code blocks, tables and images; paths that exist, web
//! addresses, pull requests and artifacts as links; " -- " as an em dash.

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

use super::links::{self, Link, Paths};

/// How a span is set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    /// Inline code: the code's letters, a little smaller, on a faint grey.
    pub code: bool,
}

/// A run of text set one way, maybe a link.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Span {
    pub text: String,
    pub style: Style,
    pub link: Option<Link>,
}

impl Span {
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            style: Style::default(),
            link: None,
        }
    }
}

/// One block of a message, drawn one under another 6px apart.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Para(Vec<Span>),
    /// A heading, its level 1–6 (# 1.44em, ## 1.2em, ### and on at body size, all bold).
    Heading(u8, Vec<Span>),
    /// A list item: its depth (18px a level from 6px), its marker (•, ◦, "1.", "2)"), its text.
    Item {
        depth: usize,
        marker: String,
        spans: Vec<Span>,
    },
    Quote(Vec<Span>),
    Rule,
    /// A fenced (or indented) code block: its fence's tag and its text.
    Code {
        lang: String,
        text: String,
    },
    /// A table: its rows (the first its header), each a row of cells of spans; short rows padded.
    Table(Vec<Vec<Vec<Span>>>),
    /// An image alone on its line: its alt text and where it's from.
    Image {
        alt: String,
        src: String,
    },
}

/// Text as its spans' words, the way a copy gives it.
pub fn plain(spans: &[Span]) -> String {
    spans.iter().map(|s| s.text.as_str()).collect()
}

/// A bullet by depth (markdownview.bullet_for): • at the top, ◦ one in, alternating.
pub fn bullet_for(depth: usize) -> &'static str {
    if depth % 2 == 0 { "•" } else { "◦" }
}

/// Reads markdown into blocks, its paths looked up in `paths`; `repo`: the chat's GitHub repository, what a bare #12
/// names.
pub fn parse(source: &str, paths: &Paths, repo: Option<&str>) -> Vec<Block> {
    let options =
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS;
    let mut blocks = Vec::new();
    let mut spans: Vec<Span> = Vec::new();
    let mut style = Style::default();
    let mut links: Vec<Option<Link>> = Vec::new();
    let mut link_text_start: Vec<usize> = Vec::new();
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut items: Vec<(usize, String)> = Vec::new();
    let mut heading: Option<u8> = None;
    let mut quotes = 0usize;
    let mut code: Option<(String, String)> = None;
    let mut table: Option<Vec<Vec<Vec<Span>>>> = None;
    let mut image: Option<(String, String)> = None;
    let mut in_cell = false;

    // (what's been read so far, as the block it's in)
    let flush = |blocks: &mut Vec<Block>,
                 spans: &mut Vec<Span>,
                 heading: Option<u8>,
                 items: &[(usize, String)],
                 quotes: usize| {
        trim(spans);
        if spans.is_empty() {
            return;
        }
        let taken = enrich(std::mem::take(spans), paths, repo);
        blocks.push(if let Some(level) = heading {
            Block::Heading(level, taken)
        } else if let Some((depth, marker)) = items.last() {
            Block::Item {
                depth: *depth,
                marker: marker.clone(),
                spans: taken,
            }
        } else if quotes > 0 {
            Block::Quote(taken)
        } else {
            Block::Para(taken)
        });
    };

    for (event, range) in Parser::new_ext(source, options).into_offset_iter() {
        if let Some((_, text)) = code.as_mut() {
            match event {
                Event::Text(t) => text.push_str(&t),
                Event::End(TagEnd::CodeBlock) => {
                    let (lang, text) = code.take().unwrap();
                    blocks.push(Block::Code {
                        lang,
                        text: text.trim_end_matches('\n').to_owned(),
                    });
                }
                _ => {}
            }
            continue;
        }
        if let Some((alt, _)) = image.as_mut() {
            match event {
                Event::Text(t) | Event::Code(t) => alt.push_str(&t),
                Event::End(TagEnd::Image) => {
                    let (alt, src) = image.take().unwrap();
                    // (an image alone in its paragraph is a block of its own; else a link to it inline)
                    if spans.iter().all(|s| s.text.trim().is_empty()) && table.is_none() {
                        spans.clear();
                        blocks.push(Block::Image { alt, src });
                    } else {
                        let link = links::classify(&src, paths);
                        spans.push(Span {
                            text: if alt.is_empty() { src } else { alt },
                            style,
                            link,
                        });
                    }
                }
                _ => {}
            }
            continue;
        }
        let link = links.last().cloned().flatten();
        match event {
            Event::Start(Tag::Table(_)) => {
                flush(&mut blocks, &mut spans, heading, &items, quotes);
                table = Some(Vec::new());
            }
            Event::End(TagEnd::Table) => {
                if let Some(mut rows) = table.take() {
                    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
                    for row in &mut rows {
                        row.resize(width, Vec::new());
                    }
                    blocks.push(Block::Table(rows));
                }
            }
            Event::Start(Tag::TableHead | Tag::TableRow) => {
                if let Some(rows) = table.as_mut() {
                    rows.push(Vec::new());
                }
            }
            Event::Start(Tag::TableCell) => {
                in_cell = true;
                spans.clear();
            }
            Event::End(TagEnd::TableCell) => {
                in_cell = false;
                trim(&mut spans);
                let cell = enrich(std::mem::take(&mut spans), paths, repo);
                if let Some(row) = table.as_mut().and_then(|rows| rows.last_mut()) {
                    row.push(cell);
                }
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                flush(&mut blocks, &mut spans, heading, &items, quotes);
                let lang = match kind {
                    CodeBlockKind::Fenced(tag) => {
                        tag.split_whitespace().next().unwrap_or("").to_owned()
                    }
                    CodeBlockKind::Indented => String::new(),
                };
                code = Some((lang, String::new()));
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                image = Some((String::new(), dest_url.into_string()))
            }
            Event::Text(text) => push(&mut spans, &text, style, link),
            Event::Html(text) | Event::InlineHtml(text) => push(&mut spans, &text, style, link),
            Event::Code(text) => {
                let link = link.or_else(|| {
                    paths
                        .resolve(&text)
                        .map(|(path, line)| Link::File { path, line })
                });
                spans.push(Span {
                    text: text.into_string(),
                    style: Style {
                        code: true,
                        ..style
                    },
                    link,
                });
            }
            Event::Start(Tag::Strong) => style.bold = true,
            Event::End(TagEnd::Strong) => style.bold = false,
            Event::Start(Tag::Emphasis) => style.italic = true,
            Event::End(TagEnd::Emphasis) => style.italic = false,
            Event::Start(Tag::Strikethrough) => style.strike = true,
            Event::End(TagEnd::Strikethrough) => style.strike = false,
            Event::Start(Tag::Link { dest_url, .. }) => {
                links.push(links::classify(&dest_url, paths));
                link_text_start.push(spans.len());
            }
            Event::End(TagEnd::Link) => {
                let link = links.pop().flatten();
                let start = link_text_start.pop().unwrap_or(spans.len());
                // (a pull request's link reads as its number, the pill's logo saying it's one: no "#"; one that
                // can't be a pill yet stays the link it was, as written)
                let link = match link {
                    Some(Link::Pr { repo, url, .. }) if !links::pillable(&repo, true) => {
                        let web = Some(Link::Web(url));
                        for span in &mut spans[start..] {
                            span.link = web.clone();
                        }
                        web
                    }
                    other => other,
                };
                if let Some(Link::Pr { number, .. }) = &link {
                    for span in &mut spans[start..] {
                        span.text = pr_numbered(&span.text, *number);
                    }
                }
                // (an artifact's link written as its own URL reads as its title, as it's known)
                if let Some(Link::Artifact(url)) = &link
                    && plain(&spans[start..]) == *url
                {
                    spans.truncate(start);
                    spans.push(Span {
                        text: url.clone(),
                        style,
                        link: link.clone(),
                    });
                }
            }
            Event::Start(Tag::Heading { level, .. }) => {
                flush(&mut blocks, &mut spans, heading, &items, quotes);
                heading = Some(level as u8);
            }
            Event::End(TagEnd::Heading(_)) => {
                flush(&mut blocks, &mut spans, heading, &items, quotes);
                heading = None;
            }
            Event::Start(Tag::Paragraph) => {
                if !spans.is_empty() && !in_cell {
                    // (a second paragraph in an item: a break, the item's text continuing)
                    if items.is_empty() {
                        flush(&mut blocks, &mut spans, heading, &items, quotes);
                    } else {
                        push(&mut spans, "\n", Style::default(), None);
                    }
                }
            }
            Event::End(TagEnd::Paragraph) => {
                if items.is_empty() {
                    flush(&mut blocks, &mut spans, heading, &items, quotes);
                }
            }
            Event::Start(Tag::List(start)) => {
                flush(&mut blocks, &mut spans, heading, &items, quotes);
                lists.push(start);
            }
            Event::End(TagEnd::List(_)) => {
                lists.pop();
            }
            Event::Start(Tag::Item) => {
                flush(&mut blocks, &mut spans, heading, &items, quotes);
                let depth = lists.len().saturating_sub(1);
                let written = source[range.clone()].trim_start();
                let marker = match lists.last_mut() {
                    Some(Some(number)) => {
                        let delimiter = written
                            .trim_start_matches(|c: char| c.is_ascii_digit())
                            .chars()
                            .next()
                            .filter(|c| *c == ')')
                            .unwrap_or('.');
                        *number += 1;
                        format!("{}{delimiter}", *number - 1)
                    }
                    _ => bullet_for(depth).to_owned(),
                };
                items.push((depth, marker));
            }
            Event::End(TagEnd::Item) => {
                flush(&mut blocks, &mut spans, heading, &items, quotes);
                items.pop();
            }
            Event::Start(Tag::BlockQuote(_)) => {
                flush(&mut blocks, &mut spans, heading, &items, quotes);
                quotes += 1;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                flush(&mut blocks, &mut spans, heading, &items, quotes);
                quotes -= 1;
                // (consecutive quotes join into one, keeping their line breaks)
                let joined = join_quotes(&mut blocks);
                let _ = joined;
            }
            Event::SoftBreak | Event::HardBreak => push(&mut spans, "\n", style, link),
            Event::Rule => {
                flush(&mut blocks, &mut spans, heading, &items, quotes);
                blocks.push(Block::Rule);
            }
            Event::TaskListMarker(done) => {
                push(&mut spans, if done { "☑ " } else { "☐ " }, style, None)
            }
            _ => {}
        }
    }
    if let Some((lang, text)) = code.take() {
        // (an unclosed fence while streaming: a code block up to the end)
        blocks.push(Block::Code {
            lang,
            text: text.trim_end_matches('\n').to_owned(),
        });
    }
    flush(&mut blocks, &mut spans, heading, &items, quotes);
    blocks
}

fn join_quotes(blocks: &mut Vec<Block>) -> bool {
    let n = blocks.len();
    if n < 2 {
        return false;
    }
    if let (Block::Quote(_), Block::Quote(_)) = (&blocks[n - 2], &blocks[n - 1])
        && let Some(Block::Quote(last)) = blocks.pop()
        && let Some(Block::Quote(first)) = blocks.last_mut()
    {
        first.push(Span::plain("\n"));
        first.extend(last);
        return true;
    }
    false
}

fn push(spans: &mut Vec<Span>, text: &str, style: Style, link: Option<Link>) {
    if let Some(last) = spans.last_mut()
        && last.style == style
        && last.link == link
        && !last.style.code
    {
        last.text.push_str(text);
        return;
    }
    spans.push(Span {
        text: text.to_owned(),
        style,
        link,
    });
}

fn trim(spans: &mut Vec<Span>) {
    while spans
        .last()
        .is_some_and(|s| s.text.trim().is_empty() && !s.style.code)
    {
        spans.pop();
    }
    if let Some(last) = spans.last_mut()
        && !last.style.code
    {
        last.text = last.text.trim_end().to_owned();
    }
    while spans
        .first()
        .is_some_and(|s| s.text.trim().is_empty() && !s.style.code)
    {
        spans.remove(0);
    }
}

/// A pull request's own #12 (PR #12, pull request #12, owner/name#12) as its number alone (markdownview.pr_numbered).
pub fn pr_numbered(text: &str, number: u64) -> String {
    let re =
        regex::Regex::new(r"(?i)(?:(?:PR|pull request) ?)?(?:[\w.-]+/[\w.-]+)?#(\d+)").unwrap();
    re.replace_all(text, |caps: &regex::Captures| {
        if caps[1].parse::<u64>().ok() == Some(number) {
            caps[1].to_owned()
        } else {
            caps[0].to_owned()
        }
    })
    .into_owned()
}

/// Plain spans' bare web addresses, paths that exist, a bare #12 of the chat's repository's pull requests and " -- ",
/// made what they are (_inline_markup's later passes).
fn enrich(spans: Vec<Span>, paths: &Paths, repo: Option<&str>) -> Vec<Span> {
    let url = regex::Regex::new(r#"https?://[^\s<>"'`)\]]+"#).unwrap();
    let bare_pr = regex::Regex::new(r"#(\d{1,7})").unwrap();
    let mut out = Vec::new();
    for span in spans {
        if span.link.is_some() || span.style.code {
            out.push(span);
            continue;
        }
        let text = span.text.replace(" -- ", " — ");
        // (found: byte ranges and their links, in order, not overlapping)
        let mut found: Vec<(std::ops::Range<usize>, Link)> = Vec::new();
        for m in url.find_iter(&text) {
            let mut end = m.end();
            while text[..end].ends_with(['.', ',', ';', ':', '!', '?']) {
                end -= 1;
            }
            let target = &text[m.start()..end];
            if let Some(link) = links::classify(target, paths) {
                found.push((m.start()..end, link));
            }
        }
        for (range, link) in paths.find(&text) {
            if !found
                .iter()
                .any(|(r, _)| r.start < range.end && range.start < r.end)
            {
                found.push((range, link));
            }
        }
        if let Some(repo) = repo {
            for caps in bare_pr.captures_iter(&text) {
                let m = caps.get(0).unwrap();
                let before = text[..m.start()].chars().next_back();
                let after = text[m.end()..].chars().next();
                if before.is_some_and(|c| c.is_alphanumeric() || "_&#/.-".contains(c))
                    || after.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '-')
                {
                    continue;
                }
                let number: u64 = caps[1].parse().unwrap_or(0);
                if !links::known_pr(repo, number) {
                    continue;
                }
                if !found
                    .iter()
                    .any(|(r, _)| r.start < m.end() && m.start() < r.end)
                {
                    let url = format!("https://github.com/{repo}/pull/{number}");
                    found.push((
                        m.range(),
                        Link::Pr {
                            repo: repo.to_owned(),
                            number,
                            url,
                            bare: true,
                        },
                    ));
                }
            }
        }
        found.sort_by_key(|(range, _)| range.start);
        let mut at = 0;
        for (range, link) in found {
            if range.start < at {
                continue;
            }
            if range.start > at {
                out.push(Span {
                    text: text[at..range.start].to_owned(),
                    style: span.style,
                    link: None,
                });
            }
            let link = match link {
                Link::Pr {
                    repo,
                    url,
                    bare: false,
                    ..
                } if !links::pillable(&repo, true) => Link::Web(url),
                other => other,
            };
            let shown = match &link {
                Link::Pr { number, .. } => number.to_string(),
                _ => text[range.clone()].to_owned(),
            };
            out.push(Span {
                text: shown,
                style: span.style,
                link: Some(link),
            });
            at = range.end;
        }
        if at < text.len() {
            out.push(Span {
                text: text[at..].to_owned(),
                style: span.style,
                link: None,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spans_of(block: &Block) -> &[Span] {
        match block {
            Block::Para(s)
            | Block::Heading(_, s)
            | Block::Quote(s)
            | Block::Item { spans: s, .. } => s,
            _ => &[],
        }
    }

    #[test]
    fn blocks_are_read_as_the_chat_draws_them() {
        let md = "# Title\n\nOne line\nnext line **bold** `code`\n\n- a\n  - b\n2) two\n\n> q1\n> q2\n\n---\n\n```py\nx = 1\n```\n\n| a | b |\n|---|---|\n| 1 |\n";
        let blocks = parse(md, &Paths::default(), None);
        assert!(matches!(&blocks[0], Block::Heading(1, _)));
        assert_eq!(plain(spans_of(&blocks[1])), "One line\nnext line bold code");
        assert!(matches!(&blocks[2], Block::Item { depth: 0, marker, .. } if marker == "•"));
        assert!(matches!(&blocks[3], Block::Item { depth: 1, marker, .. } if marker == "◦"));
        assert!(matches!(&blocks[4], Block::Item { marker, .. } if marker == "2)"));
        assert_eq!(plain(spans_of(&blocks[5])), "q1\nq2");
        assert!(matches!(&blocks[6], Block::Rule));
        assert!(
            matches!(&blocks[7], Block::Code { lang, text } if lang == "py" && text == "x = 1")
        );
        assert!(matches!(&blocks[8], Block::Table(rows) if rows.len() == 2 && rows[1].len() == 2));
    }

    #[test]
    fn links_are_what_they_point_at() {
        let md = "See [the PR](https://github.com/a/b/pull/12) and https://example.com/x. -- ok\n\n![shot](https://x/y.png)";
        let blocks = parse(md, &Paths::default(), None);
        let spans = spans_of(&blocks[0]);
        // (a pill only where its pull requests can be read: else the link as written, markdownview.pr_pill)
        if links::pillable("a/b", true) {
            assert!(
                spans
                    .iter()
                    .any(|s| matches!(s.link, Some(Link::Pr { number: 12, .. })))
            );
        } else {
            assert!(spans.iter().any(|s| s.text == "the PR"
                && matches!(&s.link, Some(Link::Web(u)) if u.ends_with("/pull/12"))));
            assert!(
                !spans
                    .iter()
                    .any(|s| matches!(s.link, Some(Link::Pr { .. })))
            );
        }
        assert!(
            spans
                .iter()
                .any(|s| s.text == "https://example.com/x" && matches!(s.link, Some(Link::Web(_))))
        );
        assert!(plain(spans).contains("— ok"));
        assert!(matches!(&blocks[1], Block::Image { alt, .. } if alt == "shot"));
        assert_eq!(pr_numbered("PR #12", 12), "12");
    }

    #[test]
    fn an_unclosed_fence_is_code_to_the_end() {
        let blocks = parse("```rust\nfn x()", &Paths::default(), None);
        assert!(matches!(&blocks[0], Block::Code { lang, .. } if lang == "rust"));
    }
}
