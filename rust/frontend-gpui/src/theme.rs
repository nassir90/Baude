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
    let desktop = gpui_font();
    let theme = Theme::global_mut(cx);
    for mut config in themes.themes {
        if let Some((family, size)) = &desktop {
            if config.font_family.is_none() {
                config.font_family = Some(family.clone().into());
            }
            if config.font_size.is_none() {
                config.font_size = Some(*size);
            }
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

/// The desktop's own font on Linux, as libadwaita's windows draw in: GNOME's font-name where there's a session to
/// ask (libadwaita reads it from the settings portal), else libadwaita's own default, Adwaita Sans 11, if it's
/// installed, else fontconfig's sans at 11pt. (family, size in px); None elsewhere (the system's is used there).
pub fn desktop_font() -> Option<(String, f32)> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let run = |cmd: &str, args: &[&str]| {
        std::process::Command::new(cmd)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let px = |pt: f32| pt * 96. / 72.;
    let gnome = std::env::var_os("DBUS_SESSION_BUS_ADDRESS").and_then(|_| run("gsettings", &["get", "org.gnome.desktop.interface", "font-name"])).and_then(|said| {
        // ("'Noto Sans 10'", "'Cantarell Bold 11'": the family's what's before the size)
        let name = said.trim_matches('\'');
        let (family, size) = name.rsplit_once(' ')?;
        let size = size.parse::<f32>().ok()?;
        (!family.trim().is_empty()).then(|| (family.trim().to_string(), px(size)))
    });
    let sans = || run("fc-match", &["-f", "%{family[0]}", "sans"]).filter(|f| !f.is_empty());
    gnome
        .or_else(|| run("fc-list", &["Adwaita Sans", "family"]).filter(|f| !f.is_empty()).map(|_| ("Adwaita Sans".to_string(), px(11.))))
        .or_else(|| sans().map(|f| (f, px(11.))))
}

/// The desktop's font as GPUI can draw it: a family that's one variable font (Adwaita Sans) GPUI draws only in its
/// regular, never bold, so there fontconfig's sans instead, at the same size, where its bold is a face of its own.
/// GPUI's own ".SystemUIFont" on Linux has no bold either.
fn gpui_font() -> Option<(String, f32)> {
    let (family, size) = desktop_font()?;
    let run = |args: &[&str]| {
        std::process::Command::new("fc-match")
            .args(args)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|f| !f.is_empty())
    };
    let file = |pattern: String| run(&["-f", "%{file}", &pattern]);
    let one_file = |family: &str| file(family.to_string()).is_some_and(|regular| file(format!("{family}:bold")).as_ref() == Some(&regular));
    if one_file(&family)
        && let Some(other) = run(&["-f", "%{family[0]}", "sans"]).filter(|other| *other != family && !one_file(other))
    {
        return Some((other, size));
    }
    Some((family, size))
}
