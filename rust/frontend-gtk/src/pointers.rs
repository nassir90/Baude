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
        let id = glib::gobject_ffi::g_signal_lookup(c"realize".as_ptr(), ty.into_glib());
        if id != 0 {
            glib::gobject_ffi::g_signal_add_emission_hook(id, 0, Some(hook), std::ptr::null_mut(), None);
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub fn start() {}
