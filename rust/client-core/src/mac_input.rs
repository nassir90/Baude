//! Real input given to a page on macOS (emissionmac.MacWeb's): AppKit's own events made and sent to its view (a
//! WKWebView, or any NSView), so a site sees what a person's mouse and keys do (isTrusted), not events a script made.
//! A mouse's (moved, pressed, dragged), a key's (named, or a character typed), a wheel's. Both Emissions' (GTK's
//! mac.rs, GPUI's web.rs). On the main thread.

#![cfg(target_os = "macos")]

use std::ffi::c_void;

use objc2::{
    msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, Bool, Sel},
    sel,
};
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType, NSView};
use objc2_foundation::{NSArray, NSPoint, NSRect, NSString};

pub const SHIFT: usize = 1 << 17;
pub const CTRL: usize = 1 << 18;
pub const ALT: usize = 1 << 19;
pub const CMD: usize = 1 << 20;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventCreateScrollWheelEvent2(source: *const c_void, units: u32, count: u32, w1: i32, w2: i32, w3: i32) -> *mut c_void;
    fn CGEventSetLocation(event: *mut c_void, at: NSPoint);
    fn CGEventSetIntegerValueField(event: *mut c_void, field: u32, value: i64);
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: *mut c_void);
}

/// A CGEvent as AppKit's eventWithCGEvent: takes it (its type said, as objc2's checked sends want).
#[repr(transparent)]
struct CgEvent(*mut c_void);

// SAFETY: a pointer to CoreGraphics' opaque __CGEvent struct, as AppKit's headers declare it.
unsafe impl objc2::Encode for CgEvent {
    const ENCODING: objc2::Encoding = objc2::Encoding::Pointer(&objc2::Encoding::Struct("__CGEvent", &[]));
}

fn ns(text: &str) -> Retained<NSString> {
    NSString::from_str(text)
}

/// The modifier keys' flags (shift, ctrl, alt, cmd).
pub fn mod_flags(mods: &[String]) -> usize {
    mods.iter()
        .map(|m| match m.as_str() {
            "shift" => SHIFT,
            "ctrl" => CTRL,
            "alt" => ALT,
            "cmd" | "meta" => CMD,
            _ => 0,
        })
        .fold(0, |a, b| a | b)
}

/// A named key's code and what it types.
pub fn mac_key(name: &str) -> Option<(u16, String)> {
    let (code, chars) = match name {
        "Enter" | "Return" => (36, "\r"),
        "Tab" => (48, "\t"),
        "Space" => (49, " "),
        "Backspace" => (51, "\u{7f}"),
        "Escape" => (53, "\u{1b}"),
        "Delete" => (117, "\u{f728}"),
        "Left" | "ArrowLeft" => (123, "\u{f702}"),
        "Right" | "ArrowRight" => (124, "\u{f703}"),
        "Down" | "ArrowDown" => (125, "\u{f701}"),
        "Up" | "ArrowUp" => (126, "\u{f700}"),
        "Home" => (115, "\u{f729}"),
        "End" => (119, "\u{f72b}"),
        "PageUp" => (116, "\u{f72c}"),
        "PageDown" => (121, "\u{f72d}"),
        _ => return None,
    };
    Some((code, chars.to_string()))
}

/// A US keyboard's key code for a character.
pub fn char_code(c: char) -> u16 {
    const KEYS: &str = "asdfhgzxcv bqweryt123465=97-80]ou[ip lj'k;\\,/nm.";
    if c == '`' {
        return 50;
    }
    KEYS.chars().position(|k| k == c && k != ' ').map_or(0, |i| i as u16)
}

/// The key a shifted character's typed with, on a US keyboard.
pub fn unshifted(c: char) -> Option<char> {
    const SHIFTED: &str = "!@#$%^&*()_+{}|:\"<>?~";
    const BASE: &str = "1234567890-=[]\\;',./`";
    SHIFTED.chars().position(|s| s == c).and_then(|i| BASE.chars().nth(i))
}

/// The editing a key runs in a window that isn't key (only Return's comes with its events there).
pub fn mac_command(name: &str, mods: &[&str]) -> Option<Sel> {
    Some(match (name, mods) {
        ("Enter", []) => sel!(insertNewline:),
        ("a", ["cmd"]) => sel!(selectAll:),
        ("c", ["cmd"]) => sel!(copy:),
        ("x", ["cmd"]) => sel!(cut:),
        ("v", ["cmd"]) => sel!(paste:),
        ("z", ["cmd"]) => sel!(undo:),
        ("z", ["cmd", "shift"]) => sel!(redo:),
        ("Left", ["cmd"]) => sel!(moveToBeginningOfLine:),
        ("Right", ["cmd"]) => sel!(moveToEndOfLine:),
        ("Up", ["cmd"]) => sel!(moveToBeginningOfDocument:),
        ("Down", ["cmd"]) => sel!(moveToEndOfDocument:),
        _ => return None,
    })
}

