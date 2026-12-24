//! Generated Baude protocol types and framing.

use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};

/// Maximum characters of a string in a permission input preview before the trailing ellipsis.
pub const ASK_PREVIEW_CHARS: usize = 400;

/// Whether a message is a request, reply, event or mesh frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Request,
    Reply,
    Event,
    Frame,
}

/// A named message from the protocol schema.
pub trait Message: Serialize + DeserializeOwned {
    const OP: &'static str;
    const KIND: Kind;
}

/// Encode a message as one UTF-8 JSON object followed by a newline.
pub fn encode_line<T: Message>(message: &T) -> serde_json::Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec(message)?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// Decode one line read from the transport, with or without its terminating newline.
pub fn decode_line<T: Message>(line: &[u8]) -> serde_json::Result<T> {
    serde_json::from_slice(line)
}

// Supplying deserialize_with makes Serde require the key, even when T is Option.
fn deserialize_value<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    input: D,
) -> Result<T, D::Error> {
    T::deserialize(input)
}

// The outer Option is presence; for nullable values T is itself an Option.
fn deserialize_present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    input: D,
) -> Result<Option<T>, D::Error> {
    deserialize_value(input).map(Some)
}

include!(concat!(env!("OUT_DIR"), "/schema.rs"));

pub use baude_tokens as tokens;

mod framing;
pub mod starting;
pub mod text;
pub mod unnull;

pub use framing::{LineReader, write_line};

/// A JSON integer, retaining its exact decimal representation at any width.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Integer(serde_json::Number);

impl Integer {
    pub fn as_number(&self) -> &serde_json::Number {
        &self.0
    }

    pub fn as_i64(&self) -> Option<i64> {
        self.0.as_i64()
    }
}

impl Default for Integer {
    fn default() -> Self {
        Self(0.into())
    }
}

impl From<i64> for Integer {
    fn from(value: i64) -> Self {
        Self(value.into())
    }
}

impl<'de> Deserialize<'de> for Integer {
    fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        let number = serde_json::Number::deserialize(input)?;
        if number
            .as_str()
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'-')
        {
            Ok(Self(number))
        } else {
            Err(serde::de::Error::custom("expected a JSON integer"))
        }
    }
}

/// Whether a user row's text is only Claude Code's own note on an image it scaled down to show
/// ("[Image: original 1900x2269, displayed at 1758x2100. Multiply coordinates by 1.08 to map to original image.]"),
/// one per line: never something said. A message that only mentions one says more, and is kept.
pub fn is_image_scale_note(text: &str) -> bool {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty()).peekable();
    lines.peek().is_some()
        && lines.all(|l| l.starts_with("[Image: original ") && l.ends_with("to map to original image.]"))
}

#[cfg(test)]
mod image_scale_note {
    use super::is_image_scale_note as note;

    const ONE: &str = "[Image: original 1900x2269, displayed at 1758x2100. Multiply coordinates by 1.08 to map to original image.]";

    #[test]
    fn claude_codes_notes_are_known() {
        assert!(note(ONE));
        assert!(note(&format!("\n  {ONE}\n\n{ONE}  \n")), "several, one a line");
    }

    #[test]
    fn a_message_that_mentions_one_is_not() {
        assert!(!note(&format!("Can I stop getting stuff like this: {ONE}")));
        assert!(!note(&format!("{ONE}\nwhy does this show?")));
        assert!(!note(""));
        assert!(!note("  \n "));
        assert!(!note("[Image: original 10x10]"));
    }
}

/// mesh-<the member's id's first 8>-<the provider's>, 31 characters at most.
pub fn endpoint_id(member: &str, provider: &str) -> String {
    let mut slug: String = provider
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    if slug.chars().count() > 17 {
        let hash = sha1_smol::Sha1::from(provider).digest().to_string();
        slug = format!(
            "{}-{}",
            slug.chars().take(10).collect::<String>(),
            &hash[..6]
        );
    }
    let member: String = member
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .take(8)
        .collect();
    format!("mesh-{member}-{slug}")
}
