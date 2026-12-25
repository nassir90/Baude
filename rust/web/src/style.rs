//! The look (the GTK frontend's style.rs): every design token from schema/tokens as a CSS custom
//! property (`--libadwaita-view_bg_color`, `--radius-card`), light and dark as the browser prefers, resolved by
//! baude-theme as the desktop resolves them, under Baude for the Web's stylesheet.

use baude_theme::{Mode, Theme};
use serde_json::Value;

const STYLESHEET: &str = concat!(include_str!("../style/fonts.css"), include_str!("../style/baude.css"), include_str!("../style/settings.css"));

/// The tokens' properties for one mode: every colour, then every dimension, number and font weight.
fn properties(theme: &Theme, mode: Mode) -> String {
    let palette = theme.palette(mode);
    let mut css = String::new();
    for (path, color) in &palette.colors {
        css.push_str(&format!("--{}:{};", name(path), color.css()));
    }
    // (a group's $type is its tokens', unless one says its own)
    let mut walk = vec![(String::new(), &palette.tokens, None::<&str>)];
    while let Some((path, node, inherited)) = walk.pop() {
        let Some(map) = node.as_object() else {
            continue;
        };
        let kind = map.get("$type").and_then(Value::as_str).or(inherited);
        if let Some(value) = map.get("$value") {
            let text = match (kind, value) {
                (Some("dimension" | "duration"), Value::Object(v)) => {
                    format!("{}{}", v["value"], v["unit"].as_str().unwrap_or_default())
                }
                (Some("number" | "fontWeight"), Value::Number(n)) => n.to_string(),
                // (a colour the palette doesn't resolve, as the accents and avatars: its sRGB components)
                (Some("color"), Value::Object(v)) if !palette.colors.contains_key(&path) => {
                    let part = |i: usize| v["components"][i].as_f64().unwrap_or(0.0) * 255.0;
                    let alpha = v.get("alpha").and_then(Value::as_f64).unwrap_or(1.0);
                    format!(
                        "rgb({:.0} {:.0} {:.0} / {alpha})",
                        part(0),
                        part(1),
                        part(2)
                    )
                }
                // (a measure that aliases another: the other's property; colours are resolved above)
                (Some(kind), Value::String(alias))
                    if kind != "color" && alias.starts_with('{') && alias.ends_with('}') =>
                {
                    format!("var(--{})", name(&alias[1..alias.len() - 1]))
                }
                _ => continue,
            };
            css.push_str(&format!("--{}:{text};", name(&path)));
            continue;
        }
        for (key, child) in map.iter().filter(|(key, _)| !key.starts_with('$')) {
            let child_path = if path.is_empty() {
                key.clone()
            } else {
                format!("{path}.{key}")
            };
            walk.push((child_path, child, kind));
        }
    }
    css
}

fn name(path: &str) -> String {
    path.replace('.', "-")
}

/// The stylesheet for a theme: its tokens for light and dark, then Baude for the Web's rules over them.
pub fn stylesheet(theme: &Theme) -> String {
    format!(
        ":root{{color-scheme:light dark;{}}}\n@media (prefers-color-scheme: dark){{:root{{{}}}}}\n{STYLESHEET}",
        properties(theme, Mode::Light),
        properties(theme, Mode::Dark),
    )
}

/// Puts the default look on the page.
pub fn install() {
    let Some(document) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    let Ok(theme) = Theme::from_files("Default", None, None) else {
        return;
    };
    if let (Ok(style), Some(head)) = (document.create_element("style"), document.head()) {
        style.set_text_content(Some(&stylesheet(&theme)));
        let _ = head.append_child(&style);
    }
}
