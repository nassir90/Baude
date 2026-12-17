//! A package's skin.json as typed values for renderers: the surfaces it dresses (glass, papers, foil, liquid-glass
//! blobs, orbs, the shelf), the cards chats are drawn on, scrollbars, avatars, the greeting and working pictures, and
//! the colours a scene stands on. Defaults are themeskin.py's, so a renderer draws what the Python desktop does.
//! See android/README-themes.md for the keys.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::{Color, Theme};

/// The short cards a chat with no sub-chats is drawn on, picked by its id (themeskin.LEAF).
pub const LEAF: [&str; 6] = ["note", "tag", "kraft", "ticket", "airmail", "evergreen"];

#[derive(Clone, Debug)]
pub struct Paper {
    pub paper: Color,
    pub ink: Color,
    pub dim: Option<Color>,
    /// Repeated over the paper.
    pub texture: Option<Vec<u8>>,
    pub radius: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Glass {
    pub fill: Color,
    pub edge: Color,
    pub radius: f32,
    /// How much of the view colour a full-screen pane keeps over the scene (0: clear).
    pub pane: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Foil {
    pub from: Color,
    pub to: Color,
    pub ink: Color,
    pub rule: Color,
    pub radius: f32,
}

/// Liquid glass (format 2): a gradient drop with a gloss and a rim.
#[derive(Clone, Debug)]
pub struct Blob {
    pub fill: [Color; 2],
    pub tints: Vec<Color>,
    pub inbox: [Color; 2],
    pub inbox_ink: Color,
    pub bar: [Color; 2],
    pub rim: Color,
    pub gloss: Color,
    pub shadow: Color,
    pub radius: f32,
    pub ink: Color,
    pub dim: Color,
}

/// The side panel's pages as glossy orbs.
#[derive(Clone, Debug)]
pub struct Orbs {
    pub colors: Vec<Color>,
    pub idle: Vec<Color>,
    pub ink: Color,
    pub icon: Color,
    pub shadow: Color,
}

/// The side panel's pages as presents on a wooden shelf.
#[derive(Clone, Debug)]
pub struct Shelf {
    pub wood: Option<Vec<u8>>,
    pub presents: Vec<Vec<u8>>,
    /// For each present, where its front face is in the picture (shelf.faces): a page's label goes there.
    pub faces: Vec<Option<Face>>,
    pub snow: Color,
    pub tag: Color,
    pub tag_ink: Color,
    pub twine: Color,
}

/// A present's front face: its four corners (top left, top right, bottom right, bottom left) as fractions of the
/// picture, and how far toward the eye a layer standing off it moves (out, a fraction of the picture per unit).
#[derive(Clone, Copy, Debug)]
pub struct Face {
    pub plate: [[f32; 2]; 4],
    pub out: [f32; 2],
}

#[derive(Clone, Debug)]
pub struct Picture {
    pub bytes: Vec<u8>,
    pub size: f32,
}

#[derive(Clone, Debug)]
pub struct Working {
    pub picture: Vec<u8>,
    pub spins: bool,
    pub pulses: bool,
    /// Seconds per turn or breath.
    pub period: f32,
}

/// The sky a scene is drawn in, top to bottom, for a renderer that can't draw the scene itself.
#[derive(Clone, Copy, Debug)]
pub struct Backdrop {
    pub zenith: Color,
    pub horizon: Color,
    pub ground: Color,
}

#[derive(Clone, Debug, Default)]
pub struct Look {
    /// Font families by skin role (title, label, ui, heading, italic).
    pub fonts: BTreeMap<String, String>,
    /// The words over the scene: the header's, the sidebar's folder names.
    pub header_ink: Option<Color>,
    pub header_shadow: Option<Color>,
    pub gold: Option<Color>,
    pub glass: Option<Glass>,
    pub papers: BTreeMap<String, Paper>,
    pub foil: Option<Foil>,
    pub blob: Option<Blob>,
    pub orbs: Option<Orbs>,
    pub shelf: Option<Shelf>,
    /// What each part is dressed as: inbox, toolCard, search, bottomBar, header, menu, folder, bot.
    pub surfaces: BTreeMap<String, String>,
    /// Card kinds: bot, group, big, and the leaf list.
    pub cards: BTreeMap<String, String>,
    pub leaf: Vec<String>,
    pub classic_scrollbars: bool,
    /// The skin's "gutters": false (Claude's apps): the sidebar, the chat and the side panel flush, edge to edge, the
    /// chat no inset card (no margin round it, no edge, no corners).
    pub gutterless: bool,
    /// The skin's "sidebar": {"height": "full"} (Claude's apps): the sidebar the window's whole height, from its top,
    /// the header bar over the chat and the side panel only, its start (the sidebar's toggle, the status light) at the
    /// sidebar's top.
    pub sidebar_full: bool,
    /// The skin's "sidebar": {"search": "row"}: a plain Search row in the sidebar for its search box and filters
    /// (shown as it's clicked).
    pub search_row: bool,
    /// The skin's "status": the line under the composer (its host, folder, cost, context) "quiet" (dimmed) or
    /// "accent" (in the theme's accent colour).
    pub status: Option<String>,
    pub avatars: Option<(Vec<Color>, Color)>,
    pub welcome: Option<Picture>,
    /// welcome without a picture still greets.
    pub greets: bool,
    pub working: Option<Working>,
    /// control, card and composer corner radii.
    pub shapes: BTreeMap<String, f32>,
    pub backdrop: Option<Backdrop>,
    /// The skin dresses something (surfaces, cards, the address bar or the tabs): one that doesn't is of the window's
    /// chrome only (scrollbars), its theme.css drawing the rest (themeskin.DRESSES).
    pub drawn: bool,
}

impl Look {
    /// A skin that dresses surfaces (not only the chrome).
    pub fn dressed(&self) -> bool {
        !self.surfaces.is_empty() || !self.cards.is_empty()
    }

    pub fn surface(&self, part: &str) -> Option<&str> {
        self.surfaces.get(part).map(String::as_str)
    }

    /// The card a chat is drawn on (themeskin.card_for): by whether it's a Bot and how many sub-chats it has.
    pub fn card_for(&self, key: &str, kids: usize, bot: bool) -> String {
        let named = |name: &str, default: &str| {
            self.cards
                .get(name)
                .cloned()
                .unwrap_or_else(|| default.into())
        };
        if bot {
            named("bot", "greeting")
        } else if kids >= 3 {
            named("big", "letter")
        } else if kids > 0 {
            named("group", "postcard")
        } else if self.leaf.is_empty() {
            pick(key, &LEAF).to_string()
        } else {
            pick(key, &self.leaf).clone()
        }
    }

    /// The paper a card kind is printed on (themeskin.css's table).
    pub fn paper_of(&self, kind: &str) -> Option<&Paper> {
        let paper = match kind {
            "postcard" | "note" | "ticket" | "airmail" | "letter" => "postcard",
            "kraft" | "tag" => "kraft",
            "evergreen" => "evergreen",
            "greeting" => "greeting",
            _ => return None,
        };
        self.papers.get(paper)
    }
}

/// One of options, the same every time and in every app, by key (crc32, as themeskin.pick and the phone's Skin.pick).
pub fn pick<'a, T>(key: &str, options: &'a [T]) -> &'a T {
    &options[crc32fast::hash(key.as_bytes()) as usize % options.len()]
}

