use serde_json::{Map, Value, json};

use crate::{Mode, Theme};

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
    /// after the last, for after the theme's theme.css (themes.option_css).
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

    /// A gpui-component ThemeSet document. Deserialize it in the GPUI frontend.
    pub fn gpui_theme_set(&self) -> Value {
        let artwork = self.artwork();
        let skin = artwork.and_then(|artwork| artwork.skin.as_ref());
        let font = artwork
            .and_then(|artwork| artwork.font("ui"))
            .and_then(|font| font.families.first());
        let mut themes = Vec::new();
        for mode in [Mode::Light, Mode::Dark] {
            let palette = &self.palette(mode).colors;
            let mut colors = Map::new();
            for (role, token) in GPUI_COLORS {
                if let Some(color) = palette.get(*token) {
                    colors.insert((*role).into(), Value::String(color.css()));
                }
            }
            // (dim text as GTK's dim-label draws it: the window's ink at 55%, not blended over muted's fill)
            if let Some(&crate::Color([r, g, b, a])) = palette.get("libadwaita.window_fg_color") {
                let dim = crate::Color([r, g, b, (f32::from(a) * 0.55).round() as u8]);
                colors.insert("muted.foreground".into(), Value::String(dim.css()));
                // (a switch that's off: its track the window's ink, thin, as libadwaita's, so it's seen on any ground)
                let track = crate::Color([r, g, b, (f32::from(a) * 0.25).round() as u8]);
                colors.insert("switch.background".into(), Value::String(track.css()));
            }
            let mut theme = json!({
                "name": format!("{} {}", self.name, match mode { Mode::Light => "Light", Mode::Dark => "Dark" }),
                "mode": mode.name(),
                "colors": colors,
            });
            if let Some(font) = font {
                theme["font.family"] = json!(font);
            }
            for (role, key) in [("radius", "control"), ("radius.lg", "card")] {
                if let Some(radius) = skin
                    .and_then(|skin| skin.properties.get("shapes"))
                    .and_then(|shapes| shapes[key].as_f64())
                    .filter(|radius| *radius >= 0.0)
                {
                    theme[role] = json!(radius.round() as usize);
                }
            }
            if let Some(primary) = skin
                .and_then(|skin| skin.properties.get("buttons"))
                .and_then(|buttons| buttons.get("primary"))
            {
                let colors = theme["colors"].as_object_mut().unwrap();
                if primary == "ink" {
                    for (role, token) in [
                        ("primary.background", "libadwaita.window_fg_color"),
                        ("primary.foreground", "libadwaita.window_bg_color"),
                    ] {
                        colors.insert(role.into(), json!(palette[token].css()));
                    }
                } else {
                    for (key, role) in [
                        ("fill", "primary.background"),
                        ("ink", "primary.foreground"),
                        ("hover", "primary.hover.background"),
                    ] {
                        if let Some(color) = primary[key].as_str().and_then(crate::Color::from_skin)
                        {
                            colors.insert(role.into(), json!(color.css()));
                        }
                    }
                }
            }
            themes.push(theme);
        }
        json!({ "name": self.name, "themes": themes })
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
