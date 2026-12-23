//! A terminal's clears of the screen done as iTerm2 does them, for the terminals the daemon runs and those the apps run
//! themselves: Ctrl+L's and clear's `ESC[H ESC[2J` (either way round, the home as `ESC[1;1H` too) rewritten in what the
//! program writes, before anything draws it. The rows down to the lowest one written go into the scrollback with no
//! blank screen of rows after them: the cursor sent to that row, a newline for each of the screen's rows, then home and
//! erase. Left as they are on the alternate screen and while a scroll region is set. Where the cursor is, and the lowest
//! row written, are followed well enough for that: rows written, wrapped and moved to; erased, inserted and scrolled.

use std::time::Duration;

/// How long an incomplete escape sequence or the first half of a clear is held waiting for the rest.
pub const HOLD: Duration = Duration::from_millis(50);

/// Maximum length of an unended escape sequence to hold across reads.
const HOLD_MOST: usize = 4096;

/// No screen has as many rows or columns: a larger number moves as far.
const MOST: isize = 1 << 20;

/// Tracks terminal cursor position and rewrites full-screen clears into scroll-populated-only clears.
#[derive(Debug)]
pub struct Clears {
    held: Vec<u8>,
    alt: bool,
    region: bool,
    saved: (isize, isize),
    primary: Option<(isize, isize, isize, bool)>,
    row: isize,
    col: isize,
    low: isize,
    bare: bool,
    rows: isize,
    columns: isize,
}

impl Clears {
    /// A terminal of this size, nothing written on it yet.
    pub fn new(rows: usize, columns: usize) -> Self {
        let mut s = Self {
            held: Vec::new(),
            alt: false,
            region: false,
            saved: (0, 0),
            primary: None,
            row: 0,
            col: 0,
            low: 0,
            bare: true,
            rows: 24,
            columns: 80,
        };
        s.size(rows, columns);
        s
    }

    /// Something is held (an unended sequence or a clear's first half): flush it if no more comes within HOLD.
    pub fn has_held(&self) -> bool {
        !self.held.is_empty()
    }

    /// The screen's size (0: not known, taken as 24 rows of 80).
    pub fn size(&mut self, rows: usize, columns: usize) {
        self.rows = if rows == 0 { 24 } else { rows as isize };
        self.columns = if columns == 0 { 80 } else { columns as isize };
        self.moved(0);
    }

    fn reset(&mut self) {
        let (rows, columns, held) = (self.rows, self.columns, std::mem::take(&mut self.held));
        *self = Self::new(rows as usize, columns as usize);
        self.held = held;
    }

    /// Process incoming PTY output bytes, optionally holding a trailing incomplete escape sequence
    /// or the first half of a clear sequence (`ESC[H`, `ESC[1;1H`, `ESC[2J`).
    pub fn take(&mut self, input: &[u8], hold: bool) -> Vec<u8> {
        let data: Vec<u8> = if self.held.is_empty() {
            input.to_vec()
        } else {
            let mut combined = std::mem::take(&mut self.held);
            combined.extend_from_slice(input);
            combined
        };

        if !data.contains(&0x1b) {
            self.text(&data);
            return data;
        }

        let mut tokens = scan_tokens(&data);
        let mut cut = data.len();
        if hold {
            if let Some(last_esc) = data.iter().rposition(|&b| b == 0x1b) {
                let trailing_after_tokens = tokens.last().is_none_or(|t| t.end <= last_esc);
                if trailing_after_tokens
                    && data.len() - last_esc < HOLD_MOST
                    && is_unended_escape(&data[last_esc..])
                {
                    cut = last_esc;
                }
            }
            if let Some(last_tok) = tokens.last()
                && last_tok.end == cut
                && is_clear_half(&data[last_tok.start..last_tok.end])
            {
                cut = last_tok.start;
                tokens.pop();
            }
            if cut < data.len() {
                self.held.extend_from_slice(&data[cut..]);
            }
        }

        let slice = &data[..cut];
        let mut out = Vec::with_capacity(slice.len());
        let mut at = 0;
        for tok in tokens {
            if tok.start > at {
                self.text(&slice[at..tok.start]);
                out.extend_from_slice(&slice[at..tok.start]);
            }
            self.apply_sequence(&slice[tok.start..tok.end], tok.kind, &mut out);
            at = tok.end;
        }
        if at < slice.len() {
            self.text(&slice[at..]);
            out.extend_from_slice(&slice[at..]);
        }
        out
    }

