//! A package's skin.json as typed values for renderers: the surfaces it dresses (glass, papers, foil, liquid-glass
//! blobs, orbs, the shelf), the cards chats are drawn on, scrollbars, avatars, the greeting and working pictures, and
//! the colours a scene stands on.
//! See android/README-themes.md for the keys.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::{Color, Theme};

/// The short cards a chat with no sub-chats is drawn on, picked by its id.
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
    /// The skin has surfaces or cards: one without is of the window's chrome only (scrollbars, the address bar, the
    /// tabs), its theme.css drawing the rest.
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

    /// The card a chat is drawn on: by whether it's a Bot and how many sub-chats it has.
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

    /// The paper a card kind is printed on.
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

/// One of options, the same every time and in every app, by key (crc32, as the phone's Skin.pick).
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
        look.drawn = skin.surfaces.given || skin.cards.given;
        let colour = |hex: &str| Color::from_skin(hex).unwrap();
        let number = |given: Option<f64>, or: f32| given.map_or(or, |v| v.max(0.0) as f32);
        let asset = |path: &Option<String>| artwork.asset(path.as_deref()?).map(<[u8]>::to_vec);

        for role in skin.fonts.keys() {
            if let Some(family) = artwork.font(role).and_then(|font| font.families.first()) {
                look.fonts.insert(role.clone(), family.clone());
            }
        }
        if let Some(header) = &skin.header {
            look.header_ink = header.ink;
            look.header_shadow = header.shadow;
        }
        look.gold = skin.gold;
        look.glass = skin.glass.as_ref().map(|glass| Glass {
            fill: glass.fill.unwrap_or_else(|| colour("#94091430")),
            edge: glass.edge.unwrap_or_else(|| colour("#24ffffff")),
            radius: number(glass.radius, 14.0),
            pane: number(glass.pane, 0.55).min(1.0),
        });
        for (key, given, paper, ink) in [
            ("postcard", &skin.postcard, "#f6eedb", "#2a1d14"),
            ("kraft", &skin.kraft, "#c4a074", "#3a2614"),
            ("evergreen", &skin.evergreen, "#1e4634", "#f6eedb"),
            ("greeting", &skin.greeting, "#8e1520", "#fbefd5"),
        ] {
            let given = given.as_ref();
            look.papers.insert(
                key.into(),
                Paper {
                    paper: given.and_then(|p| p.paper).unwrap_or_else(|| colour(paper)),
                    ink: given.and_then(|p| p.ink).unwrap_or_else(|| colour(ink)),
                    dim: given.and_then(|p| p.dim),
                    texture: given.and_then(|p| asset(&p.texture)),
                    radius: number(given.and_then(|p| p.radius), 4.0),
                },
            );
        }
        look.foil = skin.foil.as_ref().map(|foil| Foil {
            from: foil.from.unwrap_or_else(|| colour("#a3141c")),
            to: foil.to.unwrap_or_else(|| colour("#5e0b10")),
            ink: foil.ink.unwrap_or_else(|| colour("#f7dc8a")),
            rule: foil.rule.unwrap_or_else(|| colour("#e6bd5a")),
            radius: number(foil.radius, 6.0),
        });
        look.blob = skin.blob.as_ref().map(|blob| {
            let glass = ["#e0ffffff", "#bfe9f8ff"].map(colour);
            let fill = blob.fill.ends(glass);
            let ink = blob.ink.unwrap_or_else(|| colour("#0b2a57"));
            Blob {
                fill,
                tints: blob.tints.all().into_iter().take(8).collect(),
                inbox: if blob.inbox.is_list() { blob.inbox.ends(glass) } else { fill },
                inbox_ink: blob.inbox_ink.unwrap_or(ink),
                bar: blob.bar.ends(["#8cffffff", "#66d2f1ff"].map(colour)),
                rim: blob.rim.unwrap_or_else(|| colour("#f2ffffff")),
                gloss: blob.gloss.unwrap_or_else(|| colour("#bfffffff")),
                shadow: blob.shadow.unwrap_or_else(|| colour("#2e063d70")),
                radius: number(blob.radius, 20.0),
                ink,
                dim: blob.dim.unwrap_or_else(|| colour("#46658a")),
            }
        });
        look.orbs = skin.orbs.as_ref().map(|orbs| {
            let some = |list: Vec<Color>| Some(list).filter(|l| !l.is_empty());
            let colors = some(orbs.colors.all()).unwrap_or_else(|| ["#0a4fc0", "#2a9be8", "#9debff"].map(colour).into());
            Orbs {
                idle: some(orbs.idle.all()).unwrap_or_else(|| colors.clone()),
                colors,
                ink: orbs.ink.unwrap_or_else(|| colour("#0b2a57")),
                icon: orbs.icon.unwrap_or_else(|| colour("#ffffff")),
                shadow: orbs.shadow.unwrap_or_else(|| colour("#55003c8c")),
            }
        });
        if let Some(shelf) = &skin.shelf {
            let presents: Vec<_> =
                shelf.presents.iter().filter_map(|path| artwork.asset(path)).map(<[u8]>::to_vec).collect();
            if !presents.is_empty() {
                look.shelf = Some(Shelf {
                    wood: asset(&shelf.wood),
                    presents,
                    faces: shelf.faces.clone(),
                    snow: shelf.snow.unwrap_or_else(|| colour("#f2f6ff")),
                    tag: shelf.tag.unwrap_or_else(|| colour("#fbf5e6")),
                    tag_ink: shelf.tag_ink.unwrap_or_else(|| colour("#a3141c")),
                    twine: shelf.twine.unwrap_or_else(|| colour("#d8c08a")),
                });
            }
        }
        look.surfaces = skin.surfaces.looks.clone();
        look.cards = skin.cards.looks.clone();
        look.leaf = skin.cards.leaf.clone();
        look.classic_scrollbars = skin.scrollbars.as_deref() == Some("classic");
        look.gutterless = skin.gutters == Some(false);
        if let Some(sidebar) = &skin.sidebar {
            look.sidebar_full = sidebar.height.as_deref() == Some("full");
            look.search_row = sidebar.search.as_deref() == Some("row");
        }
        look.status = skin.status.clone().filter(|s| matches!(s.as_str(), "quiet" | "accent"));
        if let Some(avatars) = &skin.avatars {
            let colors = avatars.colors.all();
            if !colors.is_empty() {
                look.avatars = Some((colors, avatars.ink.unwrap_or_else(|| colour("#ffffff"))));
            }
        }
        if let Some(welcome) = &skin.welcome {
            look.greets = true;
            look.welcome = asset(&welcome.picture).map(|bytes| Picture { bytes, size: number(welcome.size, 40.0) });
        }
        if let Some(working) = &skin.working
            && let Some(picture) = asset(&working.picture)
        {
            let motion = working.motion.as_deref().unwrap_or("spin");
            look.working = Some(Working {
                picture,
                spins: motion.split_whitespace().any(|m| m == "spin"),
                pulses: motion.split_whitespace().any(|m| m == "pulse"),
                period: Some(number(working.period, 2.4)).filter(|p| *p > 0.0).unwrap_or(2.4),
            });
        }
        look.shapes = skin.shapes.iter().filter(|(_, r)| **r >= 0.0).map(|(k, r)| (k.clone(), *r as f32)).collect();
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
