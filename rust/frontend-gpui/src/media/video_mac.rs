//! A video played by macOS (AVPlayer: whatever QuickTime plays, its sound with it), its frames handed to GPUI as they
//! come (AVPlayerItemVideoOutput), each drawn from the buffer it was decoded into: nothing copied, one held at a time.

use std::{path::Path, time::Duration};

use gpui::{AnyElement, IntoElement as _, Styled as _};
use objc2::{AllocAnyThread as _, MainThreadMarker, rc::Retained, runtime::AnyObject};
use objc2_av_foundation::{AVPlayer, AVPlayerItem, AVPlayerItemStatus, AVPlayerItemVideoOutput, AVURLAsset, AVVideoComposition};
use objc2_core_foundation::CFRetained;
use objc2_core_media::{CMTime, kCMTimeZero};
use objc2_core_video::{CVPixelBuffer, kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_420YpCbCr8BiPlanarFullRange};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};

use super::play::Plays;

/// A video read as far as it takes to play it.
pub struct Opened {
    asset: Retained<AVURLAsset>,
    /// How it's turned and sized (a phone's, held upright): its frames come as they were filmed without it.
    turned: Retained<AVVideoComposition>,
}

// (made on one thread, then only used on the window's: an asset may be, and nothing else holds the composition)
unsafe impl Send for Opened {}

/// Slow: call it off the window's thread.
pub fn open(path: &Path) -> Result<Opened, String> {
    objc2::rc::autoreleasepool(|_| {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        let asset = unsafe { AVURLAsset::URLAssetWithURL_options(&url, None) };
        if !unsafe { asset.isPlayable() } {
            return Err(format!("{}: not a video this Mac plays", path.display()));
        }
        #[allow(deprecated)]
        let turned = unsafe { AVVideoComposition::videoCompositionWithPropertiesOfAsset(&asset) };
        Ok(Opened { asset, turned })
    })
}

pub struct Video {
    player: Retained<AVPlayer>,
    item: Retained<AVPlayerItem>,
    frames: Retained<AVPlayerItemVideoOutput>,
    now: Option<CFRetained<CVPixelBuffer>>,
    muted: bool,
}

fn seconds(t: CMTime) -> Duration {
    // (none yet: an indefinite time, its timescale 0)
    if t.timescale > 0 { Duration::from_secs_f64((t.value as f64 / f64::from(t.timescale)).max(0.)) } else { Duration::ZERO }
}

impl Video {
    pub fn new(_: &Path, opened: Opened) -> Result<Self, String> {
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
            Ok(Self { player, item, frames, now: None, muted })
        }
    }
}

impl Plays for Video {
    fn play(&mut self) {
        if self.ended() {
            self.seek(Duration::ZERO);
        }
        unsafe { self.player.play() };
    }

    fn pause(&mut self) {
        unsafe { self.player.pause() };
    }

    fn at(&self) -> Duration {
        seconds(unsafe { self.player.currentTime() })
    }

    fn length(&self) -> Duration {
        seconds(unsafe { self.item.duration() })
    }

    fn seek(&mut self, to: Duration) {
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

    fn step(&mut self) -> bool {
        unsafe {
            let at = self.item.currentTime();
            if !self.frames.hasNewPixelBufferForItemTime(at) {
                return false;
            }
            let next = self.frames.copyPixelBufferForItemTime_itemTimeForDisplay(at, std::ptr::null_mut());
            let any = next.is_some();
            if let Some(next) = next {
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
