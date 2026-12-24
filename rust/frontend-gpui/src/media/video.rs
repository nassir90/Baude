//! A video played where the system has no player to ask: an MP4's H.264 decoded a frame ahead on a thread of its own
//! (OpenH264, as an ask's looping one is), its sound played by rodio, which the frames keep time with.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

use gpui::{AnyElement, IntoElement as _, RenderImage, Styled as _, StyledImage as _};

use super::{play::Plays, sound};
use crate::looping_video;

type Frame = (Duration, Arc<RenderImage>);

/// A video read as far as it takes to play it: its length, and its sound if it has one this plays.
pub struct Opened {
    length: Duration,
    sound: Option<rodio::Decoder<std::io::BufReader<std::fs::File>>>,
}

/// Slow: call it off the window's thread.
pub fn open(path: &Path) -> Result<Opened, String> {
    let length = looping_video::h264(path, Duration::ZERO, &mut |_, _| false)?;
    Ok(Opened { length, sound: sound::open(path).ok() })
}

pub struct Video {
    path: PathBuf,
    length: Duration,
    sound: Option<sound::Sound>,
    frames: mpsc::Receiver<Frame>,
    now: Option<Arc<RenderImage>>,
    next: Option<Frame>,
    /// Where it was when it was last started or stopped, and since when it's played (without a sound to keep time by).
    from: Duration,
    since: Option<Instant>,
}

/// path's frames from there on, two ahead of what's taken, till no one takes them.
fn frames(path: &Path, from: Duration) -> mpsc::Receiver<Frame> {
    let (send, frames) = mpsc::sync_channel(2);
    let path = path.to_owned();
    std::thread::spawn(move || {
        let done = looping_video::h264(&path, from, &mut |at, yuv| {
            // (those before it only decoded: the ones after need them)
            if at + Duration::from_millis(50) < from {
                return true;
            }
            looping_video::picture(yuv).is_none_or(|p| send.send((at, crate::scene::render_image(p))).is_ok())
        });
        if let Err(why) = done {
            eprintln!("{}: not played on: {why}", path.display());
        }
    });
    frames
}

impl Video {
    pub fn new(path: &Path, opened: Opened) -> Result<Self, String> {
        // (no speakers, or no sound in it: played all the same)
        let sound = opened.sound.and_then(|read| sound::Sound::new(path, read).ok());
        let frames = frames(path, Duration::ZERO);
        Ok(Self { path: path.to_owned(), length: opened.length, sound, frames, now: None, next: None, from: Duration::ZERO, since: None })
    }
}

impl Plays for Video {
    fn play(&mut self) {
        if self.ended() {
            self.seek(Duration::ZERO);
        }
        if let Some(sound) = &mut self.sound {
            sound.play();
        }
        self.since.get_or_insert_with(Instant::now);
    }

    fn pause(&mut self) {
        self.from = self.at();
        self.since = None;
        if let Some(sound) = &mut self.sound {
            sound.pause();
        }
    }

    fn at(&self) -> Duration {
        // (by its sound while that lasts; its own clock past it, or with none)
        match &self.sound {
            Some(sound) if !sound.ended() => sound.at(),
            _ => (self.from + self.since.map_or(Duration::ZERO, |s| s.elapsed())).min(self.length),
        }
    }

    fn length(&self) -> Duration {
        self.length
    }

    fn seek(&mut self, to: Duration) {
        self.from = to;
        self.since = self.since.map(|_| Instant::now());
        self.next = None;
        self.frames = frames(&self.path, to);
        if let Some(sound) = &mut self.sound {
            sound.seek(to);
        }
    }

    fn mute(&mut self, muted: bool) {
        if let Some(sound) = &mut self.sound {
            sound.mute(muted);
        }
    }

    fn muted(&self) -> bool {
        self.sound.as_ref().is_some_and(Plays::muted)
    }

    fn ended(&self) -> bool {
        self.at() + Duration::from_millis(30) >= self.length
    }

    fn step(&mut self) -> bool {
        let at = self.at();
        let mut any = false;
        loop {
            if self.next.is_none() {
                self.next = self.frames.try_recv().ok();
            }
            // (its first shown before it's played; one that's late passed over)
            match self.next.take() {
                Some((when, image)) if when <= at || self.now.is_none() => {
                    self.now = Some(image);
                    any = true;
                }
                later => {
                    self.next = later;
                    return any;
                }
            }
        }
    }

    fn drawn(&self) -> Option<AnyElement> {
        self.now.clone().map(|now| gpui::img(now).size_full().object_fit(gpui::ObjectFit::Contain).into_any_element())
    }
}
