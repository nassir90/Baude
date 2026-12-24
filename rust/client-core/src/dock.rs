//! The app's logo in the accent on macOS's Dock tile (theming.follow_accent's): set from Baude's logo as the accent
//! changes, at once. Nothing elsewhere: the window icon and launchers carry it there (app_list).

/// The largest a Dock tile gets, in points: AppKit keeps a bitmap of the icon at its size, twice that a side and 8 bytes
/// a pixel, for as long as the app runs (8.4 MB at 512).
#[cfg(target_os = "macos")]
const TILE: f64 = 128.;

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
        image.setSize(objc2_foundation::NSSize::new(TILE, TILE));
        // SAFETY: on the main thread (mtm), with an image AppKit keeps its own reference to.
        unsafe { NSApplication::sharedApplication(mtm).setApplicationIconImage(Some(&image)) };
    }
}

#[cfg(not(target_os = "macos"))]
pub fn set_icon(_svg: &str) {}

/// The app brought to the front with its windows, as an app opened from the Dock is. Asked only to activate, macOS
/// (14 on) lets an app started by another (a terminal, a launcher, a restart) be left behind the window it was started
/// from: its windows are put in front regardless, then it's activated. On the main thread, once its windows are open.
#[cfg(target_os = "macos")]
pub fn bring_to_front() {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    for window in app.windows().iter() {
        window.orderFrontRegardless();
    }
    // (activate is macOS 14's; before it, activateIgnoringOtherApps does it)
    if objc2::runtime::NSObjectProtocol::respondsToSelector(&*app, objc2::sel!(activate)) {
        app.activate();
    } else {
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
    }
}

#[cfg(not(target_os = "macos"))]
pub fn bring_to_front() {}
