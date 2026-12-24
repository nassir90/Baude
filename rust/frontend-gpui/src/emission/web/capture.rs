//! Capture only the webview viewport. The watcher keeps the original logical
//! viewport for input, even when the picture is smaller or the display is HiDPI.
use super::{Fut, Picture, wry};
use image::RgbaImage;

pub(super) fn picture(view: &wry::WebView, within: Option<(u32, u32)>) -> Fut<Result<Picture, String>> {
    use gtk3::cairo::Format;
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
        let alpha = match image.format() {
            Format::ARgb32 => true,
            Format::Rgb24 => false,
            other => return Err(format!("Unsupported browser surface format {other:?}")),
        };
        // Map only on GTK's thread. Hand off one owned copy, never the WebKit
        // surface or its borrowed bytes. Both supported formats use 32-bit words.
        let stride = image.stride() as usize;
        let mut bytes = Vec::new();
        image.with_data(|data| bytes.extend_from_slice(data)).map_err(|e| e.to_string())?;
        drop(image);
        drop(surface);
        client_core::lines::runtime()
            .spawn_blocking(move || convert(bytes, w as u32, h as u32, stride, alpha, within))
            .await
            .map_err(|e| e.to_string())?
    })
}

fn convert(
    mut bytes: Vec<u8>,
    w: u32,
    h: u32,
    stride: usize,
    alpha: bool,
    within: Option<(u32, u32)>,
) -> Result<Picture, String> {
    let row = w as usize * 4;
    if stride < row || bytes.len() < stride * h as usize {
        return Err("Incomplete browser surface".into());
    }
    if stride != row {
        for y in 1..h as usize {
            bytes.copy_within(y * stride..y * stride + row, y * row);
        }
    }
    bytes.truncate(row * h as usize);
    // thumbnail averages channels independently. Resize native words before
    // unpacking them, keeping alpha premultiplied until after filtering.
    let mut pixels = RgbaImage::from_raw(w, h, bytes).ok_or("Incomplete browser surface")?;
    if let Some((mw, mh)) = within
        && (w > mw || h > mh)
    {
        pixels = image::DynamicImage::ImageRgba8(pixels).thumbnail(mw.max(1), mh.max(1)).into_rgba8();
    }
    let (width, height) = pixels.dimensions();
    let mut rgba = pixels.into_raw();
    for pixel in rgba.chunks_exact_mut(4) {
        let [a, r, g, b] = u32::from_ne_bytes(pixel.try_into().unwrap()).to_be_bytes();
        let straight_rgba = match (alpha, a) {
            (false, _) | (_, 255) => [r, g, b, 255],
            (_, 0) => [0; 4],
            (_, a) => {
                let straight = |c: u8| ((c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8;
                [straight(r), straight(g), straight(b), a]
            }
        };
        pixel.copy_from_slice(&straight_rgba);
    }
    Ok(Picture { width, height, rgba })
}

#[test]
fn cairo_rows_are_tight_straight_rgba() {
    let words = [0x80004080u32, 0xdeadbeef, 0x00000000, 0xdeadbeef];
    let bytes = words.into_iter().flat_map(u32::to_ne_bytes).collect::<Vec<_>>();
    let image = convert(bytes.clone(), 1, 2, 8, true, None).unwrap();
    assert_eq!(image.rgba, [0, 128, 255, 128, 0, 0, 0, 0]);
    let opaque = convert(bytes.clone(), 1, 2, 8, false, None).unwrap();
    assert_eq!(opaque.rgba, [0, 64, 128, 255, 0, 0, 0, 255]);
    let small = convert(bytes, 1, 2, 8, false, Some((1, 1))).unwrap();
    assert_eq!((small.width, small.height), (1, 1));
    assert!(convert(vec![0; 7], 1, 2, 4, true, None).is_err());
}
