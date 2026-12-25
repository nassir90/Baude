//! A video played where the system has no player to ask: an MP4's H.264 decoded a frame ahead on a thread of its own
//! (OpenH264, as an ask's looping one is), its sound played by rodio, which the frames keep time with.

use std::{
    sync::{Arc, atomic::{AtomicU64, Ordering}, mpsc},
    time::{Duration, Instant},
};

use gpui::{AnyElement, IntoElement as _, RenderImage, Styled as _, StyledImage as _};

use super::{Media, index, play::Plays, sound};
use crate::looping_video;

/// One that comes as it's played is held where there's less than this of it to go on with, till there's this much.
const FEW: u64 = 96 * 1024;
const ENOUGH: u64 = 1024 * 1024;

type Frame = (Duration, Arc<RenderImage>);

/// A video read as far as it takes to play it: its length, and its sound if it has one this plays.
pub struct Opened {
    length: Duration,
    sound: Option<sound::Opened>,
    /// Where its frames are in the file, and when: of one that comes as it's played.
    places: Vec<(u64, Duration)>,
}

/// Slow: call it off the window's thread.
pub fn open(media: &Media) -> Result<Opened, String> {
    let length = looping_video::h264(media, Duration::ZERO, &mut |_, _| false)?;
    // (no speakers, or no sound in it: played all the same)
    let places = match media {
        Media::Here(_) => None,
        Media::There(_) => looping_video::places(media),
    };
    Ok(Opened { length, sound: sound::open(media).ok(), places: places.unwrap_or_default() })
}

pub struct Video {
    media: Media,
    places: Vec<(u64, Duration)>,
    /// Told to play, and whether it's held for what isn't here yet.
    on: bool,
    waits: bool,
    /// Moved, and no frame of there has come yet.
    owes: bool,
    /// Its frames have all been given.
    last: bool,
    length: Duration,
    sound: Option<sound::Sound>,
    frames: mpsc::Receiver<Frame>,
    /// Where it is, in ms, as of its last step: what its frames keep up with.
    clock: Arc<AtomicU64>,
    now: Option<Arc<RenderImage>>,
    next: Option<Frame>,
    /// Where it was when it was last started or stopped, and since when it's played (without a sound to keep time by).
    from: Duration,
    since: Option<Instant>,
}

/// path's frames from there on, two ahead of what's taken, till no one takes them; fewer of them while it's behind clock.
fn frames(media: &Media, from: Duration, clock: &Arc<AtomicU64>) -> mpsc::Receiver<Frame> {
    let (send, frames) = mpsc::sync_channel(2);
    let (media, clock) = (media.clone(), Arc::clone(clock));
    std::thread::spawn(move || {
        let clock = || Duration::from_millis(clock.load(Ordering::Relaxed));
        let done = looping_video::h264_in_time(&media, from, &clock, &mut |at, yuv| {
            // (those before it only decoded: the ones after need them)
            if at + Duration::from_millis(50) < from {
                return true;
            }
            looping_video::picture(yuv).is_none_or(|p| send.send((at, crate::scene::render_image(p))).is_ok())
        });
        if let Err(why) = done {
            eprintln!("{}: not played on: {why}", media.path().display());
        }
    });
    frames
}

impl Video {
    pub fn new(media: &Media, opened: Opened) -> Result<Self, String> {
        let sound = opened.sound.map(|sound| sound::Sound::new(media, sound));
        let clock = Arc::default();
        let frames = frames(media, Duration::ZERO, &clock);
        Ok(Self {
            media: media.clone(),
            places: opened.places,
            on: false,
            waits: false,
            owes: false,
            last: false,
            length: opened.length,
            sound,
            frames,
            clock,
            now: None,
            next: None,
            from: Duration::ZERO,
            since: None,
        })
    }

    /// Its clock and its sound going, or stopped where they are.
    fn run(&mut self, on: bool) {
        if on {
            self.since.get_or_insert_with(Instant::now);
        } else {
            self.from = self.at();
            self.since = None;
        }
        match &mut self.sound {
            // (one that's ended before its picture isn't started again)
            Some(sound) if on && sound.ended() => {}
            Some(sound) if on => sound.play(),
            Some(sound) => sound.pause(),
            None => {}
        }
    }

    /// Held where what's here is about to run out (its sound's read by the speakers' own thread, never to wait there),
    /// and let go on once there's enough and its next frame's ready.
    fn hold(&mut self) {
        let Media::There(stream) = &self.media else { return };
        if !self.on || self.ended() {
            return;
        }
        let settled = self.sound.as_ref().is_none_or(sound::Sound::settled);
        if self.waits && settled && stream.ahead(ENOUGH) && (self.next.is_some() || self.last) {
            self.waits = false;
            self.run(true);
        } else if !self.waits && !stream.ahead(FEW) {
            self.waits = true;
            self.run(false);
        }
    }
}

