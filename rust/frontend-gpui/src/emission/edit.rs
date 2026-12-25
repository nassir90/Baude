//! ⌘C, ⌘X, ⌘V, ⌘A, ⌘Z and ⇧⌘Z in a page on macOS (BaudeInternal#763). The system has them an Edit menu's, and these apps
//! have no menu, so a page heard the keys and nothing was copied. As WebKit asks what a key it was given does ("noop:",
//! nothing, for these), it's told: the page still hears the key first, and one that uses it itself (an editor's own
//! undo) keeps it.

use std::cell::RefCell;

use gpui_kit::wry::{WebView, WebViewExtMacOS};
use objc2::{
    ClassType, ffi, msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, Imp, Sel},
    sel,
};
use objc2_foundation::NSString;
use objc2_web_kit::WKWebView;

/// NSEventModifierFlags' Shift, Control, Option and Command.
const SHIFT: usize = 1 << 17;
const CONTROL: usize = 1 << 18;
const OPTION: usize = 1 << 19;
const COMMAND: usize = 1 << 20;

thread_local! {
    /// The key a page was given last.
    static KEY: RefCell<Option<(String, usize)>> = const { RefCell::new(None) };
}

/// What a key does in a page's text, if it's one of these.
fn does(key: &str, held: usize) -> Option<Sel> {
    if held & (COMMAND | CONTROL | OPTION) != COMMAND {
        return None;
    }
    Some(match (key.to_lowercase().as_str(), held & SHIFT != 0) {
        ("c", false) => sel!(copy:),
        ("x", false) => sel!(cut:),
        ("v", false) => sel!(paste:),
        ("a", false) => sel!(selectAll:),
        ("z", false) => sel!(undo:),
        ("z", true) => sel!(redo:),
        _ => return None,
    })
}

/// Pages like view, wry's, told of these keys: once, for all of them.
pub fn keys(view: &WebView) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    let page = view.webview();
    ONCE.call_once(|| {
        let class: &AnyClass = unsafe { msg_send![&*page, class] };
        let class = std::ptr::from_ref(class).cast_mut();
        // SAFETY: both are methods of NSResponder's, with these arguments; each calls WebKit's own.
        unsafe {
            let down = std::mem::transmute::<unsafe extern "C-unwind" fn(_, _, _), Imp>(key_down);
            ffi::class_replaceMethod(class, sel!(keyDown:), down, c"v@:@".as_ptr());
            let command = std::mem::transmute::<unsafe extern "C-unwind" fn(_, _, _), Imp>(do_command);
            ffi::class_replaceMethod(class, sel!(doCommandBySelector:), command, c"v@::".as_ptr());
        }
    });
}

unsafe extern "C-unwind" fn key_down(page: *mut AnyObject, _: Sel, event: *mut AnyObject) {
    unsafe {
        let key: Option<Retained<NSString>> = msg_send![event, characters];
        let held: usize = msg_send![event, modifierFlags];
        KEY.set(key.map(|key| (key.to_string(), held)));
        let _: () = msg_send![super(page, WKWebView::class()), keyDown: event];
    }
}

unsafe extern "C-unwind" fn do_command(page: *mut AnyObject, _: Sel, command: Sel) {
    let given = (command == sel!(noop:)).then(|| KEY.with_borrow(|key| key.as_ref().and_then(|(key, held)| does(key, *held)))).flatten();
    unsafe {
        let _: () = msg_send![super(page, WKWebView::class()), doCommandBySelector: given.unwrap_or(command)];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_these_keys_edit() {
        // (caps lock on, too: the character's a capital, Shift isn't held)
        for (key, held, wanted) in [
            ("c", COMMAND, Some(sel!(copy:))),
            ("C", COMMAND | 1 << 16, Some(sel!(copy:))),
            ("v", COMMAND, Some(sel!(paste:))),
            ("z", COMMAND, Some(sel!(undo:))),
            ("z", COMMAND | SHIFT, Some(sel!(redo:))),
            ("v", COMMAND | SHIFT, None),
            ("c", COMMAND | OPTION, None),
            ("c", CONTROL, None),
            ("c", 0, None),
            ("t", COMMAND, None),
        ] {
            assert_eq!(does(key, held), wanted, "{key} {held:x}");
        }
    }
}
