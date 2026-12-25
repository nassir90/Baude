//! The theme Settings has picked: what every app draws in, unless it was started with
//! --no-theme (BAUDE_NO_THEME=1). Its package, or its folder for a theme without one.

use std::path::PathBuf;

use crate::state::Settings;

/// A theme's name: 1 to 40 letters, digits, spaces, - or _, starting with a letter or digit.
pub fn is_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && name.chars().count() <= 40
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '-'))
}

/// Where installed themes are.
pub fn folder() -> Option<PathBuf> {
    use etcetera::BaseStrategy;
    Some(
        etcetera::choose_base_strategy()
            .ok()?
            .data_dir()
            .join("baude/themes"),
    )
}

/// The theme to draw: its package (or folder), or None for Baude's own look.
pub fn picked() -> Option<PathBuf> {
    picked_in(&Settings::load_default().ok()?)
}

/// The theme settings pick: its package (or folder), or None for Baude's own look (or BAUDE_NO_THEME=1).
pub fn picked_in(settings: &Settings) -> Option<PathBuf> {
    if std::env::var("BAUDE_NO_THEME").as_deref() == Ok("1") {
        return None;
    }
    kept(settings.theme.as_deref()?)
}

/// Where the theme of that name is here: its package, or its folder where there's none or it has CSS or tokens of its
/// own beside it (they're drawn over the package's). None: there's no such theme.
pub fn kept(name: &str) -> Option<PathBuf> {
    is_name(name).then(|| kept_in(&folder()?, name))?
}

fn kept_in(root: &std::path::Path, name: &str) -> Option<PathBuf> {
    let dir = root.join(name);
    if ["theme.css", "tokens.json"].iter().any(|file| dir.join(file).is_file()) {
        return Some(dir);
    }
    baude_bundled_themes::package(root, name).or_else(|| dir.is_dir().then_some(dir))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_themes_own_files_are_drawn_over_its_package() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("Paper");
        assert_eq!(super::kept_in(root.path(), "Paper"), None);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("package.baudetheme"), b"").unwrap();
        assert_eq!(super::kept_in(root.path(), "Paper"), Some(dir.join("package.baudetheme")));
        std::fs::write(dir.join("theme.css"), b"").unwrap();
        assert_eq!(super::kept_in(root.path(), "Paper"), Some(dir));
    }

    #[test]
    fn names() {
        assert!(super::is_name("Christmas"));
        assert!(super::is_name("XP 2"));
        assert!(!super::is_name(" lead"));
        assert!(!super::is_name("../up"));
    }
}