fn uptime() -> f64 {
    unsafe {
        let info: Retained<AnyObject> = msg_send![AnyClass::get(c"NSProcessInfo").unwrap(), processInfo];
        msg_send![&info, systemUptime]
    }
}

/// (x, y) on the page (CSS pixels from its top left) in its window's terms.
fn in_window(view: &NSView, x: f64, y: f64) -> NSPoint {
    let p = NSPoint::new(x, if view.isFlipped() { y } else { view.bounds().size.height - y });
    view.convertPoint_toView(p, None)
}

fn mouse(view: &NSView, kind: NSEventType, x: f64, y: f64, count: isize, flags: usize) -> Option<Retained<NSEvent>> {
    let number = view.window().map_or(0, |w| w.windowNumber());
    NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        kind,
        in_window(view, x, y),
        NSEventModifierFlags(flags),
        uptime(),
        number,
        None,
        0,
        count,
        if matches!(kind, NSEventType::MouseMoved | NSEventType::LeftMouseDragged) { 0.0 } else { 1.0 },
    )
}

/// event given to view as its sel (mouseDown:, keyDown:…), as AppKit gives it.
pub fn send(view: &NSView, sel: Sel, event: Option<Retained<NSEvent>>) {
    if let Some(event) = event {
        let _: *mut AnyObject = unsafe { msg_send![view, performSelector: sel, withObject: &*event] };
    }
}

fn key_event(view: &NSView, kind: NSEventType, chars: &str, plain: &str, code: u16, flags: usize) -> Option<Retained<NSEvent>> {
    let number = view.window().map_or(0, |w| w.windowNumber());
    NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        kind,
        NSPoint::new(0.0, 0.0),
        NSEventModifierFlags(flags),
        uptime(),
        number,
        None,
        &ns(chars),
        &ns(plain),
        false,
        code,
    )
}

/// Whether view's window has the keys (a key's own events reach a page only there; elsewhere its editing's run).
pub fn keyed(view: &NSView) -> bool {
    view.window().is_some_and(|w| w.isKeyWindow())
}

/// keys sent with view its window's first responder (given back to whatever had them after).
pub fn keys_here<T>(view: &NSView, f: impl FnOnce() -> T) -> T {
    let Some(win) = view.window() else { return f() };
    let before = win.firstResponder();
    let mine = before
        .as_ref()
        .is_some_and(|r| std::ptr::eq(Retained::as_ptr(r) as *const c_void, view as *const NSView as *const c_void));
    if mine {
        return f();
    }
    win.makeFirstResponder(Some(view));
    let got = f();
    if let Some(b) = before {
        win.makeFirstResponder(Some(&b));
    }
    got
}

pub fn move_to(view: &NSView, x: f64, y: f64) {
    send(view, sel!(mouseMoved:), mouse(view, NSEventType::MouseMoved, x, y, 0, 0));
}

/// A press (left, middle, right) at (x, y): count times, or held press_ms.
pub fn click(view: &NSView, x: f64, y: f64, button: &str, count: u32, mods: &[String], press_ms: Option<u64>) {
    let flags = mod_flags(mods);
    let (down, up, dsel, usel) = match button {
        "middle" => (NSEventType::OtherMouseDown, NSEventType::OtherMouseUp, sel!(otherMouseDown:), sel!(otherMouseUp:)),
        "right" => (NSEventType::RightMouseDown, NSEventType::RightMouseUp, sel!(rightMouseDown:), sel!(rightMouseUp:)),
        _ => (NSEventType::LeftMouseDown, NSEventType::LeftMouseUp, sel!(mouseDown:), sel!(mouseUp:)),
    };
    move_to(view, x, y);
    match press_ms {
        Some(ms) => {
            send(view, dsel, mouse(view, down, x, y, 1, flags));
            std::thread::sleep(std::time::Duration::from_millis(ms.min(5000)));
            send(view, usel, mouse(view, up, x, y, 1, flags));
        }
        None => {
            for n in 1..=count.max(1) as isize {
                send(view, dsel, mouse(view, down, x, y, n, flags));
                send(view, usel, mouse(view, up, x, y, n, flags));
            }
        }
    }
}

/// The left button held along path.
pub fn drag(view: &NSView, path: &[(f64, f64)]) {
    let Some(&(x, y)) = path.first() else { return };
    move_to(view, x, y);
    send(view, sel!(mouseDown:), mouse(view, NSEventType::LeftMouseDown, x, y, 1, 0));
    let mut last = (x, y);
    for &(x, y) in &path[1..] {
        send(view, sel!(mouseDragged:), mouse(view, NSEventType::LeftMouseDragged, x, y, 1, 0));
        last = (x, y);
    }
    send(view, sel!(mouseUp:), mouse(view, NSEventType::LeftMouseUp, last.0, last.1, 1, 0));
}

/// A named key (Enter, Left…) or a character's, with mods, given to view (its window's first responder meanwhile).
pub fn key(view: &NSView, name: &str, mods: &[String]) -> Result<(), String> {
    keys_here(view, || real_key(view, name, mods))
}

