//! A picture macOS gives (a web view's snapshot, a video's frame) as RGBA pixels, drawn once into the buffer that's
//! kept: no TIFF or PNG of it made and read back.

use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo, CGImageByteOrderInfo, kCGColorSpaceSRGB};

/// Its pixels in sRGB, 8 bits each, any see-through part premultiplied; None if macOS won't draw it.
pub fn rgba(image: &CGImage) -> Option<image::RgbaImage> {
    let (w, h) = (CGImage::width(Some(image)), CGImage::height(Some(image)));
    let mut pixels = image::RgbaImage::new(u32::try_from(w).ok()?, u32::try_from(h).ok()?);
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))?;
    let layout = CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order32Big.0;
    // (the context's let go of before pixels, whose buffer it draws in)
    let context = unsafe { CGBitmapContextCreate(pixels.as_mut_ptr().cast(), w, h, 8, w * 4, Some(&space), layout) }?;
    let whole = CGRect { origin: CGPoint { x: 0., y: 0. }, size: CGSize { width: w as f64, height: h as f64 } };
    CGContext::draw_image(Some(&context), whole, Some(image));
    drop(context);
    Some(pixels)
}

/// Pixels (sRGB, any see-through part premultiplied) as a picture macOS draws; None if it won't make one.
pub fn image(mut pixels: image::RgbaImage) -> Option<objc2_core_foundation::CFRetained<CGImage>> {
    let (w, h) = (pixels.width() as usize, pixels.height() as usize);
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))?;
    let layout = CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order32Big.0;
    // (the picture's its own copy: the context and its buffer are let go of here)
    let context = unsafe { CGBitmapContextCreate(pixels.as_mut_ptr().cast(), w, h, 8, w * 4, Some(&space), layout) }?;
    objc2_core_graphics::CGBitmapContextCreateImage(Some(&context))
}

#[cfg(test)]
mod tests {
    use objc2::AllocAnyThread as _;
    use objc2_app_kit::NSBitmapImageRep;
    use objc2_foundation::NSData;

    #[test]
    fn a_picture_comes_back_pixel_for_pixel() {
        let made = image::RgbaImage::from_fn(7, 5, |x, y| image::Rgba([(x * 30) as u8, (y * 50) as u8, 200, 255]));
        let mut png = std::io::Cursor::new(Vec::new());
        made.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let rep = NSBitmapImageRep::initWithData(NSBitmapImageRep::alloc(), &NSData::with_bytes(png.get_ref())).unwrap();
        let got = super::rgba(&rep.CGImage().unwrap()).unwrap();
        assert_eq!(got.dimensions(), (7, 5));
        // (top row first, red first; a step either way for the colour match)
        assert!(got.pixels().zip(made.pixels()).all(|(a, b)| a.0.iter().zip(b.0).all(|(a, b)| a.abs_diff(b) <= 1)), "{got:?}");
        assert_eq!(super::rgba(&super::image(made.clone()).unwrap()).unwrap(), made);
    }
}
