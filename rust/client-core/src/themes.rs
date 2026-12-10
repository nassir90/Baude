//! The theme Settings has picked (themelook.picked): what every app draws in, unless it was started with
//! --no-theme (BAUDE_NO_THEME=1). Its package, or its folder for a theme without one.

use std::path::PathBuf;

use crate::state::Settings;

/// A theme's name: 1 to 40 letters, digits, spaces, - or _, starting with a letter or digit (themes.NAME).
pub fn is_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && name.chars().count() <= 40
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '-'))
}

/// Where installed themes are (themes.folder).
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
    let name = settings.theme.as_deref()?;
    if !is_name(name) {
        return None;
    }
    let dir = folder()?.join(name);
    let package = dir.join("package.baudetheme");
    if package.is_file() {
        Some(package)
    } else {
        dir.is_dir().then_some(dir)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn names() {
        assert!(super::is_name("Christmas"));
        assert!(super::is_name("XP 2"));
        assert!(!super::is_name(" lead"));
        assert!(!super::is_name("../up"));
    }
}
