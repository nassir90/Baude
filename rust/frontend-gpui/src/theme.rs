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
    let desktop = desktop_font();
    let theme = Theme::global_mut(cx);
    for mut config in themes.themes {
        if config.font_family.is_none() {
            config.font_family = desktop.clone().map(Into::into);
        }
        let config = Rc::new(config);
        if config.mode.is_dark() {
            theme.dark_theme = config;
        } else {
            theme.light_theme = config;
        }
    }
    Theme::change(mode, window, cx);
    Ok(())
}

/// The desktop's own font on Linux, as gtk draws in (GNOME's font-name, else fontconfig's sans): GPUI's
/// ".SystemUIFont" there is a face with no bold. None elsewhere (GPUI's is the system's).
fn desktop_font() -> Option<String> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let run = |cmd: &str, args: &[&str]| {
        std::process::Command::new(cmd).args(args).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let gnome = run("gsettings", &["get", "org.gnome.desktop.interface", "font-name"]).and_then(|said| {
        let name = said.trim_matches('\'');
        // ("Noto Sans 10", "Cantarell Bold 11": the family is what's before the size and any style)
        let family = name.rsplit_once(' ').map_or(name, |(family, size)| if size.parse::<f32>().is_ok() { family } else { name }).trim();
        (!family.is_empty()).then(|| family.to_string())
    });
    gnome.or_else(|| run("fc-match", &["-f", "%{family[0]}", "sans"]).filter(|f| !f.is_empty()))
}
