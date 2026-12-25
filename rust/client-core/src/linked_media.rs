//! The files a reply links that Baude shows itself (schema/ui/LinkedMedia.element.json): its pictures, videos, sounds
//! and PDFs, each with the paragraph (or the list) that first links it, under it or beside it; and the media a folded
//! run of tool calls read (ToolGroup). Which files, and where they go; a head draws them. The phone's are the same
//! (LinkedMedia.kt), told by the same endings (schema/media.json).

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    path::{Path, PathBuf},
    sync::LazyLock,
};

use regex::Regex;
use serde::Deserialize;

use crate::history::{ToolCall, ToolImage, ToolRun};

/// What kind of file Baude shows itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Image,
    Video,
    Audio,
    Pdf,
}

/// schema/media.json: each kind's endings.
#[derive(Deserialize)]
struct Endings {
    image: Vec<String>,
    video: Vec<String>,
    audio: Vec<String>,
    pdf: Vec<String>,
}

static ENDINGS: LazyLock<Endings> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../../schema/media.json")).expect("schema/media.json"));

impl Kind {
    /// By its name's ending (any case); None: not one shown.
    pub fn of(path: impl AsRef<Path>) -> Option<Self> {
        let ending = path.as_ref().extension()?.to_str()?.to_lowercase();
        let e = &*ENDINGS;
        [(Self::Image, &e.image), (Self::Video, &e.video), (Self::Audio, &e.audio), (Self::Pdf, &e.pdf)]
            .into_iter()
            .find_map(|(kind, endings)| endings.contains(&ending).then_some(kind))
    }
}

/// A size of theirs: the "media" tokens (schema/tokens/base.tokens.json), a length in px or a number.
pub fn token(name: &str) -> f32 {
    // (a token's $value is either. Read as JSON first, not into an untagged enum, which drops the numbers:
    // the workspace's serde_json has arbitrary_precision)
    static MEDIA: LazyLock<HashMap<String, f32>> = LazyLock::new(|| {
        let document = |text: &str| serde_json::from_str::<serde_json::Value>(text).ok()?.get("media")?.as_object().cloned();
        let media = baude_tokens::DOCUMENTS.iter().find_map(|(_, text)| document(text)).unwrap_or_default();
        let size = |token: &serde_json::Value| {
            let value = token.get("$value")?;
            value.get("value").unwrap_or(value).as_f64()
        };
        media.iter().filter_map(|(name, token)| Some((name.clone(), size(token)? as f32))).collect()
    });
    MEDIA.get(name).copied().unwrap_or_default()
}

/// Where a reply's files are drawn: under the paragraph that links them, or beside it (at its right, where there's the
/// width for it). settings.json's "linked_media" ("below", "beside"); DEFAULT is the one place it's picked for all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Below,
    Beside,
}

impl Place {
    pub const DEFAULT: Self = Self::Below;

    pub fn picked(setting: Option<&str>) -> Self {
        match setting {
            Some("below") => Self::Below,
            Some("beside") => Self::Beside,
            _ => Self::DEFAULT,
        }
    }
}

/// A reply's blocks as its files go with them (each its lines' bytes): a paragraph, a heading, a quote, a table, a
/// code block; a list whole, however many items it has.
pub fn blocks(text: &str) -> Vec<(Range<usize>, bool)> {
    #[derive(PartialEq, Clone, Copy)]
    enum In {
        Nothing,
        Text,
        List,
    }
    // (each block's bytes, and whether it's a code block)
    let mut out: Vec<(Range<usize>, bool)> = Vec::new();
    let mut now = In::Nothing;
    let mut fence: Option<(char, usize)> = None;
    let mut blank = false;
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let (from, to) = (at, at + line.len());
        at = to;
        let bare = line.trim();
        let mark = bare.chars().next().filter(|c| matches!(c, '`' | '~'));
        let run = mark.map_or(0, |m| bare.chars().take_while(|c| *c == m).count());
        if let Some((m, n)) = fence {
            if let Some(last) = out.last_mut() {
                last.0.end = to;
            }
            if mark == Some(m) && run >= n && bare.chars().all(|c| c == m) {
                fence = None;
                blank = true;
            }
            continue;
        }
        if bare.is_empty() {
            blank = true;
            continue;
        }
        let indented = line.starts_with([' ', '\t']);
        if run >= 3 && !(now == In::List && indented) {
            fence = mark.map(|m| (m, run));
            out.push((from..to, true));
            now = In::Nothing;
            blank = false;
            continue;
        }
        let item = ITEM.is_match(line);
        let goes_on = match now {
            In::Nothing => false,
            // (a list starts on its own; a heading's alone)
            In::Text => !blank && !item && !bare.starts_with('#'),
            In::List => item || indented || !blank,
        };
        match out.last_mut() {
            Some(last) if goes_on => last.0.end = to,
            _ => out.push((from..to, false)),
        }
        now = if goes_on {
            now
        } else if item {
            In::List
        } else if bare.starts_with('#') {
            In::Nothing
        } else {
            In::Text
        };
        blank = false;
    }
    out
}

