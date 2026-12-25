//! The app's logo in the accent on macOS's Dock tile: set from Baude's logo as the accent
//! changes, at once. Nothing elsewhere: the window icon and launchers carry it there (app_list).
//! And whether this run has a tile at all: a test's, a scene's, a render's or a bench's has none.

use std::sync::atomic::{AtomicBool, Ordering};

/// Set (to anything) for an app started by a test or a script: kept_off.
pub const NO_DOCK: &str = "BAUDE_NO_DOCK";

static KEPT_OFF: AtomicBool = AtomicBool::new(false);

/// This run kept off the Dock from here on: asked before the app's made (frontend_gpui::app_window::application).
pub fn keep_off() {
    KEPT_OFF.store(true, Ordering::Relaxed);
}

/// Whether this run is somebody's test, not somebody's app: it gets no tile on the Dock and no menu bar, and never
/// takes the keyboard from the app in front. A scene's or a picture's always is (--snapshot, BAUDE_SNAPSHOT_RENDER);
/// anything else that starts an app by itself sets BAUDE_NO_DOCK.
pub fn kept_off() -> bool {
    KEPT_OFF.load(Ordering::Relaxed)
        || crate::links::kept_in().is_some()
        || std::env::var_os("BAUDE_SNAPSHOT_RENDER").is_some()
        || std::env::var_os(NO_DOCK).is_some()
}

/// What this run starts in its own place is a test's if it is.
pub fn hand_on(command: &mut std::process::Command) {
    if kept_off() {
        command.env(NO_DOCK, "1");
    }
}

/// Whether the Dock would keep a tile for this process (own, its program) once it's been replaced by program: it goes by
/// the program's file, so for one at another path it adds a second tile, and at the end takes only one of the two away.
/// The other stays, for an app that's gone, till it's clicked. (An app in a bundle's kept to one, wherever the next is.)
#[cfg(any(target_os = "macos", test))]
fn leaves_a_tile(own: &std::path::Path, program: &std::path::Path) -> bool {
    let real = |path: &std::path::Path| path.canonicalize().unwrap_or_else(|_| path.to_owned());
    !own.components().any(|c| c.as_os_str().to_string_lossy().ends_with(".app")) && real(own) != real(program)
}

/// This process about to be replaced by program (a restart, an update): its tile taken off the Dock first where the Dock
/// would keep it (leaves_a_tile). What's started puts up its own. Dropped (it couldn't be replaced), the tile's put back.
/// (With whether it was the app in front: it's put back there too.)
pub struct OffDock(#[cfg(target_os = "macos")] Option<(objc2::rc::Retained<objc2_app_kit::NSApplication>, bool)>);

impl OffDock {
    #[cfg(target_os = "macos")]
    pub fn take(program: &std::path::Path) -> Self {
        use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy as Policy};
        #[link(name = "AppKit", kind = "framework")]
        unsafe extern "C" {
            static NSApp: *const NSApplication;
        }
        if !std::env::current_exe().is_ok_and(|own| leaves_a_tile(&own, program)) {
            return Self(None);
        }
        // (none made yet, as at a start that goes onto a newer version: no tile, and one isn't to be made here, as
        // GPUI's is of a class of its own)
        // SAFETY: AppKit's own, written once, on the main thread, which this is.
        if objc2::MainThreadMarker::new().is_none() || unsafe { NSApp }.is_null() {
            return Self(None);
        }
        // SAFETY: not null, and it lives as long as the process.
        let app = unsafe { objc2::rc::Retained::retain(NSApp.cast_mut()) };
        let front = app.as_ref().is_some_and(|app| app.isActive());
        Self(app.filter(|app| app.activationPolicy() == Policy::Regular && app.setActivationPolicy(Policy::Accessory)).map(|app| (app, front)))
    }

    #[cfg(not(target_os = "macos"))]
    pub fn take(_program: &std::path::Path) -> Self {
        Self()
    }
}

#[cfg(target_os = "macos")]
impl Drop for OffDock {
    fn drop(&mut self) {
        if let Some((app, front)) = &self.0 {
            app.setActivationPolicy(objc2_app_kit::NSApplicationActivationPolicy::Regular);
            if *front {
                bring_to_front();
            }
        }
    }
}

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
    if kept_off() {
        return;
    }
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

#[cfg(test)]
#[test]
fn only_a_bare_program_going_onto_another_path_leaves_a_tile() {
    let leaves = |own: &str, program: &str| leaves_a_tile(own.as_ref(), program.as_ref());
    assert!(leaves("/none/apps/1001/baude", "/none/apps/1002/baude"));
    assert!(!leaves("/none/apps/1001/baude", "/none/apps/1001/baude"));
    assert!(!leaves("/none/1001/Baude.app/Contents/MacOS/baude", "/none/1002/Baude.app/Contents/MacOS/baude"));
}
