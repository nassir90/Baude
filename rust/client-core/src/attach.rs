//! What's attached to a message as it's written: an image made one the API takes (a kind it reads, its longest side and
//! its bytes within the limits), a PDF as it is; anything else, of any size, a file for the chat's host (filesend.rs).

use std::{
    io::Read,
    path::{Path, PathBuf},
};

use crate::{filesend::GivenFile, inboxask::Attachment};

/// An attached image's longest side, in pixels: larger ones scaled down (the wire's IMAGE_EDGE_MAX).
pub const IMAGE_EDGE_MAX: u32 = 1568;
/// An attached image's bytes, at most (the wire's IMAGE_BYTES_MAX: 5 MB once base64-encoded).
pub const IMAGE_BYTES_MAX: usize = 3_750_000;
/// A PDF's bytes for it to go in the message, at most (a bigger one goes as a file).
pub const PDF_BYTES_MAX: usize = crate::inboxask::Attachment::BYTES;
/// A picture read to be made one the API takes, at most (a bigger one goes as a file).
const READ_MAX: u64 = 64 * 1024 * 1024;

const API_IMAGE_TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];

/// Something picked, pasted or dropped: what goes in the message itself, or a file sent to the chat's host for its agent
/// to open. A folder isn't sent: its path's said, to an agent on this machine.
#[derive(Debug)]
pub enum Picked {
    Attached(Attachment),
    File(GivenFile),
    Folder(PathBuf),
}

/// What a file is as it's attached; why it can't be, if it can't be read.
pub fn from_path(path: &Path) -> Result<Picked, String> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let unread = |e: std::io::Error| crate::filesend::unread(&name, &e);
    let meta = std::fs::metadata(path).map_err(unread)?;
    if meta.is_dir() {
        return Ok(Picked::Folder(path.to_owned()));
    }
    // (a pipe or a device has no end to send)
    if !meta.is_file() {
        return Err(unread(std::io::Error::from(std::io::ErrorKind::InvalidInput)));
    }
    let mut head = Vec::new();
    std::fs::File::open(path).and_then(|f| f.take(16).read_to_end(&mut head)).map_err(unread)?;
    let file = || Picked::File(GivenFile::new(name.clone(), meta.len(), path.to_owned()));
    let pdf = head.starts_with(b"%PDF");
    let most = if pdf { PDF_BYTES_MAX as u64 } else { READ_MAX };
    if meta.len() > most || !pdf && image::guess_format(&head).is_err() {
        return Ok(file());
    }
    let data = std::fs::read(path).map_err(unread)?;
    if pdf {
        return Ok(Picked::Attached(Attachment { name, media_type: "application/pdf".into(), data }));
    }
    Ok(image(name.clone(), data).map_or_else(|_| file(), Picked::Attached))
}

/// An image's bytes made one the API takes: as they are if they already are, else scaled
/// to IMAGE_EDGE_MAX and written as PNG, or as JPEG if that's too big.
pub fn image(name: String, data: Vec<u8>) -> Result<Attachment, String> {
    let format = image::guess_format(&data).map_err(|e| e.to_string())?;
    let media_type = format.to_mime_type().to_owned();
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(&data), format);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(512 * 1024 * 1024);
    reader.limits(limits);
    let decoded = reader.decode().map_err(|e| e.to_string())?;
    let (w, h) = (decoded.width(), decoded.height());
    if API_IMAGE_TYPES.contains(&media_type.as_str()) && w.max(h) <= IMAGE_EDGE_MAX && data.len() <= IMAGE_BYTES_MAX {
        return Ok(Attachment { name, media_type, data });
    }
    let scaled = if w.max(h) > IMAGE_EDGE_MAX {
        decoded.resize(IMAGE_EDGE_MAX, IMAGE_EDGE_MAX, image::imageops::FilterType::Lanczos3)
    } else {
        decoded
    };
    let mut png = Vec::new();
    scaled
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    if png.len() <= IMAGE_BYTES_MAX {
        return Ok(Attachment { name, media_type: "image/png".into(), data: png });
    }
    // (JPEG has no alpha: flattened onto white)
    let rgb = image::DynamicImage::ImageRgb8(flatten(&scaled.to_rgba8()));
    for quality in [90, 75, 60] {
        let mut jpg = Vec::new();
        let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, quality);
        rgb.write_with_encoder(encoder).map_err(|e| e.to_string())?;
        if jpg.len() <= IMAGE_BYTES_MAX {
            return Ok(Attachment { name, media_type: "image/jpeg".into(), data: jpg });
        }
    }
    Err("image too large even after compression".into())
}

fn flatten(rgba: &image::RgbaImage) -> image::RgbImage {
    image::RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0;
        let over = |c: u8| ((c as u32 * a as u32 + 255 * (255 - a as u32)) / 255) as u8;
        image::Rgb([over(r), over(g), over(b)])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_big_image_is_scaled_to_the_edge_and_a_small_one_kept() {
        let png = |w, h| {
            let mut out = Vec::new();
            image::DynamicImage::new_rgba8(w, h)
                .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
                .unwrap();
            out
        };
        let small = png(10, 10);
        assert_eq!(image("a.png".into(), small.clone()).unwrap().data, small);
        let big = image("b.png".into(), png(3000, 1500)).unwrap();
        let back = image::load_from_memory(&big.data).unwrap();
        assert_eq!((back.width(), back.height()), (1568, 784));
        assert!(image("c.txt".into(), b"hello".to_vec()).is_err());
    }

    /// What didn't go in the message went as its path, which is of no use to an agent on another machine
    /// (BaudeInternal#771).
    #[test]
    fn whatever_isnt_a_picture_or_a_pdf_the_model_reads_is_a_file_whatever_its_size() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str, head: &[u8], size: u64| {
            let path = dir.path().join(name);
            std::fs::write(&path, head).unwrap();
            // (sparse: no room taken)
            std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(size).unwrap();
            from_path(&path)
        };
        for (name, head, size) in [
            ("room.mp4", &b"\0\0\0\x20ftypisom"[..], 3_000_000_000),
            ("notes.txt", b"hello", 5),
            ("empty", b"", 0),
            ("book.pdf", b"%PDF-1.4", PDF_BYTES_MAX as u64 + 1),
            ("broken.png", b"\x89PNG\r\n\x1a\n", 100),
        ] {
            let Ok(Picked::File(file)) = at(name, head, size) else { panic!("{name} is a file") };
            assert_eq!((file.name.as_str(), file.size), (name, size));
        }
        assert!(matches!(at("a.pdf", b"%PDF-1.4", 100), Ok(Picked::Attached(a)) if a.media_type == "application/pdf"));
        assert!(matches!(from_path(dir.path()), Ok(Picked::Folder(_))));
        assert!(from_path(&dir.path().join("gone.mp4")).unwrap_err().contains("gone.mp4"));
    }
}
