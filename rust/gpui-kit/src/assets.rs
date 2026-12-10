//! The icons the components draw (IconName's): gpui-component-assets 0.5.1's Lucide SVGs (Apache-2.0; Lucide's own
//! ISC), embedded, by their path under assets/ (icons/….svg).

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

static ASSETS: include_dir::Dir<'static> = include_dir::include_dir!("$CARGO_MANIFEST_DIR/assets");

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path.is_empty() {
            return Ok(None);
        }
        ASSETS
            .get_file(path)
            .map(|file| Some(Cow::Borrowed(file.contents())))
            .ok_or_else(|| anyhow::anyhow!("could not find asset at path \"{path}\""))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(ASSETS
            .get_dir(path)
            .map(|dir| {
                dir.files()
                    .map(|file| file.path().to_string_lossy().into_owned().into())
                    .collect()
            })
            .unwrap_or_default())
    }
}
