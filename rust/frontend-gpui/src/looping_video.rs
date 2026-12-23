//! An ask's MP4, played as asks play them (BaudeInternal#640, P640-1: muted, looping, as the phone's and the web's
//! `<video muted loop>`): GPUI draws no video, but it does play an animated picture, so the MP4's H.264 is decoded
//! once (mp4's demuxer, OpenH264) and written beside it as a looping GIF, smaller and slower than the video (at most
//! WIDE px wide, FPS frames a second, SECONDS long), which is then drawn where the video goes. Done off the window's
//! thread; the GIF written whole, then put in place, so a half-written one is never drawn.
//!
//! It's played a frame at a time (frame): gpui decodes an animated picture whole, 140 MB for twenty seconds of one.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    fs::File,
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

use gpui::{App, EntityId, RenderImage, Window};

/// The looping GIF drawn for a video: at most this wide, this many frames a second, this long.
const WIDE: u32 = 480;
const FPS: f64 = 12.;
const SECONDS: f64 = 20.;

/// Whether what's kept at path is a video this plays (by its name: the Inbox keeps a picture under its own).
pub fn is_video(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4") || e.eq_ignore_ascii_case("m4v") || e.eq_ignore_ascii_case("mov"))
}

/// Where the video at path is drawn from once it's been made into its looping GIF.
pub fn looping_path(video: &Path) -> PathBuf {
    let mut name = video.file_name().unwrap_or_default().to_os_string();
    name.push(".loop.gif");
    video.with_file_name(name)
}

/// Whether this is a video's looping GIF (looping_path's).
pub fn is_looping(path: &Path) -> bool {
    path.file_name().is_some_and(|n| n.to_string_lossy().ends_with(".loop.gif"))
}

/// A frame as it's drawn, and how long it's shown.
type Shown = (Arc<RenderImage>, Duration);

/// A looping GIF being played: the frame it's on, and the next ones as its thread decodes them.
struct Player {
    frames: mpsc::Receiver<Shown>,
    now: Option<Shown>,
    since: Instant,
    /// The views that drew it, to be drawn again with its next frame.
    views: HashSet<EntityId>,
    /// Its next frame's being waited for.
    waiting: bool,
}

thread_local!(static PLAYING: RefCell<HashMap<Arc<Path>, Player>> = RefCell::default());

/// The frame gif's on, for the view being drawn, which is drawn again as the next comes; None till its first is
/// decoded. It moves on only while it's drawn in a window that's in front (as gpui plays an animated picture).
pub fn frame(gif: &Arc<Path>, window: &mut Window, cx: &mut App) -> Option<Arc<RenderImage>> {
    let moves = window.is_window_active() && !cx.reduce_motion();
    let view = window.current_view();
    let (now, wait) = PLAYING.with_borrow_mut(|playing| {
        let player = playing.entry(Arc::clone(gif)).or_insert_with(|| Player {
            frames: play(gif),
            now: None,
            since: Instant::now(),
            views: HashSet::new(),
            waiting: false,
        });
        player.views.insert(view);
        let wait = !player.waiting && (moves || player.now.is_none());
        player.waiting |= wait;
        (player.now.as_ref().map(|(image, _)| Arc::clone(image)), wait)
    });
    if wait {
        let gif = Arc::clone(gif);
        cx.spawn(async move |cx| {
            while let Some(left) = PLAYING.with_borrow_mut(|playing| playing.get_mut(&gif).and_then(Player::step)) {
                cx.background_executor().timer(left).await;
            }
            let views = PLAYING.with_borrow_mut(|playing| playing.get_mut(&gif).map(|p| std::mem::take(&mut p.views)));
            cx.update(|cx| views.into_iter().flatten().for_each(|view| cx.notify(view)));
        })
        .detach();
    }
    now
}