/// A list item's mark.
static ITEM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(?:[-*+]|\d{1,9}[.)])\s").unwrap());

/// A file a reply links or shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub path: PathBuf,
    /// How it was written, if it's a picture shown where it's written (![alt](src)) and not only linked.
    pub embedded: Option<Embed>,
}

/// A picture as a reply embeds it: ![alt](src).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Embed {
    pub alt: String,
    /// As it was written, but for its percent signs.
    pub src: String,
}

/// A Markdown link, or a picture (its !): its words, and what it goes to in one of the last two.
static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(!?)\[([^\]\n]*)\]\((?:<([^>\n]+)>|([^)\s]+))[^)\n]*\)").unwrap());
static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`([^`\n]+)`").unwrap());

/// The code blocks inside a block (a list's, a quote's), their fences' lines with them.
fn fenced(block: &str) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut at = 0;
    for line in block.split_inclusive('\n') {
        let (from, to) = (at, at + line.len());
        at = to;
        // (after a quote's >, and an item's mark on its first line)
        let bare = line.trim_start_matches([' ', '\t', '>']);
        let bare = if fence.is_none() { ITEM.find(bare).map_or(bare, |m| &bare[m.end()..]) } else { bare }.trim();
        let mark = bare.chars().next().filter(|c| matches!(c, '`' | '~'));
        let run = mark.map_or(0, |m| bare.chars().take_while(|c| *c == m).count());
        match fence {
            Some((m, n)) => {
                if let Some(last) = out.last_mut() {
                    last.end = to;
                }
                if mark == Some(m) && run >= n && bare.chars().all(|c| c == m) {
                    fence = None;
                }
            }
            // (```x``` in a line is a code span)
            None if run >= 3 && !(mark == Some('`') && bare[run..].contains('`')) => {
                fence = mark.map(|m| (m, run));
                out.push(from..to);
            }
            None => {}
        }
    }
    out
}

/// A block's embedded pictures (not one written as code): where each is written, and how.
fn embeds(block: &str) -> Vec<(Range<usize>, Embed)> {
    let code: Vec<Range<usize>> = CODE.find_iter(block).map(|m| m.range()).chain(fenced(block)).collect();
    LINK.captures_iter(block)
        .filter(|c| &c[1] == "!")
        .filter_map(|c| {
            let (whole, src) = (c.get(0)?.range(), c.get(3).or(c.get(4))?.as_str());
            let in_code = code.iter().any(|s| s.start < whole.end && whole.start < s.end);
            (!in_code).then(|| (whole, Embed { alt: c[2].to_owned(), src: percent_encoding::percent_decode_str(src).decode_utf8_lossy().into_owned() }))
        })
        .collect()
}

/// The pictures a text shows (![alt](src)), in order, each source as it was written.
pub fn picture_sources(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for block in blocks(text).into_iter().filter(|(_, code)| !code).map(|(range, _)| &text[range]) {
        out.extend(embeds(block).into_iter().filter_map(|(at, _)| {
            let c = LINK.captures(&block[at])?;
            Some(c.get(3).or(c.get(4))?.as_str().to_owned())
        }));
    }
    out
}

/// The file on this machine a Markdown picture's source names by its whole path (/a/b.png, file:///a%20b.png).
pub fn whole_path(src: &str) -> Option<PathBuf> {
    let path = src.strip_prefix("file://").map_or(src, |p| p.strip_prefix("localhost").unwrap_or(p));
    let path = percent_encoding::percent_decode_str(path).decode_utf8().ok()?;
    Path::new(path.as_ref()).is_absolute().then(|| PathBuf::from(path.as_ref()))
}

