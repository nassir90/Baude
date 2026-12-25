//! ⌘C, ⌘X, ⌘V, ⌘A, ⌘Z and ⇧⌘Z in a page on macOS (BaudeInternal#763). The system has them an Edit menu's, and these apps
//! have no menu, so a page heard the keys and nothing was copied. WebKit gives a key the page didn't use back to the app,
//! for its menu, and so to the page's keyDown: again: that's when they're done here, by the menu's own actions (WebKit
//! lets a page have the clipboard only for those). A page that uses one itself (an editor's own undo) keeps it.

use std::cell::RefCell;

use gpui_kit::wry::{WebView, WebViewExtMacOS};
use objc2::{
    ClassType, Message, ffi, msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, Bool, Imp, Sel},
    sel,
};
use objc2_app_kit::{NSEvent, NSEventModifierFlags};
use objc2_web_kit::WKWebView;

thread_local! {
    /// The key a page was given last.
    static GIVEN: RefCell<Option<Retained<NSEvent>>> = const { RefCell::new(None) };
}

const SHIFT: NSEventModifierFlags = NSEventModifierFlags::Shift;
const CONTROL: NSEventModifierFlags = NSEventModifierFlags::Control;
const OPTION: NSEventModifierFlags = NSEventModifierFlags::Option;
const COMMAND: NSEventModifierFlags = NSEventModifierFlags::Command;

/// What a key does in a page's text, if it's one of these.
fn does(key: &str, held: NSEventModifierFlags) -> Option<Sel> {
    if held & (COMMAND | CONTROL | OPTION) != COMMAND {
        return None;
    }
    Some(match (key.to_lowercase().as_str(), held.contains(SHIFT)) {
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
        // SAFETY: NSResponder's method, with its arguments; it calls WebKit's own.
        unsafe {
            let down = std::mem::transmute::<unsafe extern "C-unwind" fn(_, _, _), Imp>(key_down);
            ffi::class_replaceMethod(class, sel!(keyDown:), down, c"v@:@".as_ptr());
        }
    });
}

unsafe extern "C-unwind" fn key_down(page: *mut AnyObject, _: Sel, event: &NSEvent) {
    // (the same event again: the page has heard it and made nothing of it)
    let again = GIVEN.with_borrow(|given| given.as_deref().is_some_and(|given| std::ptr::eq(given, event)));
    if again
        && let Some(action) = event.characters().and_then(|key| does(&key.to_string(), event.modifierFlags()))
    {
        GIVEN.take();
        // (as a menu's: the page's own, or, undo and redo, its window's)
        let _: Bool = unsafe { msg_send![page, tryToPerform: action, with: std::ptr::null::<AnyObject>()] };
        return;
    }
    GIVEN.set(Some(event.retain()));
    let _: () = unsafe { msg_send![super(page, WKWebView::class()), keyDown: event] };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_these_keys_edit() {
        // (caps lock on, too: the character's a capital, Shift isn't held)
        for (key, held, wanted) in [
            ("c", COMMAND, Some(sel!(copy:))),
            ("C", COMMAND | NSEventModifierFlags::CapsLock, Some(sel!(copy:))),
            ("v", COMMAND, Some(sel!(paste:))),
            ("z", COMMAND, Some(sel!(undo:))),
            ("z", COMMAND | SHIFT, Some(sel!(redo:))),
            ("v", COMMAND | SHIFT, None),
            ("c", COMMAND | OPTION, None),
            ("c", CONTROL, None),
            ("c", NSEventModifierFlags(0), None),
            ("t", COMMAND, None),
        ] {
            assert_eq!(does(key, held), wanted, "{key} {held:?}");
        }
    }
}
