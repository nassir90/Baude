//! A video played by macOS (AVPlayer: whatever QuickTime plays, its sound with it), its frames handed to GPUI as they
//! come (AVPlayerItemVideoOutput), each drawn from the buffer it was decoded into: nothing copied, one held at a time.

use std::time::Duration;

use gpui::{AnyElement, IntoElement as _, Styled as _};
use objc2::{AllocAnyThread as _, MainThreadMarker, rc::Retained, runtime::AnyObject};
use objc2_av_foundation::{AVPlayer, AVPlayerItem, AVPlayerItemStatus, AVPlayerItemVideoOutput, AVURLAsset, AVVideoComposition, NSValueAVFoundationExtensions as _};
use objc2_core_foundation::CFRetained;
use objc2_core_media::{CMTime, kCMTimeZero};
use objc2_core_video::{CVPixelBuffer, kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_420YpCbCr8BiPlanarFullRange};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};

use super::{Media, loader::Loader, play::Plays};

/// What's to be here past where it is before one that comes as it's played starts, or goes on.
const ENOUGH: Duration = Duration::from_secs(1);

/// A video read as far as it takes to play it.
pub struct Opened {
    asset: Retained<AVURLAsset>,
    /// How it's turned and sized (a phone's, held upright): its frames come as they were filmed without it.
    turned: Retained<AVVideoComposition>,
    loader: Option<Retained<Loader>>,
}

// (made on one thread, then only used on the window's: an asset may be, a loader holds what's Send, and nothing else holds the composition)
unsafe impl Send for Opened {}

/// A video as the system reads it, and what gives it its bytes if it's on another host: to be held for as long as it's used.
pub fn asset(media: &Media) -> Result<(Retained<AVURLAsset>, Option<Retained<Loader>>), String> {
    Ok(match media {
        Media::Here(path) => {
            let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
            (unsafe { AVURLAsset::URLAssetWithURL_options(&url, None) }, None)
        }
        Media::There(stream) => {
            let loader = Loader::new(stream.clone());
            (loader.asset()?, Some(loader))
        }
    })
}

/// Slow: call it off the window's thread.
pub fn open(media: &Media) -> Result<Opened, String> {
    objc2::rc::autoreleasepool(|_| {
        let (asset, loader) = asset(media)?;
        if !unsafe { asset.isPlayable() } {
            return Err(format!("{}: not a video this Mac plays", media.path().display()));
        }
        #[allow(deprecated)]
        let turned = unsafe { AVVideoComposition::videoCompositionWithPropertiesOfAsset(&asset) };
        Ok(Opened { asset, turned, loader })
    })
}

pub struct Video {
    player: Retained<AVPlayer>,
    item: Retained<AVPlayerItem>,
    frames: Retained<AVPlayerItemVideoOutput>,
    now: Option<CFRetained<CVPixelBuffer>>,
    muted: bool,
    /// What gives it its bytes, if they come as it's played: held for as long as it plays.
    loader: Option<Retained<Loader>>,
    /// Told to play, and whether it waits for what isn't here yet.
    on: bool,
    waits: bool,
    /// Where it was moved to, no frame of there come yet.
    moved: Option<Duration>,
}

fn seconds(t: CMTime) -> Duration {
    // (none yet: an indefinite time, its timescale 0)
    if t.timescale > 0 { Duration::from_secs_f64((t.value as f64 / f64::from(t.timescale)).max(0.)) } else { Duration::ZERO }
}

impl Video {
    pub fn new(_: &Media, opened: Opened) -> Result<Self, String> {
        let main = MainThreadMarker::new().ok_or("not on the window's thread")?;
        // (as GPUI draws a buffer: 4:2:0, full range)
        let format = NSNumber::new_u32(kCVPixelFormatType_420YpCbCr8BiPlanarFullRange);
        let key: &NSString = unsafe { &*std::ptr::from_ref(kCVPixelBufferPixelFormatTypeKey).cast() };
        let asked: Retained<NSDictionary<NSString, AnyObject>> = NSDictionary::from_slices(&[key], &[&**format as &AnyObject]);
        let muted = super::silent();
        unsafe {
            let frames = AVPlayerItemVideoOutput::initWithPixelBufferAttributes(AVPlayerItemVideoOutput::alloc(), Some(&asked));
            let item = AVPlayerItem::playerItemWithAsset(&opened.asset, main);
            item.setVideoComposition(Some(&opened.turned));
            item.addOutput(&frames);
            let player = AVPlayer::playerWithPlayerItem(Some(&item), main);
            player.setMuted(muted);
            // (as AVPlayer asks of one whose bytes it's given: it stops where they run out, and is told to go on)
            player.setAutomaticallyWaitsToMinimizeStalling(opened.loader.is_none());
            Ok(Self { player, item, frames, now: None, muted, loader: opened.loader, on: false, waits: false, moved: None })
        }
    }

