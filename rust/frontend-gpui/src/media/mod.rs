//! Videos, sounds and PDFs shown and played in the app: what's shown of one before it's opened (preview), it being
//! played (play), its pages (pdf). Files on this machine; one on another host is brought here first
//! (client_core::host_files), but for a video, which comes as it's read (client_core::host_stream).

#[cfg(target_os = "macos")]
#[path = "loader_mac.rs"]
mod loader;
#[cfg(any(test, not(target_os = "macos")))]
pub(crate) mod index;
mod file;
pub mod pdf;
pub mod play;
mod sound;
#[cfg(target_os = "macos")]
#[path = "video_mac.rs"]
mod video;
#[cfg(target_os = "macos")]
pub(crate) use video::asset;
#[cfg(not(target_os = "macos"))]
mod video;
// (the player where the system has none, checked on a Mac too)
#[cfg(all(test, target_os = "macos"))]
#[path = "video.rs"]
#[allow(dead_code)]
mod own_video;

pub use file::{EMBEDDED, File, TALL, not_fetched};

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use client_core::{host_stream::Stream, linked_media::Kind};

/// What's played: a file here, or one on another host, read as it comes.
#[derive(Clone)]
pub enum Media {
    Here(PathBuf),
    There(Stream),
}

/// Its icon where there's no picture of it.
pub fn icon(kind: Kind) -> &'static str {
    match kind {
        Kind::Image => "adwaita/image-x-generic-symbolic.svg",
        Kind::Video => "adwaita/video-x-generic-symbolic.svg",
        Kind::Audio => "adwaita/audio-x-generic-symbolic.svg",
        Kind::Pdf => "adwaita/x-office-document-symbolic.svg",
    }
}

/// What's shown of a file before it's opened: its picture (a video's first frame, a PDF's first page) as a file's
/// bytes, that picture's size, how long it is, its sound's shape (0 to 1, PEAKS of them), its pages.
#[derive(Clone, Debug, Default)]
pub struct Preview {
    pub picture: Option<Arc<client_core::encoded::Encoded>>,
    pub size: (u32, u32),
    pub length: Duration,
    pub peaks: Vec<f32>,
    pub pages: usize,
}

/// A sound's shape is this many heights.
pub const PEAKS: usize = 48;

/// The file at path's preview, its picture at most tall pixels high. Slow: call it off the window's thread.
pub fn preview(path: &Path, kind: Kind, tall: u32) -> Result<Preview, String> {
    match kind {
        Kind::Image => picture(path, tall),
        Kind::Video => film(&Media::Here(path.to_owned()), tall),
        Kind::Audio => {
            let (length, peaks) = sound::shape(path)?;
            Ok(Preview { length, peaks, ..Preview::default() })
        }
        Kind::Pdf => {
            let (page, pages) = pdf::first(path, tall)?;
            Ok(Preview { size: page.dimensions(), pages, picture: Some(file_of(&page)?), ..Preview::default() })
        }
    }
}

/// A video's preview: of one on another host, only its index and its first frame are read. Slow, as preview is.
pub fn film(video: &Media, tall: u32) -> Result<Preview, String> {
    let first = crate::looping_video::first(video, tall)?;
    Ok(Preview { size: first.size, length: first.length, picture: Some(file_of(&first.picture)?), ..Preview::default() })
}

/// A picture's own bytes if they're small, or it moves; else a smaller one's.
fn picture(path: &Path, tall: u32) -> Result<Preview, String> {
    const SMALL: usize = 512 * 1024;
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    let format = image::guess_format(&data).map_err(|e| e.to_string())?;
    let size = match client_core::pictures::size(&data) {
        Some(size) => size,
        None => image::ImageReader::with_format(std::io::Cursor::new(&data), format).into_dimensions().map_err(|e| e.to_string())?,
    };
    if data.len() <= SMALL || format == image::ImageFormat::Gif {
        return Ok(Preview { picture: Some(Arc::new(data.into())), size, ..Preview::default() });
    }
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(&data), format);
    reader.limits(image::Limits::default());
    let mut whole = reader.decode().map_err(|e| e.to_string())?;
    whole.apply_orientation(client_core::pictures::turn(&data));
    let small = if size.1 > tall { whole.resize(u32::MAX, tall, image::imageops::FilterType::Triangle) } else { whole };
    Ok(Preview { picture: Some(file_of(&small.into_rgba8())?), size, ..Preview::default() })
}

/// A picture's pixels as a file's bytes (a JPEG where nothing shows through it, much the smaller).
fn file_of(image: &image::RgbaImage) -> Result<Arc<client_core::encoded::Encoded>, String> {
    let mut out = std::io::Cursor::new(Vec::new());
    let written = if image.pixels().all(|p| p.0[3] == 255) {
        let rgb = image::DynamicImage::ImageRgba8(image.clone()).into_rgb8();
        rgb.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88))
    } else {
        image.write_to(&mut out, image::ImageFormat::Png)
    };
    written.map_err(|e| e.to_string())?;
    Ok(Arc::new(out.into_inner().into()))
}

