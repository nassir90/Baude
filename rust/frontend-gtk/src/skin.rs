//! A theme package's skin, as themeskin.py draws it, in every gtk-rs window.
//! - Baude's own window: baude-theme's skin CSS (baude_theme::skin, the Python app's selectors) at the user's priority
//!   over the theme's colours, its pictures in a cache folder, and the classes it styles put on the window's widgets as
//!   themeskin's dress_sidebar, dress_ask, dress_shelf and dress_window do: the sidebar's chats on cards, folder names
//!   as titles, the top box on glass, the Inbox row in foil, an ask on its Bot's card, the side panel's pages as
//!   presents on a shelf (or orbs), an empty chat's greeting; classic scrollbars. None of it's made while no package
//!   with a skin is drawn (apply).
//! - A window of one inside (Multiplex's, Emission's, Record's): the chrome's art (Emission's address bar, the tab
//!   strips: chrome_css), the frame see-through over the theme's scene with the inside on glass and the bar's words in
//!   the header's ink (scene_css), put in with the theme's own CSS (css).
//! - The package's fonts given to Pango so its CSS can name them (themepackage.give_fonts).

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Mutex,
};

use baude_theme::{
    Artwork, Look, Theme, ThreeSlice, pick,
    skin::{BotLook, SkinCss, TINTS, ask_classes, bot_class, card_classes},
};
use gtk::{gdk, gio, prelude::*};
use gtk4 as gtk;
use libadwaita as adw;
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

// ---- Baude's own window

const PRIORITY: u32 = gtk::STYLE_PROVIDER_PRIORITY_USER + 10;

#[derive(Default)]
struct State {
    provider: Option<gtk::CssProvider>,
    shelf: Option<gtk::CssProvider>,
    /// The skin drawn (a theme's whose skin dresses something), and where its pictures are.
    look: Option<Rc<Look>>,
    dir: PathBuf,
    /// gtk-overlay-scrolling as it was before a classic skin turned it off.
    overlay: Option<bool>,
    /// A chat's card as the sidebar was last drawn whole, kept while it's searched.
    kept: HashMap<String, (String, Option<BotLook>)>,
    /// Asks' cards drawn, dressed again as the skin changes.
    asks: Vec<(glib::WeakRef<gtk::Widget>, String)>,
    /// Called once a new skin's drawn: the window dresses its parts again.
    changed: Vec<Rc<dyn Fn()>>,
    fonts: Vec<PathBuf>,
}

use gtk::glib;

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// The skin drawn, if it puts its own looks on the app's surfaces (cards, glass, foil): themeskin.paper_skin.
pub fn paper() -> Option<Rc<Look>> {
    STATE.with_borrow(|s| s.look.clone().filter(|l| l.paper()))
}

/// The skin drawn, plain or not.
pub fn look() -> Option<Rc<Look>> {
    STATE.with_borrow(|s| s.look.clone())
}

/// f called each time a theme's skin is drawn (or taken away).
pub fn on_change(f: impl Fn() + 'static) {
    STATE.with_borrow_mut(|s| s.changed.push(Rc::new(f)));
}

/// theme's skin drawn in every window (themeskin.apply): Default, or a package without a skin, Baude's own again.
pub fn apply(theme: &Theme) {
    let Some(display) = gdk::Display::default() else {
        return;
    };
    if let Some(artwork) = theme.artwork() {
        give_fonts(artwork);
    }
    let dir = baude_theme::skin::cache_dir(theme).unwrap_or_else(std::env::temp_dir);
    let skin = SkinCss::new(theme, &dir);
    let look = skin.look().clone();
    scrollbars(look.classic_scrollbars);
    let wanted = theme.artwork().is_some() && skin.wanted();
    let css = wanted.then(|| skin.css());
    let changed = STATE.with_borrow_mut(|s| {
        s.kept.clear();
        s.dir = dir;
        match css {
            Some(css) => {
                let provider = s.provider.get_or_insert_with(|| {
                    let p = gtk::CssProvider::new();
                    p.connect_parsing_error(|_, section, error| {
                        eprintln!("baude: the skin's CSS, {}: {error}", section.to_str());
                    });
                    gtk::style_context_add_provider_for_display(&display, &p, PRIORITY);
                    p
                });
                provider.load_from_string(&css);
                s.look = look.drawn.then(|| Rc::new(look));
            }
            None => {
                if let Some(p) = s.provider.take() {
                    gtk::style_context_remove_provider_for_display(&display, &p);
                }
                s.look = None;
            }
        }
        s.changed.clone()
    });
    for f in changed {
        f();
    }
    let asks = STATE.with_borrow_mut(|s| {
        s.asks.retain(|(w, _)| w.upgrade().is_some());
        s.asks.clone()
    });
    for (card, key) in asks {
        if let Some(card) = card.upgrade() {
            dress_ask(&card, &key);
        }
    }
}

