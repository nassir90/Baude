//! A package's skin.json, as it's written: android/README-themes.md says what each key does. A theme is someone's own
//! file, so what isn't a colour, a number or a name where one goes is read as not given, and the rest of the skin is
//! still drawn. (Only the art of `address` and `tabs` has to be right: a package whose isn't doesn't load.)

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use serde_json::Value;

use crate::{Color, Face, package::ThreeSlice};

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Skin {
    pub address: Option<ThreeSlice>,
    pub tabs: Option<ThreeSlice>,
    /// What each part is dressed as.
    pub(crate) surfaces: Dressing,
    /// The card each kind of chat is on.
    pub(crate) cards: Dressing,
    /// Font files of the package by role (and the headings' weight, a number, which isn't one).
    #[serde(deserialize_with = "texts")]
    pub(crate) fonts: BTreeMap<String, String>,
    #[serde(deserialize_with = "part")]
    pub(crate) header: Option<Header>,
    #[serde(deserialize_with = "colour")]
    pub(crate) gold: Option<Color>,
    #[serde(deserialize_with = "part")]
    pub(crate) glass: Option<Glass>,
    #[serde(deserialize_with = "part")]
    pub(crate) postcard: Option<Paper>,
    #[serde(deserialize_with = "part")]
    pub(crate) kraft: Option<Paper>,
    #[serde(deserialize_with = "part")]
    pub(crate) evergreen: Option<Paper>,
    #[serde(deserialize_with = "part")]
    pub(crate) greeting: Option<Paper>,
    #[serde(deserialize_with = "part")]
    pub(crate) foil: Option<Foil>,
    #[serde(deserialize_with = "part")]
    pub(crate) blob: Option<Blob>,
    #[serde(deserialize_with = "part")]
    pub(crate) orbs: Option<Orbs>,
    #[serde(deserialize_with = "part")]
    pub(crate) shelf: Option<Shelf>,
    #[serde(deserialize_with = "given")]
    pub(crate) scrollbars: Option<String>,
    #[serde(deserialize_with = "given")]
    pub(crate) gutters: Option<bool>,
    #[serde(deserialize_with = "part")]
    pub(crate) sidebar: Option<Sidebar>,
    #[serde(deserialize_with = "given")]
    pub(crate) status: Option<String>,
    #[serde(deserialize_with = "part")]
    pub(crate) avatars: Option<Avatars>,
    #[serde(deserialize_with = "object")]
    pub(crate) welcome: Option<Welcome>,
    #[serde(deserialize_with = "part")]
    pub(crate) working: Option<Working>,
    /// Corner radii: control, card, composer.
    #[serde(deserialize_with = "numbers")]
    pub(crate) shapes: BTreeMap<String, f64>,
    #[serde(deserialize_with = "part")]
    pub(crate) buttons: Option<Buttons>,
}

impl Skin {
    /// (through a map first: of a key written twice the last counts, where a struct would refuse the file)
    pub(crate) fn read(text: &str) -> Result<Self, serde_json::Error> {
        Self::deserialize(Value::Object(serde_json::from_str(text)?))
    }

    pub fn is_plain(&self) -> bool {
        !self.surfaces.holds && !self.cards.holds
    }

    /// The header bar's height, if the theme has one of its own.
    pub fn header_height(&self) -> Option<f64> {
        self.header.as_ref()?.height
    }

    /// The postcard's stamp.
    pub fn stamp(&self) -> Option<Color> {
        self.postcard.as_ref()?.stamp
    }
}

/// The surfaces or the cards, each part with the look it's given.
#[derive(Debug, Default)]
pub(crate) struct Dressing {
    /// The skin has the key (null's as good as none).
    pub given: bool,
    /// There's something in it.
    pub holds: bool,
    pub looks: BTreeMap<String, String>,
    /// The cards' "leaf": the looks a chat on its own is picked one of.
    pub leaf: Vec<String>,
}