    /// Whether where it is, is here.
    fn here(&self) -> bool {
        let at = self.at();
        self.loaded().iter().any(|(from, to)| *from <= at + Duration::from_millis(100) && at < *to)
    }

    /// Whether what follows where it is, is here: enough of it to go on, or all there is.
    fn ready(&self) -> bool {
        let at = self.at();
        let end = self.length().saturating_sub(Duration::from_millis(100));
        self.loaded().iter().any(|(from, to)| *from <= at + Duration::from_millis(100) && (*to >= at + ENOUGH || *to >= end))
    }
}

impl Plays for Video {
    fn play(&mut self) {
        if self.ended() {
            self.seek(Duration::ZERO);
        }
        self.on = true;
        self.waits = self.loader.is_some() && !self.ready();
        if !self.waits {
            unsafe { self.player.play() };
        }
    }

    fn pause(&mut self) {
        self.on = false;
        self.waits = false;
        unsafe { self.player.pause() };
    }

    fn at(&self) -> Duration {
        self.moved.unwrap_or_else(|| seconds(unsafe { self.player.currentTime() }))
    }

    fn length(&self) -> Duration {
        seconds(unsafe { self.item.duration() })
    }

    fn seek(&mut self, to: Duration) {
        self.moved = self.loader.as_ref().map(|_| to);
        unsafe { self.player.seekToTime_toleranceBefore_toleranceAfter(CMTime::with_seconds(to.as_secs_f64(), 600), kCMTimeZero, kCMTimeZero) };
    }

    fn mute(&mut self, muted: bool) {
        self.muted = muted;
        unsafe { self.player.setMuted(muted || super::silent()) };
    }

    fn muted(&self) -> bool {
        self.muted
    }

    fn ended(&self) -> bool {
        let length = self.length();
        !length.is_zero() && self.at() + Duration::from_millis(30) >= length
    }

    fn failed(&self) -> Option<String> {
        if unsafe { self.item.status() } != AVPlayerItemStatus::Failed {
            return None;
        }
        Some(unsafe { self.item.error() }.map(|e| e.localizedDescription().to_string()).unwrap_or_default())
    }

    fn loaded(&self) -> Vec<(Duration, Duration)> {
        if self.loader.is_none() {
            return Vec::new();
        }
        let ranges = unsafe { self.item.loadedTimeRanges() };
        ranges.iter().map(|r| unsafe { r.CMTimeRangeValue() }).map(|r| (seconds(r.start), seconds(r.start) + seconds(r.duration))).collect()
    }

    fn owes(&self) -> bool {
        self.moved.is_some()
    }

    fn waits(&self) -> bool {
        self.waits
    }

    fn step(&mut self) -> bool {
        if self.on && self.loader.is_some() && !self.ended() {
            if unsafe { self.player.rate() } == 0. {
                // (stopped where what's here ran out: on again once there's enough)
                self.waits = !self.ready();
                if !self.waits {
                    unsafe { self.player.play() };
                }
            } else {
                // (moved to where nothing's here yet: it goes on by itself as that comes)
                self.waits = self.moved.is_some();
            }
        }
        unsafe {
            let at = self.item.currentTime();
            if !self.frames.hasNewPixelBufferForItemTime(at) {
                return false;
            }
            let next = self.frames.copyPixelBufferForItemTime_itemTimeForDisplay(at, std::ptr::null_mut());
            let any = next.is_some();
            if let Some(next) = next {
                // (one of where it was can still come: not till where it was moved to is here)
                if self.here() {
                    self.moved = None;
                }
                self.now = Some(next.into());
            }
            any
        }
    }

    fn drawn(&self) -> Option<AnyElement> {
        self.now.clone().map(|now| gpui::surface(now).size_full().into_any_element())
    }
}

impl Drop for Video {
    fn drop(&mut self) {
        unsafe {
            self.player.pause();
            self.player.replaceCurrentItemWithPlayerItem(None);
        }
    }
}
