//! Small widget helpers shared by the window's parts (widgets.py's).

use gtk::prelude::*;
use gtk4 as gtk;
use gtk::glib;

/// A dimension token's pixels (baudelib.tokens.px): schema/tokens, as the Python and Android apps read them.
pub fn px(path: &str) -> i32 {
    baude_theme::css_template(&format!("{{{path}}}"))
        .ok()
        .and_then(|value| value.strip_suffix("px").and_then(|n| n.parse::<f64>().ok()))
        .map_or(0, |n| n.round() as i32)
}

pub fn column(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, spacing)
}

pub fn label(text: &str) -> gtk::Label {
    gtk::Label::builder().label(text).xalign(0.0).build()
}

pub fn paragraph(text: &str) -> gtk::Label {
    let label = label(text);
    label.set_wrap(true);
    label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    label.set_selectable(true);
    label.set_focusable(false);
    label
}

pub fn margins(widget: &impl IsA<gtk::Widget>, horizontal: i32, vertical: i32) {
    widget.set_margin_start(horizontal);
    widget.set_margin_end(horizontal);
    widget.set_margin_top(vertical);
    widget.set_margin_bottom(vertical);
}

pub fn scrolled(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder()
        .child(child)
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build()
}

pub fn icon_button(name: &str, tip: &str) -> gtk::Button {
    gtk::Button::builder()
        .icon_name(name)
        .tooltip_text(tip)
        .css_classes(["flat"])
        .build()
}

/// name if the icon theme has it, else fallback (widgets.themed_icon: Yaru's and Adwaita's differ).
pub fn themed_icon(name: &'static str, fallback: &'static str) -> &'static str {
    let has = gtk::gdk::Display::default()
        .is_some_and(|display| gtk::IconTheme::for_display(&display).has_icon(name));
    if has { name } else { fallback }
}

/// widget set into the frame under its bar (widgets.inside(under_bar=True)): the inside's look, the gap around it.
pub fn inside(widget: &impl IsA<gtk::Widget>) {
    let gap = px("gap.inside");
    widget.add_css_class("baude-inside");
    widget.add_css_class("baude-under-bar");
    widget.set_overflow(gtk::Overflow::Hidden);
    widget.set_margin_start(gap);
    widget.set_margin_end(gap);
    widget.set_margin_bottom(gap);
}

/// An app's logo by its app id (svgs: each size's, "scalable" and "16x16"), from an icon folder of its own in the
/// cache, as each app's themed_icon puts it: the window's icon from then on.
pub fn app_icon(display: &gtk::gdk::Display, app_id: &str, svgs: &[(&str, &str)]) {
    use etcetera::BaseStrategy;
    let Some(root) = etcetera::choose_base_strategy()
        .ok()
        .map(|b| b.cache_dir().join("baude").join("app-icons"))
    else {
        return;
    };
    for (size, svg) in svgs {
        let path = root
            .join("hicolor")
            .join(size)
            .join("apps")
            .join(format!("{app_id}.svg"));
        if std::fs::read_to_string(&path).ok().as_deref() != Some(*svg) {
            let _ = std::fs::create_dir_all(path.parent().expect("a folder"));
            let _ = std::fs::write(&path, svg);
        }
    }
    gtk::IconTheme::for_display(display).add_search_path(&root);
    gtk::Window::set_default_icon_name(app_id);
}

/// Baude's own icons (baude-claude-symbolic, baude-meta-symbolic…) and the ones it carries (Adwaita's, Kubernetes',
/// the models'), found by name: from icons/ beside the program, else the checkout's schema/icons.
pub fn baude_icons(display: &gtk::gdk::Display) {
    let beside = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.canonicalize().ok())
        .and_then(|exe| Some(exe.parent()?.join("icons")));
    let icons = beside
        .filter(|folder| folder.join("baude").is_dir())
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema/icons")
        });
    let theme = gtk::IconTheme::for_display(display);
    for folder in ["baude", "kube", "adwaita", "models"] {
        theme.add_search_path(icons.join(folder));
    }
}

/// work done on a thread of its own, what it gives handed to done on the main loop (done isn't called if the thread
/// panics).
pub fn off_main<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(T) + 'static,
) {
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    gtk::glib::spawn_future_local(async move {
        if let Ok(value) = rx.await {
            done(value);
        }
    });
}