/// gif let go of: out of sight. Its thread ends as it next has a frame to give; drawn again, it plays from its start.
pub fn stop(gif: &Path) {
    PLAYING.with_borrow_mut(|playing| playing.remove(gif));
}

impl Player {
    /// The next frame taken if it's time and it's there; else how long till it's worth asking again.
    fn step(&mut self) -> Option<Duration> {
        let left = self.now.as_ref().map_or(Duration::ZERO, |(_, shown)| shown.saturating_sub(self.since.elapsed()));
        if !left.is_zero() {
            return Some(left);
        }
        match self.frames.try_recv() {
            Ok(next) => {
                self.now = Some(next);
                self.since = Instant::now();
            }
            Err(mpsc::TryRecvError::Empty) => return Some(Duration::from_millis(10)),
            // (it can't be read, or one frame's all it has: left on the frame it's on, not asked again)
            Err(mpsc::TryRecvError::Disconnected) => return None,
        }
        self.waiting = false;
        None
    }
}

/// gif's frames, round and round, decoded on a thread of its own one ahead of what's taken, till no one takes them.
fn play(gif: &Path) -> mpsc::Receiver<Shown> {
    use image::AnimationDecoder as _;
    let (send, frames) = mpsc::sync_channel(1);
    let gif = gif.to_owned();
    std::thread::spawn(move || {
        loop {
            let read = File::open(&gif).map_err(image::ImageError::from).and_then(|f| image::codecs::gif::GifDecoder::new(std::io::BufReader::new(f)));
            let decoder = match read {
                Ok(decoder) => decoder,
                Err(e) => return eprintln!("{}: not played: {e}", gif.display()),
            };
            let mut count = 0;
            for frame in decoder.into_frames() {
                let frame = match frame {
                    Ok(frame) => frame,
                    Err(e) => return eprintln!("{}: not played on: {e}", gif.display()),
                };
                let shown = Duration::from(frame.delay());
                if send.send((crate::scene::render_image(frame.into_buffer()), shown)).is_err() {
                    return;
                }
                count += 1;
            }
            if count < 2 {
                return;
            }
        }
    });
    frames
}

/// What to draw for a picture kept at path: itself; a video, its looping GIF once it's made (None till then).
pub fn shown(path: &Path) -> Option<PathBuf> {
    if !is_video(path) {
        return Some(path.to_owned());
    }
    let gif = looping_path(path);
    gif.is_file().then_some(gif)
}

/// The video at path made into its looping GIF (looping_path), if it isn't yet. Slow: call it off the window's thread.
pub fn make_looping(video: &Path) -> Result<PathBuf, String> {
    let out = looping_path(video);
    if out.is_file() {
        return Ok(out);
    }
    let part = out.with_extension("gif.part");
    // (each frame written as it's decoded, never all of them held at once; a half-written one taken away)
    let written = (|| -> Result<usize, String> {
        let file = File::create(&part).map_err(|e| e.to_string())?;
        let mut encoder = image::codecs::gif::GifEncoder::new_with_speed(std::io::BufWriter::new(file), 20);
        encoder.set_repeat(image::codecs::gif::Repeat::Infinite).map_err(|e| e.to_string())?;
        let delay = image::Delay::from_numer_denom_ms(1000, FPS as u32);
        let mut count = 0;
        let mut failed = None;
        decode(video, &mut |frame| {
            if failed.is_none() {
                match encoder.encode_frame(image::Frame::from_parts(frame, 0, 0, delay)) {
                    Ok(()) => count += 1,
                    Err(e) => failed = Some(e.to_string()),
                }
            }
        })?;
        match failed {
            Some(why) => Err(why),
            None => Ok(count),
        }
    })();
    match written {
        Ok(0) => {
            let _ = std::fs::remove_file(&part);
            Err(format!("{}: no frames in it", video.display()))
        }
        Ok(_) => std::fs::rename(&part, &out).map(|()| out).map_err(|e| {
            let _ = std::fs::remove_file(&part);
            e.to_string()
        }),
        Err(why) => {
            let _ = std::fs::remove_file(&part);
            Err(why)
        }
    }
}