impl Theme {
    /// The package's skin, typed. Empty for a theme with no artwork.
    pub fn look(&self) -> Look {
        let Some(artwork) = self.artwork() else {
            return Look::default();
        };
        let mut look = Look::default();
        if let Some(scene) = artwork.scene_for_window() {
            let env = &scene
                .properties
                .get("environment")
                .cloned()
                .unwrap_or(Value::Null);
            let color = |key: &str| scene_color(&env[key]);
            if let (Some(zenith), Some(horizon), Some(ground)) =
                (color("zenith"), color("horizon"), color("ground"))
            {
                look.backdrop = Some(Backdrop {
                    zenith,
                    horizon,
                    ground,
                });
            }
        }
        let Some(skin) = &artwork.skin else {
            return look;
        };
        let sk = &skin.properties;
        look.drawn = crate::skin::DRESSES.iter().any(|k| {
            sk.get(*k)
                .is_some_and(|v| !v.is_null())
        });
        let color = |value: &Value, fallback: &str| {
            value
                .as_str()
                .and_then(Color::from_skin)
                .or_else(|| Color::from_skin(fallback))
                .unwrap()
        };
        let opt = |value: &Value| value.as_str().and_then(Color::from_skin);
        let number = |value: &Value, fallback: f32| {
            value
                .as_f64()
                .map(|v| v.max(0.0) as f32)
                .unwrap_or(fallback)
        };
        let asset = |value: &Value| {
            value
                .as_str()
                .and_then(|path| artwork.asset(path))
                .map(<[u8]>::to_vec)
        };
        let pair = |value: &Value, fallback: [&str; 2]| {
            let items = value.as_array();
            let first = items.and_then(|a| a.first()).unwrap_or(&Value::Null);
            let last = items.and_then(|a| a.last()).unwrap_or(&Value::Null);
            [color(first, fallback[0]), color(last, fallback[1])]
        };
        let list = |value: &Value| -> Vec<Color> {
            value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c.as_str().and_then(Color::from_skin))
                .collect()
        };

