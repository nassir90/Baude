use std::{borrow::Cow, rc::Rc};

use gpui::{App, Window};
use gpui_component::{Theme, ThemeMode, ThemeSet};

/// Install the package fonts and both palettes so system appearance can switch between them.
/// Call after gpui-component initialization, whenever the selected package changes.
pub fn apply(
    package: &baude_theme::Theme,
    mode: ThemeMode,
    window: Option<&mut Window>,
    cx: &mut App,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let themes: ThemeSet = serde_json::from_value(package.gpui_theme_set())?;
    if let Some(artwork) = package.artwork() {
        let fonts: Vec<_> = artwork
            .fonts
            .values()
            .filter(|font| !font.families.is_empty())
            .map(|font| Cow::Owned(font.bytes.to_vec()))
            .collect();
        if !fonts.is_empty() {
            cx.text_system()
                .add_fonts(fonts)
                .map_err(|error| error.into_boxed_dyn_error())?;
        }
    }
    let theme = Theme::global_mut(cx);
    for config in themes.themes {
        let config = Rc::new(config);
        if config.mode.is_dark() {
            theme.dark_theme = config;
        } else {
            theme.light_theme = config;
        }
    }
    Theme::change(mode, window, cx);
    desktop_font(cx);
    Ok(())
}

/// Linux: the system font where the theme names none (".SystemUIFont"), as the Python app's libadwaita draws: Adwaita
/// Sans, when it's installed. gpui reads ".SystemUIFont" there as IBM Plex Sans, which most desktops don't have, and
/// falls back to a face with no bold or italic.
fn desktop_font(cx: &mut App) {
    if !cfg!(target_os = "linux") || Theme::global(cx).font_family.as_ref() != ".SystemUIFont" {
        return;
    }
    const FAMILY: &str = "Adwaita Sans";
    if cx.text_system().all_font_names().iter().any(|n| n == FAMILY) {
        Theme::global_mut(cx).font_family = FAMILY.into();
    }
}
