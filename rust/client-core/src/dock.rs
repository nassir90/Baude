//! The app's logo in the accent on macOS's Dock tile (theming.follow_accent's): set from Baude's logo as the accent
//! changes, at once. Nothing elsewhere: the window icon and launchers carry it there (app_list).

/// The Dock tile drawn from svg (Baude's logo, its tile in the accent). On the main thread.
#[cfg(target_os = "macos")]
pub fn set_icon(svg: &str) {
    use objc2::{AllocAnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Some(png) = crate::app_list::icon_png(svg, 512, true) else {
        return;
    };
    let data = NSData::with_bytes(&png);
    if let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) {
        // SAFETY: on the main thread (mtm), with an image AppKit keeps its own reference to.
        unsafe { NSApplication::sharedApplication(mtm).setApplicationIconImage(Some(&image)) };
    }
}

#[cfg(not(target_os = "macos"))]
pub fn set_icon(_svg: &str) {}
