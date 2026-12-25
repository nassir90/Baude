//! A chat's pictures as it shows them: sized from the file's header at once, so the chat's
//! laid out right away; decoded off the main thread at the size it's shown at, not the file's (a screenshot thousands of
//! pixels wide, uploaded whole on its first paint, held a frame up for 80 ms). The large view decodes the original.

use crate::history::{ChatBlock, ToolCall, ToolImage};
use image::metadata::Orientation;
use std::{io::Read as _, path::Path, sync::Arc};

/// Visit only this pane's pictures, keeping the original allocations so a click
/// identifies one occurrence even when the same file was sent twice.
pub fn visit_chat_images<'a>(
    blocks: &'a [Arc<ChatBlock>],
    mut visit: impl FnMut(Option<&'a ToolCall>, &'a ToolImage),
) {
    for block in blocks {
        let mut tool_images = |tool: &'a ToolCall| {
            for image in &tool.images {
                visit(Some(tool), image);
            }
        };
        match block.as_ref() {
            ChatBlock::Tool(tool) => tool_images(tool),
            ChatBlock::Tools(run) => run.calls().for_each(tool_images),
            ChatBlock::Pictures(images) | ChatBlock::StartPrompt { images, .. } => {
                for image in images {
                    visit(None, image);
                }
            }
            _ => {}
        }
    }
}

/// The picture's own size as it's shown (a phone's photo turned the way its camera says it was held), from its header (no
/// decoding).
pub fn size(bytes: &[u8]) -> Option<(u32, u32)> {
    let s = imagesize::blob_size(bytes).ok()?;
    let (w, h) = (u32::try_from(s.width).ok()?, u32::try_from(s.height).ok()?);
    Some(if on_its_side(turn(bytes)) { (h, w) } else { (w, h) })
}

/// What's read of a file for its size and which way up it is.
const HEAD: u64 = 256 * 1024;

fn head_of(file: &Path) -> Option<Vec<u8>> {
    let mut head = Vec::new();
    std::fs::File::open(file).ok()?.take(HEAD).read_to_end(&mut head).ok()?;
    Some(head)
}

/// A picture file's own size as it's shown, from its header (blocking).
pub fn size_of(file: &Path) -> Option<(u32, u32)> {
    size(&head_of(file)?)
}

/// How a photo's to be turned to be the right way up, as its camera wrote in it (a JPEG's: what phones take).
pub fn turn(bytes: &[u8]) -> Orientation {
    // (its markers walked to the camera's own, whose text the image crate reads; the rest isn't looked at)
    let mut at = 2;
    while bytes.starts_with(&[0xff, 0xd8]) && bytes.get(at) == Some(&0xff) {
        let (Some(&mark), Some(&[a, b])) = (bytes.get(at + 1), bytes.get(at + 2..at + 4).and_then(|n| n.first_chunk::<2>())) else { break };
        let end = at + 2 + usize::from(u16::from_be_bytes([a, b]));
        if mark == 0xda {
            break;
        }
        if mark == 0xe1
            && let Some(exif) = bytes.get(at + 4..end).and_then(|c| c.strip_prefix(b"Exif\0\0"))
        {
            return Orientation::from_exif_chunk(exif).unwrap_or(Orientation::NoTransforms);
        }
        at = end;
    }
    Orientation::NoTransforms
}

fn on_its_side(turn: Orientation) -> bool {
    matches!(turn, Orientation::Rotate90 | Orientation::Rotate270 | Orientation::Rotate90FlipH | Orientation::Rotate270FlipH)
}

/// A picture decoded, the right way up. Slow: off the main thread.
pub fn decoded(bytes: &[u8]) -> Option<image::DynamicImage> {
    let mut picture = image::load_from_memory(bytes).ok()?;
    picture.apply_orientation(turn(bytes));
    Some(picture)
}

/// The picture decoded and made to fit in most_w × most_h (its shape kept; never made bigger): its size and its pixels,
/// RGBA, rows packed. Slow: off the main thread.
pub fn decoded_to_fit(bytes: &[u8], most_w: u32, most_h: u32) -> Option<(u32, u32, Vec<u8>)> {
    let picture = decoded(bytes)?;
    let (w, h) = (picture.width(), picture.height());
    let picture = if w > most_w || h > most_h { picture.thumbnail(most_w, most_h) } else { picture };
    let rgba = picture.to_rgba8();
    Some((rgba.width(), rgba.height(), rgba.into_raw()))
}

