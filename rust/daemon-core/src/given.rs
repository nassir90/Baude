//! What's given to the host (a tool's arguments, a head's request's free-form object, an agent's record, a file
//! another version wrote) read into a struct of the fields read: the readers here take what's given as leniently as
//! the host always has (an empty string or a null as nothing given, an integer as int() takes one, a flag by its
//! truthiness), each a serde deserialize_with.

use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use serde_json::Value;

use crate::tools::Error;

/// a (a tool's free-form input) read as T; Err says which field wasn't as the tool takes it.
pub(crate) fn read<T: DeserializeOwned>(a: &Value) -> Result<T, Error> {
    T::deserialize(a).map_err(|e| Error::value(e.to_string()))
}

/// Any JSON value, the reader's own input.
fn any<'de, D: Deserializer<'de>>(d: D) -> Result<Value, D::Error> {
    Value::deserialize(d)
}

/// A string given that isn't empty (anything else: none).
pub(crate) fn text<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match any(d)? {
        Value::String(s) if !s.is_empty() => Some(s),
        _ => None,
    })
}

/// Whatever was given, by its truthiness (an empty string or list, 0 and null are false).
pub(crate) fn truthy<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(crate::state::truthy(&any(d)?))
}

/// true unless it's given as false.
pub(crate) fn unless_false<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(any(d)? != Value::Bool(false))
}

/// Only true given as true.
pub(crate) fn only_true<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(any(d)? == Value::Bool(true))
}

/// An integer as int() takes one (a number, truncated; its text; a flag), none if nothing (falsy) was given.
pub(crate) fn int<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    let v = any(d)?;
    if !crate::state::truthy(&v) {
        return Ok(None);
    }
    loose_int(&v)
        .map(Some)
        .ok_or_else(|| serde::de::Error::custom(format!("invalid integer: {v}")))
}

/// A whole JSON number given (not a flag, not text), else none.
pub(crate) fn whole<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    Ok(any(d)?.as_i64())
}

/// A JSON number given (not a flag, not text), else none.
pub(crate) fn number<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    Ok(any(d)?.as_f64())
}

/// An integer as int() takes one, or none.
/// (any JSON: what another program or a head gave, read here)
pub(crate) fn loose_int(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f.trunc() as i64)),
        Value::String(s) => crate::text::parse_int(s),
        Value::Bool(b) => Some(*b as i64),
        _ => None,
    }
}

/// The value given, none for null or nothing; a field of T's type (a wire field the tool passes on as it is).
pub(crate) fn given<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    d: D,
) -> Result<Option<T>, D::Error> {
    match any(d)? {
        Value::Null => Ok(None),
        v => T::deserialize(v)
            .map(Some)
            .map_err(serde::de::Error::custom),
    }
}

/// Any value given, as text: a string as it is, anything else as JSON says it.
pub(crate) fn said<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(crate::text::str_of(&any(d)?))
}

/// Any value given, as text (said's): a map's values read so.
#[derive(Clone, Debug, Default)]
pub(crate) struct Said(pub String);

impl<'de> Deserialize<'de> for Said {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        said(d).map(Said)
    }
}

/// said, none for null.
pub(crate) fn said_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match any(d)? {
        Value::Null => None,
        v => Some(crate::text::str_of(&v)),
    })
}

/// A string given, empty or not (anything else: none).
pub(crate) fn string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match any(d)? {
        Value::String(s) => Some(s),
        _ => None,
    })
}

/// A flag given: true only as true (null or anything else false); none if it isn't given at all.
pub(crate) fn flag<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    Ok(Some(any(d)? == Value::Bool(true)))
}

/// A field given, null too (Some(None)), as a nullable field of the wire's: none if it isn't given at all.
pub(crate) fn present<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    match any(d)? {
        Value::Null => Ok(Some(None)),
        v => T::deserialize(v)
            .map(|t| Some(Some(t)))
            .map_err(serde::de::Error::custom),
    }
}

/// A field given, whatever it holds (Some, its T left to say what isn't one); none if it isn't given at all.
pub(crate) fn said_as<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

/// What was given as T, or T's default if it isn't one (another version's, or an agent's own record).
pub(crate) fn lenient<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(
    d: D,
) -> Result<T, D::Error> {
    Ok(T::deserialize(any(d)?).unwrap_or_default())
}

/// What was given as T if it's a JSON object (an array isn't one, though serde would fill a struct from it), else
/// T's default.
pub(crate) fn object<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(d: D) -> Result<T, D::Error> {
    Ok(match any(d)? {
        v @ Value::Object(_) => T::deserialize(v).unwrap_or_default(),
        _ => T::default(),
    })
}