/// Played silently: a page drawn to a picture (BAUDE_SNAPSHOT_RENDER), a test.
pub fn silent() -> bool {
    cfg!(test) || std::env::var_os("BAUDE_SNAPSHOT_RENDER").is_some()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Half a second of a note, louder in its second half, as a .wav.
    pub(crate) fn wav(at: &Path) {
        let rate = 8000u32;
        let samples: Vec<i16> = (0..rate / 2)
            .map(|i| ((i as f32 * 0.35).sin() * if i < rate / 4 { 4000. } else { 16000. }) as i16)
            .collect();
        let bytes = samples.len() as u32 * 2;
        let mut out = Vec::new();
        out.extend(b"RIFF");
        out.extend((36 + bytes).to_le_bytes());
        out.extend(b"WAVEfmt ");
        out.extend(16u32.to_le_bytes());
        out.extend([1u16, 1].iter().flat_map(|n| n.to_le_bytes()));
        out.extend([rate, rate * 2].iter().flat_map(|n| n.to_le_bytes()));
        out.extend([2u16, 16].iter().flat_map(|n| n.to_le_bytes()));
        out.extend(b"data");
        out.extend(bytes.to_le_bytes());
        out.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
        std::fs::write(at, out).unwrap();
    }

    #[test]
    fn a_large_picture_is_kept_small() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        // (noise: a PNG of it isn't small)
        let mut n = 7u32;
        image::RgbaImage::from_fn(900, 600, |_, _| {
            n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            image::Rgba([(n >> 24) as u8, (n >> 16) as u8, (n >> 8) as u8, 255])
        })
        .save(&path)
        .unwrap();
        let got = preview(&path, Kind::Image, 200).unwrap();
        assert_eq!(got.size, (900, 600));
        assert_eq!(crate::picture::size(&got.picture.unwrap()), Some((300, 200)));
        assert!(preview(&dir.path().join("none.png"), Kind::Image, 200).is_err());
    }

    #[test]
    fn a_sounds_length_and_shape() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        wav(&path);
        let got = preview(&path, Kind::Audio, 0).unwrap();
        assert_eq!(got.length.as_millis(), 500);
        assert_eq!(got.peaks.len(), PEAKS);
        assert!(got.peaks[5] < 0.4 && got.peaks[40] > 0.9, "{:?}", got.peaks);
    }

    /// A made film's bytes, as another host gives them, which parts it's asked for kept.
    pub(crate) struct Far {
        bytes: Arc<[u8]>,
        pub(crate) asked: Arc<std::sync::Mutex<Vec<u64>>>,
        /// None given, once it's set, past the first quarter of it.
        pub(crate) held: Arc<std::sync::atomic::AtomicBool>,
        /// Only this many of its first bytes and its last END are ever given: what's asked for between never comes.
        only_ends: Option<u64>,
    }

    const START: u64 = 4 << 20;
    const END: u64 = 1 << 20;
    /// What the system's player may want of a film before it's open: what's fetched ahead of its first second.
    const AHEAD: u64 = 46 << 20;

    impl client_core::host_stream::Source for Far {
        fn part(&self, offset: u64, most: u64) -> std::pin::Pin<Box<dyn Future<Output = Result<client_core::host_stream::Part, client_core::host_stream::Trouble>> + Send>> {
            self.asked.lock().unwrap().push(offset);
            let (bytes, held) = (Arc::clone(&self.bytes), Arc::clone(&self.held));
            let never = self.only_ends.is_some_and(|start| offset >= start) && offset + most < bytes.len() as u64 - END;
            Box::pin(async move {
                if never {
                    std::future::pending::<()>().await;
                }
                while held.load(std::sync::atomic::Ordering::Relaxed) && offset > bytes.len() as u64 / 4 {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                let (from, to) = (offset as usize, bytes.len().min((offset + most) as usize));
                Ok(client_core::host_stream::Part { bytes: bytes[from..to].to_vec(), size: bytes.len() as u64 })
            })
        }
    }

    /// Ten seconds of film, ten frames each, a whole one every second, its index at its end; about 80 MB (each frame
    /// padded with a NAL unit a player passes over): more than's fetched ahead.
    pub(crate) fn film() -> Far {
        use openh264::{OpenH264API, encoder::{Encoder, EncoderConfig, IntraFramePeriod, Profile}, formats::YUVBuffer};
        let config = EncoderConfig::new().profile(Profile::Baseline).intra_frame_period(IntraFramePeriod::from_num_frames(10)).skip_frames(false);
        let mut encoder = Encoder::with_api_config(OpenH264API::from_source(), config).unwrap();
        let brand = |b: &str| b.parse().unwrap();
        let about = mp4::Mp4Config { major_brand: brand("isom"), minor_version: 512, compatible_brands: vec![brand("isom"), brand("avc1")], timescale: 1000 };
        let mut out = mp4::Mp4Writer::write_start(std::io::Cursor::new(Vec::new()), &about).unwrap();
        for n in 0..100u32 {
            let mut yuv = vec![128u8; 160 * 96 * 3 / 2];
            yuv[..160 * 96].fill(40 + n as u8);
            let coded = encoder.encode(&YUVBuffer::from_vec(yuv, 160, 96)).unwrap().to_vec();
            // (its NAL units, each after a start code)
            let starts: Vec<usize> = coded.windows(3).enumerate().filter(|(_, w)| *w == [0, 0, 1]).map(|(i, _)| i).collect();
            let units: Vec<&[u8]> = starts.iter().enumerate().map(|(i, from)| {
                let mut end = starts.get(i + 1).copied().unwrap_or(coded.len());
                while i + 1 < starts.len() && coded[end - 1] == 0 {
                    end -= 1;
                }
                &coded[from + 3..end]
            }).collect();
            let of = |kind: u8| units.iter().find(|u| u[0] & 31 == kind).map(|u| u.to_vec());
            if n == 0 {
                let media_conf = mp4::MediaConfig::AvcConfig(mp4::AvcConfig { width: 160, height: 96, seq_param_set: of(7).unwrap(), pic_param_set: of(8).unwrap() });
                out.add_track(&mp4::TrackConfig { track_type: mp4::TrackType::Video, timescale: 1000, language: "und".into(), media_conf }).unwrap();
            }
            let mut sample = Vec::new();
            let mut padding = vec![0xffu8; 800_000];
            padding[0] = 12;
            for unit in units.iter().copied().filter(|u| !matches!(u[0] & 31, 7 | 8)).chain([padding.as_slice()]) {
                sample.extend((unit.len() as u32).to_be_bytes());
                sample.extend(unit);
            }
            let is_sync = of(5).is_some();
            out.write_sample(1, &mp4::Mp4Sample { start_time: u64::from(n) * 100, duration: 100, rendering_offset: 0, is_sync, bytes: sample.into() }).unwrap();
        }
        out.write_end().unwrap();
        Far { bytes: out.into_writer().into_inner().into(), asked: Arc::default(), held: Arc::default(), only_ends: None }
    }

    /// It opened, on a runtime of its own (held for as long as it's used).
    pub(crate) fn far(film: Far) -> (tokio::runtime::Runtime, Stream) {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let stream = runtime.block_on(Stream::open(film, Path::new("/there/film.mp4"), "Desk")).unwrap();
        (runtime, stream)
    }

    /// Nothing in the middle was asked for: past what's fetched ahead of its first second, before to (a share of it).
    pub(crate) fn untouched(asked: &[u64], size: u64, to: f64) -> bool {
        !asked.iter().any(|at| *at > AHEAD && (*at as f64) < size as f64 * to)
    }

    /// Its first frame and how long it is come of its start and its index at its end alone: it's made though nothing
    /// between ever comes. (Not told by how many parts were asked for: the system's player reads on till it's stopped,
    /// further on a busy machine.)
    #[test]
    fn a_far_films_preview_takes_little_of_it() {
        let film = Far { only_ends: Some(START), ..film() };
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let stream = runtime.block_on(Stream::peek(film, Path::new("/there/film.mp4"), "Desk")).unwrap();
        assert!(stream.size() > 10 * (START + END));
        // (one that needs more of it fails here, not waits for good)
        let late = stream.clone();
        runtime.spawn(async move {
            tokio::time::sleep(Duration::from_secs(120)).await;
            late.close();
        });
        let made = super::film(&Media::There(stream.clone()), 48).unwrap();
        stream.close();
        assert_eq!((made.size.0 as f32 / made.size.1 as f32 * 10.).round(), (160f32 / 96. * 10.).round());
        assert_eq!(made.length.as_secs_f32().round(), 10.);
        assert_eq!(crate::picture::size(&made.picture.unwrap()), Some((80, 48)));
        // (one that's let go of while it's read stops what reads it)
        assert!(super::film(&Media::There(stream), 48).is_err());
    }

    /// The system's own player opens a host's film by its start and its index, wherever that is: it's open though nothing
    /// between ever comes. (Not told by what was asked for, as above.)
    #[cfg(target_os = "macos")]
    #[test]
    fn a_far_film_is_opened_by_its_ends() {
        let (runtime, stream) = far(Far { only_ends: Some(AHEAD), ..film() });
        // (one that needs more of it fails here, not waits for good)
        let late = stream.clone();
        runtime.spawn(async move {
            tokio::time::sleep(Duration::from_secs(120)).await;
            late.close();
        });
        if let Err(why) = video::open(&Media::There(stream.clone())) {
            panic!("{why}");
        }
        stream.close();
    }
}
