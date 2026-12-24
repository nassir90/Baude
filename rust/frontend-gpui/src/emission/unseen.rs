//! A Bot's window put in where no one sees it while it's watched: WebKit draws a page in a window that's in (its
//! animations run, its timers aren't slowed to one a second, its picture changes), not one that never was. Out again
//! once no one's watching, its page then drawn only as the Bot's tools ask.

use gpui::Window;
use objc2::rc::Retained;
use objc2_app_kit::{NSView, NSWindow, NSWindowCollectionBehavior, NSWindowOrderingMode};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGWindowLevelForKey(key: i32) -> i32;
}
/// kCGDesktopWindowLevelKey.
const DESKTOP: i32 = 2;

/// window as AppKit has it: put in and taken out with nothing of GPUI's borrowed, as AppKit may size it on the spot,
/// which GPUI hears at once.
pub fn native(window: &Window) -> Option<Retained<NSWindow>> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let RawWindowHandle::AppKit(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw() else {
        return None;
    };
    unsafe { handle.ns_view.cast::<NSView>().as_ref() }.window()
}

/// In: see-through, clicked through, under everything at the desktop's level, out of Mission Control and window cycling.
pub fn put_in(win: &NSWindow) {
    win.setAlphaValue(0.0);
    win.setIgnoresMouseEvents(true);
    win.setHasShadow(false);
    win.setLevel(unsafe { CGWindowLevelForKey(DESKTOP) } as isize);
    win.setCollectionBehavior(
        NSWindowCollectionBehavior::Transient
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    win.orderWindow_relativeTo(NSWindowOrderingMode::Below, 0);
}

pub fn take_out(win: &NSWindow) {
    win.orderOut(None);
}

/// WebKit told not to take view's page for hidden because its window's covered (its own setting, not a public one:
/// asked for only if it's there).
pub fn never_covered(view: &gpui_kit::wry::WebView) {
    use gpui_kit::wry::WebViewExtMacOS;
    use objc2::{msg_send, runtime::{Bool, NSObjectProtocol}, sel};
    let view = view.webview();
    if view.respondsToSelector(sel!(_setWindowOcclusionDetectionEnabled:)) {
        let _: () = unsafe { msg_send![&view, _setWindowOcclusionDetectionEnabled: Bool::NO] };
    }
}