/// tick every period while widget's mapped (its page in sight): started as it's mapped, stopped as it's unmapped.
pub fn while_mapped(
    widget: &impl IsA<gtk::Widget>,
    period: std::time::Duration,
    tick: impl Fn() + 'static,
) {
    use std::{cell::RefCell, rc::Rc};
    let tick = Rc::new(tick);
    let source: Rc<RefCell<Option<gtk::glib::SourceId>>> = Rc::default();
    let start = {
        let source = source.clone();
        move || {
            if source.borrow().is_some() {
                return;
            }
            let tick = tick.clone();
            *source.borrow_mut() = Some(gtk::glib::timeout_add_local(period, move || {
                tick();
                gtk::glib::ControlFlow::Continue
            }));
        }
    };
    if widget.is_mapped() {
        start();
    }
    widget.connect_map(move |_| start());
    widget.connect_unmap(move |_| {
        if let Some(id) = source.borrow_mut().take() {
            id.remove();
        }
    });
}

/// The cursor a widget of this kind shows under the pointer when nothing's set one for it: the pointing hand over
/// what a click does something to (buttons, switches, check boxes, an expander's title, a list's rows that open or
/// pick something). GTK leaves them all the plain arrow; text and splits already have theirs (text, col-resize).
fn clickable_cursor(widget: &gtk::Widget) -> Option<&'static str> {
    if widget.cursor().is_some() {
        return None;
    }
    // (a menu's items made from its model are GtkModelButtons, not buttons; a dropdown's are its list's rows)
    let clicks = widget.is::<gtk::Button>()
        || matches!(widget.type_().name(), "GtkModelButton" | "GtkPopoverMenuBarItem")
        || widget.is::<gtk::Switch>()
        || widget.is::<gtk::CheckButton>()
        || (widget.css_name() == "title" && widget.ancestor(gtk::Expander::static_type()).is_some())
        || widget.downcast_ref::<gtk::ListBoxRow>().is_some_and(|row| {
            row.is_activatable()
                && row
                    .parent()
                    .and_downcast::<gtk::ListBox>()
                    .is_some_and(|list| list.selection_mode() != gtk::SelectionMode::None || has_handlers(&list, "row-activated"))
        })
        || (widget.type_().name() == "GtkListItemWidget"
            && widget
                .parent()
                .and_downcast::<gtk::ListView>()
                .and_then(|list| list.model())
                .is_some_and(|model| !model.is::<gtk::NoSelection>()));
    if clicks {
        return Some("pointer");
    }
    // (a split's handle: dragged sideways, or up and down)
    let paned = widget.parent().and_downcast::<gtk::Paned>().filter(|_| widget.css_name() == "separator")?;
    Some(match paned.orientation() {
        gtk::Orientation::Horizontal => "col-resize",
        _ => "row-resize",
    })
}

/// Whether anything's connected to object's signal (a list whose rows' activation does something).
fn has_handlers(object: &impl IsA<glib::Object>, signal: &str) -> bool {
    use glib::translate::{IntoGlib, ToGlibPtr};
    let Some(id) = glib::subclass::SignalId::lookup(signal, object.type_()) else {
        return false;
    };
    // SAFETY: a live object and a signal of its type, as g_signal_has_handler_pending asks.
    unsafe {
        glib::gobject_ffi::g_signal_has_handler_pending(
            object.as_ref().to_glib_none().0,
            id.into_glib(),
            0,
            glib::ffi::GFALSE,
        ) != glib::ffi::GFALSE
    }
}

/// Every widget shown from now on, in every window, popover and dialog, given the pointing hand if it's clickable
/// (clickable_cursor): once, as the app starts. A hook on every widget's map rather than each button made by hand,
/// so a new one can't be missed.
pub fn pointer_cursors() {
    use glib::translate::IntoGlib;
    unsafe extern "C" fn mapped(
        _: *mut glib::gobject_ffi::GSignalInvocationHint,
        count: std::ffi::c_uint,
        values: *const glib::gobject_ffi::GValue,
        _: glib::ffi::gpointer,
    ) -> glib::ffi::gboolean {
        if count > 0 {
            // SAFETY: glib::Value is a transparent GValue; the first is the widget mapped.
            let value = unsafe { &*values.cast::<glib::Value>() };
            if let Ok(widget) = value.get::<gtk::Widget>() {
                if let Some(name) = clickable_cursor(&widget) {
                    widget.set_cursor_from_name(Some(name));
                }
                if let Some(dialog) = widget.downcast_ref::<libadwaita::Dialog>() {
                    submit_on_primary_return(dialog);
                }
                if let Some(popover) = widget.downcast_ref::<gtk::Popover>() {
                    closes_on_its_button(popover);
                }
            }
        }
        glib::ffi::GTRUE
    }
    // (the widget class made first: its signals are made with it)
    let _class = glib::Class::<gtk::Widget>::from_type(gtk::Widget::static_type());
    let Some(id) = glib::subclass::SignalId::lookup("map", gtk::Widget::static_type()) else {
        eprintln!("baude: no map signal to give clickable widgets the pointer");
        return;
    };
    // SAFETY: map is a RUN_FIRST signal of GtkWidget's, so hooks may be added; the hook lives as long as the app.
    unsafe {
        glib::gobject_ffi::g_signal_add_emission_hook(id.into_glib(), 0, Some(mapped), std::ptr::null_mut(), None);
    }
}

