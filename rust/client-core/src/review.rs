//! The review bar under a page an agent changed (reviewbar.DocsBar): the grey footer that counts its changes, steps
//! through them (↑ ↓), and accepts or rejects the one highlighted, or every one on the page when Accept or Reject is
//! held till its fill completes. One for a Bot's Memory and docs now, Record's and Meta's pages later.

use crate::copy::say;

/// How long Accept or Reject is held to decide every change on the page (diff.hold-ms).
pub const HOLD_MS: u64 = 900;

/// A page's structural change (a page added, removed or moved): decided whole, one change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whole {
    Added,
    Removed,
    Moved,
}

impl Whole {
    pub fn of(change: Option<&str>) -> Option<Self> {
        match change? {
            "added" => Some(Whole::Added),
            "removed" => Some(Whole::Removed),
            "moved" => Some(Whole::Moved),
            _ => None,
        }
    }
}

/// What the bar shows: how many changes, which is highlighted, and what it says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bar {
    pub n: usize,
    pub index: usize,
    /// What it says in place of "Change i of n" (a page added, removed, moved).
    pub status: Option<String>,
    pub enabled: bool,
    /// Accept (true) or Reject held, and how far its fill is (0 to 1).
    pub holding: Option<(bool, f32)>,
}

impl Bar {
    /// The bar for a page with n changes (or a structural one: whole, from the path it moved from), the one at
    /// index highlighted (kept in range).
    pub fn new(
        n: usize,
        index: usize,
        whole: Option<(Whole, Option<&str>)>,
        enabled: bool,
    ) -> Self {
        let n = if whole.is_some() { 1 } else { n };
        let status = whole.map(|(kind, from)| match (kind, from) {
            (Whole::Moved, Some(from)) => {
                say("bot_memory.doc_moved_from", &[("path", from.into())])
            }
            (Whole::Added, _) => say("bot_memory.doc_added", &[]),
            (Whole::Removed, _) => say("bot_memory.doc_removed", &[]),
            (Whole::Moved, None) => say("bot_memory.doc_moved", &[]),
        });
        Self {
            n,
            index: index.min(n.saturating_sub(1)),
            status,
            enabled,
            holding: None,
        }
    }

    /// Shown only while there's something to decide.
    pub fn shown(&self) -> bool {
        self.n > 0
    }

    /// What it says: "Accept all n…" while a button's held, else its status or "Change i of n".
    pub fn text(&self) -> String {
        if let Some((accept, at)) = self.holding
            && at > 0.
        {
            let key = if accept {
                "bot_memory.accept_holding"
            } else {
                "bot_memory.reject_holding"
            };
            return say(key, &[("n", self.n.into())]);
        }
        self.status.clone().unwrap_or_else(|| {
            say(
                "bot_memory.changes_position",
                &[("n", self.n.into()), ("index", (self.index + 1).into())],
            )
        })
    }

    /// ↑ and ↓ are on only with more than one change.
    pub fn can_step(&self) -> bool {
        self.n > 1
    }

    /// The next (1) or previous (-1) change highlighted, round from the last to the first.
    pub fn step(&mut self, delta: i32) {
        if self.n > 1 {
            self.index = (self.index as i64 + delta as i64).rem_euclid(self.n as i64) as usize;
        }
    }
}

/// A press on Accept or Reject: a tap decides the change highlighted; held for HOLD_MS, every one on the page.
#[derive(Clone, Copy, Debug, Default)]
pub struct Hold {
    started: Option<std::time::Instant>,
    /// Held still at this far (the scenes' hold:accept:0.5: its fill shown partway).
    frozen: Option<f32>,
}

impl Hold {
    pub fn press(&mut self) {
        self.started = Some(std::time::Instant::now());
    }

    /// A hold stopped partway (at: 0 to 1), its fill shown and nothing decided.
    pub fn frozen(at: f32) -> Self {
        Self {
            started: None,
            frozen: Some(at.clamp(0., 0.99)),
        }
    }

    /// How far the fill is (0 to 1), or None if it isn't pressed.
    pub fn fill(&self) -> Option<f32> {
        if self.frozen.is_some() {
            return self.frozen;
        }
        self.started
            .map(|at| (at.elapsed().as_millis() as f32 / HOLD_MS as f32).min(1.))
    }

    /// Let go (or the pointer left): whether it was a tap (pressed, not held through).
    pub fn release(&mut self) -> bool {
        let was = self.fill().is_some_and(|f| f < 1.);
        self.started = None;
        self.frozen = None;
        was
    }

    pub fn cancel(&mut self) {
        self.started = None;
        self.frozen = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_round() {
        let mut bar = Bar::new(3, 5, None, true);
        assert_eq!(bar.index, 2);
        bar.step(1);
        assert_eq!(bar.index, 0);
        bar.step(-1);
        assert_eq!(bar.index, 2);
        let whole = Bar::new(4, 0, Some((Whole::Added, None)), true);
        assert_eq!(whole.n, 1);
        assert!(!whole.can_step());
    }
}

#[derive(serde::Deserialize)]
struct DiffTokensDoc {
    #[serde(default)]
    diff: std::collections::BTreeMap<String, DiffEntry>,
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum DiffEntry {
    Number {
        #[serde(rename = "$value")]
        value: serde_json::Number,
    },
    Color {
        #[serde(rename = "$value")]
        value: DiffColor,
    },
    Other(serde::de::IgnoredAny),
}

#[derive(serde::Deserialize)]
struct DiffColor {
    hex: String,
}

/// One diff palette for every page an agent changes (Memory, Record, Meta: P729): a diff colour's RGB from
/// schema/tokens (diff.added, diff.removed, diff.moved, diff.edited; the light set's, as Record draws a change on its
/// page in light and dark alike), and a number token (diff.added-text-alpha, diff.mark-alpha, diff.hold-ms).
pub fn diff_color(kind: &str) -> [u8; 3] {
    let docs = tokens();
    let hex = ["light.tokens.json", "base.tokens.json"]
        .iter()
        .find_map(|doc| match docs.get(*doc)?.diff.get(kind)? {
            DiffEntry::Color { value } => Some(value.hex.as_str()),
            _ => None,
        });
    hex.and_then(|h| {
        let h = h.trim_start_matches('#');
        let n = u32::from_str_radix(h.get(..6)?, 16).ok()?;
        Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
    })
    .unwrap_or([128, 128, 128])
}

pub fn diff_number(name: &str) -> Option<f64> {
    let docs = tokens();
    ["light.tokens.json", "base.tokens.json"]
        .iter()
        .find_map(|doc| match docs.get(*doc)?.diff.get(name)? {
            DiffEntry::Number { value } => value.as_f64(),
            _ => None,
        })
}

fn tokens() -> &'static std::collections::BTreeMap<&'static str, DiffTokensDoc> {
    static DOCS: std::sync::OnceLock<std::collections::BTreeMap<&'static str, DiffTokensDoc>> =
        std::sync::OnceLock::new();
    DOCS.get_or_init(|| {
        baude_tokens::DOCUMENTS
            .iter()
            .filter_map(|(name, text)| Some((*name, serde_json::from_str(text).ok()?)))
            .collect()
    })
}

#[cfg(test)]
mod palette_tests {
    #[test]
    fn diff_colours_found() {
        assert_ne!(super::diff_color("removed"), [128, 128, 128]);
        assert_eq!(super::diff_number("added-text-alpha"), Some(0.22));
    }
}
