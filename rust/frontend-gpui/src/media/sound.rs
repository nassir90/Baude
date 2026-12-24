//! A sound file played (rodio: MP3, M4A, AAC, WAV, FLAC, Ogg Vorbis, on every system), and its shape drawn before it is.

use std::{
    cell::RefCell,
    fs::File,
    io::BufReader,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    time::Duration,
};

use rodio::{Decoder, OutputStream, Sink, Source};

use super::{PEAKS, play::Plays};

type Read = Decoder<BufReader<File>>;

/// The file read as a sound. Slow for a long one: call it off the window's thread.
pub fn open(path: &Path) -> Result<Read, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    let mut read = Decoder::builder().with_data(BufReader::new(file)).with_byte_len(size).with_seekable(true).with_coarse_seek(true);
    if let Some(ending) = path.extension().and_then(|e| e.to_str()) {
        read = read.with_hint(&ending.to_lowercase());
    }
    read.build().map_err(|e| e.to_string())
}

/// How long it is, and how loud (0 to 1) at PEAKS places through it.
pub fn shape(path: &Path) -> Result<(Duration, Vec<f32>), String> {
    /// (a moment's samples)
    const EACH: usize = 1024;
    let read = open(path)?;
    let told = read.total_duration();
    let (rate, channels) = (f64::from(read.sample_rate()), f64::from(read.channels()));
    let mut loud: Vec<f32> = Vec::new();
    let mut count = 0usize;
    for sample in read {
        if count.is_multiple_of(EACH) {
            loud.push(0.);
        }
        count += 1;
        if let Some(last) = loud.last_mut() {
            *last = last.max(sample.abs());
        }
    }
    let length = told.unwrap_or_else(|| Duration::from_secs_f64(count as f64 / channels / rate));
    let most = loud.iter().copied().fold(0f32, f32::max);
    if most <= 0. {
        return Ok((length, Vec::new()));
    }
    let peaks = (0..PEAKS).map(|i| {
        let (a, b) = (i * loud.len() / PEAKS, ((i + 1) * loud.len()).div_ceil(PEAKS));
        loud[a..b.max(a + 1).min(loud.len())].iter().copied().fold(0f32, f32::max) / most
    });
    Ok((length, peaks.collect()))
}

thread_local! {
    /// The speakers, open while anything's played through them.
    static OUT: RefCell<Weak<OutputStream>> = const { RefCell::new(Weak::new()) };
}

fn speakers() -> Result<Rc<OutputStream>, String> {
    OUT.with_borrow_mut(|out| {
        if let Some(open) = out.upgrade() {
            return Ok(open);
        }
        let mut sink = rodio::OutputStreamBuilder::open_default_stream().map_err(|e| e.to_string())?;
        sink.log_on_drop(false);
        let sink = Rc::new(sink);
        *out = Rc::downgrade(&sink);
        Ok(sink)
    })
}

/// A sound being played.
pub struct Sound {
    path: PathBuf,
    player: Sink,
    length: Duration,
    muted: bool,
    _out: Rc<OutputStream>,
}

impl Sound {
    /// read (open's) ready to be played, not yet playing.
    pub fn new(path: &Path, read: Read) -> Result<Self, String> {
        let out = speakers()?;
        let player = Sink::connect_new(out.mixer());
        player.pause();
        let length = read.total_duration().unwrap_or_default();
        player.append(read);
        let muted = super::silent();
        player.set_volume(if muted { 0. } else { 1. });
        Ok(Self { path: path.to_owned(), player, length, muted, _out: out })
    }
}

impl Plays for Sound {
    fn play(&mut self) {
        // (ended: played again from its start)
        if self.player.empty() && let Ok(read) = open(&self.path) {
            self.player.append(read);
        }
        self.player.play();
    }

    fn pause(&mut self) {
        self.player.pause();
    }

    fn at(&self) -> Duration {
        if self.player.empty() { self.length } else { self.player.get_pos() }
    }

    fn length(&self) -> Duration {
        self.length
    }

    fn seek(&mut self, to: Duration) {
        if self.player.empty() {
            let Ok(read) = open(&self.path) else { return };
            self.player.append(read);
        }
        if let Err(e) = self.player.try_seek(to) {
            eprintln!("{}: not moved to {to:?}: {e}", self.path.display());
        }
    }

    fn mute(&mut self, muted: bool) {
        self.muted = muted;
        self.player.set_volume(if muted || super::silent() { 0. } else { 1. });
    }

    fn muted(&self) -> bool {
        self.muted
    }

    fn ended(&self) -> bool {
        self.player.empty()
    }
}