/// The picture own is, from the file it was read from, where that's the better copy (a tool's picture is made smaller, or
/// squeezed again, for the model): more pixels, or as many in more bytes, and still the same picture. None: own is as
/// good, or the file's something else by now (or isn't there). Reads and decodes both: off the main thread.
pub fn original(own: &[u8], file: &Path) -> Option<Vec<u8>> {
    let (w, h) = size(own)?;
    // (its header first: most are no better, and aren't read whole to say so)
    // (only a file: a pipe there would never end)
    if !file.is_file() {
        return None;
    }
    let told = size(&head_of(file)?);
    // (a notebook's or a PDF's picture: the file isn't one)
    if told.is_none() && crate::linked_media::Kind::of(file) != Some(crate::linked_media::Kind::Image) {
        return None;
    }
    if told.is_some_and(|(tw, _)| tw < w) {
        return None;
    }
    let data = std::fs::read(file).ok()?;
    let (fw, fh) = told.or_else(|| size(&data))?;
    if data == own || fw < w || (fw == w && data.len() <= own.len()) {
        return None;
    }
    let (shape, its) = (f64::from(w) / f64::from(h.max(1)), f64::from(fw) / f64::from(fh.max(1)));
    ((its - shape).abs() <= 0.02 * shape && same_picture(own, &data, w, h)).then_some(data)
}

