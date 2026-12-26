//! What a skin picks: which card a chat or an ask is drawn on and a Bot's look (by the same crc32 as every app's), how
//! the side panel's pages are switched, and colours moved until they read on a ground.

use crate::{Color, LEAF, Look, pick};

/// The card looks drawn; another's left as Baude's own.
pub const KINDS: [&str; 10] = [
    "note", "tag", "kraft", "ticket", "airmail", "evergreen", "greeting", "postcard", "letter", "blob",
];
/// A blob card's tints, at most.
const TINTS: usize = 8;
const BOT_PAPERS: [&str; 4] = ["greeting", "evergreen", "postcard", "kraft"];
const BOT_TRIMS: [&str; 3] = ["rule", "ribbon", "stamp"];
const BOT_ORNAMENTS: [&str; 4] = ["bauble", "holly", "star", "none"];

/// A Bot card's (paper, trim, ornament).
pub type BotLook = (&'static str, &'static str, &'static str);

/// Every Bot look (in an order kept as it is, so a Bot's pick is the same in every app).
fn bot_looks() -> Vec<BotLook> {
    let mut out = Vec::new();
    for orn in BOT_ORNAMENTS {
        for trim in BOT_TRIMS {
            for paper in BOT_PAPERS {
                out.push((paper, trim, orn));
            }
        }
    }
    out
}

impl Look {
    /// The skin's own looks are drawn on the app's surfaces (cards, glass, foil): it dresses something, and isn't
    /// plain.
    pub fn paper(&self) -> bool {
        self.drawn && self.dressed()
    }

    /// A Bot's card look under this skin, by its id; None where Bots aren't on paper (a blob's liquid glass).
    pub fn bot_look(&self, key: &str) -> Option<BotLook> {
        let bot = self.cards.get("bot").map_or("greeting", String::as_str);
        (KINDS.contains(&bot) && bot != "blob").then(|| *pick(key, &bot_looks()))
    }

    /// The cards an ask may be drawn on: the sidebar's postcard, then its leaf cards, those drawn here.
    fn ask_cards(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let group = self
            .cards
            .get("group")
            .cloned()
            .unwrap_or_else(|| "postcard".into());
        let leaf: Vec<String> = if self.leaf.is_empty() {
            LEAF.map(String::from).to_vec()
        } else {
            self.leaf.clone()
        };
        for kind in std::iter::once(group).chain(leaf) {
            if KINDS.contains(&kind.as_str()) && kind != "blob" && !out.contains(&kind) {
                out.push(kind);
            }
        }
        if out.is_empty() {
            out.push("postcard".into());
        }
        out
    }

    /// (kind, tint): the card an ask is drawn on, picked by key (its Bot's chat's id, else its own: as the phone's
    /// Skin.askCard); under a blob Inbox, a blob and its tint. None without a paper skin.
    pub fn ask_card_for(&self, key: &str) -> Option<(String, Option<usize>)> {
        if !self.paper() {
            return None;
        }
        if self.surface("inbox") == Some("blob")
            && let Some(blob) = &self.blob
        {
            let n = blob.tints.len().min(TINTS);
            let tint = (n > 0).then(|| *pick(key, &(0..n).collect::<Vec<_>>()));
            return Some(("blob".into(), tint));
        }
        Some((pick(key, &self.ask_cards()).clone(), None))
    }

    /// The side panel's switcher: "shelf" (presents), "orbs", or None (Baude's own).
    pub fn switcher(&self) -> Option<&'static str> {
        if !self.drawn {
            return None;
        }
        if self.surface("bottomBar") == Some("orbs") && self.orbs.is_some() {
            Some("orbs")
        } else if self.shelf.is_some() {
            Some("shelf")
        } else {
            None
        }
    }
}

pub(crate) fn rgb_f(c: Color) -> [f64; 3] {
    [0, 1, 2].map(|i| f64::from(c.0[i]) / 255.0)
}

pub(crate) fn luminance(rgb: [f64; 3]) -> f64 {
    let lin = rgb.map(|c| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2]
}

/// How light a colour is, 0 to 1 (WCAG's relative luminance; its alpha left out).
pub fn luminance_of(c: Color) -> f64 {
    luminance(rgb_f(c))
}

/// fg as it reads on bg: itself if it's 4.5:1 against it, else moved toward ink only as far as that takes
/// (a gold link on a cream postcard was all but invisible).
pub fn readable_color(fg: Color, bg: Color, ink: Color) -> Color {
    readable_at(4.5, fg, bg, ink)
}

/// readable_color, to another contrast than 4.5:1 (`least`:1).
pub fn readable_at(least: f64, fg: Color, bg: Color, ink: Color) -> Color {
    let (f, b, k) = (rgb_f(fg), rgb_f(bg), rgb_f(ink));
    let lb = luminance(b);
    for step in 0..=10 {
        let t = f64::from(step) / 10.0;
        let c = [0, 1, 2].map(|i| f[i] + (k[i] - f[i]) * t);
        let lc = luminance(c);
        if (lc.max(lb) + 0.05) / (lc.min(lb) + 0.05) >= least {
            let [r, g, b] = c.map(|x| (x * 255.0).round() as u8);
            return Color([r, g, b, 255]);
        }
    }
    ink
}
