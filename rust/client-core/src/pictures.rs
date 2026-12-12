//! A chat's pictures as it shows them (imageviews.FixedPicture): sized from the file's header at once, so the chat's
//! laid out right away; decoded off the main thread at the size it's shown at, not the file's (a screenshot thousands of
//! pixels wide, uploaded whole on its first paint, held a frame up for 80 ms). The large view decodes the original.

/// The picture's own size, from its header (no decoding).
pub fn size(bytes: &[u8]) -> Option<(u32, u32)> {
    let s = imagesize::blob_size(bytes).ok()?;
    Some((u32::try_from(s.width).ok()?, u32::try_from(s.height).ok()?))
}

/// The picture decoded and made to fit in most_w × most_h (its shape kept; never made bigger): its size and its pixels,
/// RGBA, rows packed. Slow: off the main thread.
pub fn decoded_to_fit(bytes: &[u8], most_w: u32, most_h: u32) -> Option<(u32, u32, Vec<u8>)> {
    let picture = image::load_from_memory(bytes).ok()?;
    let (w, h) = (picture.width(), picture.height());
    let picture = if w > most_w || h > most_h { picture.thumbnail(most_w, most_h) } else { picture };
    let rgba = picture.to_rgba8();
    Some((rgba.width(), rgba.height(), rgba.into_raw()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(w, h).write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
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
