//! The window captured for Send Feedback: GPUI can't draw itself to a picture, so the platform's own window capture
//! (xcap: X11/Wayland, macOS, Windows) takes it, by its title.

/// The window titled title as a PNG, and its size.
pub fn window_png(title: &str) -> Option<(Vec<u8>, i32, i32)> {
    let windows = xcap::Window::all().ok()?;
    let window = windows.into_iter().find(|w| w.title().is_ok_and(|t| t == title))?;
    let image = window.capture_image().ok()?;
    let (w, h) = (image.width() as i32, image.height() as i32);
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image).write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some((out.into_inner(), w, h))
}
