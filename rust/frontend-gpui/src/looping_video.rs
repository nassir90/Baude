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
#[cfg(any(test, not(target_os = "macos")))]
use {
    openh264::decoder::{Decoder, DecoderConfig, Flush},
    std::{cmp::Reverse, collections::BinaryHeap},
};

use crate::media::Media;
#[cfg(any(test, not(target_os = "macos")))]
use crate::media::index;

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

/// The video made into its looping GIF (out, its looping_path), if it isn't yet: of one on another host, no more is
/// fetched than that takes. Slow: call it off the window's thread.
pub fn make_looping(video: &Media, out: PathBuf) -> Result<PathBuf, String> {
    if out.is_file() {
        return Ok(out);
    }
    // (a name of its own: another window may be making it too)
    static MADE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let made = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let part = out.with_extension(format!("gif.{}-{made}.part", std::process::id()));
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
        // (one that stopped coming has frames missing)
        let stopped = match video { Media::There(stream) => stream.failure(), Media::Here(_) => None };
        match failed.or(stopped) {
            Some(why) => Err(why),
            None => Ok(count),
        }
    })();
    match written {
        Ok(0) => {
            let _ = std::fs::remove_file(&part);
            Err(format!("{}: no frames in it", video.path().display()))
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

/// What a video's shown by before it's played: its first frame at most tall pixels high, its own size, how long it is.
pub struct First {
    pub picture: image::RgbaImage,
    pub size: (u32, u32),
    pub length: Duration,
}

/// The video's first frame. Slow: call it off the window's thread.
#[cfg(target_os = "macos")]
pub fn first(video: &Media, tall: u32) -> Result<First, String> {
    objc2::rc::autoreleasepool(|_| {
        // (what gives it its bytes held till its frame's made)
        let (asset, _loader) = crate::media::asset(video)?;
        let (generator, seconds) = generator(&asset, (f64::from(tall) * 4., f64::from(tall)));
        #[allow(deprecated)]
        let cg = unsafe { generator.copyCGImageAtTime_actualTime_error(objc2_core_media::CMTime::with_seconds(0., 600), std::ptr::null_mut()) }
            .map_err(|e| e.localizedDescription().to_string())?;
        let picture = crate::mac_picture::rgba(&cg).ok_or_else(|| format!("{}: its first frame can't be drawn", video.path().display()))?;
        // (its shape's what's asked of it: its own size isn't known without its tracks being loaded)
        let size = picture.dimensions();
        Ok(First { picture, size, length: Duration::from_secs_f64(seconds.max(0.)) })
    })
}

/// The video's first frame. Slow: call it off the window's thread.
#[cfg(not(target_os = "macos"))]
pub fn first(video: &Media, tall: u32) -> Result<First, String> {
    let mut got = None;
    let length = h264(video, Duration::ZERO, &mut |_, yuv| {
        got = picture(yuv);
        got.is_none()
    })?;
    let picture = got.ok_or_else(|| format!("{}: no frames in it", video.path().display()))?;
    let (w, h) = picture.dimensions();
    let picture = if h > tall && tall > 0 {
        image::imageops::resize(&picture, (w * tall / h).max(1), tall, image::imageops::FilterType::Triangle)
    } else {
        picture
    };
    Ok(First { picture, size: (w, h), length })
}

/// The video's frames as the system's decoder gives them, turned as it says, at most this wide and high;
/// and its length in seconds.
#[cfg(target_os = "macos")]
fn generator(asset: &objc2_av_foundation::AVURLAsset, most: (f64, f64)) -> (objc2::rc::Retained<objc2_av_foundation::AVAssetImageGenerator>, f64) {
    let generator = unsafe { objc2_av_foundation::AVAssetImageGenerator::assetImageGeneratorWithAsset(asset) };
    unsafe {
        generator.setAppliesPreferredTrackTransform(true);
        generator.setMaximumSize(objc2_core_foundation::CGSize { width: most.0, height: most.1 });
    }
    let length = unsafe { asset.duration() };
    (generator, if length.timescale > 0 { length.value as f64 / f64::from(length.timescale) } else { 0. })
}

/// The video's first SECONDS, FPS frames a second, each at most WIDE wide: on macOS by the system's own decoder
/// (AVFoundation reads whatever QuickTime plays: B-frames, HEVC); elsewhere by OpenH264 (H.264 alone).
#[cfg(target_os = "macos")]
fn decode(video: &Media, frame: &mut dyn FnMut(image::RgbaImage)) -> Result<(), String> {
    use objc2_core_media::{CMTime, kCMTimeZero};
    // (what gives it its bytes held till its frames are made)
    let (asset, _loader) = crate::media::asset(video)?;
    let (generator, seconds) = generator(&asset, (f64::from(WIDE), f64::from(WIDE) * 4.));
    unsafe {
        // (near enough a frame at each time, not exactly it: each exact one decodes back from its keyframe)
        let near = CMTime::with_seconds(1.0 / 24.0, 600);
        generator.setRequestedTimeToleranceBefore(near);
        generator.setRequestedTimeToleranceAfter(kCMTimeZero);
    }
    let mut any = false;
    let mut refused = None;
    let mut at = 0.0;
    while at < seconds.min(SECONDS) {
        // (each frame's objects let go of as it's done: this thread has no pool of its own)
        let got = objc2::rc::autoreleasepool(|_| -> Result<Option<image::RgbaImage>, String> {
            #[allow(deprecated)]
            let cg = unsafe { generator.copyCGImageAtTime_actualTime_error(CMTime::with_seconds(at, 600), std::ptr::null_mut()) }
                .map_err(|e| e.localizedDescription().to_string())?;
            Ok(crate::mac_picture::rgba(&cg))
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
        Some(why) if !any => Err(format!("{}: {why}", video.path().display())),
        _ => Ok(()),
    }
}

/// The video's first SECONDS, FPS frames a second, each at most WIDE wide (OpenH264: H.264 alone).
#[cfg(not(target_os = "macos"))]
fn decode(video: &Media, frame: &mut dyn FnMut(image::RgbaImage)) -> Result<(), String> {
    let mut next = 0.0;
    h264(video, Duration::ZERO, &mut |at, yuv| {
        let at = at.as_secs_f64();
        if at > SECONDS {
            return false;
        }
        // (every frame decoded, each needing those before it; only those FPS apart kept)
        if at + 1e-6 >= next && let Some(img) = picture(yuv) {
            next = at + 1.0 / FPS;
            let (w, h) = img.dimensions();
            frame(if w > WIDE {
                image::imageops::resize(&img, WIDE, (h * WIDE / w).max(1), image::imageops::FilterType::Triangle)
            } else {
                img
            });
        }
        true
    })
    .map(drop)
}

#[cfg(any(test, not(target_os = "macos")))]
pub(crate) fn picture(yuv: &openh264::decoder::DecodedYUV<'_>) -> Option<image::RgbaImage> {
    use openh264::formats::YUVSource as _;
    let (w, h) = yuv.dimensions();
    let mut rgba = vec![0u8; w * h * 4];
    yuv.write_rgba8(&mut rgba);
    image::RgbaImage::from_raw(w as u32, h as u32, rgba)
}

/// When an MP4's frames are shown and which are whole, by its tables: in ticks, its frames from 1.
#[cfg(any(test, not(target_os = "macos")))]
struct Tables {
    /// How many samples each last how long (stts), and are shown how long after they're read (ctts).
    runs: Vec<(u32, u32)>,
    after: Vec<(u32, i32)>,
    /// Its whole frames (stss); None: each is.
    whole: Option<Vec<u32>>,
    /// Its time 0: with B-frames, a frame or two after its first is read, which its edit list takes off.
    zero: i64,
}

#[cfg(any(test, not(target_os = "macos")))]
impl Tables {
    fn of(track: &mp4::Mp4Track) -> Self {
        let tables = &track.trak.mdia.minf.stbl;
        let after: Vec<(u32, i32)> = tables.ctts.iter().flat_map(|c| &c.entries).map(|e| (e.sample_count, e.sample_offset)).collect();
        let edits = track.trak.edts.as_ref().and_then(|e| e.elst.as_ref());
        let edit = edits.and_then(|e| e.entries.iter().find_map(|e| i64::try_from(e.media_time).ok().filter(|at| *at != i64::from(u32::MAX))));
        // (no more than it takes: of what a cut film has before its start, its sound has as much)
        let zero = edit.unwrap_or(0).min(after.first().map_or(0, |(_, long)| i64::from(*long))).max(0);
        // (one written in fragments has no tables: none of its frames known to be whole)
        let whole = if track.trafs.is_empty() { tables.stss.as_ref().map(|s| s.entries.clone()) } else { Some(Vec::new()) };
        Self { runs: tables.stts.entries.iter().map(|e| (e.sample_count, e.sample_delta)).collect(), after, whole, zero }
    }

    fn shown(&self, sample: u32) -> i64 {
        let after = index::said_of(self.after.iter().copied(), sample).map_or(0, i64::from);
        index::read_at(self.runs.iter().copied(), sample) as i64 + after - self.zero
    }

    /// When the next is shown after it. (Those read about when it is: with B-frames, not the next that's read.)
    fn over(&self, sample: u32) -> Option<i64> {
        let shown = self.shown(sample);
        let last: u32 = self.runs.iter().map(|(count, _)| *count).sum();
        (sample.saturating_sub(16).max(1)..=(sample + 16).min(last)).map(|n| self.shown(n)).filter(|at| *at > shown).min()
    }

    /// The whole frames shown by ticks, the last first.
    fn whole_by(&self, ticks: i64) -> impl Iterator<Item = u32> {
        let at = index::sample_at(self.runs.iter().copied(), (ticks + self.zero).max(0) as u64);
        let listed = self.whole.iter().flatten().rev().copied().filter(move |n| *n <= at && self.shown(*n) <= ticks);
        self.whole.is_none().then_some(at).into_iter().chain(listed)
    }
}

/// A picture this far behind what's being played is late: what can be passed over is, till it's caught up.
#[cfg(any(test, not(target_os = "macos")))]
const LATE: f64 = 0.25;

/// The H.264 video in the MP4 at path decoded from the last whole frame at or before from, each frame given with its
/// time till frame says to stop, in the order they're shown (which isn't the file's with B-frames: those are kept after
/// the later frames they're made from); the video's length. (A frame it can't read is skipped, as a player does; said
/// only if none could be.)
#[cfg(any(test, not(target_os = "macos")))]
pub(crate) fn h264(media: &Media, from: Duration, frame: &mut dyn FnMut(Duration, &openh264::decoder::DecodedYUV<'_>) -> bool) -> Result<Duration, String> {
    h264_in_time(media, from, &|| Duration::ZERO, frame)
}

/// h264, keeping up with what's being played (clock): once a frame's late, those no other's made from are passed over,
/// and it goes on from the next whole one as soon as that's due.
#[cfg(any(test, not(target_os = "macos")))]
pub(crate) fn h264_in_time(media: &Media, from: Duration, clock: &dyn Fn() -> Duration, frame: &mut dyn FnMut(Duration, &openh264::decoder::DecodedYUV<'_>) -> bool) -> Result<Duration, String> {
    let video = media.path();
    let (bytes, size) = media.bytes()?;
    let mut mp4 = mp4::Mp4Reader::read_header(bytes, size).map_err(|e| format!("{}: {e}", video.display()))?;
    let length = mp4.duration();
    let track = h264_track(&mp4).ok_or_else(|| format!("{}: no H.264 video in it", video.display()))?;
    let (id, samples, timescale) = (track.track_id(), track.sample_count(), f64::from(track.timescale().max(1)));
    let start = annex_b(&[track.sequence_parameter_set().map_err(|e| e.to_string())?, track.picture_parameter_set().map_err(|e| e.to_string())?]);
    // (not emptied after each frame, as it is unless told: what's in it is what the next are made from)
    let config = DecoderConfig::new().flush_after_decode(Flush::NoFlush);
    let mut decoder = Decoder::with_api_config(openh264::OpenH264API::from_source(), config).map_err(|e| e.to_string())?;
    let tables = Tables::of(track);
    let ticks = |at: Duration| (at.as_secs_f64() * timescale) as i64;
    // (where to start: the last whole frame that isn't shown past from. By its tables, nothing of the video read for it;
    // one written in fragments has none: looked through)
    let mut begin = 1;
    if !from.is_zero() && track.trafs.is_empty() {
        // (and one the decoder starts from: with open GOPs, not each of them is)
        for n in tables.whole_by(ticks(from)) {
            begin = n;
            if mp4.read_sample(id, n).map_err(|e| e.to_string())?.is_some_and(|s| anew(&nal_units(&s.bytes))) {
                break;
            }
        }
    } else if !from.is_zero() {
        for i in 1..=samples {
            let Some(sample) = mp4.read_sample(id, i).map_err(|e| e.to_string())? else { continue };
            if sample.start_time as f64 / timescale > from.as_secs_f64() {
                break;
            }
            if sample.is_sync {
                begin = i;
            }
        }
    }
    // (its parameter sets go in ahead of its first frame)
    let mut first = Some(start);
    let mut refused = None;
    let mut any = false;
    // (when those in the decoder are shown: the next it gives is the soonest)
    let mut times = BinaryHeap::new();
    let next = |times: &mut BinaryHeap<Reverse<i64>>| Duration::from_secs_f64(times.pop().map_or(0, |Reverse(at)| at.max(0)) as f64 / timescale);
    // (a whole frame it couldn't go on from, not looked at again)
    let mut not = 0;
    let mut following = begin;
    let most = (LATE * timescale) as i64;
    while following <= samples {
        let mut i = following;
        let now = ticks(clock());
        let mut late = !tables.runs.is_empty() && tables.shown(i) + most < now;
        if late && let Some(n) = tables.whole_by(now).next().filter(|n| *n > i && *n != not) {
            if mp4.read_sample(id, n).map_err(|e| e.to_string())?.is_some_and(|s| anew(&nal_units(&s.bytes))) {
                (i, late) = (n, false);
            } else {
                not = n;
            }
        }
        following = i + 1;
        let Some(sample) = mp4.read_sample(id, i).map_err(|e| e.to_string())? else { continue };
        let units = nal_units(&sample.bytes);
        if units.is_empty() || late && spare(&units) && tables.over(i).is_some_and(|at| at <= now) {
            continue;
        }
        let shown = sample.start_time as i64 + i64::from(sample.rendering_offset) - tables.zero;
        times.push(Reverse(shown));
        let mut nals = first.take().unwrap_or_default();
        nals.extend(annex_b(&units));
        match decoder.decode(&nals) {
            Ok(Some(yuv)) => {
                any = true;
                if !frame(next(&mut times), &yuv) {
                    return Ok(length);
                }
            }
            Ok(None) => {}
            Err(e) => {
                times.retain(|Reverse(at)| *at != shown);
                refused.get_or_insert_with(|| e.to_string());
            }
        }
    }
    // (the last few, still in it)
    for yuv in decoder.flush_remaining().map_err(|e| e.to_string())? {
        any = true;
        if !frame(next(&mut times), &yuv) {
            break;
        }
    }
    match refused {
        Some(why) if !any => Err(format!("{}: {why}", video.path().display())),
        _ => Ok(length),
    }
}

#[cfg(any(test, not(target_os = "macos")))]
fn h264_track<R>(mp4: &mp4::Mp4Reader<R>) -> Option<&mp4::Mp4Track>
where
    R: std::io::Read + std::io::Seek,
{
    mp4.tracks().values().find(|t| matches!(t.media_type(), Ok(mp4::MediaType::H264)))
}

/// Where in the file each stretch of the video's frames starts, and when it's played.
#[cfg(any(test, not(target_os = "macos")))]
pub(crate) fn places(media: &Media) -> Option<Vec<(u64, Duration)>> {
    let (bytes, size) = media.bytes().ok()?;
    let mp4 = mp4::Mp4Reader::read_header(bytes, size).ok()?;
    let track = h264_track(&mp4)?;
    let tables = &track.trak.mdia.minf.stbl;
    let chunks: Vec<u64> = match (&tables.stco, &tables.co64) {
        (Some(near), _) => near.entries.iter().map(|o| u64::from(*o)).collect(),
        (None, Some(far)) => far.entries.clone(),
        (None, None) => return None,
    };
    let runs: Vec<(u32, u32)> = tables.stsc.entries.iter().map(|e| (e.first_chunk, e.samples_per_chunk)).collect();
    let times = tables.stts.entries.iter().map(|e| (e.sample_count, e.sample_delta));
    Some(index::places(&chunks, &runs, times, track.timescale()))
}

/// NAL units, each after a start code (OpenH264 reads Annex B).
#[cfg(any(test, not(target_os = "macos")))]
fn annex_b(nals: &[&[u8]]) -> Vec<u8> {
    nals.iter().flat_map(|n| [0, 0, 0, 1].iter().chain(n.iter()).copied()).collect()
}

/// Whether the decoder can start from this frame, nothing before it needed.
#[cfg(any(test, not(target_os = "macos")))]
fn anew(units: &[&[u8]]) -> bool {
    units.iter().any(|u| u.first().is_some_and(|b| b & 31 == 5))
}

/// Whether no other frame is made from this one (nor from the parameter sets with it).
#[cfg(any(test, not(target_os = "macos")))]
fn spare(units: &[&[u8]]) -> bool {
    let mut kinds = units.iter().filter_map(|u| u.first()).map(|b| (b & 31, b >> 5 & 3)).filter(|(kind, _)| matches!(kind, 1..=5 | 7 | 8)).peekable();
    kinds.peek().is_some() && kinds.all(|(_, used)| used == 0)
}

/// An MP4 sample's NAL units, each after its 4-byte length in it (avcC's usual).
#[cfg(any(test, not(target_os = "macos")))]
fn nal_units(sample: &[u8]) -> Vec<&[u8]> {
    let mut units = Vec::new();
    let mut left = sample;
    while let Some((len, rest)) = left.split_first_chunk::<4>() {
        let (unit, after) = rest.split_at((u32::from_be_bytes(*len) as usize).min(rest.len()));
        units.push(unit);
        left = after;
    }
    units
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
        let gif = make_looping(&Media::Here(clip.clone().into()), looping_path(Path::new(&clip))).expect("made");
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

    /// Three seconds of film, ten frames each, a whole one every second and two in three B-frames; each frame's a grey
    /// lighter than the one before it. usual; open: its whole frames but the first don't start anew; gap: its second
    /// second's 4 s later; held: its frame at 0.8 s, which none's made from, is shown for 4 s; cut: from 1.5 s on, the half second before that still in it.
    fn b_frames(which: &str) -> Media {
        Media::Here(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/b-frames/{which}.mp4")))
    }

    /// Its frames from at (ms) on: when each is, in tenths of a second, and its grey.
    fn given(film: &Media, at: u64) -> Vec<(usize, u8)> {
        let mut got = Vec::new();
        h264(film, Duration::from_millis(at), &mut |at, yuv| {
            got.push(((at.as_secs_f64() * 10.).round() as usize, picture(yuv).unwrap()[(80, 48)][0]));
            true
        })
        .unwrap();
        got
    }

    fn lighter(frames: &[(usize, u8)]) -> bool {
        frames.windows(2).all(|w| w[0].1 < w[1].1)
    }

    #[test]
    fn a_film_with_b_frames_gives_every_one_in_the_order_theyre_shown() {
        let all = given(&b_frames("usual"), 0);
        assert!(all.iter().map(|(n, _)| *n).eq(0..30) && lighter(&all), "{all:?}");
        // (from the whole frame before where it's moved to)
        assert_eq!(given(&b_frames("usual"), 1550), all[10..]);
    }

    #[test]
    fn a_film_with_b_frames_moved_to_where_its_next_whole_frame_isnt_shown_yet_starts_before_it() {
        let all = given(&b_frames("gap"), 0);
        assert!(all.iter().map(|(n, _)| *n).eq((0..10).chain(50..70)) && lighter(&all), "{all:?}");
        assert_eq!(given(&b_frames("gap"), 3000), all);
        assert_eq!(given(&b_frames("gap"), 5000), all[10..]);
    }

    #[test]
    fn a_film_with_b_frames_whose_whole_frames_dont_start_anew_starts_from_one_that_does() {
        let all = given(&b_frames("open"), 0);
        assert!(all.iter().map(|(n, _)| *n).eq(0..30) && lighter(&all), "{all:?}");
        assert_eq!(given(&b_frames("open"), 2500), all);
    }

    /// Its frames from from (ms) on once it's being played at at (ms), and those it doesn't give.
    fn late(film: &str, from: u64, at: u64) -> (Vec<(usize, u8)>, Vec<usize>) {
        let all = given(&b_frames(film), 0);
        let mut got = Vec::new();
        h264_in_time(&b_frames(film), Duration::from_millis(from), &|| Duration::from_millis(at), &mut |at, yuv| {
            got.push(((at.as_secs_f64() * 10.).round() as usize, picture(yuv).unwrap()[(80, 48)][0]));
            true
        })
        .unwrap();
        // (each it does give is as it should be, its time and its picture)
        assert!(got.iter().all(|f| all.contains(f)) && got.windows(2).all(|w| w[0].0 < w[1].0), "{got:?}");
        let missing = all.iter().filter(|f| !got.contains(f)).map(|(n, _)| *n).collect();
        (got, missing)
    }

    #[test]
    fn a_film_thats_late_goes_on_from_the_last_whole_frame_thats_due() {
        assert_eq!(late("usual", 0, 2200).1, (0..20).collect::<Vec<_>>());
        assert!(late("usual", 0, 100).1.is_empty());
    }

    #[test]
    fn a_film_thats_late_with_no_whole_frame_due_passes_over_those_none_is_made_from() {
        // (0.95 s: the whole frame at 1 s isn't due, and what's shown now, the one at 0.9 s, is given)
        for from in [0, 950] {
            assert_eq!(late("usual", from, 950).1, [2, 5]);
        }
    }

    #[test]
    fn a_film_thats_late_gives_a_frame_thats_still_to_be_shown() {
        // (the one at 0.8 s lasts till 4.9 s)
        assert_eq!(late("held", 0, 2000).1, [2, 5]);
    }

    #[test]
    fn a_cut_film_with_b_frames_keeps_time_with_its_sound() {
        // (its sound has the half second before the cut too, and starts with it)
        let all = given(&b_frames("cut"), 0);
        assert!(all.iter().map(|(n, _)| *n).eq(0..20) && lighter(&all), "{all:?}");
    }

    #[test]
    fn a_looping_gif_of_a_film_with_b_frames_has_them_all() {
        let mut greys = Vec::new();
        decode(&b_frames("usual"), &mut |frame| greys.push(frame[(80, 48)][0])).unwrap();
        assert!(greys.len() >= 30 && greys.windows(2).all(|w| w[0] <= w[1]) && greys[29] > greys[0] + 150, "{greys:?}");
    }

    #[test]
    fn length_prefixed_nals_become_annex_b() {
        let sample = [0, 0, 0, 2, 0x65, 0xAA, 0, 0, 0, 1, 0x41];
        assert_eq!(annex_b(&nal_units(&sample)), [0, 0, 0, 1, 0x65, 0xAA, 0, 0, 0, 1, 0x41]);
    }
}