/// A popover's button (a dropdown, a menu button, a button it hangs from) closing it when pressed again, rather than
/// closing it and opening it straight back (BaudeInternal#662). The press that lands on the button while its popover
/// is up first hides the popover (autohide: a press outside it), then reaches the button, which sees it closed and
/// opens it again; on macOS, where a popover is a window of its own, that's every such press. So a press on the
/// button while its popover is up, or in the moment it was closed by that same press, is the button's to swallow:
/// taken before the button's own click (capture phase) and claimed. Once a button.
fn closes_on_its_button(popover: &gtk::Popover) {
    use std::{cell::Cell, time::Instant};
    /// How soon after the popover closed a press on its button is still the press that closed it.
    const SAME_PRESS: std::time::Duration = std::time::Duration::from_millis(250);
    /// When the button's popover last closed (any of them: a button may make a new one each time).
    type Closed = std::rc::Rc<Cell<Option<Instant>>>;
    let Some(button) = popover.parent() else {
        return;
    };
    // SAFETY: only this function sets or reads these keys, each always as the one type.
    let closed: Closed = unsafe {
        match button.data::<Closed>("baude-popover-closed") {
            Some(closed) => closed.as_ref().clone(),
            None => {
                let closed: Closed = Default::default();
                button.set_data("baude-popover-closed", closed.clone());
                let press = gtk::GestureClick::new();
                press.set_propagation_phase(gtk::PropagationPhase::Capture);
                let (weak, seen) = (button.downgrade(), closed.clone());
                press.connect_pressed(move |gesture, _, x, y| {
                    let Some(button) = weak.upgrade() else {
                        return;
                    };
                    // (only a press on the button itself: the popover is the button's child, so a press on one of
                    // its items, picking it, comes through here first and must be left alone)
                    if !on_button_itself(&button, x, y) {
                        return;
                    }
                    let up = popover_up(&button);
                    let just_closed = seen.get().is_some_and(|at| at.elapsed() < SAME_PRESS);
                    if up.is_some() || just_closed {
                        if let Some(popover) = up {
                            popover.popdown();
                        }
                        seen.set(None);
                        gesture.set_state(gtk::EventSequenceState::Claimed);
                    }
                });
                button.add_controller(press);
                closed
            }
        }
    };
    // SAFETY: as above.
    unsafe {
        if popover.data::<()>("baude-popover-watched").is_none() {
            popover.set_data("baude-popover-watched", ());
            popover.connect_closed(move |_| closed.set(Some(Instant::now())));
        }
    }
}

/// Whether a press at (x, y), in button's own space, is on the button, not on a popover hanging from it.
fn on_button_itself(button: &gtk::Widget, x: f64, y: f64) -> bool {
    if !button.contains(x, y) {
        return false;
    }
    let Some(hit) = button.pick(x, y, gtk::PickFlags::DEFAULT) else {
        return true;
    };
    let mut at = Some(hit);
    while let Some(w) = at {
        if w.is::<gtk::Popover>() {
            return false;
        }
        if &w == button {
            return true;
        }
        at = w.parent();
    }
    true
}

/// The popover hanging from button that's up, if one is.
fn popover_up(button: &gtk::Widget) -> Option<gtk::Popover> {
    let mut child = button.first_child();
    while let Some(c) = child {
        if let Some(p) = c.downcast_ref::<gtk::Popover>().filter(|p| p.is_visible()) {
            return Some(p.clone());
        }
        child = c.next_sibling();
    }
    None
}