impl<'de> Deserialize<'de> for Dressing {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Leaf {
            #[serde(default, deserialize_with = "each")]
            leaf: Vec<String>,
        }
        let read = Value::deserialize(d)?;
        let holds = match &read {
            Value::Null => false,
            Value::Object(o) => !o.is_empty(),
            Value::Array(a) => !a.is_empty(),
            _ => true,
        };
        let leaf = object_as::<Leaf>(&read).map(|l| l.leaf).unwrap_or_default();
        Ok(Self { given: !read.is_null(), holds, looks: entries(read), leaf })
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Header {
    #[serde(deserialize_with = "colour")]
    pub ink: Option<Color>,
    #[serde(deserialize_with = "colour")]
    pub shadow: Option<Color>,
    #[serde(deserialize_with = "given")]
    pub height: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Glass {
    #[serde(deserialize_with = "colour")]
    pub fill: Option<Color>,
    #[serde(deserialize_with = "colour")]
    pub edge: Option<Color>,
    #[serde(deserialize_with = "given")]
    pub radius: Option<f64>,
    #[serde(deserialize_with = "given")]
    pub pane: Option<f64>,
}

/// A paper the cards are printed on (the stamp, the postmark and the rule are the postcard's).
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Paper {
    #[serde(deserialize_with = "colour")]
    pub paper: Option<Color>,
    #[serde(deserialize_with = "colour")]
    pub ink: Option<Color>,
    #[serde(deserialize_with = "colour")]
    pub dim: Option<Color>,
    #[serde(deserialize_with = "given")]
    pub texture: Option<String>,
    #[serde(deserialize_with = "given")]
    pub radius: Option<f64>,
    #[serde(deserialize_with = "colour")]
    pub stamp: Option<Color>,
    #[serde(deserialize_with = "colour")]
    pub stamp_ink: Option<Color>,
    #[serde(deserialize_with = "colour")]
    pub postmark: Option<Color>,
    #[serde(deserialize_with = "colour")]
    pub divider: Option<Color>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Foil {
    #[serde(deserialize_with = "colour")]
    pub from: Option<Color>,
    #[serde(deserialize_with = "colour")]
    pub to: Option<Color>,
    #[serde(deserialize_with = "colour")]
    pub ink: Option<Color>,
    #[serde(deserialize_with = "colour")]
    pub rule: Option<Color>,
    #[serde(deserialize_with = "given")]
    pub radius: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Blob {
    pub fill: Colours,
    pub tints: Colours,
    pub inbox: Colours,
    #[serde(deserialize_with = "colour")]
    pub inbox_ink: Option<Color>,
    pub bar: Colours,
    #[serde(deserialize_with = "colour")]
    pub rim: Option<Color>,
    #[serde(deserialize_with = "colour")]
    pub gloss: Option<Color>,
    #[serde(deserialize_with = "colour")]
    pub shadow: Option<Color>,
    #[serde(deserialize_with = "given")]
    pub radius: Option<f64>,
    #[serde(deserialize_with = "colour")]
    pub ink: Option<Color>,
    #[serde(deserialize_with = "colour")]
    pub dim: Option<Color>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Orbs {
    pub colors: Colours,
    pub idle: Colours,
    #[serde(deserialize_with = "colour")]
    pub ink: Option<Color>,
    #[serde(deserialize_with = "colour")]
    pub icon: Option<Color>,
    #[serde(deserialize_with = "colour")]
    pub shadow: Option<Color>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Shelf {
    #[serde(deserialize_with = "given")]
    pub wood: Option<String>,
    #[serde(deserialize_with = "each")]
    pub presents: Vec<String>,
    /// (one for each present: one that can't be read is kept as none, so the rest stay beside theirs)
    #[serde(deserialize_with = "faces")]
    pub faces: Vec<Option<Face>>,
    #[serde(deserialize_with = "colour")]
    pub snow: Option<Color>,
    #[serde(deserialize_with = "colour")]
    pub tag: Option<Color>,
    #[serde(deserialize_with = "colour")]
    pub tag_ink: Option<Color>,
    #[serde(deserialize_with = "colour")]
    pub twine: Option<Color>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Sidebar {
    #[serde(deserialize_with = "given")]
    pub height: Option<String>,
    #[serde(deserialize_with = "given")]
    pub search: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Avatars {
    pub colors: Colours,
    #[serde(deserialize_with = "colour")]
    pub ink: Option<Color>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Welcome {
    #[serde(deserialize_with = "given")]
    pub picture: Option<String>,
    #[serde(deserialize_with = "given")]
    pub size: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Working {
    #[serde(deserialize_with = "given")]
    pub picture: Option<String>,
    #[serde(deserialize_with = "given")]
    pub motion: Option<String>,
    #[serde(deserialize_with = "given")]
    pub period: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Buttons {
    #[serde(deserialize_with = "given")]
    pub primary: Option<Primary>,
}

/// How the suggested action is drawn.
#[derive(Debug)]
pub(crate) enum Primary {
    /// "ink": in the theme's text colour, its words in the window's.
    Ink,
    Colours(Button),
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Button {
    #[serde(deserialize_with = "colour")]
    pub fill: Option<Color>,
    #[serde(deserialize_with = "colour")]
    pub ink: Option<Color>,
    #[serde(deserialize_with = "colour")]
    pub hover: Option<Color>,
}

impl<'de> Deserialize<'de> for Primary {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let read = Value::deserialize(d)?;
        Ok(if read == "ink" { Self::Ink } else { Self::Colours(object_as(&read).unwrap_or_default()) })
    }
}

/// A list of colours, each none where it isn't one (None: not a list).
#[derive(Debug, Default)]
pub(crate) struct Colours(Option<Vec<Option<Color>>>);

impl Colours {
    /// Its colours.
    pub fn all(&self) -> Vec<Color> {
        self.0.iter().flatten().flatten().copied().collect()
    }

    /// Its first and its last, for what's drawn from one to the other.
    pub fn ends(&self, or: [Color; 2]) -> [Color; 2] {
        let list = self.0.as_deref().unwrap_or_default();
        [list.first().copied().flatten().unwrap_or(or[0]), list.last().copied().flatten().unwrap_or(or[1])]
    }

    pub fn is_list(&self) -> bool {
        self.0.is_some()
    }
}

impl<'de> Deserialize<'de> for Colours {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Self(match Value::deserialize(d)? {
            Value::Array(items) => Some(items.iter().map(colour_of).collect()),
            _ => None,
        }))
    }
}

fn colour_of(read: &Value) -> Option<Color> {
    read.as_str().and_then(Color::from_skin)
}

/// The colour given ("#rrggbb", or "#aarrggbb").
fn colour<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Color>, D::Error> {
    Value::deserialize(d).map(|read| colour_of(&read))
}

/// What's given, if it's a T.
fn given<'de, D: Deserializer<'de>, T: DeserializeOwned>(d: D) -> Result<Option<T>, D::Error> {
    Ok(T::deserialize(Value::deserialize(d)?).ok())
}

/// An object as T (nothing else is one: serde would fill a struct from a list too).
fn object_as<T: DeserializeOwned>(read: &Value) -> Option<T> {
    read.is_object().then(|| T::deserialize(read).ok()).flatten()
}

/// The object given.
fn object<'de, D: Deserializer<'de>, T: DeserializeOwned>(d: D) -> Result<Option<T>, D::Error> {
    Value::deserialize(d).map(|read| object_as(&read))
}

/// A look that's drawn once its key's there, whatever's in it: what isn't given is as it's drawn without.
fn part<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(d: D) -> Result<Option<T>, D::Error> {
    object(d).map(|read| Some(read.unwrap_or_default()))
}

/// Each of a list that's a T.
fn each<'de, D: Deserializer<'de>, T: DeserializeOwned>(d: D) -> Result<Vec<T>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Array(items) => items.into_iter().filter_map(|x| T::deserialize(x).ok()).collect(),
        _ => Vec::new(),
    })
}

/// Each of an object's that's a T, by its key.
fn entries<T: DeserializeOwned>(read: Value) -> BTreeMap<String, T> {
    match read {
        Value::Object(map) => map.into_iter().filter_map(|(k, v)| Some((k, T::deserialize(v).ok()?))).collect(),
        _ => BTreeMap::new(),
    }
}

fn texts<'de, D: Deserializer<'de>>(d: D) -> Result<BTreeMap<String, String>, D::Error> {
    Value::deserialize(d).map(entries)
}

fn numbers<'de, D: Deserializer<'de>>(d: D) -> Result<BTreeMap<String, f64>, D::Error> {
    Value::deserialize(d).map(entries)
}

fn faces<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Option<Face>>, D::Error> {
    #[derive(Deserialize)]
    struct Read {
        plate: Vec<Vec<f64>>,
        #[serde(default, deserialize_with = "given")]
        out: Option<Vec<f64>>,
    }
    let at = |p: &Vec<f64>| Some([*p.first()? as f32, *p.get(1)? as f32]);
    let face = |read: &Value| {
        let Read { plate, out } = object_as(read)?;
        let plate = plate.iter().map(at).collect::<Option<Vec<_>>>()?.try_into().ok()?;
        Some(Face { plate, out: out.as_ref().and_then(at).unwrap_or_default() })
    };
    Ok(match Value::deserialize(d)? {
        Value::Array(items) => items.iter().map(face).collect(),
        _ => Vec::new(),
    })
}