/// block without its lines that are nothing but pictures shown says are drawn (embeds' sources): what's left to draw as
/// text. One in a line of words stays, its alt text among them.
pub fn without_embeds(block: &str, shown: impl Fn(&str) -> bool) -> String {
    let drawn: Vec<Range<usize>> = embeds(block).into_iter().filter(|(_, e)| shown(&e.src)).map(|(at, _)| at).collect();
    let mut at = 0;
    block
        .split_inclusive('\n')
        .filter(|line| {
            let (from, to) = (at, at + line.len());
            at = to;
            let here: Vec<_> = drawn.iter().filter(|d| from <= d.start && d.end <= to).collect();
            let mut left = String::new();
            let mut done = from;
            for d in &here {
                left.push_str(&block[done..d.start]);
                done = d.end;
            }
            left.push_str(&block[done..to]);
            here.is_empty() || !left.trim().is_empty()
        })
        .collect()
}

/// A reply's files, each block's bytes and those it's the first to link: not known to be there yet (kept). A picture
/// it embeds goes where it does, whatever links it before. base: the chat's folder; home: its host's.
pub fn linked(text: &str, base: Option<&Path>, home: Option<&Path>) -> Vec<(Range<usize>, Vec<Link>)> {
    let at = |raw: &str| {
        let raw = raw.strip_prefix("file://").map_or(raw, |p| p.strip_prefix("localhost").unwrap_or(p));
        if raw.contains("://") {
            return None;
        }
        Kind::of(raw)?;
        crate::links::absolute_on(raw, base, home)
    };
    let picture = |raw: &str| at(raw).filter(|p| Kind::of(p) == Some(Kind::Image));
    let blocks: Vec<Range<usize>> = blocks(text).into_iter().filter(|(_, code)| !code).map(|(range, _)| range).collect();
    let mut embedded: HashSet<PathBuf> =
        blocks.iter().flat_map(|r| embeds(&text[r.clone()])).filter_map(|(_, e)| picture(&e.src)).collect();
    let mut seen = embedded.clone();
    let mut out = Vec::new();
    for range in blocks {
        let block = &text[range.clone()];
        let mut found: Vec<(usize, Link)> = Vec::new();
        for (at, embed) in embeds(block) {
            // (each once: where it's first embedded)
            if let Some(path) = picture(&embed.src).filter(|p| embedded.remove(p)) {
                found.push((at.start, Link { path, embedded: Some(embed) }));
            }
        }
        let mut named: Vec<(usize, PathBuf)> = Vec::new();
        for c in LINK.captures_iter(block).filter(|c| c[1].is_empty()) {
            let Some(target) = c.get(3).or(c.get(4)) else { continue };
            let written = percent_encoding::percent_decode_str(target.as_str()).decode_utf8_lossy();
            named.extend(at(&written).map(|p| (target.start(), p)));
        }
        for c in CODE.captures_iter(block) {
            named.extend(at(c[1].trim()).map(|p| (c.get(1).map_or(0, |m| m.start()), p)));
        }
        // (paths in plain words: the links and code spans, taken already, spaced out)
        let mut plain = block.to_owned();
        for m in LINK.find_iter(block).chain(CODE.find_iter(block)) {
            plain.replace_range(m.range(), &" ".repeat(m.len()));
        }
        for link in crate::links::candidates(&plain, base.unwrap_or(Path::new("/"))) {
            if let crate::links::Target::File { .. } = link.target {
                let raw = block[link.start..link.end].trim_end_matches(|c: char| c.is_ascii_digit() || c == ':');
                let raw = if Kind::of(raw).is_some() { raw } else { &block[link.start..link.end] };
                named.extend(at(raw).map(|p| (link.start, p)));
            }
        }
        named.sort_by_key(|(at, _)| *at);
        found.extend(named.into_iter().filter(|(_, p)| seen.insert(p.clone())).map(|(at, path)| (at, Link { path, embedded: None })));
        found.sort_by_key(|(at, _)| *at);
        if !found.is_empty() {
            out.push((range, found.into_iter().map(|(_, link)| link).collect()));
        }
    }
    out
}