/// skin.json's scrollbars: "classic" puts every scrollbar beside what it scrolls, always shown (gtk-overlay-scrolling
/// off), for a theme.css to bevel; else GTK's own again.
fn scrollbars(classic: bool) {
    let Some(settings) = gtk::Settings::default() else {
        return;
    };
    STATE.with_borrow_mut(|s| {
        if classic && s.overlay.is_none() {
            s.overlay = Some(settings.is_gtk_overlay_scrolling());
            settings.set_gtk_overlay_scrolling(false);
        } else if !classic && let Some(was) = s.overlay.take() {
            settings.set_gtk_overlay_scrolling(was);
        }
    });
}

// ---- the sidebar

/// A sidebar row as dress_sidebar needs it: a chat (its id, whether it's a Bot's, gone, how deep it's nested), or a
/// folder's heading (None).
pub struct RowInfo {
    pub id: String,
    pub bot: bool,
    pub dead: bool,
    pub depth: usize,
}

/// The sidebar's rows (just filled) drawn as the skin's cards and titles, or as Baude's own again: each top-level chat
/// and the sub-chats under it one card, in pieces (a row each). The Inbox row in foil or a blob; the top on glass.
pub fn dress_sidebar(
    rows: &[(gtk::ListBoxRow, Option<RowInfo>)],
    inbox: &impl IsA<gtk::Widget>,
    top: &impl IsA<gtk::Widget>,
    searching: bool,
) {
    let sk = paper();
    inbox.remove_css_class("skin-foil");
    inbox.remove_css_class("skin-blob-row");
    top.remove_css_class("skin-glass");
    top.remove_css_class("skin-blob");
    let classes = card_classes();
    for (row, _) in rows {
        for c in &classes {
            row.remove_css_class(c);
        }
    }
    let Some(sk) = sk else { return };
    let inbox_look = sk
        .surface("inboxRow")
        .or_else(|| sk.surface("inbox"))
        .unwrap_or_default();
    if inbox_look == "blob" && sk.blob.is_some() {
        inbox.add_css_class("skin-blob-row");
    } else if sk.surface("inbox") == Some("foil") {
        inbox.add_css_class("skin-foil");
    }
    top.add_css_class(if sk.surface("search") == Some("blob") && sk.blob.is_some() {
        "skin-blob"
    } else {
        "skin-glass"
    });
    let mut groups: Vec<Option<Vec<(&gtk::ListBoxRow, &RowInfo)>>> = Vec::new();
    for (row, info) in rows {
        match info {
            None => {
                row.add_css_class("skin-folder");
                groups.push(None);
            }
            Some(info) => match groups.last_mut() {
                Some(Some(group)) if info.depth > 0 => group.push((row, info)),
                _ => groups.push(Some(vec![(row, info)])),
            },
        }
    }
    let tints = sk.blob.as_ref().map_or(0, |b| b.tints.len().min(TINTS));
    for group in groups.into_iter().flatten() {
        let head = group[0].1;
        let bot = head.bot && !head.dead;
        let mut kind = sk.card_for(&head.id, group.len() - 1, bot);
        let mut look = if bot { sk.bot_look(&head.id) } else { None };
        STATE.with_borrow_mut(|s| {
            if searching {
                if let Some((k, l)) = s.kept.get(&head.id) {
                    (kind, look) = (k.clone(), *l);
                }
            } else {
                for (_, info) in &group {
                    s.kept.insert(info.id.clone(), (kind.clone(), look));
                }
            }
        });
        if let Some(look) = look {
            kind = look.0.to_owned();
        }
        if !baude_theme::skin::KINDS.contains(&kind.as_str()) || kind == "blob" && sk.blob.is_none()
        {
            continue;
        }
        let n = group.len();
        for (i, (row, _)) in group.into_iter().enumerate() {
            if let Some(look) = look {
                row.add_css_class(&bot_class(look));
            }
            row.add_css_class("skin-card");
            row.add_css_class(&format!("card-{kind}"));
            if kind == "blob" && tints > 0 {
                let tint = *pick(&head.id, &(0..tints).collect::<Vec<_>>());
                row.add_css_class(&format!("blob-tint-{tint}"));
            }
            if i == 0 {
                row.add_css_class("card-top");
            }
            if i == n - 1 {
                row.add_css_class("card-bottom");
            }
        }
    }
}

