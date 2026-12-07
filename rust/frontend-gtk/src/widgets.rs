//! Small widget helpers shared by the window's parts (widgets.py's).

use gtk::prelude::*;
use gtk4 as gtk;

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