/// ⌘↩ (Ctrl+Enter elsewhere) in a dialog pressing its main button (the suggested-action one shown and usable), as
/// a click on it would, the text it's typed in included (BaudeInternal#644): once a dialog.
fn submit_on_primary_return(dialog: &libadwaita::Dialog) {
    // SAFETY: only this function sets or reads the key, and always as a unit.
    unsafe {
        if dialog.data::<()>("baude-submit-key").is_some() {
            return;
        }
        dialog.set_data("baude-submit-key", ());
    }
    fn main_button(widget: &gtk::Widget) -> Option<gtk::Button> {
        if let Some(button) = widget.downcast_ref::<gtk::Button>()
            && button.has_css_class("suggested-action")
            && button.is_drawable()
            && button.is_sensitive()
        {
            return Some(button.clone());
        }
        let mut child = widget.first_child();
        while let Some(c) = child {
            if let Some(found) = main_button(&c) {
                return Some(found);
            }
            child = c.next_sibling();
        }
        None
    }
    use gtk::gdk;
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = dialog.downgrade();
    keys.connect_key_pressed(move |_, key, _, state| {
        let submits = client_core::keys::submits(
            matches!(key, gdk::Key::Return | gdk::Key::KP_Enter),
            state.contains(gdk::ModifierType::META_MASK),
            state.contains(gdk::ModifierType::CONTROL_MASK),
        );
        match weak.upgrade().filter(|_| submits).and_then(|d| main_button(d.upcast_ref())) {
            Some(button) => {
                button.emit_clicked();
                glib::Propagation::Stop
            }
            None => glib::Propagation::Proceed,
        }
    });
    dialog.add_controller(keys);
}

/// What cursor each kind of clickable or typeable widget under root shows (its own, else the nearest ancestor's),
/// counted: "Button pointer 41", "Button (none) 3"… (a scene's cursors survey).
pub fn cursor_survey(root: &gtk::Widget) -> std::collections::BTreeMap<String, usize> {
    fn walk(widget: &gtk::Widget, out: &mut std::collections::BTreeMap<String, usize>) {
        let kind = [
            (widget.is::<gtk::Button>(), "Button"),
            (widget.type_().name() == "GtkModelButton", "Menu item"),
            (widget.is::<gtk::Switch>(), "Switch"),
            (widget.is::<gtk::CheckButton>(), "CheckButton"),
            (widget.is::<gtk::ListBoxRow>(), "ListBoxRow"),
            (widget.is::<gtk::TextView>(), "TextView"),
            (widget.is::<gtk::Text>(), "Text"),
            (
                widget.css_name() == "separator" && widget.parent().is_some_and(|p| p.is::<gtk::Paned>()),
                "Paned handle",
            ),
        ]
        .into_iter()
        .find_map(|(is, kind)| is.then_some(kind));
        if let Some(kind) = kind
            && widget.is_mapped()
        {
            let mut at = Some(widget.clone());
            let mut cursor = None;
            while let Some(w) = at {
                if let Some(c) = w.cursor() {
                    cursor = c.name().map(|n| n.to_string());
                    break;
                }
                at = w.parent();
            }
            *out.entry(format!("{kind} {}", cursor.as_deref().unwrap_or("(none)"))).or_default() += 1;
        }
        let mut child = widget.first_child();
        while let Some(c) = child {
            walk(&c, out);
            child = c.next_sibling();
        }
    }
    let mut out = std::collections::BTreeMap::new();
    walk(root, &mut out);
    out
}

/// A key as GTK takes it, client-core's `<Primary>` (⌘ on a Mac, Ctrl elsewhere) said as GTK's own for it: GTK 4
/// reads `<Primary>` as Control on macOS too, so ⌘, and ⌘. did nothing and ☰ showed "^," (BaudeInternal#643, #644).
pub fn accel(key: &str) -> String {
    key.replace("<Primary>", if cfg!(target_os = "macos") { "<Meta>" } else { "<Control>" })
}


/// What's typed in a box sent by its send key (client_core::keys: ⌘↩ on a Mac, Ctrl+Enter anywhere), caught before
/// the box takes the Enter as a new line: a controller on the window let it reach the box first, which kept it.
pub fn on_submit(widget: &impl IsA<gtk::Widget>, send: impl Fn() + 'static) {
    use gtk::gdk;
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(move |_, key, _, state| {
        if client_core::keys::submits(
            matches!(key, gdk::Key::Return | gdk::Key::KP_Enter),
            state.contains(gdk::ModifierType::META_MASK),
            state.contains(gdk::ModifierType::CONTROL_MASK),
        ) {
            send();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    widget.add_controller(keys);
}
