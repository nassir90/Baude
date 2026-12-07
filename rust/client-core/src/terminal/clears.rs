//! A terminal's clears of the screen done as iTerm2 does them (baudelib/clearrelay.py's Clears): Ctrl+L's and
//! clear's ESC[H ESC[2J (either way round) rewritten in what the program writes, before anything draws it. The rows
//! down to the lowest one written go into the scrollback with no blank screen of rows after them: the cursor sent to
//! that row, a newline for each of the screen's rows, then home and erase. Left as they are on the alternate screen
//! and while a scroll region is set. Where the cursor is, and the lowest row written, are followed well enough for
//! that: rows written, wrapped and moved to; erased, inserted and scrolled.

use std::sync::LazyLock;

use regex::bytes::{Captures, Regex};

/// An unended sequence longer than this isn't held.
const HOLD_MOST: usize = 4096;
/// What may be a clear's first half.
const HALVES: [&[u8]; 3] = [b"\x1b[H", b"\x1b[1;1H", b"\x1b[2J"];

static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?-u)(?P<clear>\x1b\[(?:1;1)?H\x1b\[2J|\x1b\[2J\x1b\[(?:1;1)?H)|\x1b\[(?P<p>[<=>?]?)(?P<n>[0-9;:]*)[ -/]*(?P<f>[@-~])|\x1b[\]P_^X][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b(?:[ -/]+[0-~]|[\x30-\x4f\x51-\x57\x59\x5a\x5c\x60-\x7e])",
    )
    .expect("the token pattern")
});
static UNENDED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?-u)^\x1b(?:\[[<=>?]?[0-9;:]*[ -/]*|[\]P_^X][^\x07\x1b]*|[ -/]*)$")
        .expect("the unended pattern")
});

fn is_line_end(b: u8) -> bool {
    matches!(b, b'\n' | b'\r' | 0x0b | 0x0c)
}

/// Columns a run of bytes takes: its bytes but controls and UTF-8's continuing ones.
fn width(text: &[u8]) -> usize {
    text.iter()
        .filter(|&&b| !(b < 0x20 || b == 0x7f || (0x80..0xc0).contains(&b)))
        .count()
}

#[derive(Clone, Debug)]
pub struct Clears {
    held: Vec<u8>,
    alt: bool,
    region: bool,
    saved: (i64, i64),
    primary: Option<(i64, i64, i64, bool)>,
    row: i64,
    col: i64,
    low: i64,
    /// Nothing's been put on row low.
    bare: bool,
    rows: i64,
    columns: i64,
}