    /// Flush any held trailing sequence bytes unchanged.
    pub fn flush(&mut self) -> Vec<u8> {
        if self.held.is_empty() {
            Vec::new()
        } else {
            self.take(&[], false)
        }
    }

    fn moved(&mut self, below: isize) {
        self.row = self.row.clamp(0, self.rows - 1);
        self.col = self.col.max(0);
        let low = (self.low + below).max(self.row).min(self.rows - 1);
        self.bare = (self.bare || low > self.low) && below == 0;
        self.low = low;
    }

    fn wraps(&self, col: isize) -> isize {
        if col <= 0 {
            0
        } else {
            (col - 1) / self.columns
        }
    }

    fn text(&mut self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        let last = data.iter().rposition(|&b| is_line_end(b));
        let Some(last) = last else {
            let shown = display_width(data);
            let col = self.col + shown;
            self.row += self.wraps(col) - self.wraps(self.col);
            self.col = col;
            self.moved(0);
            self.bare = self.bare && !(shown > 0 && self.row == self.low);
            return;
        };

        let first = data.iter().position(|&b| is_line_end(b)).unwrap();
        let col = self.col + display_width(&data[..first]);
        let mut down = self.wraps(col) - self.wraps(self.col);
        for &b in data {
            if matches!(b, b'\n' | 0x0b | 0x0c) {
                down += 1;
            }
        }
        if last - first > self.columns as usize {
            let mut seg_start = first;
            for (offset, &b) in data[first..last].iter().enumerate() {
                if is_line_end(b) {
                    let seg = &data[seg_start..first + offset];
                    if seg.len() > self.columns as usize {
                        down += self.wraps(display_width(seg));
                    }
                    seg_start = first + offset + 1;
                }
            }
            let seg = &data[seg_start..last];
            if seg.len() > self.columns as usize {
                down += self.wraps(display_width(seg));
            }
        }
        self.row += down;
        self.col = display_width(&data[last + 1..]);
        self.row += self.wraps(self.col);
        self.moved(0);
        self.bare = self.bare && !(self.row == self.low && (self.col > 0 || data[last] == b'\r'));
    }

