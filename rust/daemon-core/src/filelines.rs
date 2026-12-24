//! A file of lines (a transcript, a day's telemetry) read through a line at a time: never held whole, as a chat's
//! can be hundreds of MB.

use std::{
    fs::File,
    io::{self, BufRead, BufReader, Seek, SeekFrom},
    path::Path,
};

pub(crate) struct FileLines {
    file: BufReader<File>,
    line: Vec<u8>,
    /// Where the whole lines given end: what to read on from the next time.
    pub done: u64,
}

impl FileLines {
    /// path's lines from an offset on (one a line starts at).
    pub fn open(path: &Path, from: u64) -> io::Result<Self> {
        let mut file = BufReader::with_capacity(1 << 16, File::open(path)?);
        file.seek(SeekFrom::Start(from))?;
        Ok(Self { file, line: Vec::new(), done: from })
    }

    /// The next line, with its line break: none at the end, or where it can't be read on. The last can be one still
    /// being written, with no line break.
    pub fn next(&mut self) -> Option<&[u8]> {
        if self.line.last().is_some_and(|c| *c != b'\n') {
            return None; // (the last was still being written: its rest isn't a line)
        }
        self.line.clear();
        let size = self.file.read_until(b'\n', &mut self.line).ok().filter(|n| *n > 0)?;
        if self.line.ends_with(b"\n") {
            self.done += size as u64;
        }
        Some(&self.line)
    }

    /// The next line that's whole, with its line break.
    pub fn next_whole(&mut self) -> Option<&[u8]> {
        self.next().filter(|line| line.ends_with(b"\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_read_on_from_its_last_whole_line() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.jsonl");
        std::fs::write(&path, "one\n\ntwo\nthr").unwrap();
        let mut lines = FileLines::open(&path, 0).unwrap();
        let mut said = vec![];
        while let Some(line) = lines.next() {
            said.push(line.to_vec());
            if line == b"thr" {
                std::fs::write(&path, "one\n\ntwo\nthree\n").unwrap();
            }
        }
        assert_eq!(said, [&b"one\n"[..], b"\n", b"two\n", b"thr"]);
        assert_eq!(lines.done, 9);
        let mut lines = FileLines::open(&path, lines.done).unwrap();
        assert_eq!(lines.next_whole(), Some(&b"three\n"[..]));
        assert_eq!(lines.next_whole(), None);
        assert_eq!(lines.done, 15);
        assert!(FileLines::open(&dir.path().join("none"), 0).is_err());
    }
}