/// What a call of a folded run read that's shown small at its line's end.
#[derive(Clone, Debug, PartialEq)]
pub enum Read<'a> {
    /// A picture its result carried.
    Image(&'a ToolCall, &'a ToolImage),
    /// A video or a sound it was given the path of: a file on the chat's host, still to be looked for there.
    File(Kind, &'a str),
}

/// A run's media, in order (a failed call's path is no file it read).
pub fn read_by(run: &ToolRun) -> Vec<Read<'_>> {
    let mut out = Vec::new();
    for tool in run.calls() {
        out.extend(tool.images.iter().map(|i| Read::Image(tool, i)));
        if !tool.images.is_empty() || tool.failed || !tool.ended {
            continue;
        }
        let path = ["file_path", "path"].iter().find_map(|k| tool.input.get(k)?.as_str().filter(|p| !p.trim().is_empty()));
        if let Some(path) = path
            && let Some(kind @ (Kind::Video | Kind::Audio)) = Kind::of(path)
        {
            out.push(Read::File(kind, path));
        }
    }
    out
}

/// Milliseconds as a player says them: 0:07, 12:40, 1:02:03.
pub fn clock(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(text: &str) -> Vec<(&str, Vec<String>)> {
        linked(text, Some(Path::new("/g")), Some(Path::new("/home/dev")))
            .into_iter()
            .map(|(r, files)| (text[r].trim(), files.iter().map(|l| {
                let path = l.path.display();
                l.embedded.as_ref().map_or_else(|| path.to_string(), |e| format!("{} at {path}", e.src))
            }).collect()))
            .collect()
    }

    #[test]
    fn kinds_by_ending() {
        assert_eq!(Kind::of("/a/b.c/Film.MP4"), Some(Kind::Video));
        assert_eq!(Kind::of("a.pdf"), Some(Kind::Pdf));
        assert_eq!(Kind::of("a.flac"), Some(Kind::Audio));
        assert_eq!((Kind::of("/a/b.mp4/notes"), Kind::of("a.rs"), Kind::of("png")), (None, None, None));
    }

    #[test]
    fn each_file_goes_with_the_block_that_first_links_it() {
        assert_eq!(
            plan("See `photos/dawn.jpg`.\n\nNothing here.\n\nAnd [the film](photos/a%20b.mp4), after `photos/dawn.jpg`."),
            [("See `photos/dawn.jpg`.", vec!["/g/photos/dawn.jpg".into()]),
             ("And [the film](photos/a%20b.mp4), after `photos/dawn.jpg`.", vec!["/g/photos/a b.mp4".into()])]
        );
        assert_eq!(plan("~/x.png and /tmp/y.pdf:3 and `my photo.jpg`")[0].1, ["/home/dev/x.png", "/tmp/y.pdf", "/g/my photo.jpg"]);
    }

    #[test]
    fn a_list_is_one_with_its_files() {
        let text = "Three:\n- `a.jpg`\n\n  more of it\n- no file\n- `b.jpg`\n\nAfter `c.jpg`.\nStill it.";
        assert_eq!(
            plan(text),
            [("- `a.jpg`\n\n  more of it\n- no file\n- `b.jpg`", vec!["/g/a.jpg".into(), "/g/b.jpg".into()]),
             ("After `c.jpg`.\nStill it.", vec!["/g/c.jpg".into()])]
        );
    }

    #[test]
    fn the_pictures_a_text_shows() {
        let text = "One ![a](/g/a%20b.png) and [a link](/g/no.png).\n\n```\n![c](/g/code.png)\n```\n\n- ![w](https://trail.invalid/w.png \"W\")\n- `![q](/g/quoted.png)`\n- ![s](</g/a space.png>)";
        assert_eq!(picture_sources(text), ["/g/a%20b.png", "https://trail.invalid/w.png", "/g/a space.png"]);
    }

    #[test]
    fn a_picture_embedded_goes_where_it_is_and_nowhere_else() {
        assert_eq!(plan("Of `dawn.jpg`:\n\n![dawn](dawn.jpg)\n\nThat's `dawn.jpg`, again: ![](dawn.jpg)"),
            [("![dawn](dawn.jpg)", vec!["dawn.jpg at /g/dawn.jpg".into()])]);
        assert_eq!(plan("![a](a%20b.png) then `c.png` and ![d](file:///x/d.png)")[0].1,
            ["a b.png at /g/a b.png", "/g/c.png", "file:///x/d.png at /x/d.png"]);
        // (only how one's written, a film, the web's: none embedded)
        assert!(plan("Write `![x](x.png)`.\n\n```\n![y](y.png)\n```\n\n![film](f.mp4) ![web](https://example.org/w.png)").is_empty());
    }

    #[test]
    fn an_example_in_a_lists_or_a_quotes_code_is_left_alone() {
        for text in ["- Add this:\n  ```md\n  ![a](s1.png)\n  ```", "> ~~~\n> ![a](s1.png)\n> ~~~", "- ```\n  ![a](s1.png)\n  ```"] {
            assert!(linked(text, Some(Path::new("/g")), None).iter().all(|(_, l)| l.iter().all(|l| l.embedded.is_none())), "{text}");
            assert_eq!(without_embeds(text, |_| true), text);
        }
        // (after the code, or after ```x``` in a line: a picture again)
        assert_eq!(without_embeds("- a\n  ```\n  x\n  ```\n  ![a](s1.png)\n", |_| true), "- a\n  ```\n  x\n  ```\n");
        assert_eq!(without_embeds("```x``` is it\n![a](s1.png)\n", |_| true), "```x``` is it\n");
    }

    #[test]
    fn a_line_of_only_pictures_shown_goes() {
        let cut = |text: &str| without_embeds(text, |src| src.starts_with('s'));
        assert_eq!(cut("See:\n![a](s1.png) ![b](<s 2.png>)\nand after"), "See:\nand after");
        assert_eq!(cut("![a](s1.png)"), "");
        // (one that isn't there, or in words: as it was)
        for kept in ["![a](gone.png)\n", "![a](s1.png) ![b](gone.png)\n", "Here: ![a](s1.png)\n", "- ![a](s1.png)\n", "`![a](s1.png)`"] {
            assert_eq!(cut(kept), kept);
        }
    }

    #[test]
    fn not_code_nor_the_webs() {
        assert!(plan("```\ncp a.jpg b.jpg\n```\nhttps://example.org/a.jpg and [b](https://example.org/b.png)").is_empty());
        // (another host's home not known: nothing to look for)
        assert!(linked("~/x.png", None, None).is_empty());
    }

    #[test]
    fn blocks_cover_what_theyre_of() {
        let text = "# One\ntext\n\n| a |\n|---|\n\n~~~\n\nx\n~~~\n1. one\n2. two\nlazy\n\nend";
        let got: Vec<&str> = blocks(text).into_iter().map(|(r, _)| text[r].trim_end()).collect();
        assert_eq!(got, ["# One", "text", "| a |\n|---|", "~~~\n\nx\n~~~", "1. one\n2. two\nlazy", "end"]);
    }

    #[test]
    fn a_runs_media() {
        use crate::history::ChatBlock;
        use std::sync::Arc;
        let call = |id: &str, path: &str, images: usize, failed: bool| {
            Arc::new(ChatBlock::Tool(ToolCall {
                id: id.into(), name: "Read".into(), input: serde_json::json!({"file_path": path}), description: String::new(),
                body: String::new(), output: None, failed, ended: true, interrupted: false, background: None,
                images: vec![ToolImage { media_type: "image/png".into(), data: Arc::new(vec![1u8].into()) }; images],
            }))
        };
        let run = ToolRun(vec![call("a", "a.png", 1, false), call("b", "b.mp4", 0, false), call("c", "c.rs", 0, false),
            call("d", "d.mp3", 0, true), call("e", "e.png", 0, false)]);
        let got = read_by(&run);
        assert!(matches!(got[..], [Read::Image(..), Read::File(Kind::Video, "b.mp4")]), "{got:?}");
    }

    #[test]
    fn sizes_are_the_tokens() {
        assert_eq!((token("one"), token("beside-share"), token("run-most"), token("widest"), token("none")), (200., 0.36, 3., 2.4, 0.));
    }

    #[test]
    fn clocks() {
        assert_eq!([clock(7_400), clock(760_000), clock(3_723_000)], ["0:07", "12:40", "1:02:03"]);
    }
}