impl Clears {
    pub fn new(rows: u16, columns: u16) -> Self {
        let mut clears = Self {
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
        clears.size(rows, columns);
        clears
    }

    pub fn size(&mut self, rows: u16, columns: u16) {
        self.rows = i64::from(if rows == 0 { 24 } else { rows });
        self.columns = i64::from(if columns == 0 { 80 } else { columns });
        self.moved(0);
    }

    /// Something is held (an unended sequence or a clear's first half): flush it if no more comes soon.
    pub fn holding(&self) -> bool {
        !self.held.is_empty()
    }

    /// data as the terminal is to get it (a sequence that may not have ended, or a clear's first half, held).
    pub fn take(&mut self, data: &[u8], hold: bool) -> Vec<u8> {
        let mut data = std::mem::take(&mut self.held)
            .into_iter()
            .chain(data.iter().copied())
            .collect::<Vec<u8>>();
        if !data.contains(&0x1b) {
            self.text(&data);
            return data;
        }
        let mut found: Vec<(usize, usize)> = TOKEN
            .find_iter(&data)
            .map(|m| (m.start(), m.end()))
            .collect();
        if hold {
            let mut cut = data.len();
            let i = data.iter().rposition(|&b| b == 0x1b).unwrap_or(0);
            if found.last().is_none_or(|&(_, end)| end <= i)
                && data.len() - i < HOLD_MOST
                && UNENDED.is_match(&data[i..])
            {
                cut = i;
            }
            if let Some(&(start, end)) = found.last()
                && end == cut
                && HALVES.contains(&&data[start..end])
            {
                cut = start;
                found.pop();
            }
            self.held = data.split_off(cut);
        }
        let mut out = Vec::with_capacity(data.len() + 16);
        let mut at = 0;
        for (start, end) in found {
            if start > at {
                self.text(&data[at..start]);
                out.extend_from_slice(&data[at..start]);
            }
            let caps = TOKEN
                .captures(&data[start..end])
                .expect("a token matches again");
            out.extend(self.sequence(&caps));
            at = end;
        }
        if at < data.len() {
            self.text(&data[at..]);
            out.extend_from_slice(&data[at..]);
        }
        out
    }

    /// What's held, as it is (no more came).
    pub fn flush(&mut self) -> Vec<u8> {
        if self.held.is_empty() {
            Vec::new()
        } else {
            self.take(b"", false)
        }
    }

    fn moved(&mut self, below: i64) {
        self.row = self.row.max(0).min(self.rows - 1);
        self.col = self.col.max(0);
        let low = (self.low + below).max(self.row).min(self.rows - 1);
        self.bare = (self.bare || low > self.low) && below == 0;
        self.low = low;
    }

    fn wraps(&self, col: i64) -> i64 {
        ((col - 1).div_euclid(self.columns)).max(0)
    }

    fn text(&mut self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        let Some(last) = data.iter().rposition(|&b| is_line_end(b)) else {
            let shown = width(data) as i64;
            let col = self.col + shown;
            self.row += self.wraps(col) - self.wraps(self.col);
            self.col = col;
            self.moved(0);
            self.bare = self.bare && !(shown > 0 && self.row == self.low);
            return;
        };
        let first = data
            .iter()
            .position(|&b| is_line_end(b))
            .expect("a line end");
        let col = self.col + width(&data[..first]) as i64;
        let mut down = self.wraps(col) - self.wraps(self.col)
            + data
                .iter()
                .filter(|&&b| matches!(b, b'\n' | 0x0b | 0x0c))
                .count() as i64;
        if (last - first) as i64 > self.columns {
            // (each run of text longer than a row between line ends wraps)
            let (mut bytes, mut shown) = (0i64, 0i64);
            for &b in data[first..last].iter().chain(std::iter::once(&b'\n')) {
                if is_line_end(b) {
                    if bytes > self.columns {
                        down += self.wraps(shown);
                    }
                    (bytes, shown) = (0, 0);
                } else {
                    bytes += 1;
                    shown += i64::from(width(&[b]) == 1);
                }
            }
        }
        self.row += down;
        self.col = width(&data[last + 1..]) as i64;
        self.row += self.wraps(self.col);
        self.moved(0);
        self.bare = self.bare && !(self.row == self.low && (self.col != 0 || data[last] == b'\r'));
    }

    fn sequence(&mut self, m: &Captures) -> Vec<u8> {
        let said = m.get(0).expect("whole").as_bytes().to_vec();
        if m.name("clear").is_some() {
            if self.alt || self.region {
                self.row = 0;
                self.col = 0;
                self.low = 0;
                return said;
            }
            let last = self.low - i64::from(self.bare);
            self.row = 0;
            self.col = 0;
            self.low = 0;
            self.bare = true;
            let mut out = Vec::new();
            if last >= 0 {
                out.extend(format!("\x1b[{};1H", last + 1).into_bytes());
                out.extend(std::iter::repeat_n(b'\n', self.rows as usize));
            }
            out.extend_from_slice(b"\x1b[H\x1b[J");
            return out;
        }
        let Some(f) = m.name("f").map(|f| f.as_bytes()[0]) else {
            match said.as_slice() {
                b"\x1bc" => {
                    let held = std::mem::take(&mut self.held);
                    *self = Self::new(self.rows as u16, self.columns as u16);
                    self.held = held;
                }
                b"\x1b7" => self.saved = (self.row, self.col),
                b"\x1b8" => (self.row, self.col) = self.saved,
                b"\x1bD" | b"\x1bE" => {
                    self.row += 1;
                    if said == b"\x1bE" {
                        self.col = 0;
                    }
                }
                b"\x1bM" => {
                    if self.row == 0 {
                        self.moved(1);
                        return said;
                    }
                    self.row -= 1;
                }
                _ => {}
            }
            self.moved(0);
            return said;
        };
        if f == b'm' {
            return said;
        }
        let p = m.name("p").map_or(&b""[..], |p| p.as_bytes());
        let n = m.name("n").map_or(&b""[..], |n| n.as_bytes());
        if p == b"?"
            && (f == b'h' || f == b'l')
            && n.split(|&b| b == b';')
                .any(|x| matches!(x, b"47" | b"1047" | b"1049"))
        {
            if f == b'h' && !self.alt {
                self.alt = true;
                self.primary = Some((self.row, self.col, self.low, self.bare));
            } else if f == b'l' && self.alt {
                self.alt = false;
                if let Some((row, col, low, bare)) = self.primary {
                    (self.row, self.col, self.low, self.bare) = (row, col, low, bare);
                }
            }
            return said;
        }
        if !p.is_empty() {
            return said;
        }
        let mut numbers = Vec::new();
        for x in n.split(|&b| b == b';' || b == b':') {
            if x.is_empty() {
                numbers.push(0i64);
            } else {
                match std::str::from_utf8(x).ok().and_then(|x| x.parse().ok()) {
                    Some(v) => numbers.push(v),
                    None => return said,
                }
            }
        }
        let a = numbers[0];
        let b = numbers.get(1).copied().unwrap_or(0);
        let one = if a == 0 { 1 } else { a };
        let mut below = 0;
        match f {
            b'H' | b'f' => (self.row, self.col) = (one - 1, (if b == 0 { 1 } else { b }) - 1),
            b'd' => self.row = one - 1,
            b'G' | b'`' => self.col = one - 1,
            b'A' => self.row -= one,
            b'B' | b'e' => self.row += one,
            b'E' => (self.row, self.col) = (self.row + one, 0),
            b'F' => (self.row, self.col) = (self.row - one, 0),
            b'C' | b'a' => self.col += one,
            b'D' => self.col -= one,
            b'J' if a == 0 || a == 2 => (self.low, self.bare) = (self.row, false),
            b'L' if self.low >= self.row => below = one,
            b'M' if self.low >= self.row => below = -one.min(self.low - self.row),
            b'S' => below = -one.min(self.low),
            b'T' => below = one,
            b'r' => {
                self.region = !(a <= 1 && (b == 0 || b >= self.rows));
                (self.row, self.col) = (0, 0);
            }
            b's' if n.is_empty() => self.saved = (self.row, self.col),
            b'u' if n.is_empty() => (self.row, self.col) = self.saved,
            _ => {}
        }
        self.moved(below);
        said
    }
}

#[cfg(test)]
mod tests {
    use super::Clears;

