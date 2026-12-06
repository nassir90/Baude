//! Generated Baude protocol types and framing.

use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};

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
