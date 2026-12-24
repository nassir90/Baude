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
    #[derive(Deserialize)]
    struct Doc {
        media: Option<HashMap<String, Entry>>,
    }
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Entry {
        Length {
            #[serde(rename = "$value")]
            value: Length,
        },
        Number {
            #[serde(rename = "$value")]
            value: f32,
        },
        /// (what's said of them all)
        Other(serde::de::IgnoredAny),
    }
    #[derive(Deserialize)]
    struct Length {
        value: f32,
    }
    static MEDIA: LazyLock<HashMap<String, Entry>> = LazyLock::new(|| {
        baude_tokens::DOCUMENTS.iter().find_map(|(_, text)| serde_json::from_str::<Doc>(text).ok()?.media).unwrap_or_default()
    });
    match MEDIA.get(name) {
        Some(Entry::Length { value: Length { value } } | Entry::Number { value }) => *value,
        _ => 0.,
    }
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
    static ITEM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(?:[-*+]|\d{1,9}[.)])\s").unwrap());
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

/// A reply's files, each block's end (a byte of its text) and the paths it's the first to link: not known to be there
/// yet (kept). base: the chat's folder; home: its host's.
pub fn linked(text: &str, base: Option<&Path>, home: Option<&Path>) -> Vec<(Range<usize>, Vec<PathBuf>)> {
    static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(!?)\[[^\]\n]*\]\((?:<([^>\n]+)>|([^)\s]+))[^)\n]*\)").unwrap());
    static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`([^`\n]+)`").unwrap());
    let at = |raw: &str| {
        let raw = raw.strip_prefix("file://").unwrap_or(raw);
        if raw.contains("://") {
            return None;
        }
        Kind::of(raw)?;
        crate::links::absolute_on(raw, base, home)
    };
    // (one it draws itself (![alt](src)) isn't drawn again, wherever it's linked)
    let mut seen: HashSet<PathBuf> = LINK
        .captures_iter(text)
        .filter(|c| &c[1] == "!")
        .filter_map(|c| at(c.get(2).or(c.get(3))?.as_str()))
        .collect();
    let mut out = Vec::new();
    for (range, code) in blocks(text) {
        if code {
            continue;
        }
        let block = &text[range.clone()];
        let mut found: Vec<(usize, PathBuf)> = Vec::new();
        for c in LINK.captures_iter(block).filter(|c| c[1].is_empty()) {
            let Some(target) = c.get(2).or(c.get(3)) else { continue };
            let written = percent_encoding::percent_decode_str(target.as_str()).decode_utf8_lossy();
            found.extend(at(&written).map(|p| (target.start(), p)));
        }
        for c in CODE.captures_iter(block) {
            found.extend(at(c[1].trim()).map(|p| (c.get(1).map_or(0, |m| m.start()), p)));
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
                found.extend(at(raw).map(|p| (link.start, p)));
            }
        }
        found.sort_by_key(|(at, _)| *at);
        let files: Vec<PathBuf> = found.into_iter().filter(|(_, p)| seen.insert(p.clone())).map(|(_, p)| p).collect();
        if !files.is_empty() {
            out.push((range, files));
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
            .map(|(r, files)| (text[r].trim(), files.iter().map(|p| p.display().to_string()).collect()))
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
    fn not_whats_drawn_already_nor_code_nor_the_webs() {
        assert!(plan("![dawn](dawn.jpg)\n\nThat's `dawn.jpg`.").is_empty());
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
                body: String::new(), output: None, failed, ended: true, interrupted: false,
                images: vec![ToolImage { media_type: "image/png".into(), data: Arc::from(vec![1u8]) }; images],
            }))
        };
        let run = ToolRun(vec![call("a", "a.png", 1, false), call("b", "b.mp4", 0, false), call("c", "c.rs", 0, false),
            call("d", "d.mp3", 0, true), call("e", "e.png", 0, false)]);
        let got = read_by(&run);
        assert!(matches!(got[..], [Read::Image(..), Read::File(Kind::Video, "b.mp4")]), "{got:?}");
    }

    #[test]
    fn sizes_are_the_tokens() {
        assert_eq!((token("one"), token("beside-share"), token("run-most"), token("none")), (200., 0.36, 3., 0.));
    }

    #[test]
    fn clocks() {
        assert_eq!([clock(7_400), clock(760_000), clock(3_723_000)], ["0:07", "12:40", "1:02:03"]);
    }
}