/// Whether data, made w×h, is the picture small is: its colours within a little of small's on a grid across it (a file
/// written again since with another picture of the same shape isn't).
fn same_picture(small: &[u8], data: &[u8], w: u32, h: u32) -> bool {
    const GRID: u32 = 24;
    let (Some(a), Some(b)) = (decoded(small), decoded(data)) else { return false };
    let (a, b) = (a.to_rgb8(), b.thumbnail_exact(w, h).to_rgb8());
    if a.dimensions() != b.dimensions() {
        return false;
    }
    let at = |n: u32, side: u32| ((f64::from(n) + 0.5) * f64::from(side) / f64::from(GRID)) as u32;
    let far: u32 = (0..GRID)
        .flat_map(|y| (0..GRID).map(move |x| (at(x, w).min(w - 1), at(y, h).min(h - 1))))
        .map(|(x, y)| a.get_pixel(x, y).0.iter().zip(b.get_pixel(x, y).0).map(|(a, b)| u32::from(a.abs_diff(b))).sum::<u32>())
        .sum();
    far < 14 * GRID * GRID * 3
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sent_and_grouped_tool_pictures_keep_their_order_and_identity() {
        use super::visit_chat_images;
        use crate::history::{ChatBlock, ToolCall, ToolImage, ToolRun};
        use std::sync::Arc;

        let image = || ToolImage { media_type: "image/png".into(), data: Arc::new(png(2, 2).into()) };
        let tool = |id: &str, images| Arc::new(ChatBlock::Tool(ToolCall {
            id: id.into(), name: "Read".into(), input: serde_json::json!({}),
            description: String::new(), body: String::new(), output: None,
            images, failed: false, ended: true, interrupted: false, background: None,
        }));
        let sent = image();
        let repeated = image();
        let pair = [image(), image()];
        let blocks = [
            Arc::new(ChatBlock::Pictures(vec![sent.clone()])),
            Arc::new(ChatBlock::User("compare".into())),
            tool("single", vec![image()]),
            Arc::new(ChatBlock::Tools(ToolRun(vec![
                tool("first", pair.to_vec()),
                tool("empty", vec![]),
                tool("last", vec![image()]),
            ]))),
            Arc::new(ChatBlock::Pictures(vec![repeated.clone()])),
        ];
        let mut seen = Vec::new();
        visit_chat_images(&blocks, |tool, image| {
            seen.push((tool.map(|t| t.id.as_str()), &image.data));
        });
        assert_eq!(seen.iter().map(|p| p.0).collect::<Vec<_>>(),
            [None, Some("single"), Some("first"), Some("first"), Some("last"), None]);
        assert!(Arc::ptr_eq(seen[0].1, &sent.data));
        assert!(Arc::ptr_eq(seen[2].1, &pair[0].data));
        assert!(Arc::ptr_eq(seen[3].1, &pair[1].data));
        assert!(Arc::ptr_eq(seen[5].1, &repeated.data));
        assert!(!Arc::ptr_eq(seen[0].1, seen[5].1));
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(w, h).write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    /// A picture with something to tell it by: bands across it, seed's colour.
    fn drawn(w: u32, h: u32, seed: u8) -> image::RgbImage {
        image::RgbImage::from_fn(w, h, |x, y| {
            image::Rgb([(x * 255 / w) as u8, (y * 255 / h) as u8, seed])
        })
    }

    fn written(picture: &image::RgbImage, format: image::ImageFormat) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        picture.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    #[test]
    fn the_original_is_the_file_when_its_the_better_copy_of_the_same_picture() {
        use image::ImageFormat::{Jpeg, Png};
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("photo.png");
        let own = written(&drawn(400, 250, 90), Jpeg);
        // (not there)
        assert!(original(&own, &file).is_none());
        // (more pixels of the same)
        let big = written(&drawn(1600, 1000, 90), Png);
        std::fs::write(&file, &big).unwrap();
        assert_eq!(original(&own, &file).as_deref(), Some(&big[..]));
        // (the very same bytes, and a smaller one)
        assert!(original(&big, &file).is_none());
        std::fs::write(&file, written(&drawn(200, 125, 90), Png)).unwrap();
        assert!(original(&own, &file).is_none());
        // (another picture written there since; the same colours in another shape)
        std::fs::write(&file, written(&drawn(1600, 1000, 250), Png)).unwrap();
        assert!(original(&own, &file).is_none());
        std::fs::write(&file, written(&drawn(1600, 1200, 90), Png)).unwrap();
        assert!(original(&own, &file).is_none());
        // (as many pixels: only in more bytes)
        let less = written(&drawn(400, 250, 90), Jpeg);
        let mut same = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut same, 100).encode_image(&drawn(400, 250, 90)).unwrap();
        assert!(same.len() > less.len());
        std::fs::write(&file, &same).unwrap();
        assert_eq!(original(&less, &file).as_deref(), Some(&same[..]));
        std::fs::write(&file, &less).unwrap();
        assert_eq!(original(&same, &file), None);
        // (a page that isn't a picture)
        let page = dir.path().join("page.pdf");
        std::fs::write(&page, b"%PDF-1.7").unwrap();
        assert!(original(&own, &page).is_none());
    }

    /// A JPEG whose camera was held on its side (turn it right to see it as it was).
    fn held_sideways(picture: &image::RgbImage) -> Vec<u8> {
        let plain = written(picture, image::ImageFormat::Jpeg);
        let tiff = [b"MM\0\x2a\0\0\0\x08\0\x01".as_slice(), &[1, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0], &[0; 4]].concat();
        let exif = [b"Exif\0\0".as_slice(), &tiff].concat();
        let long = u16::try_from(exif.len() + 2).unwrap().to_be_bytes();
        [&plain[..2], &[0xff, 0xe1], &long, &exif, &plain[2..]].concat()
    }

    #[test]
    fn a_phones_photo_is_the_way_it_was_held() {
        let photo = held_sideways(&drawn(400, 250, 90));
        assert_eq!(size(&photo), Some((250, 400)));
        assert_eq!(decoded(&photo).map(|p| (p.width(), p.height())), Some((250, 400)));
        assert_eq!(size(&written(&drawn(400, 250, 90), image::ImageFormat::Jpeg)), Some((400, 250)));
        // (cut short, or not one: no way to turn it)
        assert!(matches!(turn(&photo[..8]), Orientation::NoTransforms));
        assert!(matches!(turn(b"\xff\xd8\xff"), Orientation::NoTransforms));
        // (made smaller for the model with its turn lost: not the picture that's shown, so what's held stays)
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("photo.jpg");
        std::fs::write(&file, held_sideways(&drawn(1600, 1000, 90))).unwrap();
        assert!(original(&written(&drawn(400, 250, 90), image::ImageFormat::Jpeg), &file).is_none());
        assert!(original(&photo, &file).is_some());
    }

    #[test]
    fn sized_from_the_header_and_fitted_when_decoded() {
        let big = png(4000, 500);
        assert_eq!(size(&big), Some((4000, 500)));
        let (w, h, px) = decoded_to_fit(&big, 1800, 720).unwrap();
        assert_eq!((w, h), (1800, 225));
        assert_eq!(px.len(), (w * h * 4) as usize);
        let small = png(100, 50);
        assert_eq!(decoded_to_fit(&small, 1800, 720).map(|(w, h, _)| (w, h)), Some((100, 50)));
    }
}
