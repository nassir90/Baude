//! What's attached to a message (chatinput.Attachment): images and PDFs go to the model as content blocks, an image
//! shrunk and recompressed to what the API takes (IMAGE_EDGE_MAX, IMAGE_BYTES_MAX); anything else goes as its path,
//! for the agent to open with its tools. A pasted image is "pasted image.png".

use std::{io::Cursor, path::Path, sync::OnceLock};

use base64::Engine;
use baude_wire::constants::{IMAGE_BYTES_MAX, IMAGE_EDGE_MAX};
use image::{DynamicImage, GenericImageView, ImageFormat, imageops::FilterType};
use regex::Regex;
use serde_json::{Value, json};

use crate::copy::say;

const API_IMAGE_TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];
const MAX_PDF_BYTES: u64 = 32_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Image,
    Pdf,
    File,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Attachment {
    pub name: String,
    pub kind: Kind,
    pub media_type: Option<String>,
    /// An image's or a PDF's bytes (as they're sent).
    #[serde(with = "b64", default)]
    pub data: Option<Vec<u8>>,
    pub path: Option<String>,
}

mod b64 {
    use base64::Engine;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(data: &Option<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
        match data {
            Some(d) => s.serialize_some(&base64::engine::general_purpose::STANDARD.encode(d)),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'d, D: Deserializer<'d>>(d: D) -> Result<Option<Vec<u8>>, D::Error> {
        let text: Option<String> = Option::deserialize(d)?;
        Ok(text.and_then(|t| base64::engine::general_purpose::STANDARD.decode(t).ok()))
    }
}

fn encode(image: &DynamicImage) -> Result<(String, Vec<u8>), String> {
    let mut png = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    if png.len() as u64 <= IMAGE_BYTES_MAX as u64 {
        return Ok(("image/png".into(), png));
    }
    // (JPEG has no alpha: flattened onto white)
    let rgba = image.to_rgba8();
    let mut flat = image::RgbImage::new(rgba.width(), rgba.height());
    for (x, y, p) in rgba.enumerate_pixels() {
        let a = p[3] as u32;
        let mix = |c: u8| ((c as u32 * a + 255 * (255 - a)) / 255) as u8;
        flat.put_pixel(x, y, image::Rgb([mix(p[0]), mix(p[1]), mix(p[2])]));
    }
    for quality in [90, 75, 60] {
        let mut jpg = Vec::new();
        let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, quality);
        if flat.write_with_encoder(encoder).is_ok() && jpg.len() as u64 <= IMAGE_BYTES_MAX as u64 {
            return Ok(("image/jpeg".into(), jpg));
        }
    }
    Err("image too large even after compression".into())
}

/// (media type, bytes) the API takes: a type it reads, at most IMAGE_EDGE_MAX px on a side, small enough
/// (chatinput.prepare_image).
pub fn prepare_image(data: &[u8], mime: &str) -> Result<(String, Vec<u8>), String> {
    let image = image::load_from_memory(data).map_err(|e| e.to_string())?;
    let (w, h) = image.dimensions();
    let edge = IMAGE_EDGE_MAX as u32;
    if API_IMAGE_TYPES.contains(&mime)
        && w.max(h) <= edge
        && data.len() as u64 <= IMAGE_BYTES_MAX as u64
    {
        return Ok((mime.to_owned(), data.to_vec()));
    }
    let scale = (edge as f64 / w.max(h) as f64).min(1.0);
    let image = if scale < 1.0 {
        image.resize_exact(
            ((w as f64 * scale).round() as u32).max(1),
            ((h as f64 * scale).round() as u32).max(1),
            FilterType::Lanczos3,
        )
    } else {
        image
    };
    encode(&image)
}

/// A file's media type by its name.
pub fn mime_of(path: &Path) -> String {
    mime_guess::from_path(path)
        .first()
        .map(|m| m.essence_str().to_owned())
        .unwrap_or_default()
}

impl Attachment {
    /// A file attached (chatinput.Attachment.from_path): a PDF (not too big) or an image as itself, anything else, or
    /// what can't be read, as its path.
    pub fn from_path(path: &Path) -> Self {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mime = mime_of(&path);
        let shown = Some(path.to_string_lossy().into_owned());
        if mime == "application/pdf"
            && std::fs::metadata(&path).is_ok_and(|m| m.len() <= MAX_PDF_BYTES)
            && let Ok(data) = std::fs::read(&path)
        {
            return Self {
                name,
                kind: Kind::Pdf,
                media_type: Some(mime),
                data: Some(data),
                path: shown,
            };
        }
        if mime.starts_with("image/")
            && let Ok(bytes) = std::fs::read(&path)
            && let Ok((media_type, data)) = prepare_image(&bytes, &mime)
        {
            return Self {
                name,
                kind: Kind::Image,
                media_type: Some(media_type),
                data: Some(data),
                path: shown,
            };
        }
        Self {
            name,
            kind: Kind::File,
            media_type: Some(mime).filter(|m| !m.is_empty()),
            data: None,
            path: shown,
        }
    }

    /// An image pasted (its encoded bytes, PNG as clipboards give them).
    pub fn pasted(bytes: &[u8]) -> Result<Self, String> {
        let (media_type, data) = prepare_image(bytes, "image/png")?;
        Ok(Self {
            name: "pasted image.png".into(),
            kind: Kind::Image,
            media_type: Some(media_type),
            data: Some(data),
            path: None,
        })
    }

