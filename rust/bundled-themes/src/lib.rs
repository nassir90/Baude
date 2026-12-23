//! Read-only fallbacks shared by the desktop and the host. A site update or a
//! loose local theme always takes precedence. Never install over either.
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const CATALOG: &[(&str, &str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/catalog.rs"));

pub fn names() -> impl Iterator<Item = &'static str> {
    CATALOG.iter().map(|entry| entry.0)
}

pub fn package(root: &Path, name: &str) -> Option<PathBuf> {
    let local = root.join(name);
    let installed = local.join("package.baudetheme");
    if installed.is_file() {
        return Some(installed);
    }
    let (_, file, data) = CATALOG.iter().find(|e| e.0 == name)?;
    if local.join("theme.css").is_file() || local.join("tokens.json").is_file() {
        return None;
    }
    // Existing readers need a seekable path. Content addressing lets old and
    // new versions of Baude run concurrently without changing each other's files.
    let cache = root.join(".bundled");
    let path = cache.join(file);
    if !path.is_file() {
        fs::create_dir_all(&cache).ok()?;
        let mut tmp = tempfile::NamedTempFile::new_in(&cache).ok()?;
        tmp.write_all(data).ok()?;
        if tmp.persist_noclobber(&path).is_err() && !path.is_file() {
            return None;
        }
    }
    Some(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fresh_install_and_overrides() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for name in names() {
            let path = package(root, name).unwrap();
            let theme =
                baude_theme::Theme::load(&path, baude_wire::constants::VERSION as i64).unwrap();
            assert_eq!(theme.name, name);
            assert!(theme.artwork().is_some(), "{name}");
            let phone: serde_json::Value =
                serde_json::from_slice(theme.artwork().unwrap().asset("colours.json").unwrap())
                    .unwrap();
            for (key, mode) in [
                ("light", baude_theme::Mode::Light),
                ("dark", baude_theme::Mode::Dark),
            ] {
                let desktop: std::collections::BTreeMap<_, _> = theme
                    .palette(mode)
                    .overrides
                    .iter()
                    .map(|(path, color)| (path, color.css()))
                    .collect();
                assert_eq!(phone[key], serde_json::json!(desktop), "{name} {key}");
            }
            let look = theme.look();
            match name {
                "Claude" => {
                    assert!(look.gutterless && look.sidebar_full && look.search_row);
                    assert_eq!(look.status.as_deref(), Some("accent"));
                    assert!(look.fonts.contains_key("reply"));
                }
                "IceWM" => {
                    assert!(look.classic_scrollbars);
                    assert_eq!(look.shapes["control"], 0.);
                    let skin = theme.artwork().unwrap().skin.as_ref().unwrap();
                    assert_eq!(skin.properties["header"]["height"], 30);
                }
                "XP" => {
                    use baude_theme::Mode;
                    let light = &theme.palette(Mode::Light).colors;
                    let dark = &theme.palette(Mode::Dark).colors;
                    for key in [
                        "libadwaita.window_bg_color",
                        "libadwaita.view_bg_color",
                        "libadwaita.sidebar_bg_color",
                        "libadwaita.window_fg_color",
                        "baude.frame",
                    ] {
                        assert_eq!(light[key], dark[key], "{key}");
                    }
                    let pane = theme.option_css(&Default::default());
                    let tree = theme.option_css(&[("sidebar".into(), "tree".into())].into());
                    assert!(!pane.is_empty() && !tree.is_empty() && pane != tree);
                }
                _ => unreachable!(),
            }
            let local = root.join(name);
            fs::create_dir(&local).unwrap();
            fs::write(local.join("theme.css"), "local").unwrap();
            assert!(package(root, name).is_none());
            let update = local.join("package.baudetheme");
            fs::write(&update, "site").unwrap();
            assert_eq!(package(root, name), Some(update.clone()));
            assert_eq!(fs::read(update).unwrap(), b"site");
            fs::remove_dir_all(local).unwrap();
            assert_eq!(package(root, name), Some(path));
        }
    }
}
