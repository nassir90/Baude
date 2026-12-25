//! WebView2's own picture of its page, what's on it now and no more (CapturePreview). The watcher keeps the page's own
//! size for input, even when the picture is smaller or the display is HiDPI.
use super::{Fut, Picture, shrunk, wry};
use tokio::sync::oneshot;
use webview2_com::{
    CapturePreviewCompletedHandler,
    Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_JPEG, COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
    },
};
use windows::Win32::{
    System::Com::{IStream, STREAM_SEEK_END, STREAM_SEEK_SET},
    UI::Shell::SHCreateMemStream,
};
use wry::WebViewExtWindows;

type Taken = oneshot::Receiver<windows::core::Result<()>>;

pub(super) fn picture(view: &wry::WebView, within: Option<(u32, u32)>) -> Fut<Result<Picture, String>> {
    let started = start(view, within.is_some());
    Box::pin(async move {
        let (stream, taken) = started.map_err(|e| e.to_string())?;
        taken.await.map_err(|_| "The browser tab closed")?.map_err(|e| e.to_string())?;
        let bytes = written(&stream).map_err(|e| e.to_string())?;
        client_core::lines::runtime()
            .spawn_blocking(move || {
                let pixels = image::load_from_memory(&bytes).map_err(|e| e.to_string())?.into_rgba8();
                let pixels = shrunk(pixels, within);
                Ok(Picture { width: pixels.width(), height: pixels.height(), rgba: pixels.into_raw() })
            })
            .await
            .map_err(|e| e.to_string())?
    })
}

/// The picture begun, on the page's own thread: where it's written, and word of it being done. moving: one of many,
/// taken quickly over exactly.
fn start(view: &wry::WebView, moving: bool) -> windows::core::Result<(IStream, Taken)> {
    let format = if moving {
        COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_JPEG
    } else {
        COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG
    };
    let (tx, rx) = oneshot::channel();
    let done = CapturePreviewCompletedHandler::create(Box::new(move |result| {
        let _ = tx.send(result);
        Ok(())
    }));
    // SAFETY: plain calls on the page's thread; the stream is kept by WebView2 till it's done, and by the caller.
    unsafe {
        let stream = SHCreateMemStream(None).ok_or_else(windows::core::Error::from_win32)?;
        view.webview().CapturePreview(format, &stream, &done)?;
        Ok((stream, rx))
    }
}

/// All that was written to stream.
fn written(stream: &IStream) -> windows::core::Result<Vec<u8>> {
    let (mut size, mut read) = (0u64, 0u32);
    // SAFETY: Read is given a buffer of the length it's told, and says how much of it it filled.
    unsafe {
        stream.Seek(0, STREAM_SEEK_END, Some(&mut size))?;
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let mut bytes = vec![0u8; size as usize];
        stream.Read(bytes.as_mut_ptr().cast(), bytes.len() as u32, Some(&mut read)).ok()?;
        bytes.truncate(read as usize);
        Ok(bytes)
    }
}
