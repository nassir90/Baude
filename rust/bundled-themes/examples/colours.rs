//! Recompute phone colours from the same resolver as desktop after editing tokens.
use baude_theme::{Mode, Theme};
use std::{collections::BTreeMap, fs, path::Path};

fn main() {
    for name in baude_bundled_themes::names() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../themes")
            .join(name.to_ascii_lowercase());
        let theme = Theme::load_directory(&root, baude_wire::constants::VERSION as i64).unwrap();
        let colours: BTreeMap<_, _> = [("light", Mode::Light), ("dark", Mode::Dark)]
            .map(|(key, mode)| {
                let entries: BTreeMap<_, _> = theme
                    .palette(mode)
                    .overrides
                    .iter()
                    .map(|(path, color)| (path, color.css()))
                    .collect();
                (key, entries)
            })
            .into();
        fs::write(
            root.join("colours.json"),
            serde_json::to_string_pretty(&colours).unwrap() + "\n",
        )
        .unwrap();
    }
}
