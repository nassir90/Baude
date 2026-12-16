//! Small widget helpers shared by the window's parts (widgets.py's).

use gtk::prelude::*;
use gtk4 as gtk;
use gtk::glib;

/// A dimension token's pixels (baudelib.tokens.px): schema/tokens, as the Python and Android apps read them.
/// The accent as @accent_bg_color has it where widget is drawn: a theme's own, else the one picked in Settings, else
/// the system's (widgets.accent_rgba). Not adw's accent_color_rgba, which is only ever the system's.
pub fn accent_rgba(widget: &impl IsA<gtk::Widget>) -> gtk::gdk::RGBA {
    #[allow(deprecated)]
    widget
        .as_ref()
        .style_context()
        .lookup_color("accent_bg_color")
        .unwrap_or_else(|| libadwaita::StyleManager::default().accent_color_rgba())
}

/// A colour token as the theme drawn now has it, light or dark as the window is ([r, g, b, a]).
pub fn token_color(path: &str) -> Option<[u8; 4]> {
    let shell = crate::app::active_shell()?;
    let mode = if libadwaita::StyleManager::default().is_dark() { baude_theme::Mode::Dark } else { baude_theme::Mode::Light };
    let color = shell.style.theme().color(mode, path)?;
    Some(color.0)
}

/// A popover over a box's text with its list's (child's) left side on x, a typed @'s or /'s place
/// (widgets.PickList.over). GTK centres a popover's frame (its padding round the list too) on what it points at, and
/// on macOS takes no offset: pointed half the list's width past x, the list's left lands on x, whatever the padding.
pub fn place_popover(pop: &gtk::Popover, child: &gtk::Widget, x: i32, y: i32, height: i32) {
    let (_, width, _, _) = child.measure(gtk::Orientation::Horizontal, -1);
    pop.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x + width / 2, y, 1, height)));
    pop.popup();
}

pub fn px(path: &str) -> i32 {
    baude_theme::css_template(&format!("{{{path}}}"))
        .ok()
        .and_then(|value| value.strip_suffix("px").and_then(|n| n.parse::<f64>().ok()))
        .map_or(0, |n| n.round() as i32)
}

/// A duration token's seconds (baudelib.tokens.seconds): "900ms" or "0.9s"; None if it isn't one.
pub fn seconds(path: &str) -> Option<f64> {
    let value = baude_theme::css_template(&format!("{{{path}}}")).ok()?;
    match value.strip_suffix("ms") {
        Some(ms) => ms.trim().parse::<f64>().ok().map(|n| n / 1000.0),
        None => value.strip_suffix('s')?.trim().parse::<f64>().ok(),
    }
}

