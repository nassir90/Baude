//! macOS's cursor shown for GTK's name for it (pointers.show's), and the magnifying glass over images. GDK tells macOS
//! a new cursor only for the window it was last told the pointer came into, and any leave (a popover's too) clears
//! that: from then on a widget's cursor changes and macOS still shows the old one, till the pointer leaves the window
//! and comes back. A head shows GTK's cursor through here on each move of the pointer. Nothing elsewhere.

/// macOS's cursor for GTK's name (None: one it has no cursor for) shown now, if it isn't already. On the main thread.
#[cfg(target_os = "macos")]
#[allow(deprecated)] // (the left-right and up-down arrows: what a divider and GTK's names want, on every macOS)
pub fn show(name: &str) {
    use objc2_app_kit::NSCursor;
    if objc2::MainThreadMarker::new().is_none() {
        return;
    }
    let cursor = match name {
        "pointer" => NSCursor::pointingHandCursor(),
        "text" => NSCursor::IBeamCursor(),
        "default" => NSCursor::arrowCursor(),
        "grab" => NSCursor::openHandCursor(),
        "grabbing" => NSCursor::closedHandCursor(),
        "crosshair" => NSCursor::crosshairCursor(),
        "ew-resize" | "col-resize" => NSCursor::resizeLeftRightCursor(),
        "ns-resize" | "row-resize" => NSCursor::resizeUpDownCursor(),
        "not-allowed" | "no-drop" => NSCursor::operationNotAllowedCursor(),
        "context-menu" => NSCursor::contextualMenuCursor(),
        "alias" => NSCursor::dragLinkCursor(),
        "copy" => NSCursor::dragCopyCursor(),
        "zoom-in" => zoom_in().unwrap_or_else(NSCursor::arrowCursor),
        // (one macOS has none of: the arrow, not the last one left showing)
        _ => NSCursor::arrowCursor(),
    };
    if cursor != NSCursor::currentCursor() {
        cursor.set();
    }
}

#[cfg(not(target_os = "macos"))]
pub fn show(_name: &str) {}

/// The magnifying glass: macOS's own (NSCursor.zoomInCursor, macOS 15 on), else the one it keeps as a file (vectors
/// and its hot spot, the lens's centre); made once.
#[cfg(target_os = "macos")]
fn zoom_in() -> Option<objc2::rc::Retained<objc2_app_kit::NSCursor>> {
    use objc2::{AllocAnyThread, ClassType, rc::Retained, sel};
    use objc2_app_kit::{NSCursor, NSImage};
    use objc2_foundation::{NSPoint, NSString};
    thread_local!(static MADE: Option<Retained<NSCursor>> = {
        // (a class method: asked of the metaclass)
        if NSCursor::class().metaclass().responds_to(sel!(zoomInCursor)) {
            Some(NSCursor::zoomInCursor())
        } else {
            const FOLDER: &str = "/System/Library/Frameworks/ApplicationServices.framework/Versions/A/Frameworks/HIServices.framework/Versions/A/Resources/cursors/zoomin";
            let info = std::fs::read_to_string(format!("{FOLDER}/info.plist")).unwrap_or_default();
            // (its info.plist's hotx, hoty: <key>hotx</key> <integer>12</integer>)
            let hot = |key: &str, or: f64| {
                info.split(&format!("<key>{key}</key>")).nth(1)
                    .and_then(|rest| rest.split('>').nth(1)?.split('<').next()?.trim().parse::<f64>().ok())
                    .unwrap_or(or)
            };
            NSImage::initWithContentsOfFile(NSImage::alloc(), &NSString::from_str(&format!("{FOLDER}/cursor.pdf")))
                .map(|image| NSCursor::initWithImage_hotSpot(NSCursor::alloc(), &image, NSPoint::new(hot("hotx", 12.0), hot("hoty", 11.0))))
        }
    });
    MADE.with(Clone::clone)
}

/// GDK asks macOS for the zoom-in cursor by a private number that shows the arrow now (+[gdkCoreCursor
/// gdkZoomInCursor]): that method made to give the magnifying glass. Once, with GTK loaded (the method's in it).
#[cfg(target_os = "macos")]
pub fn mend_zoom_cursor() {
    use objc2::{ffi, runtime::{AnyClass, Imp, Sel}, sel};
    let Some(core) = AnyClass::get(c"gdkCoreCursor") else { return };
    if zoom_in().is_none() {
        return;
    }
    extern "C-unwind" fn glass(_class: *mut AnyClass, _sel: Sel) -> *mut objc2_app_kit::NSCursor {
        // (kept alive by zoom_in's thread_local for as long as the app runs)
        zoom_in().map_or(std::ptr::null_mut(), |c| objc2::rc::Retained::as_ptr(&c) as *mut _)
    }
    // SAFETY: a class method taking no arguments and returning an object (types "@@:"), replaced with a function of
    // that shape; the metaclass is where class methods are.
    unsafe {
        let meta = ffi::object_getClass((core as *const AnyClass).cast());
        let imp: Imp = std::mem::transmute(glass as extern "C-unwind" fn(*mut AnyClass, Sel) -> *mut objc2_app_kit::NSCursor);
        ffi::class_replaceMethod(meta as *mut AnyClass, sel!(gdkZoomInCursor), imp, c"@@:".as_ptr());
    }
}

