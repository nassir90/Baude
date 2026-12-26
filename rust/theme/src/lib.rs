//! Package assets and resolved design tokens shared by the desktop renderers.

mod look;
mod package;
mod palette;
mod presentation;
/// A theme's shelf presents, drawn (both desktops' side panel switcher).
#[cfg(feature = "presents")]
pub mod presents;
#[cfg(feature = "presents")]
pub use image;
#[cfg(feature = "pictures")]
pub mod pictures;
pub mod skin;
mod skinfile;
pub mod stylesheet;

use std::path::Path;

pub use baude_tokens as tokens;
pub use look::{
    Backdrop, Blob, Face, Foil, Glass, LEAF, Look, Orbs, Paper, Picture, Shelf, Working, pick,
};
pub use package::{
    Artwork, Font, Image, Manifest, Scene, ThemeChoice, ThemeOption, ThreeSlice, WireCompatibility,
};
pub use palette::{Color, Palette, css_template};
pub use presentation::{GpuiTheme, GpuiThemes};
pub use skinfile::Skin;

const MAX_TEXT: u64 = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Light,
    Dark,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Zip(#[from] zip::result::ZipError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Invalid(String),
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}

pub struct Theme {
    pub name: String,
    pub manifest: Option<Manifest>,
    /// Package or host CSS exactly as authored, with no token substitution.
    pub gtk_css: Option<String>,
    light: Palette,
    dark: Palette,
    artwork: Option<Artwork>,
}

impl Theme {
    /// Load Default, or a theme containing only host CSS and/or DTCG tokens.
    pub fn from_files(
        name: impl Into<String>,
        css: Option<&str>,
        tokens: Option<&str>,
    ) -> Result<Self, Error> {
        Self::new(name.into(), css, tokens, None, None, None)
    }

    /// Load a .baudetheme archive for the caller's wire version.
    pub fn load(path: &Path, wire_version: i64) -> Result<Self, Error> {
        package::load(path, wire_version, None, None)
    }

    /// Load an installed theme directory. Explicit host CSS and tokens take precedence over its package.
    pub fn load_directory(path: &Path, wire_version: i64) -> Result<Self, Error> {
        package::load_directory(path, wire_version)
    }

    pub fn palette(&self, mode: Mode) -> &Palette {
        match mode {
            Mode::Light => &self.light,
            Mode::Dark => &self.dark,
        }
    }

    /// The mode it's drawn in when `asked` for one: a theme whose window is light in both (Windows XP) is a light one
    /// whatever the system's set to, so what's picked for the mode (inks, the code's colours) reads on it; one dark
    /// in both, a dark one.
    pub fn shown_mode(&self, asked: Mode) -> Mode {
        let [light, dark] = [Mode::Light, Mode::Dark].map(|mode| {
            self.color(mode, "baude.frame").map_or(mode, |frame| {
                // (as light to the eye as halfway between black and white)
                if skin::luminance(skin::rgb_f(frame)) > 0.18 { Mode::Light } else { Mode::Dark }
            })
        });
        if light == dark { light } else { asked }
    }

    /// Whether its windows' words can be told from what they're drawn on (the frame, and the inside chats are read
    /// on), light and dark: 1.5:1 at least, as see-through as the words are.
    pub fn legible(&self) -> bool {
        [Mode::Light, Mode::Dark].into_iter().all(|mode| {
            let Some(words) = self.color(mode, "libadwaita.window_fg_color") else { return true };
            ["baude.frame", "baude.inside"].into_iter().filter_map(|name| self.color(mode, name)).all(|ground| {
                let (w, g, seen) = (skin::rgb_f(words), skin::rgb_f(ground), f64::from(words.0[3]) / 255.);
                let drawn = [0, 1, 2].map(|i| g[i] + (w[i] - g[i]) * seen);
                let (w, g) = (skin::luminance(drawn) + 0.05, skin::luminance(g) + 0.05);
                w.max(g) / w.min(g) >= 1.5
            })
        })
    }

    /// Available for package formats and wire ranges this desktop supports.
    /// A design token's number by its dotted path (`radius.card`, `font.body`, `gap.chat-max`): a dimension's value
    /// in px, or a plain number. The package's tokens over Baude's.
    pub fn number(&self, mode: Mode, path: &str) -> Option<f32> {
        let mut node = &self.palette(mode).tokens;
        for part in path.split('.') {
            node = node.get(part)?;
        }
        let value = node.get("$value")?;
        value
            .get("value")
            .unwrap_or(value)
            .as_f64()
            .map(|v| v as f32)
    }

    /// A resolved colour by its token path (`libadwaita.window_bg_color`, `baude.rule`).
    pub fn color(&self, mode: Mode, path: &str) -> Option<Color> {
        self.palette(mode).colors.get(path).copied()
    }

    pub fn artwork(&self) -> Option<&Artwork> {
        self.artwork.as_ref()
    }

    fn new(
        name: String,
        css: Option<&str>,
        tokens: Option<&str>,
        precomputed: Option<&str>,
        manifest: Option<Manifest>,
        artwork: Option<Artwork>,
    ) -> Result<Self, Error> {
        if [css, tokens]
            .into_iter()
            .flatten()
            .any(|s| s.len() as u64 > MAX_TEXT)
        {
            return Err(invalid("theme CSS and tokens are limited to 256 KiB each"));
        }
        let tokens = tokens.map(serde_json::from_str).transpose()?;
        let precomputed = precomputed.map(serde_json::from_str).transpose()?;
        let light = palette::resolve(Mode::Light, tokens.as_ref(), precomputed.as_ref())?;
        let dark = palette::resolve(Mode::Dark, tokens.as_ref(), precomputed.as_ref())?;
        Ok(Self {
            name,
            manifest,
            gtk_css: css.map(str::to_owned),
            light,
            dark,
            artwork,
        })
    }
}
