//! Every icon the desktop apps draw, from schema/icons: Baude's own, Adwaita's, the models', and the Lucide and window
//! ones gpui-kit's components draw (gpui_kit::IconName).

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

pub struct Assets;

/// schema/icons, whole: every icon, by its path under there (adwaita/…, baude/…, kube/…).
static ICONS: include_dir::Dir<'static> =
    include_dir::include_dir!("$CARGO_MANIFEST_DIR/../../schema/icons");

/// An icon by its asset path (adwaita/…, baude/…), if there's one.
pub fn icon(path: &str) -> Option<&'static [u8]> {
    ICONS.get_file(path).map(|file| file.contents())
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if path.is_empty() {
            return Ok(None);
        }
        icon(path)
            .map(|bytes| Some(Cow::Borrowed(bytes)))
            .ok_or_else(|| anyhow::anyhow!("no icon {path:?} in schema/icons"))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(ICONS
            .get_dir(path)
            .map(|dir| dir.files().map(|file| file.path().to_string_lossy().into_owned().into()).collect())
            .unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::IconNamed;

    /// A component's icon with no file would be drawn as nothing.
    #[test]
    fn every_component_icon_is_in_schema_icons() {
        for name in gpui_kit::IconName::ALL {
            let path = name.path();
            let bytes = Assets.load(&path).unwrap().unwrap();
            assert!(String::from_utf8_lossy(&bytes).contains("<svg"), "{path}");
        }
        assert!(icon("lucide/arrow-up.svg").is_some());
        assert!(Assets.load("lucide/nothing.svg").is_err());
    }
}