/// The video's first SECONDS, FPS frames a second, each at most WIDE wide: on macOS by the system's own decoder
/// (AVFoundation reads whatever QuickTime plays: B-frames, HEVC); elsewhere by OpenH264 (baseline H.264).
#[cfg(target_os = "macos")]
fn decode(video: &Path, frame: &mut dyn FnMut(image::RgbaImage)) -> Result<(), String> {
    use objc2::AllocAnyThread as _;
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep};
    use objc2_av_foundation::{AVAssetImageGenerator, AVURLAsset};
    use objc2_core_media::{CMTime, kCMTimeZero};
    use objc2_core_foundation::CGSize;
    use objc2_foundation::{NSDictionary, NSURL, NSString};
    let url = NSURL::fileURLWithPath(&NSString::from_str(&video.to_string_lossy()));
    let asset = unsafe { AVURLAsset::URLAssetWithURL_options(&url, None) };
    let generator = unsafe { AVAssetImageGenerator::assetImageGeneratorWithAsset(&asset) };
    unsafe {
        generator.setAppliesPreferredTrackTransform(true);
        generator.setMaximumSize(CGSize { width: f64::from(WIDE), height: f64::from(WIDE) * 4. });
        // (near enough a frame at each time, not exactly it: each exact one decodes back from its keyframe)
        let near = CMTime::with_seconds(1.0 / 24.0, 600);
        generator.setRequestedTimeToleranceBefore(near);
        generator.setRequestedTimeToleranceAfter(kCMTimeZero);
    }
    let length = unsafe { asset.duration() };
    let seconds = if length.timescale > 0 { length.value as f64 / f64::from(length.timescale) } else { 0. };
    let mut any = false;
    let mut refused = None;
    let mut at = 0.0;
    while at < seconds.min(SECONDS) {
        // (each frame's objects let go of as it's done: this thread has no pool of its own)
        let got = objc2::rc::autoreleasepool(|_| -> Result<Option<image::RgbaImage>, String> {
            #[allow(deprecated)]
            let cg = unsafe { generator.copyCGImageAtTime_actualTime_error(CMTime::with_seconds(at, 600), std::ptr::null_mut()) }
                .map_err(|e| e.localizedDescription().to_string())?;
            let rep = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &cg);
            let png = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) };
            Ok(png.and_then(|png| image::load_from_memory(&png.to_vec()).ok()).map(|img| img.to_rgba8()))
        });
        at += 1.0 / FPS;
        match got {
            Ok(Some(img)) => {
                any = true;
                frame(img);
            }
            Ok(None) => {}
            Err(why) => {
                refused.get_or_insert(why);
            }
        }
    }
    match refused {
        Some(why) if !any => Err(format!("{}: {why}", video.display())),
        _ => Ok(()),
    }
}