// ---- the Inbox's asks (its AskCard, when the gtk-rs Inbox draws them, calls these)

/// What picks an ask's card (themeskin.ask_key): its Bot's chat's id (a task's ask, or a Bot chat's own), so a Bot's
/// asks look alike; an ask from a chat that isn't a Bot, its own id.
#[allow(dead_code)]
pub fn ask_key(ask: &serde_json::Value) -> String {
    let has = |k: &str| ask.get(k).is_some_and(|v| !v.is_null() && v != false && v != "");
    let text = |v: &serde_json::Value| match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    };
    if (has("bot") || has("run")) && has("session") {
        text(&ask["session"])
    } else {
        ask.get("id").map(text).unwrap_or_default()
    }
}

/// An ask's card (its widget, .ask-card.card) given its look's classes (ask-look-<kind>, ask-tint-<n>), or none;
/// dressed again as the skin changes.
#[allow(dead_code)]
pub fn dress_ask(card: &impl IsA<gtk::Widget>, key: &str) {
    let widget = card.as_ref().clone().upcast::<gtk::Widget>();
    STATE.with_borrow_mut(|s| {
        if !s
            .asks
            .iter()
            .any(|(w, _)| w.upgrade().as_ref() == Some(&widget))
        {
            s.asks.push((widget.downgrade(), key.to_owned()));
        }
    });
    for c in ask_classes() {
        card.remove_css_class(&c);
    }
    let Some((kind, tint)) = look().and_then(|l| l.ask_card_for(key)) else {
        return;
    };
    card.add_css_class(&format!("ask-look-{kind}"));
    if let Some(tint) = tint {
        card.add_css_class(&format!("ask-tint-{tint}"));
    }
}

// ---- the side panel's pages: a shelf of presents

