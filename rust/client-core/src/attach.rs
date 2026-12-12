//! What's attached to a message as it's written (chatinput.Attachment): an image made one the API takes (a kind it
//! reads, its longest side and its bytes within the limits), a PDF as it is, anything else its path in the message.

use std::path::{Path, PathBuf};

use crate::inboxask::Attachment;

/// An attached image's longest side, in pixels: larger ones scaled down (the wire's IMAGE_EDGE_MAX).
pub const IMAGE_EDGE_MAX: u32 = 1568;
/// An attached image's bytes, at most (the wire's IMAGE_BYTES_MAX: 5 MB once base64-encoded).
pub const IMAGE_BYTES_MAX: usize = 3_750_000;
/// An attached PDF's bytes, at most.
pub const PDF_BYTES_MAX: usize = crate::inboxask::Attachment::BYTES;
/// A picture read to be made one the API takes, at most (a bigger file goes as its path).
const READ_MAX: u64 = 64 * 1024 * 1024;

const API_IMAGE_TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];

/// A file picked, pasted or dropped: attached, or (not an image or a PDF, or one that couldn't be read) its path, put
/// in the message.
#[derive(Debug)]
pub enum Picked {
    Attached(Attachment),
    Path(PathBuf),
}

/// What a file is as it's attached.
pub fn from_path(path: &Path) -> Picked {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // (a file too big to be one isn't read at all, nor one that isn't an image or a PDF by its first bytes)
    let small = std::fs::metadata(path).is_ok_and(|m| m.len() <= READ_MAX);
    let head = small.then(|| std::fs::File::open(path).ok()).flatten().and_then(|mut f| {
        use std::io::Read;
        let mut head = [0u8; 16];
        f.read_exact(&mut head).ok().map(|()| head)
    });
    let Some(head) = head else { return Picked::Path(path.to_owned()) };
    if !head.starts_with(b"%PDF") && image::guess_format(&head).is_err() {
        return Picked::Path(path.to_owned());
    }
    let Ok(data) = std::fs::read(path) else { return Picked::Path(path.to_owned()) };
    if data.starts_with(b"%PDF") && data.len() <= PDF_BYTES_MAX {
        return Picked::Attached(Attachment { name, media_type: "application/pdf".into(), data });
    }
    match image(name, data) {
        Ok(attachment) => Picked::Attached(attachment),
        Err(_) => Picked::Path(path.to_owned()),
    }
}

/// An image's bytes made one the API takes (chatinput.prepare_image): as they are if they already are, else scaled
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
}
