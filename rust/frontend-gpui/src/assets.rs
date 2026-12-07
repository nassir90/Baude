//! Icons: Baude's own (schema/icons, the Python app's Adwaita and Baude symbolics), then gpui-component's Lucide set
//! for those Adwaita has no copy of here (the window controls, the sidebar toggles, the main menu).

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

pub struct Assets;

/// schema/icons, whole: every icon the Python app has, by its path under there (adwaita/…, baude/…, kube/…).
static ICONS: include_dir::Dir<'static> =
    include_dir::include_dir!("$CARGO_MANIFEST_DIR/../../schema/icons");

fn baude(path: &str) -> Option<&'static [u8]> {
    // (a model family's mark, asked for as Baude's own (baude/baude-model-…), kept with the families' in models/)
    let moved;
    let path = match path.strip_prefix("baude/baude-model-") {
        Some(rest) => {
            moved = format!("models/baude-model-{rest}");
            moved.as_str()
        }
        None => path,
    };
    ICONS.get_file(path).map(|file| file.contents())
}

/// One of Baude's own icons by its asset path (adwaita/… or baude/…), if it's one of them.
pub fn icon(path: &str) -> Option<&'static [u8]> {
    baude(path)
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        match baude(path) {
            Some(bytes) => Ok(Some(Cow::Borrowed(bytes))),
            // (the rest of Baude's icons, from the checkout's schema/icons as the Python app reads them)
            None if ["adwaita/", "baude/", "models/", "apps/", "kube/", "links/"]
                .iter()
                .any(|g| path.starts_with(g)) =>
            {
                match std::fs::read(
                    client_core::prefs::checkout()
                        .join("schema/icons")
                        .join(path),
                ) {
                    Ok(bytes) => Ok(Some(Cow::Owned(bytes))),
                    Err(_) => gpui_component_assets::Assets.load(path),
                }
            }
            None => gpui_component_assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        gpui_component_assets::Assets.list(path)
    }
}
