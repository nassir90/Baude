//! A page's keys on Linux (BaudeInternal#763). The page is an X11 window of its own in gpui's, and X gives a key to the
//! one the pointer is over: what was typed for the address went to the page under the pointer, and what was typed for the
//! page went nowhere once the pointer was off it. So the page's window asks for no keys and gpui's has them all; while
//! the page has the window's focus they're given to it here, as GTK's own events, and it's told it has the focus.
//!
//! And Ctrl+Z and Ctrl+Shift+Z, which WebKitGTK leaves to its app: done once the page has heard them and not used them.

use std::ops::Range;

use gpui::{App, Bounds, InputHandler, Keystroke, Modifiers, Pixels, Point, UTF16Selection, Window};
use gpui_kit::wry::{WebView, WebViewExtUnix};
use gtk3::{
    gdk::{self, keys::Key, keys::constants as named},
    glib::{Propagation, translate::ToGlibPtr},
    prelude::*,
};
use webkit2gtk::WebViewExt;

use crate::browser_pane::typed;

/// A page's context: the window's own shortcuts that would keep a key from it are off there (init).
pub const CONTEXT: &str = "WebPage";

/// Keys the windows a page is in would keep: Tab walks them, and in Baude Ctrl+A and Ctrl+C are the chat's.
pub fn init(cx: &mut App) {
    cx.bind_keys(["tab", "shift-tab", "ctrl-a", "ctrl-c"].map(|key| gpui::KeyBinding::new(key, gpui::NoAction {}, Some(CONTEXT))));
}

/// view's keys taken from X and left to key(); clicked, as it's clicked in.
pub fn install(view: &WebView, clicked: impl Fn() + 'static) {
    fn no_keys(page: &webkit2gtk::WebView) {
        if let Some(window) = page.window() {
            window.set_events(window.events() - (gdk::EventMask::KEY_PRESS_MASK | gdk::EventMask::KEY_RELEASE_MASK));
        }
    }
    let page = view.webview();
    no_keys(&page);
    page.connect_realize(no_keys);
    page.connect_button_press_event(move |_, _| {
        clicked();
        Propagation::Proceed
    });
    // (after WebKit's own: it says a key is dealt with as it gives it to the page, and hands it back here if the page
    // didn't use it)
    page.connect_local("key-press-event", true, |args| {
        let page = args[0].get::<webkit2gtk::WebView>().ok()?;
        let event = args[1].get::<gdk::Event>().ok()?;
        let command = undoes(event.downcast_ref::<gdk::EventKey>()?);
        if let Some(command) = command {
            page.execute_editing_command(command);
        }
        Some(command.is_some().to_value())
    });
}

fn undoes(key: &gdk::EventKey) -> Option<&'static str> {
    let held = key.state() & (gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::MOD1_MASK | gdk::ModifierType::SUPER_MASK);
    if !matches!(key.keyval(), named::z | named::Z) {
        None
    } else if held == gdk::ModifierType::CONTROL_MASK {
        Some("Undo")
    } else if held == gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK {
        Some("Redo")
    } else {
        None
    }
}

/// The page told whether it has the keys, if that's news to it.
pub fn focus(view: &WebView, has: bool) {
    let page = view.webview();
    let Some(top) = page.toplevel().and_then(|top| top.downcast::<gtk3::Window>().ok()) else { return };
    // (hidden and shown again, it may have lost its place in the toplevel and not the toplevel's focus)
    if has && !page.is_focus() {
        page.grab_focus();
    }
    if top.has_toplevel_focus() == has {
        return;
    }
    let mut event = gdk::Event::new(gdk::EventType::FocusChange);
    if let Some(change) = event.downcast_mut::<gdk::EventFocus>() {
        let raw: &mut gdk::ffi::GdkEventFocus = change.as_mut();
        raw.window = top.window().to_glib_full();
        raw.in_ = i16::from(has);
    }
    top.event(&event);
}

/// A key given to the page, as gpui heard it; held: what is (gpui leaves Shift out of a key it names by what it types
/// with it: Shift+7 is &).
pub fn key(view: &WebView, stroke: &Keystroke, held: Modifiers, down: bool) {
    if let Some(key) = value(stroke) {
        send(view, key, Modifiers { shift: held.shift || stroke.modifiers.shift, ..stroke.modifiers }, down);
    }
}

/// Shift, Ctrl, Alt and Super themselves: gpui says what's held, not each one's press.
pub fn modifiers(view: &WebView, was: Modifiers, is: Modifiers) {
    for (was_held, held, key) in [
        (was.shift, is.shift, named::Shift_L),
        (was.control, is.control, named::Control_L),
        (was.alt, is.alt, named::Alt_L),
        (was.platform, is.platform, named::Super_L),
    ] {
        if was_held != held {
            send(view, key, was, held);
        }
    }
}

