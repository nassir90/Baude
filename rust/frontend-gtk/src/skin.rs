//! A theme package's skin over a window of one inside (Multiplex's, Emission's, Record's), as themeskin.py draws it:
//! the chrome's art (Emission's address bar, the tab strips: chrome_css), the frame see-through over the theme's
//! scene with the inside on glass and the bar's words in the header's ink (scene_css), and the package's fonts given
//! to Pango so its CSS can name them (themepackage.give_fonts). Its pictures are unpacked where CSS can name them.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Mutex,
};

use baude_theme::{Artwork, Theme, ThreeSlice};
use pango::prelude::FontMapExt;
// Theme skin.json holds free-form extension properties (`baude_theme::Skin.properties`).
use serde_json::Value;

/// A skin's colour (#rrggbb, or #aarrggbb as the phone's are) as CSS's rgb()/rgba(), else fallback (themeskin.rgba).
pub fn rgba(value: Option<&Value>, fallback: &str) -> String {
    let Some(hex) = value
        .and_then(Value::as_str)
        .and_then(|v| v.strip_prefix('#'))
    else {
        return fallback.to_string();
    };
    let byte = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
    match hex.len() {
        8 => match (byte(0), byte(2), byte(4), byte(6)) {
            (Some(a), Some(r), Some(g), Some(b)) => {
                format!("rgba({r},{g},{b},{:.3})", f64::from(a) / 255.0)
            }
            _ => fallback.to_string(),
        },
        6 => match (byte(0), byte(2), byte(4)) {
            (Some(r), Some(g), Some(b)) => format!("rgb({r},{g},{b})"),
            _ => fallback.to_string(),
        },
        _ => fallback.to_string(),
    }
}

/// How opaque a full-screen pane's ground is over the scene (skin.json's glass.pane; 0.55 if none).
pub fn pane_tint(artwork: &Artwork) -> f64 {
    skin_key(artwork, "glass")
        .and_then(|g| g.get("pane"))
        .and_then(Value::as_f64)
        .unwrap_or(0.55)
        .clamp(0.0, 1.0)
}

fn skin_key<'a>(artwork: &'a Artwork, key: &str) -> Option<&'a Value> {
    artwork.skin.as_ref()?.properties.get(key)
}

fn get<'a>(v: Option<&'a Value>, key: &str) -> Option<&'a Value> {
    v.and_then(|v| v.get(key))
}

/// Where the package's files are unpacked for CSS to name (the cache's, a folder per theme).
fn unpacked(theme: &Theme, path: &str) -> Option<PathBuf> {
    let bytes = theme.artwork()?.asset(path)?;
    let safe: String = theme
        .name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let file = etcetera::choose_base_strategy().ok().map(|b| {
        use etcetera::BaseStrategy;
        b.cache_dir()
            .join("baude")
            .join("theme-art")
            .join(safe)
            .join(path)
    })?;
    if std::fs::metadata(&file).map(|m| m.len() as usize).ok() != Some(bytes.len()) {
        std::fs::create_dir_all(file.parent()?).ok()?;
        std::fs::write(&file, bytes).ok()?;
    }
    Some(file)
}

fn url(path: &Path) -> String {
    format!(
        "url(\"file://{}\")",
        path.display().to_string().replace('"', "\\\"")
    )
}

fn scaled(theme: &Theme, one: Option<&str>, two: Option<&str>) -> Option<String> {
    let one = unpacked(theme, one?)?;
    Some(match two.and_then(|t| unpacked(theme, t)) {
        Some(two) => format!("-gtk-scaled({}, {})", url(&one), url(&two)),
        None => url(&one),
    })
}

