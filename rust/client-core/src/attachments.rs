//! What's attached to a message before it's sent (chatinput.Attachment, AttachTray): images and PDFs, as a chat's box,
//! an ask's reply box and a chat's Reply take them (+, paste, drop), each shown over the box with its × and sent as a
//! content block with what's written. An image is made one the API takes first: a type it reads, its longest side
//! IMAGE_EDGE_MAX at most, IMAGE_BYTES_MAX bytes at most (re-encoded as JPEG where it must be).

use std::{io::Cursor, path::Path};

use base64::{Engine, engine::general_purpose::STANDARD};
use baude_wire::constants;
use serde_json::{Value, json};

use crate::copy::say;

/// The image types the API reads as they are.
pub const API_IMAGE_TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];
/// A PDF attached, at most, in bytes.
pub const MAX_PDF_BYTES: usize = 32_000_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Image,
    Pdf,
}

/// One thing attached: its name, kind, media type and bytes (as they're sent).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attachment {
    pub name: String,
    pub kind: Kind,
    pub media_type: String,
    pub data: Vec<u8>,
}

impl Attachment {
    /// A file picked (+) or dropped: an image or a PDF, or why it can't be attached (said in a toast).
    pub fn from_path(path: &Path) -> Result<Self, String> {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let data = std::fs::read(path).map_err(|e| e.to_string())?;
        Self::from_bytes(&name, data)
    }

    /// Bytes pasted or read, named: an image or a PDF by what they are, else why not.
    pub fn from_bytes(name: &str, data: Vec<u8>) -> Result<Self, String> {
        if data.starts_with(b"%PDF") {
            if data.len() > MAX_PDF_BYTES {
                return Err(say("chat_notes.cant_attach_file", &[("path", name.into())]));
            }
            return Ok(Self {
                name: name.to_owned(),
                kind: Kind::Pdf,
                media_type: "application/pdf".into(),
                data,
            });
        }
        let (media_type, data) = prepare_image(&data)
            .ok_or_else(|| say("chat_notes.cant_attach_file", &[("path", name.into())]))?;
        Ok(Self {
            name: name.to_owned(),
            kind: Kind::Image,
            media_type,
            data,
        })
    }

    /// The content block it's sent as (an image's, a PDF's document).
    pub fn block(&self) -> Value {
        let data = STANDARD.encode(&self.data);
        match self.kind {
            Kind::Image => json!({"type": "image", "source": {"type": "base64",
                "media_type": self.media_type, "data": data}}),
            Kind::Pdf => json!({"type": "document", "title": self.name, "source": {"type": "base64",
                "media_type": "application/pdf", "data": data}}),
        }
    }
}

/// The blocks of what's attached, as a request's attachments.
pub fn blocks(items: &[Attachment]) -> Vec<Value> {
    items.iter().map(Attachment::block).collect()
}

/// An image's (media type, bytes) as the API takes it, or None if it isn't one that can be read.
pub fn prepare_image(data: &[u8]) -> Option<(String, Vec<u8>)> {
    let reader = image::ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    let mime = reader.format()?.to_mime_type().to_owned();
    let (w, h) = reader.into_dimensions().ok()?;
    let edge = constants::IMAGE_EDGE_MAX as u32;
    let most = constants::IMAGE_BYTES_MAX as usize;
    if API_IMAGE_TYPES.contains(&mime.as_str()) && w.max(h) <= edge && data.len() <= most {
        return Some((mime, data.to_vec()));
    }
    let mut picture = image::load_from_memory(data).ok()?;
    if w.max(h) > edge {
        picture = picture.resize(edge, edge, image::imageops::FilterType::Lanczos3);
    }
    let rgb = picture.to_rgb8();
    for quality in [90, 75, 60] {
        let mut out = Vec::new();
        let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
        if rgb.write_with_encoder(encoder).is_ok() && out.len() <= most {
            return Some(("image/jpeg".into(), out));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pdf_and_not_a_picture() {
        let pdf = Attachment::from_bytes("a.pdf", b"%PDF-1.4 x".to_vec()).unwrap();
        assert_eq!(pdf.kind, Kind::Pdf);
        assert_eq!(pdf.block()["type"], "document");
        assert!(Attachment::from_bytes("a.txt", b"hello".to_vec()).is_err());
    }
}
