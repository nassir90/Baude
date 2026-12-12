//! The pointer's shape shown (pointers.py). macOS: GDK tells macOS a new cursor only for the window it was last told
//! the pointer came into, and any leave (a popover's too) clears that, so after going through panes and popovers a
//! widget's cursor changed and macOS still showed the old one. Every window, popover and dialog, as it's realized,
//! has macOS shown on each move of the pointer what GTK has worked out for what's under it
//! (client_core::macos_cursor); and the magnifying glass over images is made (GDK's shows the arrow). Elsewhere,
//! nothing: GTK's cursors are shown.
use gtk::{glib, prelude::*};
use gtk4 as gtk;
use libadwaita as adw;

/// After a tooltip's window comes up, macOS shows the arrow with no move of the pointer to put it right: shown again
/// this long after.
#[cfg(target_os = "macos")]
const TOOLTIP_UP_MS: u64 = 150;

/// The pointer's watch (owner, 2026-12-12: after opening panes the pointer's shape stops following what's under it,
/// and posted moves never show it): GTK's moves counted, what opened and closed last, and every 250 ms whether the
/// real pointer moved over the focused window with no move reaching GTK, or GTK's cursor and macOS's disagree. Each
/// time it starts and ends, a line in ~/Library/Logs/Baude/pointer.log with what had just happened.
#[cfg(target_os = "macos")]
mod watch {
    use std::{cell::{Cell, RefCell}, collections::VecDeque, io::Write, time::Duration};

    use gtk::{glib, prelude::*};
    use gtk4 as gtk;

    thread_local! {
        pub static MOVES: Cell<u64> = const { Cell::new(0) };
        static HAPPENED: RefCell<VecDeque<String>> = RefCell::default();
    }

    /// Something that may matter to the pointer, kept with the last few.
    pub fn happened(what: String) {
        let at = glib::DateTime::now_local().ok().and_then(|t| t.format("%H:%M:%S%.3f").ok()).map(|t| t.to_string()).unwrap_or_default();
        HAPPENED.with_borrow_mut(|h| {
            h.push_back(format!("{at} {what}"));
            while h.len() > 12 {
                h.pop_front();
            }
        });
    }

    fn log(line: &str) {
        let Some(home) = std::env::var_os("HOME") else { return };
        let dir = std::path::Path::new(&home).join("Library/Logs/Baude");
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("pointer.log");
        // (kept small: past 256 KB it starts again, the last kept beside it)
        if std::fs::metadata(&file).is_ok_and(|m| m.len() > 256 * 1024) {
            let _ = std::fs::rename(&file, dir.join("pointer.old.log"));
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&file) {
            let recent = HAPPENED.with_borrow(|h| h.iter().cloned().collect::<Vec<_>>().join("\n    "));
            let at = glib::DateTime::now_local().ok().and_then(|t| t.format("%F %H:%M:%S").ok()).map(|t| t.to_string()).unwrap_or_default();
            let _ = writeln!(f, "{at} {line}\n  before it:\n    {recent}\n  windows: {}", client_core::macos_cursor::windows_said());
        }
    }

    pub fn start() {
        let last = Cell::new((None::<(f64, f64)>, 0u64));
        let blind = Cell::new(0u32);
        let differ = Cell::new(0u32);
        let (in_blind, in_differ) = (Cell::new(false), Cell::new(false));
        glib::timeout_add_local(Duration::from_millis(250), move || {
            let at = client_core::macos_cursor::pointer_in_focus();
            let moves = MOVES.get();
            let (was_at, was_moves) = last.replace((at, moves));
            // (the real pointer moved over the focused window, GTK told of no move)
            let moved = matches!((at, was_at), (Some(a), Some(b)) if (a.0 - b.0).abs() + (a.1 - b.1).abs() > 2.0);
            // (in a row: a tick the pointer's still, or GTK's told, starts the count again)
            if moved && moves == was_moves {
                blind.set(blind.get() + 1);
            } else {
                blind.set(0);
            }
            if blind.get() >= 3 && !in_blind.replace(true) {
                log(&format!("moves stopped reaching GTK: the pointer's moving at {at:?}, GTK's last move count {moves}"));
            } else if blind.get() == 0 && in_blind.replace(false) {
                log("moves reach GTK again");
            }
            // (GTK's cursor for where the pointer is, and what macOS shows)
            if at.is_some() {
                let pointer = gtk::gdk::Display::default().and_then(|d| d.default_seat()).and_then(|s| s.pointer());
                let gdk_name = pointer.as_ref().and_then(|p| {
                    let (surface, _, _) = p.surface_at_position();
                    surface?.device_cursor(p)
                }).and_then(|c| c.name()).map_or_else(|| "default".to_owned(), |n| n.to_string());
                let shown = client_core::macos_cursor::shown();
                let known = matches!(gdk_name.as_str(), "text" | "default" | "pointer" | "ew-resize");
                if known && shown != "?" && shown != gdk_name {
                    differ.set(differ.get() + 1);
                } else {
                    differ.set(0);
                }
                if differ.get() >= 4 && !in_differ.replace(true) {
                    log(&format!("cursor stuck: GTK wants {gdk_name}, macOS shows {shown}, at {at:?}"));
                } else if differ.get() == 0 && in_differ.replace(false) {
                    log("cursor follows again");
                }
            }
            glib::ControlFlow::Continue
        });
    }
}