/// The video's first SECONDS, FPS frames a second, each at most WIDE wide (OpenH264: baseline H.264).
#[cfg(not(target_os = "macos"))]
fn decode(video: &Path, frame: &mut dyn FnMut(image::RgbaImage)) -> Result<(), String> {
    use openh264::{decoder::Decoder, formats::YUVSource as _};
    let file = File::open(video).map_err(|e| format!("{}: {e}", video.display()))?;
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    let mut mp4 = mp4::Mp4Reader::read_header(std::io::BufReader::new(file), size).map_err(|e| format!("{}: {e}", video.display()))?;
    let track = mp4
        .tracks()
        .values()
        .find(|t| matches!(t.media_type(), Ok(mp4::MediaType::H264)))
        .ok_or_else(|| format!("{}: no H.264 video in it", video.display()))?;
    let (id, samples, timescale) = (track.track_id(), track.sample_count(), f64::from(track.timescale().max(1)));
    let start = annex_b(&[track.sequence_parameter_set().map_err(|e| e.to_string())?, track.picture_parameter_set().map_err(|e| e.to_string())?]);
    let mut decoder = Decoder::new().map_err(|e| e.to_string())?;
    // (its parameter sets go in ahead of its first frame)
    let mut first = Some(start);
    let mut refused = None;
    let mut any = false;
    let mut next = 0.0;
    for i in 1..=samples {
        let Some(sample) = mp4.read_sample(id, i).map_err(|e| e.to_string())? else { continue };
        let at = sample.start_time as f64 / timescale;
        if at > SECONDS {
            break;
        }
        let mut nals = first.take().unwrap_or_default();
        nals.extend(length_to_annex_b(&sample.bytes));
        // (a frame it can't read skipped, as a player does; said only if none could be)
        let yuv = match decoder.decode(&nals) {
            Ok(Some(yuv)) => yuv,
            Ok(None) => continue,
            Err(e) => {
                refused.get_or_insert_with(|| e.to_string());
                continue;
            }
        };
        // (every frame decoded, each needing those before it; only those FPS apart kept)
        if at + 1e-6 < next {
            continue;
        }
        next = at + 1.0 / FPS;
        let (w, h) = yuv.dimensions();
        let mut rgba = vec![0u8; w * h * 4];
        yuv.write_rgba8(&mut rgba);
        let Some(img) = image::RgbaImage::from_raw(w as u32, h as u32, rgba) else { continue };
        any = true;
        frame(if w as u32 > WIDE {
            let tall = (h as u32 * WIDE / w as u32).max(1);
            image::imageops::resize(&img, WIDE, tall, image::imageops::FilterType::Triangle)
        } else {
            img
        });
    }
    match refused {
        Some(why) if !any => Err(format!("{}: {why}", video.display())),
        _ => Ok(()),
    }
}

/// NAL units, each after a start code (OpenH264 reads Annex B).
#[cfg(not(target_os = "macos"))]
fn annex_b(nals: &[&[u8]]) -> Vec<u8> {
    nals.iter().flat_map(|n| [0, 0, 0, 1].iter().chain(n.iter()).copied()).collect()
}

