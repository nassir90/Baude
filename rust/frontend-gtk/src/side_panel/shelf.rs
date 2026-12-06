//! The side panel's switcher as a theme's shelf (themeskin.dress_shelf): each page shown a present (shelf.presents, in
//! turn) with its icon on a folded paper label on its front, in perspective (baude_theme::presents, as themeshelf
//! draws it), its name on a gift tag, the presents standing on a snowy wooden board; or Baude's own again.

use std::path::PathBuf;

use adw::prelude::*;
use baude_theme::{Theme, image, presents};
use client_core::side_panel::Page;
use gtk::{gdk, glib};
use gtk4 as gtk;
use libadwaita as adw;

/// The shelf's CSS for a switcher showing pages (in the stack's order: index, page, shown), its present pictures drawn
/// into the cache folder once; None: the theme has no shelf.
pub fn css(theme: &Theme, pages: &[(usize, Page, bool)]) -> Option<String> {
    let look = theme.look();
    let shelf = look
        .shelf
        .as_ref()
        .filter(|shelf| !shelf.presents.is_empty())?;
    let title = look
        .fonts
        .get("title")
        .map(|font| format!("font-family: \"{font}\"; font-weight: normal;"))
        .unwrap_or_else(|| "font-weight: bold;".into());
    let (snow, tag, ink, twine) = (
        shelf.snow.css(),
        shelf.tag.css(),
        shelf.tag_ink.css(),
        shelf.twine.css(),
    );
    let folder = glib::user_cache_dir()
        .join("baude")
        .join("presents")
        .join(sanitize(&theme.name));
    let _ = std::fs::create_dir_all(&folder);
    let wood = shelf
        .wood
        .as_ref()
        .and_then(|bytes| cached(&folder.join("wood.png"), || decode(bytes)))
        .map(|path| format!(", url(\"file://{}\")", path.display()))
        .unwrap_or_default();
    let mut rules = vec![format!(
        "viewswitcher.skin-shelf {{ background-image: linear-gradient(to bottom, transparent calc(100% - 24px),
    {snow} calc(100% - 24px), {snow} calc(100% - 20px), transparent calc(100% - 20px), transparent calc(100% - 4px),
    rgba(0,0,0,0.35) calc(100% - 4px)){wood};
  background-position: 0 0, 0 calc(100% - 4px); background-size: 100% 100%, auto 16px;
  background-repeat: no-repeat, repeat-x; padding: 0 6px 6px; }}
viewswitcher.skin-shelf > button {{ background-color: transparent; background-repeat: no-repeat;
  background-position: center 7px; background-size: auto 46px; min-width: 62px; padding: 0 2px 2px;
  box-shadow: none; }}
viewswitcher.skin-shelf > button:checked {{ background-position: center 0; background-size: auto 50px; }}
viewswitcher.skin-shelf > button image {{ opacity: 0; -gtk-icon-size: 50px; margin-bottom: 2px; }}
viewswitcher.skin-shelf > button label {{ {title} font-size: 1em; color: alpha({ink}, 0.75);
  background-color: {tag}; border: 1px solid {twine}; border-radius: 3px; padding: 0 4px; transform: rotate(-3deg); }}
viewswitcher.skin-shelf > button:nth-child(even) label {{ transform: rotate(3deg); }}
viewswitcher.skin-shelf > button:checked label {{ color: {ink}; }}"
    )];
    // (dealt over the pages shown, in turn: a page coming or going deals them again, BaudeInternal#592)
    let icons = crate::app::icons_folder().join("adwaita");
    // (GTK's nth-child counts the buttons shown: a hidden page's isn't one)
    for (dealt, (_, page, _)) in pages.iter().filter(|(_, _, shown)| *shown).enumerate() {
        let k = dealt % shelf.presents.len();
        let (name, fallback) = page.icon();
        let icon = std::fs::read(icons.join(format!("{name}.svg")))
            .or_else(|_| std::fs::read(icons.join(format!("{fallback}.svg"))))
            .ok();
        let path = folder.join(format!("present-{k}-{name}.png"));
        let face = shelf.faces.get(k).and_then(Option::as_ref);
        if let Some(path) = cached(&path, || {
            presents::dress(&shelf.presents[k], face, icon.as_deref(), shelf.tag_ink)
        }) {
            rules.push(format!(
                "viewswitcher.skin-shelf > button:nth-child({}) {{ background-image: url(\"file://{}\"); }}",
                dealt + 1,
                path.display()
            ));
        }
    }
    Some(rules.join("\n"))
}

/// Over a theme's scene (the window scene-on, as themeskin's scene_css has it): the panel clear, its pages frosted as
/// the chat is, the same tint and fine edge; the switcher on the scene (P801).
pub fn scene_css(theme: &Theme) -> Option<String> {
    let look = theme.look();
    let glass = look.glass.filter(|_| look.backdrop.is_some())?;
    Some(format!(
        "window.scene-on .side-panel {{ background: none; background-color: transparent; }}
window.scene-on .side-pages {{ background-color: alpha(@view_bg_color, {pane}); box-shadow: inset 0 0 0 1px {edge}; }}",
        pane = glass.pane,
        edge = glass.edge.css()
    ))
}

/// The switcher dressed as the shelf (on) or as Baude's own: the board the panel's width, the pages centred.
pub fn dress(switcher: &adw::ViewSwitcher, on: bool, skinned: bool) {
    for (class, set) in [("skin-shelf", on), ("skin-switcher", skinned)] {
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
}

fn sanitize(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect()
}

fn decode(bytes: &[u8]) -> Option<image::RgbaImage> {
    image::load_from_memory(bytes).ok().map(|i| i.to_rgba8())
}

/// path, drawn by draw if it isn't there yet.
fn cached(path: &PathBuf, draw: impl FnOnce() -> Option<image::RgbaImage>) -> Option<PathBuf> {
    if path.exists() {
        return Some(path.clone());
    }
    let picture = draw()?;
    let (w, h) = picture.dimensions();
    let texture = gdk::MemoryTexture::new(
        w as i32,
        h as i32,
        gdk::MemoryFormat::R8g8b8a8,
        &glib::Bytes::from_owned(picture.into_raw()),
        w as usize * 4,
    );
    texture.save_to_png(path).ok()?;
    Some(path.clone())
}