    fn apply_sequence(&mut self, said: &[u8], kind: TokenKind, out: &mut Vec<u8>) {
        match kind {
            TokenKind::Clear => {
                if self.alt || self.region {
                    self.row = 0;
                    self.col = 0;
                    self.low = 0;
                    out.extend_from_slice(said);
                    return;
                }
                let last = self.low - isize::from(self.bare);
                self.row = 0;
                self.col = 0;
                self.low = 0;
                self.bare = true;
                if last >= 0 {
                    out.extend_from_slice(format!("\x1b[{};1H", last + 1).as_bytes());
                    out.resize(out.len() + self.rows as usize, b'\n');
                }
                out.extend_from_slice(b"\x1b[H\x1b[J");
            }
            TokenKind::Csi {
                prefix,
                params_start,
                params_end,
                final_byte,
            } => {
                if final_byte == b'm' {
                    out.extend_from_slice(said);
                    return;
                }
                let params = &said[params_start..params_end];
                if prefix == Some(b'?') && matches!(final_byte, b'h' | b'l') {
                    let has_alt = params
                        .split(|&b| b == b';')
                        .any(|p| matches!(p, b"47" | b"1047" | b"1049"));
                    if has_alt {
                        if final_byte == b'h' && !self.alt {
                            self.alt = true;
                            self.primary = Some((self.row, self.col, self.low, self.bare));
                        } else if final_byte == b'l' && self.alt {
                            self.alt = false;
                            if let Some((r, c, l, b)) = self.primary.take() {
                                self.row = r;
                                self.col = c;
                                self.low = l;
                                self.bare = b;
                            }
                        }
                        out.extend_from_slice(said);
                        return;
                    }
                }
                if prefix.is_some() {
                    out.extend_from_slice(said);
                    return;
                }
                let Some((a, b)) = parse_csi_params(params) else {
                    out.extend_from_slice(said);
                    return;
                };
                let one = if a == 0 { 1 } else { a };
                let mut below = 0isize;
                match final_byte {
                    b'H' | b'f' => {
                        self.row = one - 1;
                        self.col = (if b == 0 { 1 } else { b }) - 1;
                    }
                    b'd' => self.row = one - 1,
                    b'G' | b'`' => self.col = one - 1,
                    b'A' => self.row -= one,
                    b'B' | b'e' => self.row += one,
                    b'E' => {
                        self.row += one;
                        self.col = 0;
                    }
                    b'F' => {
                        self.row -= one;
                        self.col = 0;
                    }
                    b'C' | b'a' => self.col += one,
                    b'D' => self.col -= one,
                    b'J' if a == 0 || a == 2 => {
                        self.low = self.row;
                        self.bare = false;
                    }
                    b'L' if self.low >= self.row => below = one,
                    b'M' if self.low >= self.row => below = -one.min(self.low - self.row),
                    b'S' => below = -one.min(self.low),
                    b'T' => below = one,
                    b'r' => {
                        self.region = !(a <= 1 && (b == 0 || b >= self.rows));
                        self.row = 0;
                        self.col = 0;
                    }
                    b's' if params.is_empty() => self.saved = (self.row, self.col),
                    b'u' if params.is_empty() => {
                        self.row = self.saved.0;
                        self.col = self.saved.1;
                    }
                    _ => {}
                }
                self.moved(below);
                out.extend_from_slice(said);
            }
            TokenKind::Other => {
                match said {
                    b"\x1bc" => self.reset(),
                    b"\x1b7" => self.saved = (self.row, self.col),
                    b"\x1b8" => {
                        self.row = self.saved.0;
                        self.col = self.saved.1;
                    }
                    b"\x1bD" => self.row += 1,
                    b"\x1bE" => {
                        self.row += 1;
                        self.col = 0;
                    }
                    b"\x1bM" => {
                        if self.row == 0 {
                            self.moved(1);
                            out.extend_from_slice(said);
                            return;
                        }
                        self.row -= 1;
                    }
                    _ => {}
                }
                self.moved(0);
                out.extend_from_slice(said);
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum TokenKind {
    Clear,
    Csi {
        prefix: Option<u8>,
        params_start: usize,
        params_end: usize,
        final_byte: u8,
    },
    Other,
}

#[derive(Debug, Clone, Copy)]
struct Token {
    start: usize,
    end: usize,
    kind: TokenKind,
}

fn is_line_end(b: u8) -> bool {
    matches!(b, b'\n' | b'\r' | 0x0b | 0x0c)
}

fn display_width(text: &[u8]) -> isize {
    text.iter()
        .filter(|&&b| !(b < 0x20 || b == 0x7f || (0x80..0xc0).contains(&b)))
        .count() as isize
}

fn is_clear_half(seq: &[u8]) -> bool {
    matches!(seq, b"\x1b[H" | b"\x1b[1;1H" | b"\x1b[2J")
}

fn match_clear_at(data: &[u8]) -> Option<usize> {
    for pat in [
        b"\x1b[H\x1b[2J".as_slice(),
        b"\x1b[1;1H\x1b[2J",
        b"\x1b[2J\x1b[H",
        b"\x1b[2J\x1b[1;1H",
    ] {
        if data.starts_with(pat) {
            return Some(pat.len());
        }
    }
    None
}

fn scan_tokens(data: &[u8]) -> Vec<Token> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < data.len() {
        if data[i] != 0x1b {
            i += 1;
            continue;
        }
        if let Some(len) = match_clear_at(&data[i..]) {
            out.push(Token {
                start: i,
                end: i + len,
                kind: TokenKind::Clear,
            });
            i += len;
            continue;
        }
        let Some(&next) = data.get(i + 1) else {
            break;
        };
        if next == b'[' {
            let mut j = i + 2;
            let prefix = data.get(j).copied().filter(|b| b"<=>?".contains(b));
            if prefix.is_some() {
                j += 1;
            }
            let params_start = j - i;
            while j < data.len() && (data[j].is_ascii_digit() || matches!(data[j], b';' | b':')) {
                j += 1;
            }
            let params_end = j - i;
            while j < data.len() && (0x20..=0x2f).contains(&data[j]) {
                j += 1;
            }
            if let Some(&final_byte) = data.get(j).filter(|&&b| (0x40..=0x7e).contains(&b)) {
                out.push(Token {
                    start: i,
                    end: j + 1,
                    kind: TokenKind::Csi {
                        prefix,
                        params_start,
                        params_end,
                        final_byte,
                    },
                });
                i = j + 1;
                continue;
            }
            i += 1;
            continue;
        }
        if matches!(next, b']' | b'P' | b'_' | b'^' | b'X') {
            let mut j = i + 2;
            while j < data.len() && data[j] != 0x07 && data[j] != 0x1b {
                j += 1;
            }
            if data.get(j) == Some(&0x07) {
                out.push(Token {
                    start: i,
                    end: j + 1,
                    kind: TokenKind::Other,
                });
                i = j + 1;
                continue;
            }
            if data.get(j) == Some(&0x1b) && data.get(j + 1) == Some(&b'\\') {
                out.push(Token {
                    start: i,
                    end: j + 2,
                    kind: TokenKind::Other,
                });
                i = j + 2;
                continue;
            }
            i += 1;
            continue;
        }
        // Single-character or intermediate-prefixed ESC sequence: ESC [ -/]* [0-~]
        let mut j = i + 1;
        while j < data.len() && (0x20..=0x2f).contains(&data[j]) {
            j += 1;
        }
        if data.get(j).is_some_and(|&b| (0x30..=0x7e).contains(&b)) {
            out.push(Token {
                start: i,
                end: j + 1,
                kind: TokenKind::Other,
            });
            i = j + 1;
            continue;
        }
        i += 1;
    }
    out
}

fn is_unended_escape(tail: &[u8]) -> bool {
    if tail.first() != Some(&0x1b) {
        return false;
    }
    if tail.len() == 1 {
        return true;
    }
    match tail[1] {
        b'[' => {
            let mut j = 2;
            if tail.get(j).is_some_and(|b| b"<=>?".contains(b)) {
                j += 1;
            }
            while j < tail.len() && (tail[j].is_ascii_digit() || matches!(tail[j], b';' | b':')) {
                j += 1;
            }
            while j < tail.len() && (0x20..=0x2f).contains(&tail[j]) {
                j += 1;
            }
            j == tail.len()
        }
        b']' | b'P' | b'_' | b'^' | b'X' => tail[2..].iter().all(|&b| b != 0x07 && b != 0x1b),
        _ => tail[1..].iter().all(|&b| (0x20..=0x2f).contains(&b)),
    }
}

/// A sequence's first two numbers, each at most MOST (a program may send any).
fn parse_csi_params(params: &[u8]) -> Option<(isize, isize)> {
    let mut vals = [0isize; 2];
    let mut idx = 0usize;
    let mut cur = 0isize;
    for &b in params {
        if b == b';' || b == b':' {
            if idx < 2 {
                vals[idx] = cur;
            }
            idx += 1;
            cur = 0;
        } else if b.is_ascii_digit() {
            cur = (cur * 10 + isize::from(b - b'0')).min(MOST);
        } else {
            return None;
        }
    }
    if idx < 2 {
        vals[idx] = cur;
    }
    Some((vals[0], vals[1]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_clear_scrolling_only_populated_rows() {
        let mut c = Clears::new(5, 80);
        assert_eq!(c.take(b"line1\r\nline2", true), b"line1\r\nline2");
        let cleared = c.take(b"\x1b[H\x1b[2J", true);
        assert_eq!(cleared, b"\x1b[2;1H\n\n\n\n\n\x1b[H\x1b[J");
    }

    #[test]
    fn holds_split_clear_across_reads() {
        let mut c = Clears::new(4, 80);
        c.take(b"hello", true);
        assert!(c.take(b"\x1b[H", true).is_empty());
        assert!(c.has_held());
        let out = c.take(b"\x1b[2J", true);
        assert_eq!(out, b"\x1b[1;1H\n\n\n\n\x1b[H\x1b[J");
        assert!(!c.has_held());
    }

    #[test]
    fn flushes_held_half_if_not_followed_by_clear() {
        let mut c = Clears::new(4, 80);
        assert!(c.take(b"\x1b[H", true).is_empty());
        assert_eq!(c.flush(), b"\x1b[H");
        assert!(!c.has_held());
    }

    #[test]
    fn leaves_alt_screen_and_scroll_region_clears_untouched() {
        let mut c = Clears::new(5, 80);
        c.take(b"hi", true);
        c.take(b"\x1b[?1049h", true);
        assert_eq!(c.take(b"\x1b[2J\x1b[H", true), b"\x1b[2J\x1b[H");
        c.take(b"\x1b[?1049l", true);
        // Back on primary screen: row 0 has "hi"
        assert_eq!(
            c.take(b"\x1b[H\x1b[2J", true),
            b"\x1b[1;1H\n\n\n\n\n\x1b[H\x1b[J"
        );
    }

    #[test]
    fn a_clear_scrolls_only_the_written_rows_either_way_round() {
        let mut c = Clears::new(24, 80);
        let newlines = "\n".repeat(24);
        let out = c.take(b"$ ls\r\na b\r\n$ \x1b[H\x1b[2J", true);
        assert_eq!(out, format!("$ ls\r\na b\r\n$ \x1b[3;1H{newlines}\x1b[H\x1b[J").into_bytes());
        // (cleared again at once: only the prompt's row)
        let mut out = c.take(b"$ \x1b[2J\x1b[H", true);
        out.extend(c.flush());
        assert_eq!(out, format!("$ \x1b[1;1H{newlines}\x1b[H\x1b[J").into_bytes());
    }

    #[test]
    fn nothing_written_clears_without_newlines() {
        let mut c = Clears::new(24, 80);
        assert_eq!(c.take(b"\x1b[H\x1b[2J", true), b"\x1b[H\x1b[J");
    }

    #[test]
    fn a_number_past_any_screen_moves_to_its_edge() {
        let mut c = Clears::new(4, 10);
        for f in "HfdGABEFCDLMST".chars() {
            for _ in 0..3 {
                let said = format!("\x1b[{0};{0}{f}", "9".repeat(40)).into_bytes();
                assert_eq!(c.take(&said, true), said);
            }
        }
        c.take(b"\x1b[999999999999999999999Bx", true);
        assert_eq!(c.take(b"\x1b[H\x1b[2J", true), b"\x1b[4;1H\n\n\n\n\x1b[H\x1b[J");
    }

    #[test]
    fn a_size_not_known_is_a_terminals_usual() {
        let mut c = Clears::new(0, 0);
        c.take(b"x", true);
        assert_eq!(c.take(b"\x1b[H\x1b[2J", true), format!("\x1b[1;1H{}\x1b[H\x1b[J", "\n".repeat(24)).into_bytes());
    }
}