/// A list, those of its items that are Ts (null or not a list: none).
pub(crate) fn each<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    d: D,
) -> Result<Vec<T>, D::Error> {
    Ok(match any(d)? {
        Value::Array(items) => items
            .into_iter()
            .filter_map(|x| T::deserialize(x).ok())
            .collect(),
        _ => Vec::new(),
    })
}

/// The value given if it's truthy, as T; none for a falsy one.
pub(crate) fn truthy_as<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    d: D,
) -> Result<Option<T>, D::Error> {
    match any(d)? {
        v if !crate::state::truthy(&v) => Ok(None),
        v => T::deserialize(v)
            .map(Some)
            .map_err(serde::de::Error::custom),
    }
}

/// A value as text: a string as it is, null None, a bool True or False, anything else its JSON.
/// (any JSON: what another program or a head gave, read here)
pub(crate) fn py_str(value: &Value) -> String {
    match value {
        Value::Null => "None".to_owned(),
        Value::Bool(true) => "True".to_owned(),
        Value::Bool(false) => "False".to_owned(),
        other => crate::text::str_of(other),
    }
}

/// A value as a whole number, or why it isn't one.
/// (any JSON: what another program or a head gave, read here)
pub(crate) fn py_int(value: &Value) -> Result<i64, String> {
    match value {
        Value::Bool(b) => Ok(i64::from(*b)),
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().filter(|f| f.is_finite()).map(|f| f.trunc() as i64))
            .ok_or_else(|| "cannot convert non-finite float to integer".to_owned()),
        Value::String(s) => {
            let t = s.trim().replace('_', "");
            t.parse::<i64>().map_err(|_| format!("invalid integer: {s:?}"))
        }
        other => Err(format!("expected an integer, got {other}")),
    }
}

/// An integer as int() takes one, none for a falsy value (int()'s error for anything else it doesn't take).
pub(crate) fn py_int_truthy<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    match any(d)? {
        v if !crate::state::truthy(&v) => Ok(None),
        v => py_int(&v).map(Some).map_err(serde::de::Error::custom),
    }
}

/// What was given, as T, with its error as text (a module's own errors are text).
/// (any JSON: what another program or a head gave, read here)
pub(crate) fn read_as<T: DeserializeOwned>(v: &Value) -> Result<T, String> {
    T::deserialize(v).map_err(|e| e.to_string())
}

/// One value as it's given where the host takes any of several (a flag, an integer, a number, a text) and reads it as a
/// number or as text; anything else (a list, an object, null) is said not to be one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Kind {
    List,
    Object,
    Null,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Scalar {
    Flag(bool),
    Int(i64),
    Float(f64),
    Text(String),
    Other(Kind),
}

impl<'de> Deserialize<'de> for Scalar {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Visit;
        impl<'de> serde::de::Visitor<'de> for Visit {
            type Value = Scalar;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("any JSON")
            }
            fn visit_bool<E>(self, b: bool) -> Result<Scalar, E> {
                Ok(Scalar::Flag(b))
            }
            fn visit_i64<E>(self, n: i64) -> Result<Scalar, E> {
                Ok(Scalar::Int(n))
            }
            fn visit_u64<E>(self, n: u64) -> Result<Scalar, E> {
                Ok(i64::try_from(n).map_or(Scalar::Float(n as f64), Scalar::Int))
            }
            fn visit_f64<E>(self, f: f64) -> Result<Scalar, E> {
                Ok(Scalar::Float(f))
            }
            fn visit_str<E>(self, s: &str) -> Result<Scalar, E> {
                Ok(Scalar::Text(s.to_owned()))
            }
            fn visit_string<E>(self, s: String) -> Result<Scalar, E> {
                Ok(Scalar::Text(s))
            }
            fn visit_unit<E>(self) -> Result<Scalar, E> {
                Ok(Scalar::Other(Kind::Null))
            }
            fn visit_none<E>(self) -> Result<Scalar, E> {
                Ok(Scalar::Other(Kind::Null))
            }
            fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Scalar, D::Error> {
                Scalar::deserialize(d)
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Scalar, A::Error> {
                while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
                Ok(Scalar::Other(Kind::List))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Scalar, A::Error> {
                // (a number, as serde_json's arbitrary_precision hands one on inside an untagged enum: its text)
                const NUMBER: &str = "$serde_json::private::Number";
                let first = map.next_key::<String>()?;
                if first.as_deref() == Some(NUMBER) {
                    let text: String = map.next_value()?;
                    return Ok(match text.parse::<i64>() {
                        Ok(n) => Scalar::Int(n),
                        Err(_) => Scalar::Float(text.parse().unwrap_or(f64::NAN)),
                    });
                }
                if first.is_some() {
                    map.next_value::<serde::de::IgnoredAny>()?;
                }
                while map.next_entry::<serde::de::IgnoredAny, serde::de::IgnoredAny>()?.is_some() {}
                Ok(Scalar::Other(Kind::Object))
            }
        }
        d.deserialize_any(Visit)
    }
}

