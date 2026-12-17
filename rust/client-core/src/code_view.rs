//! A file read as code (codeview.CodeView, P224-2), for every head's code view (Baude's tab beside the chat,
//! Record's): whether a file is one to read here (not a folder, a binary or a very big file: those open in the editor
//! or their app), its lines, its colours (side_panel::code's, syntect's grammars in Baude's own code colours), Find
//! (FindInText: every match, ignoring case, the current one, "3 of 12") and the code's own text size (one for every
//! code view, apart from the chat's: code_zoom).

use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use crate::copy::say;

/// Bigger files open in the editor instead (codeview.CODE_LIMIT).
pub const LIMIT: u64 = 4 * 1024 * 1024;

/// Matches found at most (FindInText.MATCH_LIMIT).
pub const MATCH_LIMIT: usize = 5000;

/// The code's text size, smallest to largest, and a step of it (widgets.ZOOM_*).
pub const ZOOM_MIN: f64 = 0.6;
pub const ZOOM_MAX: f64 = 2.5;
pub const ZOOM_STEP: f64 = 0.1;

/// Why a file isn't one to read here.
#[derive(Debug, PartialEq)]
pub enum Unreadable {
    Folder,
    /// Bigger than LIMIT.
    TooBig,
    /// A NUL in its first 8 KB.
    Binary,
    /// It couldn't be read (why).
    Failed(String),
}

/// path's text, if it's a file to read here (markdownview.open_code / show_code's test); its bytes that aren't UTF-8
/// replaced.
pub fn read(path: &Path) -> Result<String, Unreadable> {
    use std::io::Read;
    if path.is_dir() {
        return Err(Unreadable::Folder);
    }
    let file = std::fs::File::open(path).map_err(|e| Unreadable::Failed(e.to_string()))?;
    let mut data = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut data).map_err(|e| Unreadable::Failed(e.to_string()))?;
    if data.len() as u64 > LIMIT {
        return Err(Unreadable::TooBig);
    }
    if data[..data.len().min(8192)].contains(&0) {
        return Err(Unreadable::Binary);
    }
    Ok(String::from_utf8_lossy(&data).into_owned())
}

/// A file's text as the code view shows it: its lines (\r\n and \r read as \n), and what it's named for its colours.
#[derive(Clone, Debug)]
pub struct Doc {
    pub path: String,
    pub text: Arc<str>,
    /// Each line's bytes in text, its newline left out.
    lines: Vec<Range<usize>>,
}

impl Doc {
    pub fn new(path: impl Into<String>, text: &str) -> Self {
        let text: Arc<str> = if text.contains('\r') {
            text.replace("\r\n", "\n").replace('\r', "\n").into()
        } else {
            text.into()
        };
        let mut lines = Vec::new();
        let mut start = 0;
        for (at, _) in text.match_indices('\n') {
            lines.push(start..at);
            start = at + 1;
        }
        lines.push(start..text.len());
        Self { path: path.into(), text, lines }
    }

    /// How many lines (an empty file has one, empty).
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// Line i (0-based), its newline left out; "" past the end.
    pub fn line(&self, i: usize) -> &str {
        self.lines.get(i).map_or("", |r| &self.text[r.clone()])
    }

    /// Where line i starts in text.
    pub fn line_start(&self, i: usize) -> usize {
        self.lines.get(i).map_or(self.text.len(), |r| r.start)
    }

    /// The line a byte of text is on.
    pub fn line_of(&self, at: usize) -> usize {
        self.lines.partition_point(|r| r.end < at).min(self.lines.len().saturating_sub(1))
    }

    /// What its colours are picked by (syntect's token: its extension, else its name: Makefile, Dockerfile).
    pub fn lang(&self) -> String {
        let p = Path::new(&self.path);
        p.extension()
            .or_else(|| p.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// Its colours, line by line: each line's coloured pieces (bytes within the line, rgb), the plain text left out.
    /// Slow on a big file: off the thread that draws (CodeView's IMAGE_POOL).
    pub fn colours(&self, dark: bool) -> Vec<Vec<(Range<usize>, [u8; 3])>> {
        let mut out = vec![Vec::new(); self.lines.len()];
        let lang = self.lang();
        // (a file syntect has no grammar for: plain, not bash's colours, side_panel::code's default)
        if lang.is_empty() || !crate::side_panel::code::knows(&lang) {
            return out;
        }
        for (start, end, rgb) in crate::side_panel::code::spans(&self.text, &lang, dark) {
            let mut at = start;
            while at < end {
                let line = self.line_of(at);
                let r = &self.lines[line];
                let until = end.min(r.end);
                if until > at {
                    out[line].push((at - r.start..until - r.start, rgb));
                }
                // (on past this line's newline)
                at = until.max(r.end + 1);
            }
        }
        out
    }
}

/// Find in a code view (FindInText): every match of what's typed, ignoring case, by line; the current one; how many.
#[derive(Clone, Debug, Default)]
pub struct Find {
    pub query: String,
    /// (line, the match's bytes within it), in order.
    pub matches: Vec<(usize, Range<usize>)>,
    pub current: Option<usize>,
    /// MATCH_LIMIT reached: there may be more.
    pub capped: bool,
}

impl Find {
    /// Every match of query in doc; the current one the first at or after the line near (what's at the top of the
    /// view), else the first.
    pub fn search(&mut self, doc: &Doc, query: &str, near: usize) {
        self.query = query.to_owned();
        self.matches.clear();
        self.current = None;
        self.capped = false;
        if query.is_empty() {
            return;
        }
        let Ok(re) = regex::RegexBuilder::new(&regex::escape(query)).case_insensitive(true).build() else { return };
        'lines: for i in 0..doc.line_count() {
            for m in re.find_iter(doc.line(i)) {
                if self.matches.len() >= MATCH_LIMIT {
                    self.capped = true;
                    break 'lines;
                }
                self.matches.push((i, m.range()));
            }
        }
        if !self.matches.is_empty() {
            self.current = Some(self.matches.iter().position(|(l, _)| *l >= near).unwrap_or(0));
        }
    }

    /// The next match (by 1) or the one before (by -1), round from the end to the start.
    pub fn step(&mut self, by: isize) {
        let n = self.matches.len() as isize;
        if n == 0 {
            return;
        }
        let at = self.current.map_or(if by < 0 { 0 } else { -1 }, |c| c as isize);
        self.current = Some((at + by).rem_euclid(n) as usize);
    }

    /// The current match's line.
    pub fn current_line(&self) -> Option<usize> {
        self.matches.get(self.current?).map(|(l, _)| *l)
    }

    /// The matches on line (their bytes, and whether each is the current one).
    pub fn on_line(&self, line: usize) -> impl Iterator<Item = (Range<usize>, bool)> + '_ {
        let from = self.matches.partition_point(|(l, _)| *l < line);
        self.matches[from..]
            .iter()
            .enumerate()
            .take_while(move |(_, (l, _))| *l == line)
            .map(move |(k, (_, r))| (r.clone(), self.current == Some(from + k)))
    }

