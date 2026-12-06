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

/// Each place query's found in label's text (any case) shaded as a match found is (chatfind.shade_found: the tokens'
/// found.match), over what else it's drawn with.
pub fn shade_found(label: &gtk::Label, query: &str) {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return;
    }
    let dark = libadwaita::StyleManager::default().is_dark();
    let Ok(theme) = baude_theme::Theme::from_files("Default", None, None) else {
        return;
    };
    let mode = if dark { baude_theme::Mode::Dark } else { baude_theme::Mode::Light };
    let Some(color) = theme.color(mode, "found.match") else {
        return;
    };
    let [r, g, b, a] = color.0;
    let text = label.text().to_string();
    let lower = text.to_lowercase();
    if lower.len() != text.len() {
        return;
    }
    let attrs = label.attributes().unwrap_or_default();
    let mut from = 0;
    while let Some(at) = lower[from..].find(&query) {
        let (start, end) = ((from + at) as u32, (from + at + query.len()) as u32);
        let mut bg = gtk::pango::AttrColor::new_background(r as u16 * 257, g as u16 * 257, b as u16 * 257);
        bg.set_start_index(start);
        bg.set_end_index(end);
        attrs.insert(bg);
        let mut alpha = gtk::pango::AttrInt::new_background_alpha((a as u32 * 257) as u16);
        alpha.set_start_index(start);
        alpha.set_end_index(end);
        attrs.insert(alpha);
        from += at + query.len();
    }
    label.set_attributes(Some(&attrs));
}
