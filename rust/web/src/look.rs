//! What Settings' General page changes of the look, put on the page as it changes, here or in another of the account's
//! pages: the accent (its fill, and its ink kept readable on the grounds it's written on), the text's, the icons' and the
//! chat's sizes, the code font, full-width text and long code lines. All of it's custom properties and classes on the
//! page's root, over style.rs's tokens: baude.css says what they do.

use baude_theme::{Color, Mode, Theme, skin::readable_color};
use client_core::{prefs::{self, Flag, GeneralSettings, Scale}, state::Settings};
use leptos::prelude::*;
use wasm_bindgen::JsCast;

use crate::settings::Saved;

/// The classes on the page's root.
const FULL: &str = "full-width";
const LONG: &str = "long-lines";
/// Once the first look is drawn: an accent changed after it fades in.
const FADES: &str = "fades";
const STYLE_ID: &str = "look";

/// Whether the chat's text runs the pane's whole width: on till it's switched off, as a fresh installation starts.
pub fn full_width(settings: &Settings) -> bool {
    Flag::FullWidth.get(settings).unwrap_or(true)
}

/// An accent as ink: as light or dark as its ground wants it, its hue its own.
fn ink([r, g, b]: [f32; 3], dark: bool) -> Color {
    let (most, least) = (r.max(g).max(b), r.min(g).min(b));
    let light = (most + least) / 2.0;
    let spread = most - least;
    let deep = if spread == 0.0 { 0.0 } else { spread / (1.0 - (2.0 * light - 1.0).abs()) };
    let to = if dark { light.max(0.7) } else { light.min(0.48) };
    let reach = (1.0 - (2.0 * to - 1.0).abs()) * deep;
    let part = |c: f32| {
        let at = if spread == 0.0 { 0.0 } else { (c - least) / spread };
        ((to - reach / 2.0 + at * reach) * 255.0).round() as u8
    };
    Color([part(r), part(g), part(b), 255])
}

/// The picked accent's properties in one mode; none for System, whose are the theme's.
fn accent(theme: &Theme, mode: Mode, name: Option<&str>) -> String {
    let Some((name, rgb)) = name.and_then(|n| Some((n, prefs::accent_rgb(n)?))) else { return String::new() };
    let palette = theme.palette(mode);
    let mut words = ink(rgb, mode == Mode::Dark);
    if let Some(&text) = palette.colors.get("libadwaita.window_fg_color") {
        for ground in ["baude.inside", "baude.frame", "libadwaita.dialog_bg_color"] {
            if let Some(&ground) = palette.colors.get(ground) {
                words = readable_color(words, ground, text);
            }
        }
    }
    format!("--libadwaita-accent_bg_color:var(--accent-{name});--libadwaita-accent_color:{};", words.css())
}

/// The text's sizes, `by` as large.
fn sizes(by: f64) -> String {
    ["body", "body-line", "caption", "title"]
        .map(|of| format!("--font-{of}:{}px;", (prefs::token_px(&format!("font.{of}")) * by * 100.0).round() / 100.0))
        .concat()
}

/// The stylesheet over the theme's for these settings.
fn stylesheet(theme: &Theme, s: &Settings) -> String {
    let (text, icon, zoom) = (s.scale(Scale::Text), s.scale(Scale::Icon), s.zoom_default());
    // (a name in a string of CSS: nothing that ends it)
    let font: String = s.code_font().chars().filter(|c| c.is_alphanumeric() || " -_".contains(*c)).collect();
    format!(
        ":root{{{}--icon-scale:{icon};--code-font:\"{font}\";{}}}\
         .chat-column,.composer{{{}font-size:var(--font-body);line-height:var(--font-body-line);}}\
         @media (prefers-color-scheme:dark){{:root{{{}}}}}",
        sizes(text),
        accent(theme, Mode::Light, s.accent()),
        sizes(text * zoom),
        accent(theme, Mode::Dark, s.accent()),
    )
}

/// Keeps the page's look as the settings have it, till the window goes (the sign-in has the usual look).
pub fn follow(saved: Saved) {
    let Ok(theme) = Theme::from_files("Default", None, None) else { return };
    let Some(document) = web_sys::window().and_then(|w| w.document()) else { return };
    let (Some(root), Some(head), Ok(style)) = (document.document_element(), document.head(), document.create_element("style")) else { return };
    style.set_id(STYLE_ID);
    let _ = head.append_child(&style);
    let shown = Memo::new(move |_| saved.with(|s| (stylesheet(&theme, s), full_width(s), s.flag(Flag::CodeWrap))));
    Effect::new(move |_| {
        let (sheet, full, wrap) = shown.get();
        let known = saved.known();
        style.set_text_content(Some(&sheet));
        let classes = root.class_list();
        let _ = classes.toggle_with_force(FULL, full);
        let _ = classes.toggle_with_force(LONG, !wrap);
        if known && !classes.contains(FADES) {
            // (the first look isn't a change)
            let classes = classes.clone();
            request_animation_frame(move || request_animation_frame(move || drop(classes.add_1(FADES))));
        }
    });
    on_cleanup(|| {
        let Some(document) = web_sys::window().and_then(|w| w.document()) else { return };
        if let Some(style) = document.get_element_by_id(STYLE_ID) {
            style.remove();
        }
        if let Some(root) = document.document_element().and_then(|r| r.dyn_into::<web_sys::Element>().ok()) {
            let _ = root.class_list().remove_3(FULL, LONG, FADES);
        }
    });
}