        for (role, _) in sk
            .get("fonts")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            if let Some(family) = artwork.font(role).and_then(|font| font.families.first()) {
                look.fonts.insert(role.clone(), family.clone());
            }
        }
        let header = &sk.get("header").cloned().unwrap_or(Value::Null);
        look.header_ink = opt(&header["ink"]);
        look.header_shadow = opt(&header["shadow"]);
        look.gold = sk.get("gold").and_then(opt_value);
        if let Some(glass) = sk.get("glass") {
            look.glass = Some(Glass {
                fill: color(&glass["fill"], "#94091430"),
                edge: color(&glass["edge"], "#24ffffff"),
                radius: number(&glass["radius"], 14.0),
                pane: number(&glass["pane"], 0.55).min(1.0),
            });
        }
        for (key, paper, ink) in [
            ("postcard", "#f6eedb", "#2a1d14"),
            ("kraft", "#c4a074", "#3a2614"),
            ("evergreen", "#1e4634", "#f6eedb"),
            ("greeting", "#8e1520", "#fbefd5"),
        ] {
            let p = sk.get(key).cloned().unwrap_or(Value::Null);
            look.papers.insert(
                key.into(),
                Paper {
                    paper: color(&p["paper"], paper),
                    ink: color(&p["ink"], ink),
                    dim: opt(&p["dim"]),
                    texture: asset(&p["texture"]),
                    radius: number(&p["radius"], 4.0),
                },
            );
        }
        if let Some(foil) = sk.get("foil") {
            look.foil = Some(Foil {
                from: color(&foil["from"], "#a3141c"),
                to: color(&foil["to"], "#5e0b10"),
                ink: color(&foil["ink"], "#f7dc8a"),
                rule: color(&foil["rule"], "#e6bd5a"),
                radius: number(&foil["radius"], 6.0),
            });
        }
        if let Some(blob) = sk.get("blob") {
            let fill = pair(&blob["fill"], ["#e0ffffff", "#bfe9f8ff"]);
            let ink = color(&blob["ink"], "#0b2a57");
            look.blob = Some(Blob {
                fill,
                tints: list(&blob["tints"]).into_iter().take(8).collect(),
                inbox: if blob["inbox"].is_array() {
                    pair(&blob["inbox"], ["#e0ffffff", "#bfe9f8ff"])
                } else {
                    fill
                },
                inbox_ink: opt(&blob["inboxInk"]).unwrap_or(ink),
                bar: pair(&blob["bar"], ["#8cffffff", "#66d2f1ff"]),
                rim: color(&blob["rim"], "#f2ffffff"),
                gloss: color(&blob["gloss"], "#bfffffff"),
                shadow: color(&blob["shadow"], "#2e063d70"),
                radius: number(&blob["radius"], 20.0),
                ink,
                dim: color(&blob["dim"], "#46658a"),
            });
        }
        if let Some(orbs) = sk.get("orbs") {
            let colors = list(&orbs["colors"]);
            let colors = if colors.is_empty() {
                list(&serde_json::json!(["#0a4fc0", "#2a9be8", "#9debff"]))
            } else {
                colors
            };
            let idle = list(&orbs["idle"]);
            look.orbs = Some(Orbs {
                idle: if idle.is_empty() {
                    colors.clone()
                } else {
                    idle
                },
                colors,
                ink: color(&orbs["ink"], "#0b2a57"),
                icon: color(&orbs["icon"], "#ffffff"),
                shadow: color(&orbs["shadow"], "#55003c8c"),
            });
        }
        if let Some(shelf) = sk.get("shelf") {
            let presents: Vec<_> = shelf["presents"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(asset)
                .collect();
            if !presents.is_empty() {
                let pair = |value: &Value| -> Option<[f32; 2]> {
                    Some([value[0].as_f64()? as f32, value[1].as_f64()? as f32])
                };
                let faces = shelf["faces"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|face| {
                        let corners: Vec<_> = face["plate"]
                            .as_array()?
                            .iter()
                            .map(pair)
                            .collect::<Option<_>>()?;
                        Some(Face {
                            plate: corners.try_into().ok()?,
                            out: pair(&face["out"]).unwrap_or([0.0, 0.0]),
                        })
                    })
                    .collect();
                look.shelf = Some(Shelf {
                    wood: asset(&shelf["wood"]),
                    presents,
                    faces,
                    snow: color(&shelf["snow"], "#f2f6ff"),
                    tag: color(&shelf["tag"], "#fbf5e6"),
                    tag_ink: color(&shelf["tagInk"], "#a3141c"),
                    twine: color(&shelf["twine"], "#d8c08a"),
                });
            }
        }
        look.surfaces = strings(sk.get("surfaces"));
        let cards = sk.get("cards").and_then(Value::as_object);
        look.cards = strings(sk.get("cards"));
        look.leaf = cards
            .and_then(|cards| cards.get("leaf"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|kind| kind.as_str().map(str::to_owned))
            .collect();
        look.classic_scrollbars = sk.get("scrollbars").and_then(Value::as_str) == Some("classic");
        look.gutterless = sk.get("gutters").and_then(Value::as_bool) == Some(false);
        let sidebar = sk.get("sidebar");
        look.sidebar_full = sidebar.and_then(|s| s.get("height")).and_then(Value::as_str) == Some("full");
        look.search_row = sidebar.and_then(|s| s.get("search")).and_then(Value::as_str) == Some("row");
        look.status = sk.get("status").and_then(Value::as_str).filter(|s| matches!(*s, "quiet" | "accent")).map(str::to_owned);
        if let Some(avatars) = sk.get("avatars") {
            let colors = list(&avatars["colors"]);
            if !colors.is_empty() {
                look.avatars = Some((colors, color(&avatars["ink"], "#ffffff")));
            }
        }
        if let Some(welcome) = sk.get("welcome").filter(|w| w.is_object()) {
            look.greets = true;
            look.welcome = asset(&welcome["picture"]).map(|bytes| Picture {
                bytes,
                size: number(&welcome["size"], 40.0),
            });
        }
        if let Some(working) = sk.get("working")
            && let Some(picture) = asset(&working["picture"])
        {
            let motion = working["motion"].as_str().unwrap_or("spin");
            look.working = Some(Working {
                picture,
                spins: motion.split_whitespace().any(|m| m == "spin"),
                pulses: motion.split_whitespace().any(|m| m == "pulse"),
                period: Some(number(&working["period"], 2.4))
                    .filter(|p| *p > 0.0)
                    .unwrap_or(2.4),
            });
        }
        for (key, value) in sk
            .get("shapes")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            if let Some(radius) = value.as_f64().filter(|r| *r >= 0.0) {
                look.shapes.insert(key.clone(), radius as f32);
            }
        }
        look
    }
}

/// A scene's colour: "#rrggbb", or [r, g, b] in linear light (three.js's), turned to sRGB.
fn scene_color(value: &Value) -> Option<Color> {
    if let Some(text) = value.as_str() {
        return Color::from_skin(text);
    }
    let channels: Vec<f64> = value.as_array()?.iter().filter_map(Value::as_f64).collect();
    let [r, g, b] = channels[..] else { return None };
    let srgb = |c: f64| {
        let c = c.clamp(0.0, 1.0);
        let s = if c <= 0.003_130_8 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        (s * 255.0).round() as u8
    };
    Some(Color([srgb(r), srgb(g), srgb(b), 255]))
}

fn opt_value(value: &Value) -> Option<Color> {
    value.as_str().and_then(Color::from_skin)
}

fn strings(value: Option<&Value>) -> BTreeMap<String, String> {
    value
        .and_then(Value::as_object)
        .map(Map::iter)
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_owned())))
        .collect()
}
