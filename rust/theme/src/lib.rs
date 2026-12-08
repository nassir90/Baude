//! Package assets and resolved design tokens shared by the desktop renderers.

mod package;
mod palette;
mod presentation;

use std::path::Path;

pub use baude_tokens as tokens;
pub use package::{Artwork, Font, Image, Manifest, Scene, Skin, ThreeSlice, WireCompatibility};
pub use palette::{Color, Palette, css_template};

const MAX_TEXT: u64 = 256 * 1024;

#[derive(Clone, Copy, Debug)]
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

    /// Available for package formats and wire ranges this desktop supports.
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