    /// Its content block (an image's or a PDF's), or None for a file sent as its path.
    pub fn block(&self) -> Option<Value> {
        let data = base64::engine::general_purpose::STANDARD.encode(self.data.as_ref()?);
        match self.kind {
            Kind::Image => Some(json!({"type": "image", "source": {"type": "base64",
                "media_type": self.media_type, "data": data}})),
            Kind::Pdf => Some(
                json!({"type": "document", "title": self.name, "source": {"type": "base64",
                "media_type": "application/pdf", "data": data}}),
            ),
            Kind::File => None,
        }
    }

    /// The chip's tooltip: its full path, or a pasted image's name.
    pub fn tip(&self) -> &str {
        self.path.as_deref().unwrap_or(&self.name)
    }

    /// The chip's name: … in the middle past 22 characters.
    pub fn short_name(&self) -> String {
        let chars: Vec<char> = self.name.chars().collect();
        if chars.len() <= 22 {
            return self.name.clone();
        }
        let head: String = chars[..11].iter().collect();
        let tail: String = chars[chars.len() - 10..].iter().collect();
        format!("{head}…{tail}")
    }
}

/// A square, centre-cropped thumbnail of an image's bytes, side px (RGBA, side × side), or None if it can't be read.
pub fn thumbnail(data: &[u8], side: u32) -> Option<image::RgbaImage> {
    let image = image::load_from_memory(data).ok()?;
    let (w, h) = image.dimensions();
    let s = w.min(h);
    Some(
        image
            .crop_imm((w - s) / 2, (h - s) / 2, s, s)
            .resize_exact(side.max(1), side.max(1), FilterType::Triangle)
            .to_rgba8(),
    )
}

/// What a message's content is (windowdrafts.user_content): its text alone with nothing attached; else its pictures
/// and documents first, then its text, the files' paths listed under it for the agent to open.
pub fn user_content(text: &str, atts: &[Attachment]) -> Value {
    if atts.is_empty() {
        return json!(text);
    }
    let mut blocks: Vec<Value> = atts.iter().filter_map(Attachment::block).collect();
    let paths: Vec<&str> = atts
        .iter()
        .filter(|a| a.kind == Kind::File)
        .filter_map(|a| a.path.as_deref())
        .collect();
    let mut text = text.to_owned();
    if !paths.is_empty() {
        let listing = paths
            .iter()
            .map(|p| format!("- {p}"))
            .collect::<Vec<_>>()
            .join("\n");
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(&format!(
            "Attached files (open them with your tools):\n{listing}"
        ));
    }
    if !text.is_empty() {
        blocks.push(json!({"type": "text", "text": text}));
    }
    json!(blocks)
}

/// What's attached to a queued message, from its content (its pictures and documents) (windowdrafts.queued_atts).
pub fn from_content(content: &Value) -> Vec<Attachment> {
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|b| {
            let src = &b["source"];
            if src["type"] != "base64" || !matches!(b["type"].as_str(), Some("image" | "document"))
            {
                return None;
            }
            let data = base64::engine::general_purpose::STANDARD
                .decode(src["data"].as_str()?)
                .ok()?;
            let image = b["type"] == "image";
            Some(Attachment {
                name: b["title"].as_str().unwrap_or("image").to_owned(),
                kind: if image { Kind::Image } else { Kind::Pdf },
                media_type: Some(
                    src["media_type"]
                        .as_str()
                        .unwrap_or("application/pdf")
                        .to_owned(),
                ),
                data: Some(data),
                path: None,
            })
        })
        .collect()
}

/// Whether copied text beside a copied image is only the image's own name or address (a browser's, a file
/// manager's), so the image is what's meant (chatinput.IMAGE_NAME).
pub fn names_an_image(text: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)^(?:\S+\.(?:png|jpe?g|gif|webp|heic|tiff?|bmp|svg)|[a-z][\w+.-]*://\S+)$")
            .unwrap()
    })
    .is_match(text.trim())
}

/// What a note says when a file can't be attached.
pub fn cant_attach(path: &str) -> String {
    say("chat_notes.cant_attach_file", &[("path", path.into())])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        DynamicImage::new_rgba8(w, h)
            .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn images_shrunk_to_what_the_api_takes() {
        let small = png(10, 10);
        assert_eq!(prepare_image(&small, "image/png").unwrap().1, small);
        let (_, big) = prepare_image(&png(3000, 1000), "image/png").unwrap();
        let shrunk = image::load_from_memory(&big).unwrap();
        assert_eq!(shrunk.dimensions(), (1568, 523));
        let att = Attachment::pasted(&small).unwrap();
        assert_eq!(att.name, "pasted image.png");
        assert_eq!(thumbnail(&png(30, 10), 8).unwrap().dimensions(), (8, 8));
    }

    #[test]
    fn content_puts_media_first_and_lists_files() {
        let file = Attachment {
            name: "x.bin".into(),
            kind: Kind::File,
            media_type: None,
            data: None,
            path: Some("/tmp/x.bin".into()),
        };
        let pic = Attachment::pasted(&png(2, 2)).unwrap();
        let content = user_content("look", &[file, pic.clone()]);
        assert_eq!(content[0]["type"], "image");
        assert!(
            content[1]["text"]
                .as_str()
                .unwrap()
                .ends_with("- /tmp/x.bin")
        );
        assert_eq!(user_content("hi", &[]), json!("hi"));
        assert_eq!(
            from_content(&content),
            vec![Attachment {
                name: "image".into(),
                path: None,
                ..pic
            }]
        );
        assert!(
            names_an_image("shot.png") && names_an_image("https://x/y") && !names_an_image("a b")
        );
    }
}