fn send(view: &WebView, key: Key, held: Modifiers, down: bool) {
    let page = view.webview();
    let Some(window) = page.window() else { return };
    let display = window.display();
    let mut event = gdk::Event::new(if down { gdk::EventType::KeyPress } else { gdk::EventType::KeyRelease });
    event.set_device(display.default_seat().and_then(|seat| seat.keyboard()).as_ref());
    let Some(press) = event.downcast_mut::<gdk::EventKey>() else { return };
    let raw: &mut gdk::ffi::GdkEventKey = press.as_mut();
    raw.window = window.to_glib_full();
    raw.keyval = *key;
    raw.state = [
        (held.shift, gdk::ffi::GDK_SHIFT_MASK),
        (held.control, gdk::ffi::GDK_CONTROL_MASK),
        (held.alt, gdk::ffi::GDK_MOD1_MASK),
        (held.platform, gdk::ffi::GDK_SUPER_MASK),
    ]
    .into_iter()
    .filter(|(held, _)| *held)
    .fold(0, |all, (_, mask)| all | mask);
    // (where the key is on the keyboard: a page's KeyboardEvent.code)
    if let Some(at) = gdk::Keymap::for_display(&display).and_then(|map| map.entries_for_keyval(*key).into_iter().next()) {
        raw.hardware_keycode = at.keycode() as u16;
        raw.group = at.group() as u8;
    }
    page.event(&event);
}

/// GTK's key for gpui's: by its name, or by the character it types.
fn value(stroke: &Keystroke) -> Option<Key> {
    let name = match stroke.key.as_str() {
        "enter" => "Return",
        "backspace" => "BackSpace",
        "tab" if stroke.modifiers.shift => "ISO_Left_Tab",
        "tab" => "Tab",
        "escape" => "Escape",
        "delete" => "Delete",
        "insert" => "Insert",
        "home" => "Home",
        "end" => "End",
        "pageup" => "Page_Up",
        "pagedown" => "Page_Down",
        "left" => "Left",
        "right" => "Right",
        "up" => "Up",
        "down" => "Down",
        "space" => "space",
        "menu" => "Menu",
        name => {
            return match typed(stroke) {
                // (Ctrl+Shift+Z, say: a capital as the keyboard's, where gpui has the key's name alone)
                Some(c) if stroke.key_char.is_none() && stroke.modifiers.shift => Some(Key::from_unicode(c.to_uppercase().next().unwrap_or(c))),
                Some(c) => Some(Key::from_unicode(c)),
                None if name.strip_prefix('f').is_some_and(|n| n.parse::<u8>().is_ok()) => Some(Key::from_name(&name.to_uppercase())),
                _ => None,
            };
        }
    };
    Some(Key::from_name(name))
}

/// What an input method writes (Chinese, Japanese, …: the window's own, as its keys are), put in the page's text.
pub struct Written {
    pub view: std::rc::Rc<WebView>,
    pub bounds: Bounds<Pixels>,
    /// Whether what's being composed is in the page's text so far, selected: what's written next takes its place.
    pub marked: std::rc::Rc<std::cell::Cell<bool>>,
}

impl Written {
    fn put(&self, text: &str) {
        let page = self.view.webview();
        if !text.is_empty() {
            page.execute_editing_command_with_argument("InsertText", text);
        } else if self.marked.get() {
            page.execute_editing_command("DeleteBackward");
        }
        self.marked.set(false);
    }
}

impl InputHandler for Written {
    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: &mut Window, _: &mut App) {
        self.put(text);
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut App) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: 0..0, reversed: false })
    }

    // (where in the page the text goes isn't known here: the input method's list is at the page's foot)
    fn bounds_for_range(&mut self, _: Range<usize>, _: &mut Window, _: &mut App) -> Option<Bounds<Pixels>> {
        Some(Bounds::new(self.bounds.bottom_left(), gpui::Size::default()))
    }

    fn marked_text_range(&mut self, _: &mut Window, _: &mut App) -> Option<Range<usize>> {
        self.marked.get().then_some(0..1)
    }

    fn text_for_range(&mut self, _: Range<usize>, _: &mut Option<Range<usize>>, _: &mut Window, _: &mut App) -> Option<String> {
        None
    }

    // (WebKitGTK shows only its own input method's: shown as text, selected)
    fn replace_and_mark_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: Option<Range<usize>>, _: &mut Window, _: &mut App) {
        self.put(text);
        for _ in text.chars() {
            self.view.webview().execute_editing_command("MoveBackwardAndModifySelection");
        }
        self.marked.set(!text.is_empty());
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut App) {
        if self.marked.replace(false) {
            self.view.webview().execute_editing_command("MoveForward");
        }
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut App) -> Option<usize> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_the_one_the_person_pressed() {
        for (key, typed, held, wanted) in [
            ("a", Some("a"), Modifiers::none(), named::a),
            ("a", Some("A"), Modifiers::shift(), named::A),
            ("z", None, Modifiers::control(), named::z),
            ("z", None, Modifiers::control_shift(), named::Z),
            ("enter", None, Modifiers::none(), named::Return),
            ("tab", None, Modifiers::shift(), named::ISO_Left_Tab),
            ("space", Some(" "), Modifiers::none(), named::space),
            ("f5", None, Modifiers::none(), named::F5),
            ("q", Some("@"), Modifiers::none(), named::at),
            ("eacute", Some("é"), Modifiers::none(), named::eacute),
            ("&", Some("&"), Modifiers::none(), named::ampersand),
            // (Caps Lock on)
            ("a", Some("a"), Modifiers::shift(), named::a),
        ] {
            let stroke = Keystroke { modifiers: held, key: key.into(), key_char: typed.map(str::to_string) };
            assert_eq!(value(&stroke), Some(wanted), "{key} {typed:?}");
        }
        // (a dead key, named by where it is on a US keyboard; a key that means nothing to a page)
        for key in ["'", "audiomute"] {
            assert_eq!(value(&Keystroke { modifiers: Modifiers::none(), key: key.into(), key_char: None }), None, "{key}");
        }
    }
}