impl Default for Scalar {
    fn default() -> Self {
        Scalar::Other(Kind::Null)
    }
}

impl Scalar {
    /// A whole number read from it, or what's said to one that isn't.
    /// (any JSON: what another program or a head gave, read here)
    pub fn py_int(&self) -> Result<i64, String> {
        match self {
            Scalar::Flag(b) => Ok(i64::from(*b)),
            Scalar::Int(n) => Ok(*n),
            Scalar::Float(f) if f.is_finite() => Ok(f.trunc() as i64),
            Scalar::Float(_) => Err("cannot convert non-finite float to integer".to_owned()),
            Scalar::Text(s) => {
                let t = s.trim().replace('_', "");
                t.parse::<i64>().map_err(|_| format!("invalid integer: {s:?}"))
            }
            Scalar::Other(kind) => Err(format!("expected an integer, got {}", kind.said())),
        }
    }

    /// It as text.
    /// (any JSON: what another program or a head gave, read here)
    pub fn py_str(&self) -> String {
        match self {
            Scalar::Flag(true) => "True".to_owned(),
            Scalar::Flag(false) => "False".to_owned(),
            Scalar::Int(n) => n.to_string(),
            Scalar::Float(f) => serde_json::Number::from_f64(*f).map_or_else(|| f.to_string(), |n| n.to_string()),
            Scalar::Text(s) => s.clone(),
            Scalar::Other(kind) => kind.said().to_owned(),
        }
    }

    /// Its truthiness: false, 0, "" and null are false; a list or an object is taken as true.
    pub fn truthy(&self) -> bool {
        match self {
            Scalar::Flag(b) => *b,
            Scalar::Int(n) => *n != 0,
            Scalar::Float(f) => *f != 0.0,
            Scalar::Text(s) => !s.is_empty(),
            Scalar::Other(kind) => *kind != Kind::Null,
        }
    }
}

impl Kind {
    fn said(self) -> &'static str {
        match self {
            Kind::List => "a list",
            Kind::Object => "an object",
            Kind::Null => "None",
        }
    }
}

/// A list given, each item as T, one that isn't T as T's default (which its reader says isn't one); anything but a
/// list: an empty one.
pub(crate) fn every<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(d: D) -> Result<Vec<T>, D::Error> {
    Ok(match any(d)? {
        Value::Array(items) => items.into_iter().map(|x| T::deserialize(x).unwrap_or_default()).collect(),
        _ => Vec::new(),
    })
}

/// What's given as T, or T's default if it isn't one (a field of a document another version or person wrote).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Lenient<T>(pub T);

impl<'de, T: DeserializeOwned + Default> Deserialize<'de> for Lenient<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        lenient(d).map(Lenient)
    }
}

/// A T, from a JSON object only (serde would fill a struct from an array's items too).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Object<T>(pub T);

impl<'de, T: DeserializeOwned> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match any(d)? {
            v @ Value::Object(_) => T::deserialize(v).map(Self).map_err(serde::de::Error::custom),
            _ => Err(serde::de::Error::custom("not an object")),
        }
    }
}

/// A list another program gave, each of its items that's a T (the rest left out; not a list: none).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(bound = "T: DeserializeOwned")]
pub(crate) struct Each<T>(#[serde(deserialize_with = "each")] pub Vec<T>);

impl<T> std::ops::Deref for Lenient<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T> std::ops::Deref for Each<T> {
    type Target = Vec<T>;
    fn deref(&self) -> &Vec<T> {
        &self.0
    }
}

/// Bytes of JSON another program wrote, read as T (through a JSON value first, so numbers read as T's own: an
/// untagged enum's included).
pub(crate) fn parse<T: DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    T::deserialize(serde_json::from_slice::<Value>(bytes).ok()?).ok()
}

/// What a JSON value says, nulls, falses and empties left out (what reads as none either way).
#[cfg(test)]
pub(crate) fn what_it_says(value: &Value) -> Value {
    match value {
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, v)| (k.clone(), what_it_says(v)))
                .filter(|(_, v)| {
                    !matches!(v, Value::Null | Value::Bool(false))
                        && v.as_object().is_none_or(|o| !o.is_empty())
                        && v.as_array().is_none_or(|a| !a.is_empty())
                })
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(what_it_says).collect()),
        Value::Number(n) => serde_json::json!(n.as_f64()),
        other => other.clone(),
    }
}