/// What GTK says the pointer is on native (a window or a popover), if it's there, shown now.
#[cfg(target_os = "macos")]
fn show(native: &gtk::Native, watch: Option<&gtk::EventControllerMotion>) {
    use gtk::gdk::prelude::*;
    if watch.is_some_and(|w| !w.contains_pointer()) {
        return;
    }
    let Some(surface) = native.surface() else { return };
    let Some(pointer) = surface.display().default_seat().and_then(|s| s.pointer()) else { return };
    let name = surface.device_cursor(&pointer).and_then(|c| c.name()).map_or_else(|| "default".to_owned(), |n| n.to_string());
    client_core::macos_cursor::show(&name);
}

/// A widget realized (the realize emission hook): a window, popover or dialog watched once; a tooltip's window, its
/// pointer put right once it's up.
#[cfg(target_os = "macos")]
fn realized(widget: &gtk::Widget) {
    // SAFETY: the mark is only ever a unit, set and read here.
    unsafe {
        if widget.data::<()>("baude-pointer-watch").is_some() {
            return;
        }
        widget.set_data("baude-pointer-watch", ());
    }
    if widget.type_().name() == "GtkTooltipWindow" {
        widget.connect_map(|tooltip| {
            let weak = tooltip.downgrade();
            glib::timeout_add_local_once(std::time::Duration::from_millis(TOOLTIP_UP_MS), move || {
                if let Some(over) = weak.upgrade().and_then(|t| t.parent()).and_then(|p| p.native()) {
                    show(&over, None);
                }
            });
        });
        return;
    }
    // (a popover or menu closing, or a dialog: the pointer nudged where it is, so what's under it is looked at again;
    // after the frame it's unmapped in)
    if widget.is::<gtk::Popover>() || widget.is::<adw::Dialog>() {
        widget.connect_unmap(|_| {
            glib::idle_add_local_once(client_core::macos_cursor::nudge);
        });
    }
    // (the window's own: after the widget under the pointer's, which may change it, has seen the move)
    let kind = widget.type_().name().to_string();
    let k = kind.clone();
    widget.connect_map(move |_| watch::happened(format!("{k} shown")));
    let k = kind.clone();
    widget.connect_unmap(move |_| watch::happened(format!("{k} hidden")));
    // (the watch's: every move GTK hands this window or popover counted, and each press, with what it's on)
    let counted = gtk::EventControllerMotion::builder().propagation_phase(gtk::PropagationPhase::Capture).build();
    counted.connect_motion(|_, _, _| watch::MOVES.set(watch::MOVES.get() + 1));
    widget.add_controller(counted);
    let pressed = gtk::GestureClick::builder().button(0).propagation_phase(gtk::PropagationPhase::Capture).build();
    pressed.connect_pressed(|g, _, x, y| {
        let on = g.widget().and_then(|w| w.pick(x, y, gtk::PickFlags::DEFAULT));
        // (what kind of widget, and its parent's: no text of the app's written down)
        let said = on.map(|w| format!("{} in {}", w.type_().name(), w.parent().map(|p| p.type_().name().to_string()).unwrap_or_default()));
        watch::happened(format!("pressed on {}", said.unwrap_or_default()));
    });
    widget.add_controller(pressed);
    let watch = gtk::EventControllerMotion::new();
    watch.connect_motion(|c, _, _| {
        if let Some(native) = c.widget().and_then(|w| w.native()) {
            show(&native, Some(c));
        }
    });
    watch.connect_enter(|c, _, _| {
        if let Some(native) = c.widget().and_then(|w| w.native()) {
            show(&native, Some(c));
        }
    });
    widget.add_controller(watch);
}

/// As the app starts, once (pointers.start).
#[cfg(target_os = "macos")]
pub fn start() {
    use glib::translate::{FromGlibPtrBorrow, IntoGlib};
    client_core::macos_cursor::mend_zoom_cursor();
    watch::start();
    unsafe extern "C" fn hook(
        _hint: *mut glib::gobject_ffi::GSignalInvocationHint,
        n: u32,
        values: *const glib::gobject_ffi::GValue,
        _data: glib::ffi::gpointer,
    ) -> glib::ffi::gboolean {
        if n > 0 {
            // SAFETY: realize's first value is the widget it's emitted on, alive through the emission.
            let object = unsafe { glib::gobject_ffi::g_value_get_object(values) };
            if !object.is_null() {
                let object = unsafe { glib::Object::from_glib_borrow(object) };
                if let Some(widget) = object.downcast_ref::<gtk::Widget>()
                    && (widget.is::<gtk::Native>() || widget.is::<adw::Dialog>())
                {
                    realized(widget);
                }
            }
        }
        glib::ffi::GTRUE // (a hook stays only while it says so)
    }
    let ty: glib::Type = gtk::Widget::static_type();
    // SAFETY: realize is GtkWidget's; the hook is a plain function with no data to free.
    unsafe {
        // (its class made first: before a widget's been, realize isn't there to look up, and the hook was never added,
        // so nothing here ever ran: the stuck pointer this was for, reported again and again)
        glib::gobject_ffi::g_type_class_ref(ty.into_glib());
        let id = glib::gobject_ffi::g_signal_lookup(c"realize".as_ptr(), ty.into_glib());
        if id != 0 {
            glib::gobject_ffi::g_signal_add_emission_hook(id, 0, Some(hook), std::ptr::null_mut(), None);
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub fn start() {}
