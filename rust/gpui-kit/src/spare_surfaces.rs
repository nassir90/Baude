//! What a window nobody can see gives back. Core Animation keeps three full-size drawables for every Metal layer
//! (about 21 MB each for a full-screen window on a Retina display), for as long as the window's open, though a covered,
//! minimised or hidden window draws nothing. The one last shown is kept (Mission Control and the window's return show
//! it); the spare ones go, and are made again by the first frames drawn once it's seen again.

use gpui::{App, Window};

/// How long a window's been out of sight before its spare drawables go: switching through windows remakes none.
#[cfg(target_os = "macos")]
const HIDDEN_FOR: std::time::Duration = std::time::Duration::from_secs(5);

/// Has window drop its spare drawables whenever it's been out of sight a while.
#[cfg(target_os = "macos")]
pub(crate) fn drop_when_hidden(window: &mut Window, _: &mut App) {
    let mut _waiting = None;
    window
        .observe_window_visibility(move |visibility, window, cx| {
            // (seen again before the wait's up: the wait's dropped, and nothing goes)
            _waiting = (!visibility.is_visible()).then(|| {
                window.spawn(cx, async move |cx| {
                    cx.background_executor().timer(HIDDEN_FOR).await;
                    let _ = cx.update(|window, _| {
                        if !window.is_visible() {
                            drop_spares(window);
                        }
                    });
                })
            });
        })
        .detach();
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn drop_when_hidden(_: &mut Window, _: &mut App) {}

#[cfg(target_os = "macos")]
fn drop_spares(window: &Window) {
    use objc2::{msg_send, rc::Retained, runtime::NSObject};
    use objc2_core_foundation::CGSize;
    use objc2_quartz_core::CAMetalLayer;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = HasWindowHandle::window_handle(window) else { return };
    let RawWindowHandle::AppKit(raw) = handle.as_raw() else { return };
    // SAFETY: gpui's own view of this live window, on the main thread (a window's update).
    let layer: Option<Retained<NSObject>> = unsafe { msg_send![raw.ns_view.as_ptr().cast::<NSObject>(), layer] };
    let Some(layer) = layer.and_then(|layer| layer.downcast::<CAMetalLayer>().ok()) else { return };
    let size = layer.drawableSize();
    if size.width <= 1. || size.height <= 1. {
        return;
    }
    // A layer lets go of drawables of another size only as it hands one out: a 1x1 one is taken, never shown, and the
    // size put back for the next frame.
    layer.setDrawableSize(CGSize::new(1., 1.));
    objc2::rc::autoreleasepool(|_| drop(layer.nextDrawable()));
    layer.setDrawableSize(size);
}