/// child in a frame as narrow as it's made, its own width held only as wide as there's room (what's past the edge
/// cut off): so one part (the find bar, the status line) never holds a chat pane wider than it's split to (owner,
/// 2026-12-13: "lower the minimum width significantly").
pub fn shrinkable(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder()
        .child(child)
        .hscrollbar_policy(gtk::PolicyType::External)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_width(true)
        .propagate_natural_height(true)
        .build()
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
    // (focusable, as a selectable label is: its selection and ⌘C/Ctrl+C go through focus; the chat doesn't jump to it,
    // its viewport doesn't scroll to focus: TranscriptView::attach_scroller)
    label.set_selectable(true);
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
    // (selectable text: the text cursor, whatever's under it, as GTK's own text has: BaudeInternal#639)
    if widget.downcast_ref::<gtk::Label>().is_some_and(|l| l.is_selectable()) {
        return Some("text");
    }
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
                    toggles_on_its_button(popover);
                }
                // (a button's popover made to toggle as the button shows, before it's ever up: its autohide can only
                // change while it's not, see toggles_on_its_button)
                if widget.is::<gtk::MenuButton>() || widget.is::<gtk::DropDown>() {
                    let mut child = widget.first_child();
                    while let Some(c) = child {
                        if let Some(popover) = c.downcast_ref::<gtk::Popover>() {
                            toggles_on_its_button(popover);
                        }
                        child = c.next_sibling();
                    }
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

/// A dropdown's or menu button's popover closed by its button when pressed again, never closed and opened straight
/// back (BaudeInternal#662). GTK's autohide closes a popover on a press outside it; on macOS, where a popover is a window
/// of its own, that same press then reaches the button, which sees it closed and opens it again. So these popovers
/// don't autohide: their button toggles them (GtkMenuButton's and GtkDropDown's own toggle), and a press anywhere else
/// in the window, or the window losing focus, closes them (closes_elsewhere). Other popovers (context menus, ones
/// anchored to rows) keep GTK's autohide. Once a popover.
fn toggles_on_its_button(popover: &gtk::Popover) {
    let Some(button) = popover.parent() else {
        return;
    };
    if !(button.is::<gtk::MenuButton>() || button.is::<gtk::DropDown>()) {
        return;
    }
    // SAFETY: only this function sets or reads the key, and always as a unit.
    unsafe {
        if popover.data::<()>("baude-toggled").is_some() {
            return;
        }
        popover.set_data("baude-toggled", ());
    }
    // (GTK makes a popover's window with its autohide: changed while it's up, the window's taken away under it and
    // GTK goes on presenting nothing every frame, "gdk_popup_present: assertion 'GDK_IS_POPUP (popup)' failed", the
    // app stuck. One already made, as the map hook sees one about to show, keeps autohide this once and changes once
    // it's closed.)
    if popover.is_realized() {
        let once = std::cell::Cell::new(true);
        popover.connect_unmap(move |popover| {
            if once.replace(false) {
                let popover = popover.clone();
                glib::idle_add_local_once(move || popover.set_autohide(false));
            }
        });
    } else {
        popover.set_autohide(false);
    }
    // (Escape closes it, as it does a popover that autohides)
    let keys = gtk::EventControllerKey::new();
    let weak = popover.downgrade();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gtk::gdk::Key::Escape
            && let Some(popover) = weak.upgrade()
        {
            popover.popdown();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    popover.add_controller(keys);
    if let Some(window) = button.root().and_downcast::<gtk::Window>() {
        closes_elsewhere(&window);
    }
}

/// The window's toggled popovers (toggles_on_its_button) closed by a press outside them and their buttons, or by the
/// window going inactive, as autohide would have. Once a window.
fn closes_elsewhere(window: &gtk::Window) {
    // SAFETY: only this function sets or reads the key, and always as a unit.
    unsafe {
        if window.data::<()>("baude-closes-elsewhere").is_some() {
            return;
        }
        window.set_data("baude-closes-elsewhere", ());
    }
    let press = gtk::GestureClick::new();
    press.set_button(0);
    press.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = window.downgrade();
    press.connect_pressed(move |gesture, _, x, y| {
        let Some(window) = weak.upgrade() else { return };
        let surface = gesture.current_event().and_then(|e| e.surface());
        for popover in toggled_open(window.upcast_ref()) {
            // (a press in the popover itself is its own; one on its button, the button's toggle)
            let inside = surface.is_some() && popover.surface() == surface;
            let on_button = popover
                .parent()
                .and_then(|b| b.compute_bounds(&window))
                .is_some_and(|r| r.contains_point(&gtk::graphene::Point::new(x as f32, y as f32)));
            if !inside && !on_button {
                popover.popdown();
            }
        }
    });
    window.add_controller(press);
    window.connect_is_active_notify(|window| {
        if !window.is_active() {
            for popover in toggled_open(window.upcast_ref()) {
                popover.popdown();
            }
        }
    });
}

/// Every toggled popover (toggles_on_its_button) under widget that's up.
fn toggled_open(widget: &gtk::Widget) -> Vec<gtk::Popover> {
    fn walk(widget: &gtk::Widget, out: &mut Vec<gtk::Popover>) {
        let mut child = widget.first_child();
        while let Some(c) = child {
            if let Some(p) = c.downcast_ref::<gtk::Popover>()
                && p.is_visible()
                // SAFETY: as toggles_on_its_button reads it.
                && unsafe { p.data::<()>("baude-toggled").is_some() }
            {
                out.push(p.clone());
            }
            walk(&c, out);
            child = c.next_sibling();
        }
    }
    let mut out = Vec::new();
    walk(widget, &mut out);
    out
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

/// A rename box as its dialog opens: focused, its text all picked, so typing replaces the name (BaudeInternal#692).
/// After the dialog's own first focus (an AlertDialog's goes to its default response as it's shown).
pub fn focus_all(entry: &gtk::Entry) {
    let entry = entry.downgrade();
    glib::idle_add_local_once(move || {
        if let Some(entry) = entry.upgrade() {
            entry.grab_focus();
            entry.select_region(0, -1);
        }
    });
}

/// The text that zooms (.zoomable: a chat's, a page's) drawn at zoom (1.0 its usual size): Baude's ⌘+ and ⌘− and its
/// Global Scale, Record's too (B-76).
pub fn set_text_zoom(zoom: f64) {
    thread_local!(static ZOOM_CSS: gtk::CssProvider = {
        let css = gtk::CssProvider::new();
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_USER + 30);
        }
        css
    });
    ZOOM_CSS.with(|css| css.load_from_string(&format!(".zoomable {{ font-size: {zoom:.2}em; }}")));
}
