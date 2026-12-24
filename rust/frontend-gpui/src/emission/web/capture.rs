//! Capture only the webview viewport. The watcher keeps the original logical
//! viewport for input, even when the picture is smaller or the display is HiDPI.
use super::{Fut, Picture, wry};
use image::RgbaImage;

pub(super) fn picture(view: &wry::WebView, within: Option<(u32, u32)>) -> Fut<Result<Picture, String>> {
    let capture = viewport(view);
    Box::pin(async move {
        let mut pixels = capture.await?;
        if let Some((w, h)) = within
            && (pixels.width() > w || pixels.height() > h)
        {
            pixels = image::DynamicImage::ImageRgba8(pixels).thumbnail(w.max(1), h.max(1)).into_rgba8();
        }
        Ok(Picture { width: pixels.width(), height: pixels.height(), rgba: pixels.into_raw() })
    })
}

fn viewport(view: &wry::WebView) -> Fut<Result<RgbaImage, String>> {
    use webkit2gtk::{SnapshotOptions, SnapshotRegion, WebViewExt};
    use wry::WebViewExtUnix;
    let (tx, rx) = tokio::sync::oneshot::channel();
    view.webview().snapshot(SnapshotRegion::Visible, SnapshotOptions::NONE, None::<&gtk3::gio::Cancellable>, move |got| {
        let _ = tx.send(got);
    });
    Box::pin(async move {
        let surface = rx.await.map_err(|_| "The browser tab closed")?.map_err(|e| e.to_string())?;
        let image = surface.map_to_image(None).map_err(|e| e.to_string())?;
        let (w, h) = (image.width(), image.height());
        if w <= 0 || h <= 0 {
            return Err("The browser viewport is empty".into());
        }
        // GDK handles Cairo's native byte order and premultiplied alpha.
        let buf = gtk3::gdk::pixbuf_get_from_surface(&image, 0, 0, w, h).ok_or("Could not read the browser surface")?;
        let buf = if buf.has_alpha() { buf } else { buf.add_alpha(false, 0, 0, 0).map_err(|e| e.to_string())? };
        let mut rgba = Vec::with_capacity(w as usize * h as usize * 4);
        for row in buf.read_pixel_bytes().chunks(buf.rowstride() as usize) {
            rgba.extend_from_slice(&row[..w as usize * 4]);
        }
        RgbaImage::from_raw(w as u32, h as u32, rgba).ok_or_else(|| "Incomplete browser surface".into())
    })
}
