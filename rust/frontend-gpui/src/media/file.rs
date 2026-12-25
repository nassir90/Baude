//! A file a chat shows (a picture, a video, a sound, a PDF): on this machine, or on a host.

use std::path::{Path, PathBuf};

use client_core::{copy::say, host_files, linked_media::{self as core, Kind, token}};

/// A linked file's preview is this tall (File::tall).
pub const TALL: u32 = 400;
/// An embedded picture's longest side at most (MarkdownImage.element.json).
pub const EMBEDDED: f32 = 480.;

/// A file of the kinds shown: on this machine, or (from) on a host, with the chat there that links it.
#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub kind: Kind,
    pub from: Option<(String, String)>,
    pub path: PathBuf,
    pub size: u64,
    /// Which writing of it this is: one written again is read again.
    pub stamp: String,
    /// The source a reply embeds it by (![alt](src)): drawn where it's written, larger, under that.
    pub embedded: Option<core::Embed>,
    /// An embedded picture's own size, if it's known before it's read.
    pub natural: Option<(u32, u32)>,
}

impl File {
    /// One on this machine, if it's there and of a kind that's shown.
    pub fn here(path: &Path) -> Option<Self> {
        let kind = Kind::of(path)?;
        let meta = std::fs::metadata(path).ok().filter(std::fs::Metadata::is_file)?;
        let changed = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).unwrap_or_default();
        Some(Self { kind, from: None, path: path.to_owned(), size: meta.len(), stamp: format!("{}:{}", meta.len(), changed.as_nanos()), embedded: None, natural: None })
    }

    pub fn name(&self) -> String {
        self.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }

    pub fn key(&self) -> String {
        let host = self.from.as_ref().map_or("", |(host, _)| host.as_str());
        format!("{host}\0{}\0{}\0{}", self.path.display(), self.stamp, self.tall())
    }

    /// Which preview of it is kept on disk: this writing's, this tall.
    pub fn kept_as(&self) -> String {
        format!("{}\0{}", self.stamp, self.tall())
    }

    /// How tall its preview's kept: the tallest it's shown, on a dense screen.
    pub fn tall(&self) -> u32 {
        if self.embedded.is_some() { EMBEDDED as u32 * 2 } else { TALL }
    }

    /// Where it is on this machine: itself, or a host's once it's been brought here.
    pub fn local(&self) -> Option<PathBuf> {
        match &self.from {
            None => Some(self.path.clone()),
            Some((host, _)) => host_files::here(host, &self.path, &self.stamp),
        }
    }

    /// A video that's on its host only: read there, a part at a time.
    pub fn film_there(&self) -> bool {
        self.kind == Kind::Video && self.local().is_none()
    }

    /// Small enough to be fetched for its preview before it's asked for.
    pub fn light(&self) -> bool {
        self.from.is_none() || self.size as f32 <= token("fetch-most") * 1024. * 1024.
    }
}

/// What's said of a file that couldn't be brought here from its host.
pub fn not_fetched(name: &str, why: &str) -> String {
    say("linked_media.not_fetched", &[("name", name.into()), ("why", why.into())])
}
