//! Videos, sounds and PDFs shown and played in the app: what's shown of one before it's opened (preview), it being
//! played (play), its pages (pdf). Files on this machine; one on another host is brought here first
//! (client_core::host_files), but for a video played, which comes as it's played (client_core::host_stream).

#[cfg(target_os = "macos")]
#[path = "loader_mac.rs"]
mod loader;
#[cfg(any(test, not(target_os = "macos")))]
pub(crate) mod index;
pub mod pdf;
pub mod play;
mod sound;
#[cfg(target_os = "macos")]
#[path = "video_mac.rs"]
mod video;
#[cfg(not(target_os = "macos"))]
mod video;
// (the player where the system has none, checked on a Mac too)
#[cfg(all(test, target_os = "macos"))]
#[path = "video.rs"]
#[allow(dead_code)]
mod own_video;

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
    pub picture: Option<Arc<[u8]>>,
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
        Kind::Video => {
            let first = crate::looping_video::first(path, tall)?;
            Ok(Preview { size: first.size, length: first.length, picture: Some(file_of(&first.picture)?), ..Preview::default() })
        }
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
        return Ok(Preview { picture: Some(Arc::from(data)), size, ..Preview::default() });
    }
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(&data), format);
    reader.limits(image::Limits::default());
    let mut whole = reader.decode().map_err(|e| e.to_string())?;
    whole.apply_orientation(client_core::pictures::turn(&data));
    let small = if size.1 > tall { whole.resize(u32::MAX, tall, image::imageops::FilterType::Triangle) } else { whole };
    Ok(Preview { picture: Some(file_of(&small.into_rgba8())?), size, ..Preview::default() })
}

/// A picture's pixels as a file's bytes (a JPEG where nothing shows through it, much the smaller).
fn file_of(image: &image::RgbaImage) -> Result<Arc<[u8]>, String> {
    let mut out = std::io::Cursor::new(Vec::new());
    let written = if image.pixels().all(|p| p.0[3] == 255) {
        let rgb = image::DynamicImage::ImageRgba8(image.clone()).into_rgb8();
        rgb.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88))
    } else {
        image.write_to(&mut out, image::ImageFormat::Png)
    };
    written.map_err(|e| e.to_string())?;
    Ok(Arc::from(out.into_inner()))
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
}
