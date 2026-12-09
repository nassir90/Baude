//! Reading fields of another program's JSON (Codex's, docker's, kubectl's, a database CLI's) as they're used: a
//! field that's what it should be or isn't (Loose), one said as its text whatever it is (Said), one only read for
//! whether it's truthy (Truthy), one that's there even as null (present).

use serde::{Deserialize, Deserializer, de::IgnoredAny};
use serde_json::Value;

/// A field that's what it should be (Is), or something else (Not: there, but not that).
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub(crate) enum Loose<T> {
    Is(T),
    Not(IgnoredAny),
}

impl<T> Loose<T> {
    pub(crate) fn get(&self) -> Option<&T> {
        match self {
            Loose::Is(t) => Some(t),
            Loose::Not(_) => None,
        }
    }

    pub(crate) fn into_is(self) -> Option<T> {
        match self {
            Loose::Is(t) => Some(t),
            Loose::Not(_) => None,
        }
    }
}

/// A field's value as Python's str() says it (a string its text, anything else its JSON).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Said(pub String);

impl<'de> Deserialize<'de> for Said {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        // (any JSON: only its text is kept)
        Ok(Said(crate::text::str_of(&Value::deserialize(d)?)))
    }
}

/// Whether a field's value is truthy, as Python's bool() has it (whatever JSON it is).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Truthy(pub bool);

impl<'de> Deserialize<'de> for Truthy {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        // (any JSON: only whether it's truthy is kept)
        Ok(Truthy(crate::state::truthy(&Value::deserialize(d)?)))
    }
}

/// A field that's there (even as null): Some.
pub(crate) fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

/// A field's text if it's there and truthy (Said's text, not empty), else "".
pub(crate) fn said(v: &Option<Said>) -> &str {
    v.as_ref().map_or("", |s| s.0.as_str())
}