/// An MP4 sample's NAL units, each after its 4-byte length (avcC's usual), as Annex B.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn length_to_annex_b(sample: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(sample.len() + 16);
    let mut at = 0;
    while at + 4 <= sample.len() {
        let len = u32::from_be_bytes([sample[at], sample[at + 1], sample[at + 2], sample[at + 3]]) as usize;
        at += 4;
        let end = (at + len).min(sample.len());
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(&sample[at..end]);
        at = end;
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The grey of the frame gif's on, if it's being played (picture's tests).
    #[cfg(feature = "snapshot")]
    pub(crate) fn on(gif: &Path) -> Option<u8> {
        PLAYING.with_borrow(|playing| playing.get(gif)?.now.as_ref().map(grey))
    }

    #[cfg(feature = "snapshot")]
    pub(crate) fn playing(gif: &Path) -> bool {
        PLAYING.with_borrow(|playing| playing.contains_key(gif))
    }

    #[test]
    fn a_videos_gif_sits_beside_it_and_pictures_are_drawn_as_they_are() {
        let v = Path::new("/k/h/a/1/clip.mp4");
        assert!(is_video(v));
        assert_eq!(looping_path(v), Path::new("/k/h/a/1/clip.mp4.loop.gif"));
        assert_eq!(shown(Path::new("/k/pic.png")).as_deref(), Some(Path::new("/k/pic.png")));
        assert_eq!(shown(Path::new("/nowhere/clip.mp4")), None);
    }

    /// LOOPING_VIDEO=<an H.264 .mp4>: it's made into its looping GIF, frames and all (by hand: needs a clip).
    #[test]
    #[ignore]
    fn a_real_clip_becomes_a_looping_gif() {
        let Ok(clip) = std::env::var("LOOPING_VIDEO") else { return };
        let gif = make_looping(Path::new(&clip)).expect("made");
        let frames = image::codecs::gif::GifDecoder::new(std::io::BufReader::new(File::open(&gif).unwrap())).unwrap();
        let frames = image::AnimationDecoder::into_frames(frames).collect_frames().unwrap();
        assert!(frames.len() > 10, "{} frames", frames.len());
        assert!(frames[0].buffer().width() <= WIDE);
    }

    /// A GIF of frames (each a grey), 20 ms each, written in a folder of its own.
    pub(crate) fn gif(name: &str, greys: &[u8]) -> PathBuf {
        let path = std::env::temp_dir().join(format!("baude-{name}-{}.loop.gif", std::process::id()));
        let mut encoder = image::codecs::gif::GifEncoder::new(File::create(&path).unwrap());
        encoder.set_repeat(image::codecs::gif::Repeat::Infinite).unwrap();
        for grey in greys {
            let drawn = image::RgbaImage::from_pixel(4, 2, image::Rgba([*grey, *grey, *grey, 255]));
            encoder.encode_frame(image::Frame::from_parts(drawn, 0, 0, image::Delay::from_numer_denom_ms(20, 1))).unwrap();
        }
        path
    }

    fn grey(shown: &Shown) -> u8 {
        assert_eq!(shown.0.frame_count(), 1);
        shown.0.as_bytes(0).unwrap()[0]
    }

    #[test]
    fn a_looping_gif_plays_round_and_round_a_frame_at_a_time() {
        let path = gif("plays", &[0, 100, 200]);
        assert!(is_looping(&path));
        let frames = play(&path);
        let taken: Vec<Shown> = frames.iter().take(7).collect();
        let _ = std::fs::remove_file(&path);
        assert_eq!(taken.iter().map(grey).collect::<Vec<_>>(), [0, 100, 200, 0, 100, 200, 0]);
        assert!(taken.iter().all(|(_, shown)| *shown == Duration::from_millis(20)));
    }

    #[test]
    fn a_frame_is_shown_for_its_time_then_the_next() {
        let (send, frames) = mpsc::sync_channel(2);
        let mut player = Player { frames, now: None, since: Instant::now(), views: HashSet::new(), waiting: true };
        // (its first not decoded yet: asked again soon)
        assert!(player.step().is_some());
        let picture = || crate::scene::render_image(image::RgbaImage::new(1, 1));
        let (first, second) = (picture(), picture());
        send.send((Arc::clone(&first), Duration::from_secs(60))).unwrap();
        send.send((Arc::clone(&second), Duration::from_secs(60))).unwrap();
        assert_eq!(player.step(), None);
        assert!(!player.waiting && player.now.as_ref().is_some_and(|(now, _)| Arc::ptr_eq(now, &first)));
        assert!(player.step().is_some_and(|left| left > Duration::from_secs(50)));
        player.since = Instant::now().checked_sub(Duration::from_secs(61)).unwrap();
        assert_eq!(player.step(), None);
        assert!(player.now.as_ref().is_some_and(|(now, _)| Arc::ptr_eq(now, &second)));
    }

    #[test]
    fn a_still_or_unreadable_gif_isnt_asked_for_again() {
        let path = gif("still", &[50]);
        let frames = play(&path);
        assert_eq!(frames.iter().map(|f| grey(&f)).collect::<Vec<_>>(), [50]);
        let _ = std::fs::remove_file(&path);
        assert!(play(&path).recv().is_err());
    }

    #[test]
    fn length_prefixed_nals_become_annex_b() {
        let sample = [0, 0, 0, 2, 0x65, 0xAA, 0, 0, 0, 1, 0x41];
        assert_eq!(length_to_annex_b(&sample), [0, 0, 0, 1, 0x65, 0xAA, 0, 0, 0, 1, 0x41]);
    }
}