    /// What's said beside the box: "3 of 12" ("3 of 5000+" capped), "No matches", or nothing before anything's typed.
    pub fn label(&self) -> String {
        if self.query.is_empty() {
            return String::new();
        }
        let Some(at) = self.current else { return say("find.no_matches", &[]) };
        let key = if self.capped { "code_view.match_of_more" } else { "code_view.match_of" };
        say(key, &[("at", (at + 1).into()), ("n", self.matches.len().into())])
    }
}

/// The code's text size kept between ZOOM_MIN and ZOOM_MAX, to two places (CodeView.set_zoom).
pub fn zoom_clamped(zoom: f64) -> f64 {
    (zoom.clamp(ZOOM_MIN, ZOOM_MAX) * 100.).round() / 100.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_files_lines_and_colours() {
        let doc = Doc::new("x.py", "def f():\r\n    return 1\n");
        assert_eq!(doc.line_count(), 3);
        assert_eq!(doc.line(1), "    return 1");
        assert_eq!(doc.line(2), "");
        assert_eq!(doc.line_of(doc.line_start(1) + 4), 1);
        let colours = doc.colours(false);
        assert_eq!(colours.len(), 3);
        // ("def" and "return" coloured, each within its own line)
        assert!(colours[0].iter().any(|(r, _)| &doc.line(0)[r.clone()] == "def"), "{colours:?}");
        assert!(colours[1].iter().any(|(r, _)| &doc.line(1)[r.clone()] == "return"), "{colours:?}");
        assert!(colours.iter().enumerate().all(|(i, l)| l.iter().all(|(r, _)| r.end <= doc.line(i).len())));
        // (a file with no grammar: plain)
        assert!(Doc::new("notes.zzz", "a b c").colours(false).iter().all(Vec::is_empty));
    }

    #[test]
    fn find_ignores_case_counts_and_steps_round() {
        let doc = Doc::new("a.txt", "Foo bar\nbar FOO foo\nnone\nfoo");
        let mut find = Find::default();
        find.search(&doc, "foo", 1);
        assert_eq!(find.matches.len(), 4);
        assert_eq!(find.current_line(), Some(1), "the first at or after the top of the view");
        assert_eq!(find.label(), "2 of 4");
        let on: Vec<_> = find.on_line(1).collect();
        assert_eq!(on, vec![(4..7, true), (8..11, false)]);
        find.step(1);
        find.step(1);
        find.step(1);
        assert_eq!(find.current, Some(0), "round from the end to the start");
        find.step(-1);
        assert_eq!(find.current, Some(3));
        find.search(&doc, "zzz", 0);
        assert_eq!(find.label(), "No matches");
        find.search(&doc, "", 0);
        assert_eq!(find.label(), "");
        let many = Doc::new("a.txt", &"x".repeat(MATCH_LIMIT + 10));
        find.search(&many, "x", 0);
        assert!(find.capped && find.matches.len() == MATCH_LIMIT);
        assert_eq!(find.label(), "1 of 5,000+");
    }

    #[test]
    fn what_is_read_here_and_what_isnt() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read(dir.path()), Err(Unreadable::Folder));
        let bin = dir.path().join("a.bin");
        std::fs::write(&bin, b"ab\0cd").unwrap();
        assert_eq!(read(&bin), Err(Unreadable::Binary));
        let text = dir.path().join("a.rs");
        std::fs::write(&text, b"fn main() {}\n\xff").unwrap();
        assert_eq!(read(&text).unwrap(), "fn main() {}\n\u{fffd}");
        assert!(matches!(read(&dir.path().join("gone")), Err(Unreadable::Failed(_))));
        assert_eq!(zoom_clamped(9.0), ZOOM_MAX);
        assert_eq!(zoom_clamped(1.234), 1.23);
    }
}
