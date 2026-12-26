//! A line of a Claude Code transcript, as far as the host reads one: what it is, what was said in it, and what names
//! its chat. Its other fields are passed over unread.

use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use serde_json::Value;

use crate::given::{self, Object};

/// Claude Code's lines are written by many versions of it: a field that isn't what's expected reads as not there.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Line {
    #[serde(rename = "type", deserialize_with = "given::string")]
    pub kind: Option<String>,
    #[serde(deserialize_with = "given::string")]
    pub uuid: Option<String>,
    #[serde(deserialize_with = "given::object")]
    pub message: Message,
    #[serde(deserialize_with = "given::string")]
    pub timestamp: Option<String>,
    /// A subagent's.
    #[serde(rename = "isSidechain", deserialize_with = "given::truthy")]
    pub sidechain: bool,
    #[serde(rename = "isMeta", deserialize_with = "given::truthy")]
    meta: bool,
    /// The summary claude wrote as it compacted.
    #[serde(rename = "isCompactSummary", deserialize_with = "given::truthy")]
    compact_summary: bool,
    /// Claude Code's own row beside a turn (an image's scaling note).
    #[serde(rename = "turnCompanion", deserialize_with = "given::truthy")]
    companion: bool,
    #[serde(deserialize_with = "given::string")]
    pub cwd: Option<String>,
    /// The program it was written from (claude-desktop).
    #[serde(deserialize_with = "given::string")]
    pub entrypoint: Option<String>,
    // (what names the chat, each on a line of its own kind)
    #[serde(rename = "customTitle", deserialize_with = "given::text")]
    pub custom_title: Option<String>,
    #[serde(rename = "agentName", deserialize_with = "given::text")]
    pub agent_name: Option<String>,
    #[serde(rename = "lastPrompt", deserialize_with = "given::text")]
    pub last_prompt: Option<String>,
    #[serde(deserialize_with = "given::text")]
    pub summary: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Message {
    #[serde(deserialize_with = "given::text")]
    pub id: Option<String>,
    pub content: Content,
}

/// What a message, or a tool's result in it, says: a text, or blocks.
#[derive(Debug, Default)]
pub(crate) enum Content {
    Text(String),
    Blocks(Vec<Block>),
    #[default]
    Nothing,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Block {
    #[serde(rename = "type", deserialize_with = "given::string")]
    pub kind: Option<String>,
    #[serde(deserialize_with = "given::string")]
    pub text: Option<String>,
    pub content: Content,
}

impl<'de> Deserialize<'de> for Content {
    /// (by its kind, not as an untagged enum: one of those fails whole on a number past 64 bits anywhere in it)
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match Value::deserialize(d)? {
            Value::String(text) => Self::Text(text),
            Value::Array(blocks) => {
                Self::Blocks(blocks.into_iter().filter_map(|b| Object::deserialize(b).ok()).map(|Object(b)| b).collect())
            }
            _ => Self::Nothing,
        })
    }
}

impl Content {
    pub(crate) fn blocks(&self) -> &[Block] {
        match self {
            Self::Blocks(blocks) => blocks,
            _ => &[],
        }
    }

    /// Its text, or its text blocks' texts.
    pub(crate) fn texts(&self) -> Vec<&str> {
        match self {
            Self::Text(text) => vec![text],
            _ => self.blocks().iter().filter(|b| b.is("text")).map(|b| b.text.as_deref().unwrap_or_default()).collect(),
        }
    }
}

impl Block {
    pub(crate) fn is(&self, kind: &str) -> bool {
        self.kind.as_deref() == Some(kind)
    }
}

impl Line {
    /// A line's bytes read (None: not a JSON object).
    pub(crate) fn of(line: &[u8]) -> Option<Self> {
        object(line)
    }

    pub(crate) fn is(&self, kind: &str) -> bool {
        self.kind.as_deref() == Some(kind)
    }

    /// When it was written.
    pub(crate) fn at(&self) -> Option<jiff::Timestamp> {
        self.timestamp.as_deref()?.parse().ok()
    }

    /// Whether it's a user's in the chat itself, not a subagent's or one Claude Code wrote.
    pub(crate) fn users(&self) -> bool {
        self.is("user") && !(self.sidechain || self.claudes_own())
    }

    /// Whether Claude Code wrote it itself, not its model or a person.
    pub(crate) fn claudes_own(&self) -> bool {
        self.meta || self.companion || self.compact_summary
    }
}

/// A JSON object's bytes as T, its fields T doesn't name passed over (None: not an object, or not whole).
fn object<T: DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    // (serde would fill T from an array's items too)
    bytes.trim_ascii_start().starts_with(b"{").then(|| serde_json::from_slice(bytes).ok())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_read_whatever_else_is_in_it() {
        let of = |line: &str| Line::of(line.as_bytes());
        let line = of(r#" {"type":"user","timestamp":"2026-01-02T03:04:05.5Z","toolUseResult":{"n":1e999,"s":"\ud83d"},"cwd":7,
            "message":{"content":[{"type":"text","text":"a"},"b",["text","c"],{"type":"text"},{"type":"image","n":100000000000000000000}]}}"#);
        let line = line.unwrap();
        assert!(line.users() && line.cwd.is_none());
        assert_eq!(line.at().unwrap().as_millisecond(), 1_767_323_045_500);
        assert_eq!((line.message.content.texts(), line.message.content.blocks().len()), (vec!["a", ""], 3));
        for own in ["isMeta", "isSidechain", "isCompactSummary", "turnCompanion"] {
            assert!(!of(&format!(r#"{{"type":"user","{own}":true}}"#)).unwrap().users(), "{own}");
        }
        let titled = of(r#"{"type":"custom-title","customTitle":"","summary":["x"]}"#).unwrap();
        assert_eq!((titled.custom_title, titled.summary), (None, None));
        for not in ["", "7", r#"["user"]"#, r#"{"type":"user""#, r#"{"type":"user"} x"#] {
            assert!(of(not).is_none(), "{not}");
        }
    }
}