impl Plays for Video {
    fn play(&mut self) {
        if self.ended() {
            self.seek(Duration::ZERO);
        }
        self.on = true;
        // (one that comes as it's played: let go by hold)
        self.waits = matches!(self.media, Media::There(_));
        if !self.waits {
            self.run(true);
        }
    }

    fn pause(&mut self) {
        self.on = false;
        self.waits = false;
        self.run(false);
    }

    fn loaded(&self) -> Vec<(Duration, Duration)> {
        match &self.media {
            Media::Here(_) => Vec::new(),
            Media::There(stream) => index::played(&self.places, &stream.here(), self.length, stream.size()),
        }
    }

    fn owes(&self) -> bool {
        self.owes
    }

    fn waits(&self) -> bool {
        self.waits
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
        if self.on && !self.waits && matches!(self.media, Media::There(_)) {
            self.waits = true;
            self.run(false);
        }
        self.last = false;
        self.owes = matches!(self.media, Media::There(_));
        self.from = to;
        self.since = self.since.map(|_| Instant::now());
        self.next = None;
        self.clock.store(to.as_millis() as u64, Ordering::Relaxed);
        self.frames = frames(&self.media, to, &self.clock);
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
        if let Some(sound) = &mut self.sound {
            sound.step();
        }
        self.hold();
        let at = self.at();
        self.clock.store(at.as_millis() as u64, Ordering::Relaxed);
        let mut any = false;
        loop {
            if self.next.is_none() {
                match self.frames.try_recv() {
                    Ok(next) => self.next = Some(next),
                    Err(e) => self.last = e == mpsc::TryRecvError::Disconnected,
                }
            }
            // (its first shown before it's played; one that's late passed over)
            match self.next.take() {
                Some((when, image)) if when <= at || self.now.is_none() => {
                    self.now = Some(image);
                    any = true;
                }
                later => {
                    if any || later.is_some() || self.last {
                        self.owes = false;
                    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::tests::{far, film, untouched};

    /// Stepped, as its player does, till ok.
    fn till(video: &mut Video, what: &str, mut ok: impl FnMut(&Video) -> bool) {
        let since = Instant::now();
        while !ok(video) {
            assert!(since.elapsed() < Duration::from_secs(20), "{what}");
            std::thread::sleep(Duration::from_millis(4));
            video.step();
        }
    }

    #[test]
    fn a_far_film_is_played_as_it_comes_and_moved_along_without_what_is_between() {
        let film = film();
        let (asked, held) = (Arc::clone(&film.asked), Arc::clone(&film.held));
        let (_runtime, stream) = far(film);
        let size = stream.size();
        let media = Media::There(stream);
        let mut video = Video::new(&media, open(&media).unwrap()).unwrap();
        assert_eq!(video.length().as_secs(), 10);
        video.play();
        assert!(video.waits());
        till(&mut video, "plays", |v| !v.waits() && v.at() > Duration::from_millis(300) && v.now.is_some());
        // (moved to where nothing is, and nothing comes: waiting there, not going on)
        held.store(true, Ordering::Relaxed);
        video.seek(Duration::from_millis(8000));
        for _ in 0..50 {
            std::thread::sleep(Duration::from_millis(4));
            video.step();
        }
        assert!(video.waits() && video.at() == Duration::from_millis(8000));
        held.store(false, Ordering::Relaxed);
        till(&mut video, "plays at 8 s", |v| !v.waits() && v.at() > Duration::from_millis(8200));
        assert!(untouched(&asked.lock().unwrap(), size, 0.75), "{:?} of {size}", asked.lock().unwrap());
        // (what's here: from its start for a while, not its middle, and where it is)
        let here = video.loaded();
        let holds = |ms| here.iter().any(|(from, to)| (*from..*to).contains(&Duration::from_millis(ms)));
        assert!(holds(500) && !holds(6500) && holds(8500), "{here:?}");
        video.pause();
        assert!(!video.waits());
        // (moved while it's paused to what isn't here: its frame owed, then drawn, nothing played)
        held.store(true, Ordering::Relaxed);
        video.seek(Duration::from_millis(6000));
        video.step();
        assert!(video.owes());
        held.store(false, Ordering::Relaxed);
        till(&mut video, "its frame at 6 s", |v| !v.owes());
        assert_eq!(video.at(), Duration::from_millis(6000));
    }
}
