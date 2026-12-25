//! ⌘C, ⌘X, ⌘V, ⌘A, ⌘Z and ⇧⌘Z in a page on macOS (BaudeInternal#763). The system has them an Edit menu's, and these apps
//! have no menu, so a page heard the keys and nothing was copied. As WebKit asks what a key does, it's told a command of
//! the page's own here; it goes to the page with its key, and comes back to be done only if the page didn't use the key
//! itself (an editor's own undo). Done as the menu would: WebKit lets a page have the clipboard only for that.
//!
//! And what goes with them: a page that has the keys has its window's focus too (GPUI has these keys first, and gave them
//! to the box focused last, the address say), and each page has an undo history of its own (a window's is one for all of
//! its tabs: ⌘Z took back what was typed in another).

use std::cell::RefCell;

use gpui_kit::wry::{WebView, WebViewExtMacOS};
use objc2::{
    ClassType, ffi, msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, Bool, Imp, Sel},
    sel,
};
use objc2_app_kit::{NSEvent, NSEventModifierFlags};
use objc2_foundation::NSUndoManager;
use objc2_web_kit::WKWebView;

use super::asks::hooks;

const SHIFT: NSEventModifierFlags = NSEventModifierFlags::Shift;
const CONTROL: NSEventModifierFlags = NSEventModifierFlags::Control;
const OPTION: NSEventModifierFlags = NSEventModifierFlags::Option;
const COMMAND: NSEventModifierFlags = NSEventModifierFlags::Command;

thread_local! {
    /// The key a page was given last: what it is and what's held with it. (Not forgotten once it's given: an input
    /// method may answer for it later.)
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
        // SAFETY: NSResponder's, with their arguments, those of WebKit's calling its own; the rest actions of a new name.
        unsafe {
            let down = std::mem::transmute::<unsafe extern "C-unwind" fn(_, _, _), Imp>(key_down);
            ffi::class_replaceMethod(class, sel!(keyDown:), down, c"v@:@".as_ptr());
            let command = std::mem::transmute::<unsafe extern "C-unwind" fn(_, _, _), Imp>(do_command);
            ffi::class_replaceMethod(class, sel!(doCommandBySelector:), command, c"v@::".as_ptr());
            let first = std::mem::transmute::<unsafe extern "C-unwind" fn(_, _) -> _, Imp>(first_responder);
            ffi::class_replaceMethod(class, sel!(becomeFirstResponder), first, c"B@:".as_ptr());
            let undo = std::mem::transmute::<unsafe extern "C-unwind" fn(_, _) -> _, Imp>(undo_manager);
            ffi::class_replaceMethod(class, sel!(undoManager), undo, c"@@:".as_ptr());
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
}

/// What WebKit asks a key it's giving the page does: "noop:", nothing, for these.
unsafe extern "C-unwind" fn do_command(page: *mut AnyObject, _: Sel, command: Sel) {
    let own = (command == sel!(noop:)).then(|| KEY.with_borrow(|key| key.as_ref().and_then(|(key, held)| does(key, *held)))).flatten();
    let _: () = unsafe { msg_send![super(page, WKWebView::class()), doCommandBySelector: own.unwrap_or(command)] };
}

/// The page has the keys: its window's focus is put on it, if it still has them once what's running is done (a Bot's
/// typing has them only for that long).
unsafe extern "C-unwind" fn first_responder(page: *mut AnyObject, _: Sel) -> Bool {
    let taken: Bool = unsafe { msg_send![super(page, WKWebView::class()), becomeFirstResponder] };
    if taken.as_bool()
        && let Some((model, _)) = hooks::page(page)
    {
        let at = page as usize;
        model.later(move |model, window, cx| {
            // (still a page of its window's, so still there)
            if hooks::page(at as *mut AnyObject).is_some() && has_keys(at as *mut AnyObject) {
                window.focus(&model.focus, cx);
            }
        });
    }
    taken
}

fn has_keys(page: *mut AnyObject) -> bool {
    unsafe {
        let window: *mut AnyObject = msg_send![page, window];
        let first: *mut AnyObject = if window.is_null() { window } else { msg_send![window, firstResponder] };
        first == page
    }
}

/// The page's own undo history, made the first time it's asked for and gone with the page.
unsafe extern "C-unwind" fn undo_manager(page: *mut AnyObject, _: Sel) -> *mut NSUndoManager {
    static OWN: u8 = 0;
    let key = (&raw const OWN).cast();
    unsafe {
        let mut own = ffi::objc_getAssociatedObject(page, key).cast::<NSUndoManager>().cast_mut();
        if own.is_null() {
            let made: Retained<NSUndoManager> = msg_send![NSUndoManager::class(), new];
            own = Retained::as_ptr(&made).cast_mut();
            ffi::objc_setAssociatedObject(page, key, own.cast(), ffi::OBJC_ASSOCIATION_RETAIN_NONATOMIC);
        }
        own
    }
}

/// One of the page's own commands, come back: done as the menu would (a page has no undo: or redo: of its own).
unsafe extern "C-unwind" fn edit(page: *mut AnyObject, own: Sel, _: *mut AnyObject) {
    if own == sel!(baudeUndo:) || own == sel!(baudeRedo:) {
        // SAFETY: the page's own history, there as long as it is.
        if let Some(history) = unsafe { undo_manager(page, own).as_ref() } {
            if own == sel!(baudeUndo:) && history.canUndo() {
                history.undo();
            } else if own == sel!(baudeRedo:) && history.canRedo() {
                history.redo();
            }
        }
        return;
    }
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