#[cfg(not(target_os = "macos"))]
pub fn mend_zoom_cursor() {}

/// GPUI's heads: the cursor GPUI asks for its vertical-text I-beam (a style no head's own views use; a web page's
/// vertical text (CSS writing-mode) in a page shown in the app shows the glass too, rare enough) made the magnifying glass,
/// so a picture that opens large shows it with that style (gpui_kit::text::PICTURE_CURSOR), GPUI setting and clearing
/// it as it does any of its own. Once, on the main thread.
#[cfg(target_os = "macos")]
pub fn glass_for_vertical_ibeam() {
    use objc2::{ClassType, ffi, runtime::{AnyClass, Imp, Sel}, sel};
    if zoom_in().is_none() {
        return;
    }
    extern "C-unwind" fn glass(_class: *mut AnyClass, _sel: Sel) -> *mut objc2_app_kit::NSCursor {
        // (kept alive by zoom_in's thread_local for as long as the app runs)
        zoom_in().map_or(std::ptr::null_mut(), |c| objc2::rc::Retained::as_ptr(&c) as *mut _)
    }
    // SAFETY: a class method taking no arguments and returning an object (types "@@:"), replaced with a function of
    // that shape; the metaclass is where class methods are.
    unsafe {
        let class = objc2_app_kit::NSCursor::class();
        let meta = ffi::object_getClass((class as *const AnyClass).cast());
        let imp: Imp = std::mem::transmute(glass as extern "C-unwind" fn(*mut AnyClass, Sel) -> *mut objc2_app_kit::NSCursor);
        ffi::class_replaceMethod(meta as *mut AnyClass, sel!(IBeamCursorForVerticalLayout), imp, c"@@:".as_ptr());
    }
}

#[cfg(not(target_os = "macos"))]
pub fn glass_for_vertical_ibeam() {}

/// Which of the app's windows macOS has key and main, and whether each takes the pointer's moves (a scene's look at
/// what a menu closing leaves behind).
#[cfg(target_os = "macos")]
pub fn windows_said() -> String {
    use objc2_app_kit::NSApplication;
    let Some(mtm) = objc2::MainThreadMarker::new() else { return String::new() };
    let app = NSApplication::sharedApplication(mtm);
    let key = app.keyWindow();
    let main = app.mainWindow();
    let mut out = Vec::new();
    for (n, w) in app.windows().iter().enumerate() {
        out.push(format!(
            "#{n} visible={} key={} main={} moves={} isKey={} canKey={}",
            w.isVisible(),
            key.as_deref().is_some_and(|k| std::ptr::eq(k, &*w)),
            main.as_deref().is_some_and(|m| std::ptr::eq(m, &*w)),
            w.acceptsMouseMovedEvents(),
            w.isKeyWindow(),
            w.canBecomeKeyWindow(),
        ));
    }
    out.join("; ")
}

#[cfg(not(target_os = "macos"))]
pub fn windows_said() -> String {
    String::new()
}

/// A pointer's move over the key window at (x, y) in its content (from its bottom left, AppKit's way), posted to the app
/// as macOS would send it, the real pointer left where it is (a scene's test of what the app does with moves).
#[cfg(target_os = "macos")]
pub fn post_move(x: f64, y: f64) {
    use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType};
    use objc2_foundation::NSPoint;
    let Some(mtm) = objc2::MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    // (the app's own window, focused or not: a scene runs while the Mac's used for other things)
    let Some(window) = app.keyWindow().or_else(|| app.mainWindow()).or_else(|| app.windows().iter().find(|w| w.isVisible())) else { return };
    let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        NSEventType::MouseMoved,
        NSPoint::new(x, y),
        NSEventModifierFlags::empty(),
        objc2_foundation::NSProcessInfo::processInfo().systemUptime(),
        window.windowNumber(),
        None,
        0,
        0,
        0.0,
    );
    if let Some(event) = event {
        app.postEvent_atStart(&event, false);
    }
}

#[cfg(not(target_os = "macos"))]
pub fn post_move(_x: f64, _y: f64) {}

/// A click of the left button at (x, y) in the key window's content (from its bottom left), posted as macOS sends
/// one, the real pointer left where it is (a scene's).
#[cfg(target_os = "macos")]
pub fn post_click(x: f64, y: f64) {
    post_buttons(x, y, true);
}

/// The left button let go at (x, y) alone (a scene's: what a press left held lets go).
#[cfg(target_os = "macos")]
pub fn post_release(x: f64, y: f64) {
    post_buttons(x, y, false);
}

