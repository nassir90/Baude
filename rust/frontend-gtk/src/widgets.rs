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
    let Some(root) = etcetera::choose_base_strategy().ok().map(|b| b.cache_dir().join("baude").join("app-icons")) else {
        return;
    };
    for (size, svg) in svgs {
        let path = root.join("hicolor").join(size).join("apps").join(format!("{app_id}.svg"));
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
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema/icons"));
    let theme = gtk::IconTheme::for_display(display);
    for folder in ["baude", "kube", "adwaita", "models"] {
        theme.add_search_path(icons.join(folder));
    }
}
