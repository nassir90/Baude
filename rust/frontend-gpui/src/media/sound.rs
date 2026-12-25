//! A sound file played (rodio: MP3, M4A, AAC, WAV, FLAC, Ogg Vorbis, on every system), and its shape drawn before it is.

use std::{
    fs::File,
    io::BufReader,
    path::Path,
    sync::{
        Arc, Mutex, PoisonError, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

use rodio::{Decoder, OutputStreamBuilder, Sink, Source, mixer::Mixer};

use super::{Media, PEAKS, play::Plays};

type Read = Decoder<Box<dyn Bytes>>;

/// A file's bytes, here or coming.
pub(crate) trait Bytes: std::io::Read + std::io::Seek + Send + Sync {}
impl<T: std::io::Read + std::io::Seek + Send + Sync> Bytes for T {}

impl Media {
    /// Its bytes from its start, and how many there are.
    pub(crate) fn bytes(&self) -> Result<(Box<dyn Bytes>, u64), String> {
        Ok(match self {
            Self::Here(path) => {
                let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
                let size = file.metadata().map_err(|e| e.to_string())?.len();
                (Box::new(BufReader::new(file)), size)
            }
            Self::There(stream) => (Box::new(BufReader::new(stream.reader())), stream.size()),
        })
    }

    /// Where it is, on its own host.
    pub(crate) fn path(&self) -> &Path {
        match self {
            Self::Here(path) => path,
            Self::There(stream) => stream.path(),
        }
    }
}

/// A sound ready to be played, and what it's played through.
pub struct Opened {
    read: Read,
    out: Arc<Speakers>,
}

/// The file's sound, ready to be played. Slow: call it off the window's thread.
pub fn open(media: &Media) -> Result<Opened, String> {
    Ok(Opened { read: read(media)?, out: speakers()? })
}

fn read(media: &Media) -> Result<Read, String> {
    let (bytes, size) = media.bytes()?;
    let mut read = Decoder::builder().with_data(bytes).with_byte_len(size).with_seekable(true).with_coarse_seek(true);
    if let Some(ending) = media.path().extension().and_then(|e| e.to_str()) {
        read = read.with_hint(&ending.to_lowercase());
    }
    read.build().map_err(|e| e.to_string())
}

/// How long it is, and how loud (0 to 1) at PEAKS places through it.
pub fn shape(path: &Path) -> Result<(Duration, Vec<f32>), String> {
    /// (a moment's samples)
    const EACH: usize = 1024;
    let read = read(&Media::Here(path.to_owned()))?;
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

/// The speakers, open while anything's played through them: held by a thread of its own (a stream can't be handed from one
/// to another everywhere), closed there as the last of these goes.
struct Speakers {
    mixer: Mixer,
    _open: mpsc::Sender<()>,
}

/// The speakers opened, or the ones open already. Slow, and it can hang in the system's own sound code (ALSA's PipeWire
/// device has): waited for only so long, and never on the window's thread.
fn speakers() -> Result<Arc<Speakers>, String> {
    const MOST: Duration = Duration::from_secs(4);
    static OUT: Mutex<Weak<Speakers>> = Mutex::new(Weak::new());
    let mut out = OUT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(open) = out.upgrade() {
        return Ok(open);
    }
    let (say, said) = mpsc::channel();
    let (open, closed) = mpsc::channel::<()>();
    std::thread::Builder::new()
        .name("speakers".into())
        .spawn(move || {
            // (the default ones, as they can be, or none: open_default_stream goes on to try every other device)
            match OutputStreamBuilder::from_default_device().and_then(|b| b.open_stream_or_fallback()) {
                Ok(mut stream) => {
                    stream.log_on_drop(false);
                    if say.send(Ok(stream.mixer().clone())).is_ok() {
                        let _ = closed.recv();
                    }
                }
                Err(e) => drop(say.send(Err(e.to_string()))),
            }
        })
        .map_err(|e| e.to_string())?;
    let mixer = said.recv_timeout(MOST).map_err(|_| "the speakers didn't open".to_owned())??;
    let made = Arc::new(Speakers { mixer, _open: open });
    *out = Arc::downgrade(&made);
    Ok(made)
}

/// A sound being played.
pub struct Sound {
    media: Media,
    player: Arc<Sink>,
    length: Duration,
    muted: bool,
    /// Where it's being moved to, and whether it's there yet.
    moving: Option<(Duration, Arc<AtomicBool>)>,
    _out: Arc<Speakers>,
}

impl Sound {
    /// opened (open's), not yet playing.
    pub fn new(media: &Media, Opened { read, out }: Opened) -> Self {
        let player = Sink::connect_new(&out.mixer);
        player.pause();
        let length = read.total_duration().unwrap_or_default();
        player.append(read);
        let muted = super::silent();
        player.set_volume(if muted { 0. } else { 1. });
        Self { media: media.clone(), player: Arc::new(player), length, muted, moving: None, _out: out }
    }
}

impl Plays for Sound {
    fn play(&mut self) {
        // (ended: played again from its start)
        if self.player.empty() && let Ok(read) = read(&self.media) {
            self.moving = None;
            self.player.append(read);
        }
        self.player.play();
    }

    fn pause(&mut self) {
        self.player.pause();
    }

    fn at(&self) -> Duration {
        match &self.moving {
            Some((to, there)) if !there.load(Ordering::Acquire) => *to,
            _ if self.player.empty() => self.length,
            _ => self.player.get_pos(),
        }
    }

    fn length(&self) -> Duration {
        self.length
    }

    fn seek(&mut self, to: Duration) {
        if self.player.empty() {
            let Ok(read) = read(&self.media) else { return };
            self.player.append(read);
        }
        let there = Arc::new(AtomicBool::new(false));
        self.moving = Some((to, Arc::clone(&there)));
        // (moved on a thread of its own: it waits for the speakers to have taken it, which unplugged ones never do)
        let (player, media) = (Arc::clone(&self.player), self.media.clone());
        std::thread::spawn(move || {
            if let Err(e) = player.try_seek(to) {
                eprintln!("{}: not moved to {to:?}: {e}", media.path().display());
            }
            there.store(true, Ordering::Release);
        });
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