#[cfg(target_os = "macos")]
fn post_buttons(x: f64, y: f64, press: bool) {
    use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType};
    use objc2_foundation::NSPoint;
    let Some(mtm) = objc2::MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    let Some(window) = app.keyWindow().or_else(|| app.mainWindow()).or_else(|| app.windows().iter().find(|w| w.isVisible())) else { return };
    let now = objc2_foundation::NSProcessInfo::processInfo().systemUptime();
    let kinds: &[(NSEventType, f32)] = if press { &[(NSEventType::LeftMouseDown, 1.0), (NSEventType::LeftMouseUp, 0.0)] } else { &[(NSEventType::LeftMouseUp, 0.0)] };
    for &(kind, pressure) in kinds {
        let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind,
            NSPoint::new(x, y),
            NSEventModifierFlags::empty(),
            now,
            window.windowNumber(),
            None,
            0,
            1,
            pressure,
        );
        if let Some(event) = event {
            app.postEvent_atStart(&event, false);
        }
    }
}

/// What macOS shows now, by the name show() takes (a scene's): "?" for one it doesn't know.
#[cfg(target_os = "macos")]
#[allow(deprecated)]
pub fn shown() -> &'static str {
    use objc2_app_kit::NSCursor;
    if objc2::MainThreadMarker::new().is_none() {
        return "?";
    }
    let now = NSCursor::currentCursor();
    for (name, c) in [
        ("text", NSCursor::IBeamCursor()),
        ("default", NSCursor::arrowCursor()),
        ("pointer", NSCursor::pointingHandCursor()),
        ("ew-resize", NSCursor::resizeLeftRightCursor()),
    ] {
        if now == c {
            return name;
        }
    }
    "?"
}

#[cfg(not(target_os = "macos"))]
pub fn shown() -> &'static str {
    ""
}

#[cfg(not(target_os = "macos"))]
pub fn post_click(_x: f64, _y: f64) {}

#[cfg(not(target_os = "macos"))]
pub fn post_release(_x: f64, _y: f64) {}

/// After a menu or popover closes: macOS sends no move (the pointer didn't), so GDK goes on taking the pointer to be
/// over the surface that's gone, and what's under it (its cursor, its hover, its clicks' target) isn't looked at again
/// till the pointer leaves the window and comes back. A move where the pointer is now is posted to the key window, as
/// a nudge of the mouse would send it.
#[cfg(target_os = "macos")]
pub fn nudge() {
    use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType};
    let Some(mtm) = objc2::MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    // (the app's main window, not whatever's key as it closes: the panel going away may still be)
    let Some(window) = app.mainWindow().or_else(|| app.keyWindow()) else { return };
    let screen = NSEvent::mouseLocation();
    let frame = window.frame();
    // (only with the pointer over it: elsewhere there's nothing to look at again)
    if screen.x < frame.origin.x
        || screen.y < frame.origin.y
        || screen.x >= frame.origin.x + frame.size.width
        || screen.y >= frame.origin.y + frame.size.height
    {
        return;
    }
    let at = window.convertPointFromScreen(screen);
    // (stamped now, as macOS stamps its own: never before the events around it)
    let now = objc2_foundation::NSProcessInfo::processInfo().systemUptime();
    let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        NSEventType::MouseMoved,
        at,
        NSEventModifierFlags::empty(),
        now,
        window.windowNumber(),
        None,
        0,
        0,
        0.0,
    );
    if let Some(event) = event {
        app.postEvent_atStart(&event, false);
    }
}

#[cfg(not(target_os = "macos"))]
pub fn nudge() {}

/// Where the real pointer is in the app's focused main window, from its top left (None: the app isn't the one in
/// use, or the pointer's outside that window). For pointers' watch: is the pointer moving over Baude.
#[cfg(target_os = "macos")]
pub fn pointer_in_focus() -> Option<(f64, f64)> {
    use objc2_app_kit::{NSApplication, NSEvent};
    let mtm = objc2::MainThreadMarker::new()?;
    let app = NSApplication::sharedApplication(mtm);
    if !app.isActive() {
        return None;
    }
    let window = app.keyWindow()?;
    if app.mainWindow().as_deref().is_none_or(|m| !std::ptr::eq(m, &*window)) {
        return None;
    }
    // (not with a button down: a drag or a window's resize, where GTK's told of no moves)
    if NSEvent::pressedMouseButtons() != 0 {
        return None;
    }
    let screen = NSEvent::mouseLocation();
    // (its content only: a title bar's moves aren't GTK's)
    let frame = window.contentRectForFrameRect(window.frame());
    let (x, y) = (screen.x - frame.origin.x, screen.y - frame.origin.y);
    (x >= 2.0 && y >= 2.0 && x < frame.size.width - 2.0 && y < frame.size.height - 2.0).then(|| (x, frame.size.height - y))
}

#[cfg(not(target_os = "macos"))]
pub fn pointer_in_focus() -> Option<(f64, f64)> {
    None
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    #[test]
    fn vertical_ibeam_is_the_glass() {
        let Some(glass) = super::zoom_in() else { return };
        super::glass_for_vertical_ibeam();
        let asked = objc2_app_kit::NSCursor::IBeamCursorForVerticalLayout();
        assert_eq!(objc2::rc::Retained::as_ptr(&asked), objc2::rc::Retained::as_ptr(&glass));
    }
}
