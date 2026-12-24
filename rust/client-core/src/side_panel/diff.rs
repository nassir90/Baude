//! A diff as it's read: git's patch text as its files, each one's hunks as rows with the line's number on both sides
//! and what the line is, and its code's colours (side_panel::code's), so a head only draws the rows in sight.

use std::ops::Range;

use super::code;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Same,
    Added,
    Removed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Change {
    #[default]
    Edited,
    Added,
    Removed,
    Renamed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct File {
    pub path: String,
    /// What it was called, if it was renamed or copied.
    pub was: Option<String>,
    pub change: Change,
    pub binary: bool,
    pub added: usize,
    pub removed: usize,
    /// Its rows, in Diff.rows.
    pub rows: Range<usize>,
    /// Its longest line: which of its rows, how many characters.
    pub widest: (usize, usize),
}

impl File {
    /// Its name, and the folder it's in ("" at the top).
    pub fn name(&self) -> (&str, &str) {
        name_and_folder(&self.path)
    }
}

/// A path's name, and the folder it's in ("" at the top).
pub fn name_and_folder(path: &str) -> (&str, &str) {
    path.rsplit_once('/').map_or((path, ""), |(folder, name)| (name, folder))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    /// Where a hunk starts: the code it's in (git's guess at the function), its first line and how many, before and
    /// after.
    Hunk { within: Range<usize>, old: (u32, u32), new: (u32, u32) },
    Line { kind: Kind, old: Option<u32>, new: Option<u32>, text: Range<usize> },
}

/// A line's coloured pieces: bytes within the line, rgb.
pub type Colours = Vec<(Range<usize>, [u8; 3])>;

#[derive(Debug, Default)]
pub struct Diff {
    text: String,
    pub files: Vec<File>,
    pub rows: Vec<Row>,
    /// Cut short by the host: it goes on past the last row.
    pub cut: bool,
}

/// As much of a line as is shown, in bytes: a minified file's one line is too much to draw.
const LONGEST: usize = 2000;

const TAB: &str = "    ";

impl Diff {
    pub fn new(text: String, cut: bool) -> Self {
        // (a tab has no width of its own as it's drawn: its spaces)
        let text = if text.contains('\t') { text.replace('\t', TAB) } else { text };
        let mut files: Vec<File> = Vec::new();
        let mut rows = Vec::new();
        // (the lines still to come of the hunk being read, before and after: a line that looks like a header within
        // them is code)
        let (mut left, mut at) = ((0u32, 0u32), (0, 0));
        let mut start = 0;
        for whole in text.split_inclusive('\n') {
            let line = whole.strip_suffix('\n').unwrap_or(whole);
            let line = line.strip_suffix('\r').unwrap_or(line);
            let span = start..start + line.len();
            start += whole.len();
            // (nothing git writes within a hunk: it ended early)
            if !matches!(line.as_bytes().first(), None | Some(b'+' | b'-' | b' ' | b'\\')) {
                left = (0, 0);
            }
            if left != (0, 0) {
                let kind = match line.as_bytes().first() {
                    Some(b'+') => Kind::Added,
                    Some(b'-') => Kind::Removed,
                    // (no newline at the end of the file)
                    Some(b'\\') => continue,
                    _ => Kind::Same,
                };
                let (old, new) = (kind != Kind::Added, kind != Kind::Removed);
                let shown = &line[..line.floor_char_boundary(LONGEST)];
                rows.push(Row::Line {
                    kind,
                    old: old.then_some(at.0),
                    new: new.then_some(at.1),
                    text: (span.start + 1).min(span.end)..span.start + shown.len(),
                });
                at = (at.0 + u32::from(old), at.1 + u32::from(new));
                left = (left.0.saturating_sub(u32::from(old)), left.1.saturating_sub(u32::from(new)));
                if let Some(f) = files.last_mut() {
                    let long = shown.chars().count().saturating_sub(1);
                    if long > f.widest.1 {
                        f.widest = (rows.len() - 1 - f.rows.start, long);
                    }
                    f.added += usize::from(kind == Kind::Added);
                    f.removed += usize::from(kind == Kind::Removed);
                    f.rows.end = rows.len();
                }
                continue;
            }
            if let Some(paths) = line.strip_prefix("diff --git ") {
                files.push(File { path: header_path(paths), rows: rows.len()..rows.len(), ..Default::default() });
                continue;
            }
            let Some(file) = files.last_mut() else { continue };
            if let Some((old, new, within)) = hunk(line) {
                (left, at) = ((old.1, new.1), (old.0, new.0));
                let from = span.end - within;
                rows.push(Row::Hunk { within: from..span.end, old, new });
                file.rows.end = rows.len();
            } else if let Some(p) = line.strip_prefix("rename from ").or_else(|| line.strip_prefix("copy from ")) {
                file.was = Some(unquoted(p));
                file.change = Change::Renamed;
            } else if let Some(p) = line.strip_prefix("rename to ").or_else(|| line.strip_prefix("copy to ")) {
                file.path = unquoted(p);
            } else if line.starts_with("new file mode") {
                file.change = Change::Added;
            } else if line.starts_with("deleted file mode") {
                file.change = Change::Removed;
            } else if line.starts_with("Binary files ") || line == "GIT binary patch" {
                file.binary = true;
            } else if let Some(p) = line.strip_prefix("+++ ").or_else(|| line.strip_prefix("--- ")) {
                // (sure of its path where the header's two run together)
                // (git ends one with a space in it with a tab)
                let p = unquoted(p.strip_suffix(TAB).unwrap_or(p));
                if let Some(p) = p.strip_prefix("b/").or_else(|| p.strip_prefix("a/")) {
                    file.path = p.to_owned();
                }
            }
        }
        Self { text, files, rows, cut }
    }

    pub fn text(&self, span: &Range<usize>) -> &str {
        &self.text[span.clone()]
    }

    /// Whether a line goes on past what's shown of it.
    pub fn goes_on(&self, span: &Range<usize>) -> bool {
        !matches!(self.text.as_bytes().get(span.end), None | Some(b'\n' | b'\r'))
    }

    /// A file's rows' colours, each row's by its place among them: its code before and after coloured each as it was.
    /// Slow on a big file: off the thread that draws.
    pub fn colours(&self, file: usize, dark: bool) -> Vec<Colours> {
        let Some(f) = self.files.get(file) else { return Vec::new() };
        let rows = &self.rows[f.rows.clone()];
        let mut out = vec![Colours::new(); rows.len()];
        let name = f.name().0;
        let lang = name.rsplit_once('.').map_or(name, |(_, ext)| ext);
        if !code::knows(lang) {
            return out;
        }
        for (side, but) in [(Kind::Removed, Kind::Added), (Kind::Added, Kind::Removed)] {
            let (mut text, mut lines) = (String::new(), Vec::new());
            for (n, row) in rows.iter().enumerate() {
                if let Row::Line { kind, text: span, .. } = row
                    && *kind != but
                {
                    lines.push((n, text.len(), *kind == side || side == Kind::Added));
                    text.push_str(self.text(span));
                    text.push('\n');
                }
            }
            for (from, to, rgb) in code::spans(&text, lang, dark) {
                // (a piece can run on over lines: a comment's)
                let first = lines.partition_point(|l| l.1 <= from).saturating_sub(1);
                for (i, &(n, start, wanted)) in lines.iter().enumerate().skip(first).take_while(|(_, l)| l.1 < to) {
                    let end = lines.get(i + 1).map_or(text.len(), |l| l.1) - 1;
                    let piece = from.max(start)..to.min(end);
                    if wanted && piece.start < piece.end {
                        out[n].push((piece.start - start..piece.end - start, rgb));
                    }
                }
            }
        }
        out
    }
}

/// "@@ -a,b +c,d @@ within": its first line and how many, before and after, and how long within is.
fn hunk(line: &str) -> Option<((u32, u32), (u32, u32), usize)> {
    let (ranges, within) = line.strip_prefix("@@ -")?.split_once(" @@")?;
    let (old, new) = ranges.split_once(" +")?;
    let range = |r: &str| {
        let (at, many) = r.split_once(',').unwrap_or((r, "1"));
        Some((at.parse().ok()?, many.parse().ok()?))
    };
    Some((range(old)?, range(new)?, within.trim_start().len()))
}

/// The path of a "diff --git a/x b/x" (its second), as well as can be told: its other lines say for sure.
fn header_path(paths: &str) -> String {
    if let Some((_, p)) = paths.rsplit_once(" \"b/") {
        return unquoted(&format!("\"{p}"));
    }
    // (the same twice, but for a rename's: which says so on a line of its own)
    let half = paths.get(paths.len() / 2 + 1..).and_then(|p| p.strip_prefix("b/"));
    half.or_else(|| paths.rsplit_once(" b/").map(|(_, p)| p)).unwrap_or(paths).to_owned()
}

/// A path as git quotes one with odd characters in it ("na\303\257ve.txt"), plain.
fn unquoted(path: &str) -> String {
    let Some(inside) = path.strip_prefix('"').and_then(|p| p.strip_suffix('"')) else { return path.to_owned() };
    let mut out = Vec::new();
    let mut bytes = inside.bytes().peekable();
    while let Some(b) = bytes.next() {
        if b != b'\\' {
            out.push(b);
            continue;
        }
        match bytes.next() {
            Some(d @ b'0'..=b'7') => {
                let mut n = u32::from(d - b'0');
                while let Some(d @ b'0'..=b'7') = bytes.peek().copied().filter(|_| n < 64) {
                    n = n * 8 + u32::from(d - b'0');
                    bytes.next();
                }
                out.push(n as u8);
            }
            Some(b't') => out.push(b'\t'),
            Some(b'n') => out.push(b'\n'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATCH: &str = "diff --git a/src/a.py b/src/a.py\nindex 1..2 100644\n--- a/src/a.py\n+++ b/src/a.py\n@@ -3,3 +3,4 @@ def f():\n     x = 1\n--- not a header\n+    y = \"two\"\n+    z = 3\n     return x\n@@ -20 +21 @@\n-old\n+new\n\\ No newline at end of file\ndiff --git a/old name.rs b/new name.rs\nsimilarity index 100%\nrename from old name.rs\nrename to new name.rs\ndiff --git a/p.png b/p.png\nnew file mode 100644\nindex 0..1\nBinary files /dev/null and b/p.png differ\ndiff --git \"a/na\\303\\257ve.txt\" \"b/na\\303\\257ve.txt\"\ndeleted file mode 100644\n--- \"a/na\\303\\257ve.txt\"\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n";

    #[test]
    fn a_patch_is_read() {
        let d = Diff::new(PATCH.into(), false);
        let files: Vec<_> = d.files.iter().map(|f| (f.path.as_str(), f.change, f.binary, f.added, f.removed)).collect();
        assert_eq!(
            files,
            [
                ("src/a.py", Change::Edited, false, 3, 2),
                ("new name.rs", Change::Renamed, false, 0, 0),
                ("p.png", Change::Added, true, 0, 0),
                ("naïve.txt", Change::Removed, false, 0, 1),
            ]
        );
        assert_eq!(d.files[0].name(), ("a.py", "src"));
        assert_eq!(d.files[1].was.as_deref(), Some("old name.rs"));
        let Row::Hunk { within, old, new } = &d.rows[0] else { panic!() };
        assert_eq!((d.text(within), *old, *new), ("def f():", (3, 3), (3, 4)));
        // (each side counts its own lines; one that looks like a header is code)
        let lines: Vec<_> = d.rows[1..6]
            .iter()
            .map(|r| match r {
                Row::Line { old, new, text, .. } => (*old, *new, d.text(text)),
                Row::Hunk { .. } => panic!(),
            })
            .collect();
        assert_eq!(lines[1], (Some(4), None, "-- not a header"));
        assert_eq!(lines[3], (None, Some(5), "    z = 3"));
        assert_eq!(lines[4], (Some(5), Some(6), "    return x"));
        assert_eq!(d.files[0].widest, (2, 15), "-- not a header");
        assert_eq!(d.files[3].rows, 9..11);
    }

    #[test]
    fn odd_lines_are_read() {
        let long = "é".repeat(3000);
        let d = Diff::new(format!("diff --git a/a b.go b/a b.go\n--- a/a b.go\t\n+++ b/a b.go\t\n@@ -1,2 +1,3 @@\n-\tone\r\n+\ttwo\r\n+{long}\n\n"), false);
        let said: Vec<_> = d.rows[1..].iter().map(|r| if let Row::Line { text, .. } = r { text } else { panic!() }).collect();
        assert_eq!((d.text(said[0]), d.text(said[1]), d.text(said[3])), ("    one", "    two", ""));
        assert_eq!(d.text(said[2]).chars().count(), 999, "as much as is shown, no letter split");
        assert_eq!(said.iter().map(|t| d.goes_on(t)).collect::<Vec<_>>(), [false, false, true, false]);
        assert_eq!((d.files[0].path.as_str(), d.files[0].widest), ("a b.go", (3, 999)));
        // (a hunk that ends before it said it would: the next file's still read)
        let d = Diff::new("diff --git a/a b/a\n@@ -1,9 +1,9 @@\n-x\ndiff --git a/b b/b\n@@ -1 +1 @@\n-y\n+z\n".into(), false);
        assert_eq!(d.files.iter().map(|f| (f.path.as_str(), f.added, f.removed)).collect::<Vec<_>>(), [("a", 0, 1), ("b", 1, 1)]);
    }

    #[test]
    fn a_files_code_has_colours() {
        let d = Diff::new(PATCH.into(), false);
        let colours = d.colours(0, false);
        assert_eq!(colours.len(), d.files[0].rows.len());
        let Row::Line { text, .. } = &d.rows[3] else { panic!() };
        let at = d.text(text).find("two").unwrap();
        assert!(colours[3].iter().any(|(r, _)| r.contains(&at)), "a string's");
        // (each row's within it, in order, none twice)
        for (c, row) in colours.iter().zip(&d.rows) {
            let Row::Line { text, .. } = row else { continue };
            assert!(c.windows(2).all(|w| w[0].0.end <= w[1].0.start) && c.iter().all(|(r, _)| r.end <= text.len()));
        }
    }
}
