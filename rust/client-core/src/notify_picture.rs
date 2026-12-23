//! Native notification attachments, using the same measurements as the phone.
use crate::{app_list, prefs::token_px};
use image::{imageops, ImageFormat, RgbaImage};

/// Keep the returned file alive through delivery. The caller falls back to the
/// application icon on a missing or unusable picture.
pub fn picture(face: RgbaImage, badge_svg: Option<&str>) -> Option<tempfile::NamedTempFile> {
    let size = token_px("notification.picture") as u32;
    let badge = token_px("notification.badge") as u32;
    let gap = token_px("notification.badge-gap") as f32;
    let side = face.width().min(face.height());
    if side == 0 || size == 0 || badge >= size {
        return None;
    }
    let crop = imageops::crop_imm(&face, (face.width() - side) / 2, (face.height() - side) / 2, side, side);
    let mut out = imageops::resize(&*crop, size, size, imageops::FilterType::Lanczos3);
    let radius = size as f32 / 2.;
    let center = size as f32 - badge as f32 / 2.;
    for (x, y, pixel) in out.enumerate_pixels_mut() {
        let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
        let mut coverage = radius - (x - radius).hypot(y - radius);
        if badge_svg.is_some() {
            coverage = coverage.min((x - center).hypot(y - center) - badge as f32 / 2. - gap);
        }
        pixel[3] = (pixel[3] as f32 * (coverage + 0.5).clamp(0., 1.)).round() as u8;
    }
    if let Some(svg) = badge_svg {
        let logo = image::load_from_memory(&app_list::icon_png(svg, badge, false)?).ok()?.into_rgba8();
        let at = i64::from(size - badge);
        imageops::overlay(&mut out, &logo, at, at);
    }
    let mut file = tempfile::Builder::new().suffix(".png").tempfile().ok()?;
    out.write_to(&mut file, ImageFormat::Png).ok()?;
    Some(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_picture_is_cropped_and_badged_only_on_linux() {
        let face = RgbaImage::from_fn(400, 200, |x, _| image::Rgba([if x < 90 { 0 } else { 230 }, 80, 40, 255]));
        let logo = app_list::baude_logo(None);
        for badge in [None, Some(logo.as_str())] {
            let file = picture(face.clone(), badge).unwrap();
            let out = image::open(file.path()).unwrap().into_rgba8();
            assert_eq!(out.dimensions(), (128, 128));
            assert_eq!(out[(0, 0)][3], 0);
            assert_eq!(out[(8, 64)][0], 230);
            assert_eq!(out[(74, 102)][3], if badge.is_some() { 0 } else { 255 });
            if badge.is_some() {
                assert_ne!(out[(102, 102)], out[(64, 64)]);
            }
        }
    }
}
