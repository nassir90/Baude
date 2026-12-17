//! A window's place on the screen, kept across a restart (BaudeInternal#708). GTK4 leaves where a window goes to the
//! window manager and has no API to read or set it; on macOS the window is Cocoa's NSWindow, which has, so there it's
//! read and set through it. Elsewhere (Wayland, X11, Windows) it's None and the window manager places it.

use gtk4 as gtk;

/// Where window's top-left corner is: screen points from the main screen's top-left, y down (restart::WindowState's).
pub fn position(window: &gtk::Window) -> Option<(i32, i32)> {
    imp::position(window)
}

/// window's top-left corner put at at (as position gives it), once it's on screen; then maximized, if maximize (on
/// the screen it's put on).
pub fn place(window: &gtk::Window, at: (i32, i32), maximize: bool) {
    use gtk::prelude::*;
    let put = move |w: &gtk::Window| {
        imp::place(w, at);
        if maximize {
            w.maximize();
        }
    };
    if window.is_mapped() {
        put(window);
        return;
    }
    let handler: std::rc::Rc<std::cell::Cell<Option<gtk::glib::SignalHandlerId>>> = Default::default();
    let h = handler.clone();
    let id = window.connect_map(move |w| {
        put(w);
        if let Some(id) = h.take() {
            w.disconnect(id);
        }
    });
    handler.set(Some(id));
}

#[cfg(target_os = "macos")]
mod imp {
    use gtk::prelude::*;
    use gtk4 as gtk;
    use objc2::{
        Encode, Encoding, class, msg_send,
        runtime::AnyObject,
    };

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    struct Point {
        x: f64,
        y: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    struct Size {
        width: f64,
        height: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    struct Rect {
        origin: Point,
        size: Size,
    }
    // SAFETY: laid out as Core Graphics' CGPoint, CGSize and CGRect (two doubles; two of those).
    unsafe impl Encode for Point {
        const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
    }
    unsafe impl Encode for Size {
        const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
    }
    unsafe impl Encode for Rect {
        const ENCODING: Encoding = Encoding::Struct("CGRect", &[Point::ENCODING, Size::ENCODING]);
    }

    /// The window's NSWindow (None before it's realized).
    fn ns_window(window: &gtk::Window) -> Option<*mut AnyObject> {
        let surface = window.surface()?.downcast::<gdk4_macos::MacosSurface>().ok()?;
        let ns = surface.native() as *mut AnyObject;
        (!ns.is_null()).then_some(ns)
    }

    /// The main screen's height (Cocoa's y counts up from its bottom).
    fn main_height() -> Option<f64> {
        // SAFETY: NSScreen's class methods and NSArray's firstObject, on the main thread (GTK's).
        unsafe {
            let screens: *mut AnyObject = msg_send![class!(NSScreen), screens];
            let first: *mut AnyObject = msg_send![screens.as_ref()?, firstObject];
            let frame: Rect = msg_send![first.as_ref()?, frame];
            Some(frame.size.height)
        }
    }

    pub fn position(window: &gtk::Window) -> Option<(i32, i32)> {
        let ns = ns_window(window)?;
        // SAFETY: a live NSWindow GDK made for this window, asked on the main thread.
        let frame: Rect = unsafe { msg_send![ns.as_ref()?, frame] };
        let top = main_height()? - (frame.origin.y + frame.size.height);
        Some((frame.origin.x.round() as i32, top.round() as i32))
    }

    pub fn place(window: &gtk::Window, (x, y): (i32, i32)) {
        let (Some(ns), Some(height)) = (ns_window(window), main_height()) else { return };
        let at = Point { x: x as f64, y: height - y as f64 };
        // SAFETY: as position; setFrameTopLeftPoint: keeps it on a screen the way Cocoa does for any window.
        unsafe {
            if let Some(ns) = ns.as_ref() {
                let _: () = msg_send![ns, setFrameTopLeftPoint: at];
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use gtk4 as gtk;

    pub fn position(_window: &gtk::Window) -> Option<(i32, i32)> {
        None
    }

    pub fn place(_window: &gtk::Window, _at: (i32, i32)) {}
}
