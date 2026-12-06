//! Icons: Baude's own (all of schema/icons, the Python app's Adwaita and Baude symbolics, embedded whole), then
//! gpui-component's Lucide set for those Adwaita has no copy of here (the window controls, the sidebar toggles, the
//! main menu).

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

pub struct Assets;

/// schema/icons, every file, by its path under it (adwaita/…svg, baude/…svg, models/…).
#[derive(rust_embed::Embed)]
#[folder = "../../schema/icons/"]
struct Icons;

/// One of Baude's own icons by its asset path (adwaita/….svg or baude/….svg), if it's one of them.
pub fn icon(path: &str) -> Option<Cow<'static, [u8]>> {
    Icons::get(path).map(|file| file.data)
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        match icon(path) {
            Some(bytes) => Ok(Some(bytes)),
            None => gpui_component_assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        gpui_component_assets::Assets.list(path)
    }
}
