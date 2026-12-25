//! ⌘C, ⌘X, ⌘V, ⌘A, ⌘Z and ⇧⌘Z in a page on macOS (BaudeInternal#763). The system has them an Edit menu's, and these apps
//! have no menu, so a page heard the keys and nothing was copied. As WebKit asks what a key does, it's told a command of
//! the page's own here; it goes to the page with its key, and comes back to be done only if the page didn't use the key
//! itself (an editor's own undo). Done as the menu would: WebKit lets a page have the clipboard only for that.

use std::cell::RefCell;

use gpui_kit::wry::{WebView, WebViewExtMacOS};
use objc2::{
    ClassType, ffi, msg_send,
    runtime::{AnyClass, AnyObject, Bool, Imp, Sel},
    sel,
};
use objc2_app_kit::{NSEvent, NSEventModifierFlags};
use objc2_web_kit::WKWebView;

const SHIFT: NSEventModifierFlags = NSEventModifierFlags::Shift;
const CONTROL: NSEventModifierFlags = NSEventModifierFlags::Control;
const OPTION: NSEventModifierFlags = NSEventModifierFlags::Option;
const COMMAND: NSEventModifierFlags = NSEventModifierFlags::Command;

thread_local! {
    /// The key a page is being given: what it is and what's held with it.
    static KEY: RefCell<Option<(String, NSEventModifierFlags)>> = const { RefCell::new(None) };
}

/// What a key does in a page's text, if it's one of these: the page's own command, which does the menu's.
fn does(key: &str, held: NSEventModifierFlags) -> Option<Sel> {
    if held & (COMMAND | CONTROL | OPTION) != COMMAND {
        return None;
    }
    Some(match (key.to_lowercase().as_str(), held.contains(SHIFT)) {
        ("c", false) => sel!(baudeCopy:),
        ("x", false) => sel!(baudeCut:),
        ("v", false) => sel!(baudePaste:),
        ("a", false) => sel!(baudeSelectAll:),
        ("z", false) => sel!(baudeUndo:),
        ("z", true) => sel!(baudeRedo:),
        _ => return None,
    })
}

/// Pages like view, wry's, given these commands: once, for all of them.
pub fn keys(view: &WebView) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    let page = view.webview();
    ONCE.call_once(|| {
        let class: &AnyClass = unsafe { msg_send![&*page, class] };
        let class = std::ptr::from_ref(class).cast_mut();
        // SAFETY: NSResponder's two, with their arguments, each calling WebKit's own; the rest actions of a new name.
        unsafe {
            let down = std::mem::transmute::<unsafe extern "C-unwind" fn(_, _, _), Imp>(key_down);
            ffi::class_replaceMethod(class, sel!(keyDown:), down, c"v@:@".as_ptr());
            let command = std::mem::transmute::<unsafe extern "C-unwind" fn(_, _, _), Imp>(do_command);
            ffi::class_replaceMethod(class, sel!(doCommandBySelector:), command, c"v@::".as_ptr());
            let edit = std::mem::transmute::<unsafe extern "C-unwind" fn(_, _, _), Imp>(edit);
            for (own, _) in edits() {
                ffi::class_addMethod(class, own, edit, c"v@:@".as_ptr());
            }
        }
    });
}

/// The page's own commands, and the menu's action each does.
fn edits() -> [(Sel, Sel); 6] {
    [
        (sel!(baudeCopy:), sel!(copy:)),
        (sel!(baudeCut:), sel!(cut:)),
        (sel!(baudePaste:), sel!(paste:)),
        (sel!(baudeSelectAll:), sel!(selectAll:)),
        (sel!(baudeUndo:), sel!(undo:)),
        (sel!(baudeRedo:), sel!(redo:)),
    ]
}

unsafe extern "C-unwind" fn key_down(page: *mut AnyObject, _: Sel, event: &NSEvent) {
    KEY.set(event.characters().map(|key| (key.to_string(), event.modifierFlags())));
    let _: () = unsafe { msg_send![super(page, WKWebView::class()), keyDown: event] };
    KEY.take();
}

/// What WebKit asks a key it's giving the page does: "noop:", nothing, for these.
unsafe extern "C-unwind" fn do_command(page: *mut AnyObject, _: Sel, command: Sel) {
    let own = (command == sel!(noop:)).then(|| KEY.with_borrow(|key| key.as_ref().and_then(|(key, held)| does(key, *held)))).flatten();
    let _: () = unsafe { msg_send![super(page, WKWebView::class()), doCommandBySelector: own.unwrap_or(command)] };
}

/// One of the page's own commands, come back: the menu's action done, by the page or (undo, redo) its window.
unsafe extern "C-unwind" fn edit(page: *mut AnyObject, own: Sel, _: *mut AnyObject) {
    if let Some((_, action)) = edits().into_iter().find(|(known, _)| *known == own) {
        let _: Bool = unsafe { msg_send![page, tryToPerform: action, with: std::ptr::null::<AnyObject>()] };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_these_keys_edit() {
        // (caps lock on, too: the character's a capital, Shift isn't held)
        for (key, held, wanted) in [
            ("c", COMMAND, Some(sel!(baudeCopy:))),
            ("C", COMMAND | NSEventModifierFlags::CapsLock, Some(sel!(baudeCopy:))),
            ("v", COMMAND, Some(sel!(baudePaste:))),
            ("z", COMMAND, Some(sel!(baudeUndo:))),
            ("z", COMMAND | SHIFT, Some(sel!(baudeRedo:))),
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
