use std::collections::BTreeMap;

use serde::Serialize;

use crate::{Mode, Theme, skinfile::Primary};

/// A gpui-component ThemeSet, as its own document has it: the theme's light and dark halves.
#[derive(Debug, Serialize)]
pub struct GpuiThemes {
    pub name: String,
    pub themes: [GpuiTheme; 2],
}

#[derive(Debug, Serialize)]
pub struct GpuiTheme {
    pub name: String,
    pub mode: &'static str,
    /// CSS colours by gpui-component's names.
    pub colors: BTreeMap<&'static str, String>,
    #[serde(rename = "font.family", skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radius: Option<usize>,
    #[serde(rename = "radius.lg", skip_serializing_if = "Option::is_none")]
    pub radius_lg: Option<usize>,
}

impl Theme {
    /// GTK token overrides followed by the package's original CSS. Use alongside the base app CSS.
    pub fn gtk_stylesheet(&self, mode: Mode) -> String {
        use std::fmt::Write as _;
        let mut css = String::new();
        for (path, color) in &self.palette(mode).overrides {
            let (group, name) = path.split_once('.').unwrap();
            let color = color.css();
            if group == "libadwaita" {
                let _ = writeln!(css, "@define-color {name} {color};");
                let _ = writeln!(css, ":root {{ --{}: {color}; }}", css_variable(name));
            } else {
                let _ = writeln!(css, "@define-color baude_{name} {color};");
            }
        }
        if self.manifest.is_some() || self.gtk_css.is_some() || !css.is_empty() {
            for (name, source) in [
                ("popover_bg_color", "dialog_bg_color"),
                ("popover_fg_color", "window_fg_color"),
                ("dialog_fg_color", "window_fg_color"),
                ("headerbar_bg_color", "window_bg_color"),
                ("headerbar_backdrop_color", "window_bg_color"),
                ("headerbar_fg_color", "window_fg_color"),
                ("card_fg_color", "view_fg_color"),
                ("sidebar_fg_color", "window_fg_color"),
            ] {
                let _ = writeln!(css, "@define-color {name} @{source};");
                let _ = writeln!(
                    css,
                    ":root {{ --{}: var(--{}); }}",
                    css_variable(name),
                    css_variable(source)
                );
            }
        }
        css.push_str(self.gtk_css.as_deref().unwrap_or_default());
        css
    }

    /// The package's options (its manifest's), each with at least one choice.
    pub fn options(&self) -> Vec<&crate::ThemeOption> {
        self.manifest
            .iter()
            .flat_map(|m| m.options.iter())
            .filter(|o| !o.choices.is_empty())
            .collect()
    }

    /// The picked choices' CSS (picked: settings.json's theme_options for this theme, {option id: choice id}), each
    /// after the last, for after the theme's theme.css.
    pub fn option_css(&self, picked: &std::collections::BTreeMap<String, String>) -> String {
        let Some(artwork) = self.artwork() else {
            return String::new();
        };
        let mut out = String::new();
        for option in self.options() {
            let choice = option.choice(picked.get(&option.id).map(String::as_str));
            if let Some(text) = choice
                .css
                .as_deref()
                .and_then(|path| artwork.asset(path))
                .filter(|bytes| bytes.len() as u64 <= crate::MAX_TEXT)
                .and_then(|bytes| std::str::from_utf8(bytes).ok())
            {
                out.push('\n');
                out.push_str(text);
            }
        }
        out
    }

    /// The theme for gpui-component. Deserialize it in the GPUI frontend.
    pub fn gpui_theme_set(&self) -> GpuiThemes {
        GpuiThemes { name: self.name.clone(), themes: [Mode::Light, Mode::Dark].map(|mode| self.gpui_theme(mode)) }
    }