/// CSS putting sel on a skin's 3-slice art (themeskin.three_slice): its caps as they are, the middle repeated a whole
/// number of times, its middle's opaque part under it; "" without the picture.
fn three_slice(
    sel: &str,
    theme: &Theme,
    spec: &ThreeSlice,
    ink: Option<&Value>,
    selected: bool,
) -> String {
    let (art, art2, middle, middle2) = if selected {
        (
            &spec.selected,
            &spec.selected2x,
            &spec.selected_middle,
            &spec.selected_middle2x,
        )
    } else {
        (&spec.art, &spec.art2x, &spec.middle, &spec.middle2x)
    };
    let Some(source) = scaled(theme, art.as_deref(), art2.as_deref()) else {
        return String::new();
    };
    let [left, right] = spec.slice;
    let [top, pr, bottom, pl] = spec.padding;
    let height = spec.height;
    let ground = match scaled(theme, middle.as_deref(), middle2.as_deref()) {
        Some(under) => format!(
            "background-image: {under}; background-repeat: no-repeat; background-position: {}px 0; background-size: \
             calc(100% - {}px) 100%;",
            left as i64 - 1,
            (left + right) as i64 - 2
        ),
        None => "background: none;".into(),
    };
    format!(
        "{sel} {{ background-color: transparent; {ground} box-shadow: none; outline: none; border: none;\n  \
         border-radius: 0; border-image-source: {source}; border-image-slice: {height} {right} 0 {left};\n  \
         border-image-width: {height}px {right}px 0 {left}px; border-image-repeat: round stretch;\n  min-height: \
         {}px; padding: {top}px {pr}px {bottom}px {pl}px;\n  color: {}; }}",
        height.saturating_sub(top + bottom),
        rgba(ink, "inherit")
    )
}

/// Emission's address bar and the tab strips on the skin's art (themeskin.chrome_css).
fn chrome_css(theme: &Theme, artwork: &Artwork) -> String {
    let Some(skin) = artwork.skin.as_ref() else {
        return String::new();
    };
    let props = &skin.properties;
    let mut parts = Vec::new();
    if let Some(address) = &skin.address {
        let ink_v = get(props.get("address"), "ink");
        let rule = three_slice(
            "entry.skin-address, entry.skin-address:focus-within",
            theme,
            address,
            ink_v,
            false,
        );
        if !rule.is_empty() {
            let ink = rgba(ink_v, "currentColor");
            parts.push(format!(
                "{rule}\nentry.skin-address > text {{ color: {ink}; caret-color: {ink}; }}\nentry.skin-address > text > \
                 placeholder {{ color: alpha({ink}, 0.6); }}\nentry.skin-address > text > selection {{ \
                 background-color: alpha({ink}, 0.22); color: {ink}; }}\nentry.skin-address > image {{ color: {ink}; }}"
            ));
        }
    }
    if let Some(tabs) = &skin.tabs {
        let tab = ".skin-tabs tabbar tab";
        let rule = three_slice(
            &format!("{tab}, {tab}:hover"),
            theme,
            tabs,
            get(props.get("tabs"), "ink"),
            false,
        );
        if !rule.is_empty() {
            parts.push(rule);
            if tabs.selected.is_some() {
                parts.push(three_slice(
                    &format!("{tab}:selected, {tab}:selected:hover"),
                    theme,
                    tabs,
                    get(props.get("tabs"), "selectedInk"),
                    true,
                ));
            }
            parts.push(format!(
                "{tab}:hover {{ filter: brightness(1.04); }}\n{tab} label, {tab} button {{ color: inherit; }}\n{tab} \
                 button {{ background: none; box-shadow: none; }}\n{tab} button:hover {{ background-color: \
                 alpha(currentColor, 0.12); }}\n.skin-tabs tabbar tabbox > separator {{ opacity: 0; }}"
            ));
        }
    }
    parts.retain(|p| !p.is_empty());
    parts.join("\n")
}

/// The family of the skin's font key (fonts.title, fonts.label), given to Pango; None without one.
pub fn font(artwork: &Artwork, key: &str) -> Option<String> {
    give_fonts(artwork);
    artwork.font(key)?.families.first().cloned()
}

static GIVEN: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// Every font in the package given to Pango (once each), so its CSS can name their families.
pub fn give_fonts(artwork: &Artwork) {
    let Some(dir) = etcetera::choose_base_strategy().ok().map(|b| {
        use etcetera::BaseStrategy;
        b.cache_dir().join("baude").join("theme-fonts")
    }) else {
        return;
    };
    let mut given = GIVEN.lock().unwrap_or_else(|e| e.into_inner());
    let given = given.get_or_insert_with(HashSet::new);
    let map = pango::FontMap::from(pangocairo::FontMap::default());
    let mut added = false;
    for (path, font) in &artwork.fonts {
        let name = format!(
            "{:016x}-{}",
            seahash(&font.bytes),
            path.rsplit('/').next().unwrap_or("font")
        );
        if !given.insert(name.clone()) {
            continue;
        }
        let file = dir.join(&name);
        if !file.exists()
            && (std::fs::create_dir_all(&dir).is_err()
                || std::fs::write(&file, &font.bytes).is_err())
        {
            continue;
        }
        added |= map.add_font_file(&file).is_ok();
    }
    if added {
        map.changed();
    }
}