fn real_key(view: &NSView, name: &str, mods: &[String]) -> Result<(), String> {
    let (code, chars) = match mac_key(name) {
        Some(k) => k,
        None if name.chars().count() == 1 => {
            let c = name.chars().next().unwrap_or(' ');
            (char_code(c.to_ascii_lowercase()), name.to_string())
        }
        None => return Err(format!("no key {name}")),
    };
    let flags = mod_flags(mods);
    let shown = if mods.iter().any(|m| m == "shift") && chars.chars().count() == 1 { chars.to_uppercase() } else { chars.clone() };
    let mut sorted: Vec<&str> = mods.iter().map(String::as_str).collect();
    sorted.sort_unstable();
    let command = mac_command(name, &sorted);
    let keyed = keyed(view);
    if mods.iter().any(|m| m == "cmd") {
        if keyed {
            let took: Bool = match key_event(view, NSEventType::KeyDown, &shown, &chars, code, flags) {
                Some(e) => unsafe { msg_send![view, performKeyEquivalent: &*e] },
                None => Bool::NO,
            };
            if took.as_bool() {
                return Ok(());
            }
        }
        // A child WKWebView has no undo: or redo: action. Like AppKit's Edit
        // menu, use its undo manager while this page is first responder.
        if command == Some(sel!(undo:)) || command == Some(sel!(redo:)) {
            if let Some(manager) = view.undoManager() {
                if command == Some(sel!(undo:)) && manager.canUndo() {
                    manager.undo();
                } else if command == Some(sel!(redo:)) && manager.canRedo() {
                    manager.redo();
                }
            }
        } else if let Some(c) = command {
            let _: () = unsafe { msg_send![view, doCommandBySelector: c] };
        }
        return Ok(());
    }
    send(view, sel!(keyDown:), key_event(view, NSEventType::KeyDown, &shown, &chars, code, flags));
    send(view, sel!(keyUp:), key_event(view, NSEventType::KeyUp, &shown, &chars, code, flags));
    if let Some(c) = command
        && !keyed
    {
        let _: () = unsafe { msg_send![view, doCommandBySelector: c] };
    }
    Ok(())
}

/// ch typed (its key pressed, shifted as a US keyboard has it): true, done.
pub fn type_char(view: &NSView, ch: char) -> bool {
    if ch == '\n' {
        return key(view, "Enter", &[]).is_ok();
    }
    let base = unshifted(ch).unwrap_or(ch.to_ascii_lowercase());
    let code = if ch == ' ' { 49 } else { char_code(base) };
    let flags = if ch.is_uppercase() || unshifted(ch).is_some() { SHIFT } else { 0 };
    let (text, plain) = (ch.to_string(), base.to_string());
    keys_here(view, || {
        send(view, sel!(keyDown:), key_event(view, NSEventType::KeyDown, &text, &plain, code, flags));
        send(view, sel!(keyUp:), key_event(view, NSEventType::KeyUp, &text, &plain, code, flags));
    });
    true
}

/// The wheel turned at (x, y) by (dx, dy) pixels, in steps as a trackpad's come.
pub fn wheel(view: &NSView, x: f64, y: f64, dx: i64, dy: i64) -> Result<(), String> {
    let mtm = objc2::MainThreadMarker::new().ok_or("not on the main thread")?;
    let win = view.window().ok_or("its page isn't in a window")?;
    let here = in_window(view, x, y);
    let screen = win.convertPointToScreen(here);
    let top = unsafe {
        let screens: Retained<NSArray<AnyObject>> = msg_send![AnyClass::get(c"NSScreen").unwrap(), screens];
        match screens.firstObject() {
            Some(s) => {
                let f: NSRect = msg_send![&s, frame];
                f.size.height
            }
            None => 0.0,
        }
    };
    move_to(view, x, y);
    let steps = ((dx.abs().max(dy.abs()) as f64 / 100.0).round() as i64).clamp(1, 12);
    let (sx, sy) = ((dx as f64 / steps as f64).round() as i32, (dy as f64 / steps as f64).round() as i32);
    let number = win.windowNumber();
    for i in 0..steps {
        if i > 0 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let mut made = None;
        for (wx, wy) in [(screen.x, top - screen.y), (here.x, top - here.y)] {
            unsafe {
                let ev = CGEventCreateScrollWheelEvent2(std::ptr::null(), 0, 2, -sy, -sx, 0);
                if ev.is_null() {
                    continue;
                }
                CGEventSetLocation(ev, NSPoint::new(wx, wy));
                for field in [91u32, 92] {
                    CGEventSetIntegerValueField(ev, field, number as i64);
                }
                let e: Option<Retained<NSEvent>> = msg_send![AnyClass::get(c"NSEvent").unwrap(), eventWithCGEvent: CgEvent(ev)];
                CFRelease(ev);
                let ours = e.as_ref().and_then(|e| e.window(mtm)).is_some_and(|w| w == win);
                made = e;
                if ours {
                    break;
                }
            }
        }
        send(view, sel!(scrollWheel:), made);
    }
    Ok(())
}