    fn gpui_theme(&self, mode: Mode) -> GpuiTheme {
        let artwork = self.artwork();
        let skin = artwork.and_then(|artwork| artwork.skin.as_ref());
        let palette = &self.palette(mode).colors;
        let named = |token: &str| palette.get(token).copied();
        let mut colors: BTreeMap<_, _> =
            GPUI_COLORS.iter().filter_map(|(role, token)| Some((*role, named(token)?.css()))).collect();
        // (dim text as GTK's dim-label draws it: the window's ink at 55%, not blended over muted's fill)
        if let Some(crate::Color([r, g, b, a])) = named("libadwaita.window_fg_color") {
            let ink = |part: f32| crate::Color([r, g, b, (f32::from(a) * part).round() as u8]).css();
            colors.insert("muted.foreground", ink(0.55));
            // (a switch that's off: its track the window's ink, thin, as libadwaita's, so it's seen on any ground)
            colors.insert("switch.background", ink(0.25));
        }
        let (fill, ink, hover) = match skin.and_then(|skin| skin.buttons.as_ref()?.primary.as_ref()) {
            Some(Primary::Ink) => (named("libadwaita.window_fg_color"), named("libadwaita.window_bg_color"), None),
            Some(Primary::Colours(button)) => (button.fill, button.ink, button.hover),
            None => (None, None, None),
        };
        for (role, color) in
            [("primary.background", fill), ("primary.foreground", ink), ("primary.hover.background", hover)]
        {
            if let Some(color) = color {
                colors.insert(role, color.css());
            }
        }
        let radius = |of: &str| {
            skin?.shapes.get(of).filter(|radius| **radius >= 0.0).map(|radius| radius.round() as usize)
        };
        let half = match mode {
            Mode::Light => "Light",
            Mode::Dark => "Dark",
        };
        GpuiTheme {
            name: format!("{} {half}", self.name),
            mode: mode.name(),
            colors,
            font: artwork.and_then(|a| a.font("ui")).and_then(|font| font.families.first().cloned()),
            radius: radius("control"),
            radius_lg: radius("card"),
        }
    }
}

fn css_variable(name: &str) -> String {
    match name {
        "borders" => "border-color".into(),
        name => name.replace('_', "-"),
    }
}

// (Baude's surfaces by their tokens: baude.frame round the work (the bars, the lists left, the panels right),
// baude.inside where it's read and written)
const GPUI_COLORS: &[(&str, &str)] = &[
    ("background", "baude.frame"),
    ("foreground", "libadwaita.window_fg_color"),
    ("border", "libadwaita.borders"),
    ("input.border", "baude.rule"),
    // (gpui-component's accent is the quiet surface under a hovered item or inline code, not the theme's accent)
    ("accent.background", "baude.raised"),
    ("accent.foreground", "libadwaita.window_fg_color"),
    // (and its muted the fill behind a code block's language and copy button: the same quiet surface, not its stock grey)
    ("muted.background", "baude.raised"),
    ("primary.background", "libadwaita.accent_bg_color"),
    ("primary.foreground", "libadwaita.accent_fg_color"),
    ("link", "libadwaita.accent_color"),
    ("ring", "libadwaita.accent_color"),
    ("selection.background", "libadwaita.accent_bg_color"),
    ("sidebar.background", "baude.frame"),
    ("sidebar.foreground", "libadwaita.window_fg_color"),
    ("sidebar.border", "libadwaita.borders"),
    ("sidebar.primary.background", "libadwaita.accent_bg_color"),
    ("sidebar.primary.foreground", "libadwaita.accent_fg_color"),
    ("popover.background", "libadwaita.dialog_bg_color"),
    ("popover.foreground", "libadwaita.window_fg_color"),
    ("list.background", "baude.inside"),
    ("table.background", "libadwaita.view_bg_color"),
    ("table.head.background", "baude.raised"),
    ("table.head.foreground", "libadwaita.view_fg_color"),
    ("table.row.border", "baude.rule"),
    ("list.hover.background", "baude.raised"),
    ("secondary.background", "libadwaita.card_bg_color"),
    ("secondary.foreground", "libadwaita.view_fg_color"),
    ("tab_bar.background", "baude.frame"),
    ("tab.background", "baude.frame"),
    ("tab.foreground", "libadwaita.window_fg_color"),
    ("tab.active.background", "libadwaita.card_bg_color"),
    ("tab.active.foreground", "libadwaita.view_fg_color"),
    ("danger.background", "libadwaita.destructive_color"),
    ("danger.foreground", "libadwaita.accent_fg_color"),
    ("success.background", "libadwaita.success_color"),
    ("warning.background", "libadwaita.warning_color"),
];