/// The side panel's switcher as the skin's shelf: each page a present (shelf.presents, in turn) with its icon on a
/// folded paper label on its front, in perspective (baude_theme::shelf), its name on a gift tag; orbs; or Baude's own.
pub fn dress_shelf(switcher: &adw::ViewSwitcher, stack: &adw::ViewStack) {
    let sk = look();
    let mode = sk.as_ref().and_then(|l| l.switcher());
    let on = mode == Some("shelf");
    for (class, set) in [
        ("skin-shelf", on),
        ("skin-orbs", mode == Some("orbs")),
        ("skin-switcher", sk.is_some()),
    ] {
        if set {
            switcher.add_css_class(class);
        } else {
            switcher.remove_css_class(class);
        }
    }
    switcher.set_halign(if on {
        gtk::Align::Fill
    } else {
        gtk::Align::Center
    });
    if !on {
        return;
    }
    let (Some(sk), Some(display)) = (sk, gdk::Display::default()) else {
        return;
    };
    let Some(shelf) = sk.shelf.as_ref() else {
        return;
    };
    let dir = STATE.with_borrow(|s| s.dir.clone());
    let icons = gtk::IconTheme::for_display(&display);
    let pages = stack.pages();
    let mut rules = Vec::new();
    for i in 0..pages.n_items() {
        let k = i as usize % shelf.presents.len();
        let icon = pages
            .item(i)
            .and_downcast::<adw::ViewStackPage>()
            .and_then(|p| p.icon_name())
            .map(|s| s.to_string())
            .unwrap_or_default();
        let out = dir.join(format!(
            "present-{k}-{}.png",
            if icon.is_empty() { "none" } else { &icon }
        ));
        if !out.is_file() {
            let svg = (!icon.is_empty())
                .then(|| icon_svg(&icons, &icon))
                .flatten();
            let face = shelf.faces.get(k).and_then(Option::as_ref);
            let Some(image) =
                baude_theme::shelf::dress(&shelf.presents[k], face, svg.as_deref(), shelf.tag_ink)
            else {
                continue;
            };
            let tmp = out.with_extension("new");
            if std::fs::create_dir_all(&dir).is_err()
                || image
                    .save_with_format(&tmp, image::ImageFormat::Png)
                    .is_err()
                || std::fs::rename(&tmp, &out).is_err()
            {
                continue;
            }
        }
        rules.push(format!(
            "viewswitcher.skin-shelf > button:nth-child({}) {{ background-image: url(\"file://{}\"); }}",
            i + 1,
            out.display()
        ));
    }
    let css = rules.join("\n");
    STATE.with_borrow_mut(|s| {
        s.shelf
            .get_or_insert_with(|| {
                let p = gtk::CssProvider::new();
                gtk::style_context_add_provider_for_display(&display, &p, PRIORITY + 1);
                p
            })
            .load_from_string(&css);
    });
}

/// A symbolic icon's SVG, as the icon theme finds it (a file, or a resource of GTK's).
fn icon_svg(icons: &gtk::IconTheme, name: &str) -> Option<Vec<u8>> {
    let paintable = icons.lookup_icon(
        name,
        &[],
        64,
        2,
        gtk::TextDirection::None,
        gtk::IconLookupFlags::empty(),
    );
    let file = paintable.file()?;
    let (bytes, _) = file.load_contents(gio::Cancellable::NONE).ok()?;
    let bytes = bytes.to_vec();
    (bytes.starts_with(b"<") || bytes.windows(4).take(256).any(|w| w == b"<svg"))
        .then_some(bytes)
}

// ---- an empty chat's greeting (skin.json's welcome)

/// The greeting over an empty chat: the hour's "Good morning" in the heading font, the picture before it at the words'
/// height (themeskin.Greeting).
pub struct Greeting {
    pub root: gtk::Box,
    picture: gtk::Image,
    label: gtk::Label,
}

impl Greeting {
    pub fn new() -> Self {
        let root = gtk::Box::builder()
            .spacing(14)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .can_target(false)
            .visible(false)
            .css_classes(["chat-greeting-box"])
            .build();
        let picture = gtk::Image::builder().valign(gtk::Align::Center).build();
        let label = gtk::Label::builder().css_classes(["chat-greeting"]).build();
        root.append(&picture);
        root.append(&label);
        Self {
            root,
            picture,
            label,
        }
    }

    /// Shown while the chat's empty under a skin with a welcome, its words the hour's as it's shown.
    pub fn follow(&self, empty: bool) {
        let look = look();
        let on = empty && look.as_ref().is_some_and(|l| l.greets);
        if on && !self.root.is_visible() {
            let hour = glib::DateTime::now_local().map_or(9, |t| t.hour());
            let key = if hour < 12 {
                "chat_greeting.morning"
            } else if hour < 18 {
                "chat_greeting.afternoon"
            } else {
                "chat_greeting.evening"
            };
            self.label.set_label(&client_core::copy::say(key, &[]));
            let welcome = look.as_ref().and_then(|l| l.welcome.as_ref());
            let texture = welcome.and_then(|w| {
                gdk::Texture::from_bytes(&glib::Bytes::from(&w.bytes[..])).ok()
            });
            self.picture.set_paintable(texture.as_ref());
            self.picture.set_visible(texture.is_some());
            if let Some(w) = welcome {
                self.picture.set_pixel_size((w.size * 1.05).round() as i32);
            }
        }
        if on != self.root.is_visible() {
            self.root.set_visible(on);
        }
    }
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