fn seahash(bytes: &[u8]) -> u64 {
    // FNV-1a: a name for a font's bytes, the same each run.
    bytes.iter().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    })
}

/// With a scene behind the window: the frame see-through, the inside on glass, the bar's words in the header's ink
/// (themeskin.scene_css: the parts a window of one inside has).
fn scene_css(artwork: &Artwork) -> String {
    if artwork.scene_for_window().is_none() {
        return String::new();
    }
    let glass = skin_key(artwork, "glass");
    let g_edge = rgba(get(glass, "edge"), "rgba(255,255,255,0.14)");
    let pane = pane_tint(artwork);
    let header = skin_key(artwork, "header");
    let h_ink = rgba(get(header, "ink"), "white");
    let h_shadow = rgba(get(header, "shadow"), "rgba(0,0,0,0.45)");
    let title = font(artwork, "title");
    let title_font = match &title {
        Some(t) => format!("font-family: \"{t}\"; font-weight: normal;"),
        None => "font-weight: bold;".into(),
    };
    let (title_em, tab_em) = if title.is_some() {
        (1.5, 1.25)
    } else {
        (1.1, 1.0)
    };
    let folder_em = if title.is_some() { 1.45 } else { 1.2 };
    format!(
        "
window.scene-on, window.scene-on .baude-frame, window.scene-on .baude-frame headerbar {{ background: none;
  background-color: transparent; }}
window.scene-on .baude-frame headerbar .title, window.scene-on .baude-frame headerbar .subtitle {{ color: {h_ink};
  text-shadow: 0 1px 6px {h_shadow}; }}
window.scene-on .baude-frame headerbar .subtitle {{ opacity: 1; }}
window.scene-on .baude-frame headerbar {{ color: {h_ink}; }}
window.scene-on .baude-frame headerbar entry {{ color: @window_fg_color; }}
window.scene-on .baude-frame headerbar button {{ -gtk-icon-shadow: 0 1px 4px {h_shadow}; text-shadow: 0 1px 4px {h_shadow}; }}
window.scene-on .baude-frame headerbar popover,
window.scene-on .baude-frame headerbar popover button {{ -gtk-icon-shadow: none; text-shadow: none; }}
window.scene-on .baude-frame headerbar, window.scene-on .baude-frame headerbar > windowhandle,
window.scene-on .baude-frame headerbar > windowhandle > box {{ background: none; box-shadow: none; border: none; }}
window.scene-on .baude-frame headerbar .title {{ {title_font} font-size: {title_em}em; }}
window.scene-on .baude-inside tabbar tab label {{ {title_font} font-size: {tab_em}em; }}
window.scene-on .baude-inside {{ background-color: alpha(@view_bg_color, {pane}); border-color: {g_edge}; }}
window.scene-on .baude-inside tabbar, window.scene-on .baude-inside tabbar .box,
window.scene-on .baude-frame tabbar, window.scene-on .baude-frame tabbar .box {{ background: none;
  box-shadow: none; }}
window.scene-on .session-sidebar .sidebar-folder {{ {title_font} font-size: {folder_em}em; opacity: 1; color: {h_ink};
  text-shadow: 0 2px 8px {h_shadow}; }}
window.scene-on .session-sidebar .sidebar-header button {{ text-shadow: 0 1px 4px {h_shadow};
  -gtk-icon-shadow: 0 1px 4px {h_shadow}; }}
window.scene-on .over-scene {{ background-color: @baude_frame; }}
window.scene-on .over-scene .baude-inside, window.scene-on .baude-inside.over-scene {{
  background-color: @baude_inside; }}
"
    )
}

/// The skin's CSS for a theme (empty: none, or Default).
pub fn css(theme: &Theme) -> String {
    let Some(artwork) = theme.artwork() else {
        return String::new();
    };
    give_fonts(artwork);
    [chrome_css(theme, artwork), scene_css(artwork)]
        .into_iter()
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skin_colours_are_androids() {
        assert_eq!(
            rgba(Some(&Value::from("#73000000")), "x"),
            "rgba(0,0,0,0.451)"
        );
        assert_eq!(rgba(Some(&Value::from("#ffffff")), "x"), "rgb(255,255,255)");
        assert_eq!(rgba(None, "white"), "white");
    }
}