    fn run(clears: &mut Clears, data: &[u8]) -> Vec<u8> {
        let mut out = clears.take(data, true);
        out.extend(clears.flush());
        out
    }

    #[test]
    fn a_clear_scrolls_only_the_written_rows() {
        let mut c = Clears::new(24, 80);
        let out = run(&mut c, b"$ ls\r\na b\r\n$ \x1b[H\x1b[2J");
        // (three rows written: the cursor to the third, 24 newlines, home and erase)
        let want = [
            b"$ ls\r\na b\r\n$ ".to_vec(),
            b"\x1b[3;1H".to_vec(),
            vec![b'\n'; 24],
            b"\x1b[H\x1b[J".to_vec(),
        ]
        .concat();
        assert_eq!(out, want);
        // (cleared again at once: only the prompt's row)
        let out = run(&mut c, b"$ \x1b[2J\x1b[H");
        assert_eq!(
            out,
            [
                b"$ ".to_vec(),
                b"\x1b[1;1H".to_vec(),
                vec![b'\n'; 24],
                b"\x1b[H\x1b[J".to_vec()
            ]
            .concat()
        );
    }

    #[test]
    fn a_clear_on_the_alternate_screen_is_left() {
        let mut c = Clears::new(24, 80);
        let out = run(&mut c, b"\x1b[?1049hhello\x1b[H\x1b[2J");
        assert_eq!(out, b"\x1b[?1049hhello\x1b[H\x1b[2J");
    }

    #[test]
    fn a_split_clear_is_held_for_its_second_half() {
        let mut c = Clears::new(24, 80);
        let first = c.take(b"x\x1b[H", true);
        assert_eq!(first, b"x");
        assert!(c.holding());
        let second = c.take(b"\x1b[2J", true);
        assert!(second.starts_with(b"\x1b[1;1H"));
        let mut c = Clears::new(24, 80);
        let _ = c.take(b"x\x1b[", true);
        assert_eq!(c.flush(), b"\x1b[");
    }

    #[test]
    fn nothing_written_clears_without_newlines() {
        let mut c = Clears::new(24, 80);
        assert_eq!(run(&mut c, b"\x1b[H\x1b[2J"), b"\x1b[H\x1b[J");
    }
}
