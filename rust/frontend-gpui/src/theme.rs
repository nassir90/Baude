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
    let mut themes: ThemeSet = serde_json::from_value(package.gpui_theme_set())?;
    // (text in the desktop's fonts where the package names none, as the Python app's is in GTK's)
    let (ui, mono) = desktop_fonts(cx);
    for config in &mut themes.themes {
        if config.font_family.is_none()
            && let Some(family) = ui
        {
            config.font_family = Some(family.into());
        }
        if config.mono_font_family.is_none()
            && let Some(family) = mono
        {
            config.mono_font_family = Some(family.into());
        }
    }
    if let Some(artwork) = package.artwork() {
        let mut fonts: Vec<_> = artwork
            .fonts
            .values()
            .filter(|font| !font.families.is_empty())
            .map(|font| Cow::Owned(font.bytes.to_vec()))
            .collect();
        // (and a variable one's weights as static faces: crate::fonts)
        let weights: Vec<_> = fonts
            .iter()
            .flat_map(|font| crate::fonts::instances(font))
            .map(Cow::Owned)
            .collect();
        fonts.extend(weights);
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
    let gnome = std::env::var_os("DBUS_SESSION_BUS_ADDRESS")
        .and_then(|_| run("gsettings", &["get", "org.gnome.desktop.interface", "font-name"]))
        .and_then(|said| {
            let name = said.trim_matches('\'');
            let (family, size) = name.rsplit_once(' ')?;
            let size = size.parse::<f32>().ok()?;
            (!family.trim().is_empty()).then(|| (family.trim().to_string(), px(size)))
        });
    let sans = || run("fc-match", &["-f", "%{family[0]}", "sans"]).filter(|f| !f.is_empty());
    gnome
        .or_else(|| {
            run("fc-list", &["Adwaita Sans", "family"])
                .filter(|f| !f.is_empty())
                .map(|_| ("Adwaita Sans".to_string(), px(11.)))
        })
        .or_else(|| sans().map(|f| (f, px(11.))))
}

/// The desktop's interface and monospace families, read once; their variable faces' weights added the first time
/// (before anything's drawn in them: gpui keeps a family's faces once it's looked them up).
fn desktop_fonts(cx: &mut App) -> (Option<&'static str>, Option<&'static str>) {
    static FAMILIES: std::sync::OnceLock<(Option<String>, Option<String>)> =
        std::sync::OnceLock::new();
    let mut first = false;
    let (ui, mono) = FAMILIES.get_or_init(|| {
        first = true;
        crate::fonts::desktop_families()
    });
    if first {
        let families: Vec<&str> = [ui, mono]
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect();
        let weights = crate::fonts::system_instances(&families);
        if !weights.is_empty()
            && let Err(error) = cx.text_system().add_fonts(weights)
        {
            eprintln!("baude: the desktop font's weights: {error}");
        }
    }
    (ui.as_deref(), mono.as_deref())
}
