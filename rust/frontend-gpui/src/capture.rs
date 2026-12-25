//! The window captured for Send Feedback: GPUI can't draw itself to a picture, so the screen under the window is
//! taken (its bounds on screen): X11's GetImage of the root window on Linux, macOS's own screencapture.

/// The screen under bounds (x, y, width, height in screen pixels) as a PNG, and its size.
pub fn window_png(bounds: (i32, i32, i32, i32)) -> Option<(Vec<u8>, i32, i32)> {
    let (x, y, w, h) = bounds;
    if w <= 0 || h <= 0 {
        return None;
    }
    let image = grab(x, y, w, h)?;
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image)
        .write_to(&mut out, image::ImageFormat::Png)
        .ok()?;
    Some((out.into_inner(), w, h))
}

#[cfg(target_os = "linux")]
fn grab(x: i32, y: i32, w: i32, h: i32) -> Option<image::RgbaImage> {
    use x11rb::connection::Connection;
    let (conn, screen) = x11rb::connect(None).ok()?;
    let root = conn.setup().roots[screen].root;
    x11_image(&conn, root, (x as i16, y as i16), (w as u16, h as u16))
}

/// An X11 window as it's on screen.
#[cfg(all(feature = "snapshot", target_os = "linux"))]
pub(crate) fn x11_window(id: u32) -> Option<image::RgbaImage> {
    use x11rb::protocol::xproto::ConnectionExt;
    let (conn, _) = x11rb::connect(None).ok()?;
    let size = conn.get_geometry(id).ok()?.reply().ok()?;
    x11_image(&conn, id, (0, 0), (size.width, size.height))
}

#[cfg(target_os = "linux")]
fn x11_image(
    conn: &impl x11rb::connection::Connection,
    of: u32,
    (x, y): (i16, i16),
    (w, h): (u16, u16),
) -> Option<image::RgbaImage> {
    use x11rb::protocol::xproto::{ConnectionExt, ImageFormat};
    let reply = conn.get_image(ImageFormat::Z_PIXMAP, of, x, y, w, h, !0).ok()?.reply().ok()?;
    let mut rgba = Vec::with_capacity(usize::from(w) * usize::from(h) * 4);
    for px in reply.data.chunks_exact(4) {
        rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
    }
    image::RgbaImage::from_raw(w.into(), h.into(), rgba)
}

#[cfg(target_os = "macos")]
fn grab(x: i32, y: i32, w: i32, h: i32) -> Option<image::RgbaImage> {
    let path = std::env::temp_dir().join(format!("baude-capture-{}.png", std::process::id()));
    let ok = std::process::Command::new("screencapture")
        .args(["-x", "-R", &format!("{x},{y},{w},{h}")])
        .arg(&path)
        .status()
        .ok()?
        .success();
    let image = ok.then(|| image::open(&path).ok()).flatten()?.to_rgba8();
    let _ = std::fs::remove_file(&path);
    Some(image)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn grab(_x: i32, _y: i32, _w: i32, _h: i32) -> Option<image::RgbaImage> {
    None
}
