//! The Bot's pointer over its page: what its tools do with the mouse, played in turn
//! (a glide there, a click's press and rings, a drag pressed along its path, a scroll's chevrons), and the glow round
//! the page's edges while the Bot's at Emission's tools. Sizes and times from schema/tokens' pointer group. Both
//! frontends draw what look() says; the shapes (arrow_at, hint_at, chevrons) and the glow's pixels (glow_frame) are
//! worked out here.

use std::{collections::BTreeMap, sync::OnceLock};

use baude_wire::types::{PointerEvent, PointerEventKind};
use serde::Deserialize;

use crate::rt::Instant;

/// schema/tokens' pointer group, read once.
pub struct Tokens {
    pub glide: (f64, f64),
    pub press: f64,
    pub ring: f64,
    pub hint: f64,
    pub idle: f64,
    pub fade: f64,
    pub appear: f64,
    pub glow_in: f64,
    pub glow_out: f64,
    pub glow_hold: f64,
    pub behind: usize,
    pub glow_reach: f64,
    pub glow_strength: f64,
    pub arrow: Vec<(f64, f64)>,
    pub arrow_shadow: (f64, f64),
    pub arrow_edge: f64,
    pub ring_edge: f64,
    pub hint_edge: f64,
    pub hint_halo: f64,
}

#[derive(Default, Deserialize)]
struct TokensDoc {
    #[serde(default)]
    pointer: PointerGroup,
}

#[derive(Default, Deserialize)]
struct PointerGroup {
    #[serde(rename = "glide-shortest")]
    glide_shortest: Option<TokenNum>,
    #[serde(rename = "glide-longest")]
    glide_longest: Option<TokenNum>,
    press: Option<TokenNum>,
    ring: Option<TokenNum>,
    hint: Option<TokenNum>,
    idle: Option<TokenNum>,
    fade: Option<TokenNum>,
    appear: Option<TokenNum>,
    behind: Option<TokenNum>,
    #[serde(default)]
    arrow: BTreeMap<String, TokenPoint>,
    #[serde(rename = "arrow-shadow")]
    arrow_shadow: Option<TokenPoint>,
    #[serde(rename = "arrow-edge")]
    arrow_edge: Option<TokenNum>,
    #[serde(rename = "ring-edge")]
    ring_edge: Option<TokenNum>,
    #[serde(rename = "hint-edge")]
    hint_edge: Option<TokenNum>,
    #[serde(rename = "hint-halo")]
    hint_halo: Option<TokenNum>,
}

#[derive(Deserialize)]
struct TokenNum {
    #[serde(rename = "$value")]
    value: TokenValue,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum TokenValue {
    Number(serde_json::Number), // (not f64s: untagged, those lose a number with a fraction)
    Unit { value: serde_json::Number },
}

impl TokenNum {
    fn as_f64(&self) -> f64 {
        match &self.value {
            TokenValue::Number(v) | TokenValue::Unit { value: v } => v.as_f64().unwrap_or_default(),
        }
    }
}

#[derive(Default, Deserialize)]
struct TokenPoint {
    x: Option<TokenNum>,
    y: Option<TokenNum>,
}

impl TokenPoint {
    fn as_pair(&self, fallback: (f64, f64)) -> (f64, f64) {
        (
            self.x.as_ref().map_or(fallback.0, TokenNum::as_f64),
            self.y.as_ref().map_or(fallback.1, TokenNum::as_f64),
        )
    }
}

pub fn tokens() -> &'static Tokens {
    static TOKENS: OnceLock<Tokens> = OnceLock::new();
    TOKENS.get_or_init(|| {
        let doc: TokensDoc = baude_wire::tokens::DOCUMENTS
            .iter()
            .find(|(name, _)| *name == "base.tokens.json")
            .and_then(|(_, text)| serde_json::from_str(text).ok())
            .unwrap_or_default();
        let group = &doc.pointer;
        let n = |slot: &Option<TokenNum>, fallback: f64| {
            slot.as_ref().map_or(fallback, TokenNum::as_f64)
        };
        let mut arrow: Vec<(u32, (f64, f64))> = group
            .arrow
            .iter()
            .filter_map(|(k, v)| Some((k.parse().ok()?, v.as_pair((0., 0.)))))
            .collect();
        arrow.sort_by_key(|(k, _)| *k);
        let mut arrow: Vec<(f64, f64)> = arrow.into_iter().map(|(_, p)| p).collect();
        if arrow.len() < 3 {
            arrow = vec![
                (0., 0.),
                (0., 21.),
                (5.5, 16.1),
                (9.1, 24.),
                (12.5, 22.6),
                (9., 14.9),
                (16.1, 14.9),
            ];
        }
        let edge=crate::glow::GlowTokens::default();
        Tokens {
            glide: (
                n(&group.glide_shortest, 0.16),
                n(&group.glide_longest, 0.65),
            ),
            press: n(&group.press, 0.14),
            ring: n(&group.ring, 0.5),
            hint: n(&group.hint, 0.6),
            idle: n(&group.idle, 6.),
            fade: n(&group.fade, 0.35),
            appear: n(&group.appear, 0.15),
            glow_in: edge.fade_in,
            glow_out: edge.fade_out,
            glow_hold: edge.hold,
            behind: n(&group.behind, 6.) as usize,
            glow_reach: edge.reach,
            glow_strength: edge.strength,
            arrow,
            arrow_shadow: group
                .arrow_shadow
                .as_ref()
                .map_or((0.6, 1.6), |p| p.as_pair((0.6, 1.6))),
            arrow_edge: n(&group.arrow_edge, 1.6),
            ring_edge: n(&group.ring_edge, 2.5),
            hint_edge: n(&group.hint_edge, 2.8),
            hint_halo: n(&group.hint_halo, 5.),
        }
    })
}

/// Steps kept waiting while nothing draws them (play's): a drag is some 45.
const MOST: usize = 256;

#[derive(Clone, Debug)]
enum Step {
    Glide((f64, f64), f64),
    Press(bool),
    Tap,
    Hint(f64, f64),
}

#[derive(Clone, Debug)]
enum Current {
    Glide {
        from: (f64, f64),
        to: (f64, f64),
        dur: f64,
    },
    Tap,
}

#[derive(Clone, Debug)]
struct Mark {
    ring: bool,
    x: f64,
    y: f64,
    t0: f64,
    way: (f64, f64),
}

/// What's drawn at a moment (BotPointer.look): the pointer's tip (None: nowhere yet), its alpha and scale, the rings
/// (x, y, radius, alpha), the chevrons (x, y, dx, dy, how far on, alpha), and the glow's strength.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    pub at: Option<(f64, f64)>,
    pub alpha: f64,
    pub scale: f64,
    pub rings: Vec<(f64, f64, f64, f64)>,
    pub hints: Vec<(f64, f64, f64, f64, f64, f64)>,
    pub glow: f64,
}

/// The Bot's pointer as it's drawn over its page: what its tools do with the mouse, played in turn. Times are seconds
/// since it was made (now()), or what a test gives look_at.
pub struct BotPointer {
    born: Instant,
    at: Option<(f64, f64)>,
    steps: Vec<Step>,
    step: Option<Current>,
    step_t: f64,
    pressed: bool,
    marks: Vec<Mark>,
    seen: f64,
    alpha: f64,
    glow: f64,
    acting: bool,
    looked: Option<f64>,
    moved: f64,
    /// The system set to reduce motion: it's at its next place at once, with no glide there; the rings of a press and
    /// a scroll's marks stay, which say what was done.
    pub still: bool,
}

impl Default for BotPointer {
    fn default() -> Self {
        Self {
            born: Instant::now(),
            at: None,
            steps: Vec::new(),
            step: None,
            step_t: 0.,
            pressed: false,
            marks: Vec::new(),
            seen: -1e9,
            alpha: 0.,
            glow: 0.,
            acting: false,
            looked: None,
            moved: -1e9,
            still: false,
        }
    }
}

fn dist(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

impl BotPointer {
    pub fn now(&self) -> f64 {
        self.born.elapsed().as_secs_f64()
    }

    /// ev (a wire PointerEvent) played here, after what's waiting.
    pub fn play(&mut self, ev: &PointerEvent) {
        let now = self.now();
        self.play_at(ev, now);
    }

    pub fn play_at(&mut self, ev: &PointerEvent, now: f64) {
        let x = ev.x.as_ref().and_then(|n| n.as_f64()).unwrap_or(0.);
        let y = ev.y.as_ref().and_then(|n| n.as_f64()).unwrap_or(0.);
        let path: Vec<(f64, f64)> = ev
            .path
            .as_deref()
            .map(|p| {
                p.iter()
                    .filter_map(|q| Some((q.first()?.as_f64()?, q.get(1)?.as_f64()?)))
                    .collect()
            })
            .unwrap_or_default();
        if ev.kind == Some(PointerEventKind::Drag) && path.len() >= 2 {
            self.steps.push(Step::Glide(path[0], 1.0));
            self.steps.push(Step::Press(true));
            let whole: f64 = path.windows(2).map(|w| dist(w[0], w[1])).sum::<f64>();
            let whole = if whole > 0. { whole } else { 1. };
            let total = (whole / 900.).clamp(0.35, 1.2);
            for w in path.windows(2) {
                self.steps
                    .push(Step::Glide(w[1], total * dist(w[0], w[1]) / whole));
            }
            self.steps.push(Step::Press(false));
        } else {
            self.steps.push(Step::Glide((x, y), 1.0));
            if ev.kind == Some(PointerEventKind::Click) {
                let count = ev
                    .count
                    .as_ref()
                    .and_then(|n| n.as_i64())
                    .unwrap_or(1)
                    .clamp(1, 3);
                for _ in 0..count {
                    self.steps.push(Step::Tap);
                }
            } else if ev.kind == Some(PointerEventKind::Scroll) {
                self.steps.push(Step::Hint(
                    ev.dx.as_ref().and_then(|n| n.as_f64()).unwrap_or(0.),
                    ev.dy.as_ref().and_then(|n| n.as_f64()).unwrap_or(0.),
                ));
            }
        }
        // (not drawn lately: the oldest skipped, the pointer where they'd have left it)
        if self.steps.len() > MOST && self.looked.is_none_or(|t| now - t > 1.0) {
            let skipped: Vec<Step> = self.steps.drain(..self.steps.len() - MOST).collect();
            for step in skipped {
                match step {
                    Step::Glide(to, _) => self.at = Some(to),
                    Step::Press(on) => self.pressed = on,
                    _ => {}
                }
            }
            self.step = None;
        }
        self.seen = now;
        self.moved = now;
    }

    pub fn set_acting(&mut self, on: bool) {
        self.acting = on;
    }

    pub fn acting(&self) -> bool {
        self.acting
    }

    fn moving(&self) -> bool {
        !self.steps.is_empty() || self.step.is_some() || !self.marks.is_empty()
    }

    fn glowing(&self, now: f64) -> bool {
        self.acting || self.moving() || now - self.moved < tokens().glow_hold
    }

    fn shown(&self, now: f64) -> bool {
        (self.at.is_some() || !self.steps.is_empty())
            && (self.acting
                || !self.steps.is_empty()
                || self.step.is_some()
                || now - self.seen < tokens().idle)
    }

    /// Whether anything's moving or about to: else what's drawn stays as it is (no frames needed).
    pub fn busy(&self) -> bool {
        let now = self.now();
        self.moving()
            || (self.alpha != 0. && self.alpha != 1.)
            || (self.glow != 0. && self.glow != 1.)
            || (self.glow > 0.) != self.glowing(now)
            || (self.alpha > 0.) != self.shown(now)
            || now - self.moved < tokens().glow_hold
    }

    pub fn look(&mut self) -> Look {
        let now = self.now();
        self.look_at(now)
    }

    pub fn look_at(&mut self, now: f64) -> Look {
        let t = tokens();
        let dt = self.looked.map_or(0., |l| (now - l).clamp(0., 0.1));
        self.looked = Some(now);
        self.advance(now);
        let want = if self.shown(now) { 1. } else { 0. };
        self.alpha = if want > self.alpha {
            (self.alpha + dt / t.appear).min(want)
        } else {
            (self.alpha - dt / t.fade).max(want)
        };
        if self.moving() {
            self.moved = now;
        }
        let g = if self.glowing(now) { 1. } else { 0. };
        self.glow = if g > self.glow {
            (self.glow + dt / t.glow_in).min(g)
        } else {
            (self.glow - dt / t.glow_out).max(g)
        };
        let mut at = self.at;
        let mut scale = if self.pressed { 0.82 } else { 1.0 };
        match &self.step {
            Some(Current::Glide { from, to, dur }) if self.at.is_some() => {
                let k = if *dur > 0. {
                    ((now - self.step_t) / dur).min(1.)
                } else {
                    1.
                };
                let e = if k < 0.5 {
                    4. * k.powi(3)
                } else {
                    1. - (-2. * k + 2.).powi(3) / 2.
                };
                at = Some((from.0 + (to.0 - from.0) * e, from.1 + (to.1 - from.1) * e));
            }
            Some(Current::Tap) if !self.still => {
                let k = (now - self.step_t) / t.press;
                scale = 1.0 - 0.18 * (std::f64::consts::PI * k.min(1.)).sin();
            }
            _ => {}
        }
        let (mut rings, mut hints) = (Vec::new(), Vec::new());
        for m in &self.marks {
            if m.ring {
                let k = (now - m.t0) / t.ring;
                rings.push((m.x, m.y, 5. + 22. * (1. - (1. - k).powi(2)), 0.9 * (1. - k)));
            } else {
                let k = (now - m.t0) / t.hint;
                hints.push((m.x, m.y, m.way.0, m.way.1, k, 1. - k * k));
            }
        }
        self.marks
            .retain(|m| now - m.t0 < if m.ring { t.ring } else { t.hint });
        Look {
            at,
            alpha: self.alpha,
            scale,
            rings,
            hints,
            glow: self.glow,
        }
    }

    fn advance(&mut self, now: f64) {
        let t = tokens();
        loop {
            if let Some(step) = &self.step {
                let dur = match step {
                    Current::Glide { dur, .. } => *dur,
                    Current::Tap => t.press,
                };
                if now - self.step_t < dur {
                    return;
                }
                if let Current::Glide { to, .. } = step {
                    self.at = Some(*to);
                }
                self.step = None;
            }
            if self.steps.is_empty() {
                return;
            }
            let step = self.steps.remove(0);
            let quick = if self.steps.len() > t.behind {
                0.35
            } else {
                1.0
            };
            match step {
                Step::Glide(to, share) => {
                    let Some(from) = self.at else {
                        self.at = Some(to);
                        continue;
                    };
                    let d = dist(from, to);
                    let (lo, hi) = t.glide;
                    let dur = if self.still {
                        0.
                    } else if share == 1.0 {
                        (lo + d / 1500.).min(hi)
                    } else {
                        share.max(0.03)
                    } * quick;
                    self.step = Some(Current::Glide { from, to, dur });
                }
                Step::Press(on) => {
                    self.pressed = on;
                    continue;
                }
                Step::Tap => {
                    self.step = Some(Current::Tap);
                    if let Some((x, y)) = self.at {
                        self.marks.push(Mark {
                            ring: true,
                            x,
                            y,
                            t0: now,
                            way: (0., 0.),
                        });
                    }
                }
                Step::Hint(dx, dy) => {
                    if (dx != 0. || dy != 0.)
                        && let Some((x, y)) = self.at
                    {
                        self.marks.push(Mark {
                            ring: false,
                            x,
                            y,
                            t0: now,
                            way: (dx, dy),
                        });
                    }
                    continue;
                }
            }
            self.step_t = now;
        }
    }
}

/// The pointer's outline, its tip at (x, y).
pub fn arrow_at(x: f64, y: f64, scale: f64) -> Vec<(f64, f64)> {
    tokens()
        .arrow
        .iter()
        .map(|(px, py)| (x + px * scale, y + py * scale))
        .collect()
}

/// A scroll's chevrons for the tip at (x, y), the wheel turned (dx, dy), k of the way through: their way (a unit
/// vector) and their middle.
pub fn hint_at(x: f64, y: f64, dx: f64, dy: f64, k: f64) -> ((f64, f64), (f64, f64)) {
    let n = dx.hypot(dy);
    let n = if n > 0. { n } else { 1. };
    let (ux, uy) = (dx / n, dy / n);
    let d = 30. + 12. * k;
    ((ux, uy), (x + 9. + ux * d, y + 13. + uy * d))
}

/// Two chevrons at (cx, cy) pointing along (ux, uy): each a line of three points.
pub fn chevrons(cx: f64, cy: f64, ux: f64, uy: f64) -> Vec<[(f64, f64); 3]> {
    let (px, py) = (-uy, ux);
    [-4.5, 3.5]
        .into_iter()
        .map(|back| {
            let (bx, by) = (cx + ux * back, cy + uy * back);
            [
                (bx - ux * 4. + px * 7., by - uy * 4. + py * 7.),
                (bx + ux * 3., by + uy * 3.),
                (bx - ux * 4. - px * 7., by - uy * 4. - py * 7.),
            ]
        })
        .collect()
}

/// The glow's strength d in from an edge: strong at it, nothing by its reach.
pub fn glow_at(d: f64) -> f64 {
    let t = tokens();
    if d < t.glow_reach {
        t.glow_strength * (1. - d / t.glow_reach).powf(2.4)
    } else {
        0.
    }
}

/// The glow for a page w by h pixels, scale pixels a point, in rgb (0 to 1 each): RGBA bytes, premultiplied (each
/// pixel as strong as its two nearest edges make it together, so its corners are as soft as its sides).
pub fn glow_frame(w: usize, h: usize, rgb: (f64, f64, f64), scale: f64) -> Vec<u8> {
    let mut out = vec![0u8; w * h * 4];
    if w == 0 || h == 0 {
        return out;
    }
    let reach = ((tokens().glow_reach * scale) as usize).min(w / 2);
    let edge: Vec<f64> = (0..reach).map(|i| glow_at(i as f64 / scale)).collect();
    let pixel = |a: f64| {
        [
            (rgb.0 * 255. * a).round() as u8,
            (rgb.1 * 255. * a).round() as u8,
            (rgb.2 * 255. * a).round() as u8,
            (255. * a).round() as u8,
        ]
    };
    for y in 0..h {
        let ey = glow_at(y.min(h - 1 - y) as f64 / scale);
        let row = &mut out[y * w * 4..(y + 1) * w * 4];
        for x in 0..w {
            let d = x.min(w - 1 - x);
            let a = if d < reach {
                1. - (1. - edge[d]) * (1. - ey)
            } else {
                ey
            };
            row[x * 4..x * 4 + 4].copy_from_slice(&pixel(a));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(s: &str) -> PointerEvent {
        serde_json::from_str(s).unwrap()
    }

    #[test]
    fn plays_a_click_and_fades() {
        let mut p = BotPointer::default();
        p.play_at(
            &ev(r#"{"seq": 1, "kind": "click", "x": 10, "y": 20, "count": 2}"#),
            0.,
        );
        let first = p.look_at(0.);
        assert_eq!(first.at, Some((10., 20.)));
        let later = p.look_at(0.2);
        assert!(!later.rings.is_empty());
        for i in 1..200 {
            p.look_at(0.2 + i as f64 * 0.1);
        }
        let gone = p.look_at(30.);
        assert_eq!(gone.alpha, 0.);
        assert_eq!(gone.glow, 0.);
    }

    #[test]
    fn kept_still_it_jumps_to_its_next_place_and_a_press_is_still_shown() {
        let click = |x| ev(&format!(r#"{{"seq":1,"kind":"click","x":{x},"y":10,"count":1}}"#));
        for (still, halfway) in [(false, true), (true, false)] {
            let mut p = BotPointer { still, ..Default::default() };
            p.play_at(&click(0), 0.);
            for n in 0..200 {
                p.look_at(f64::from(n) * 0.01);
            }
            p.play_at(&click(500), 2.);
            let look = p.look_at(2.);
            let look = if still { look } else { p.look_at(2.1) };
            let x = look.at.unwrap().0;
            assert_eq!(x > 0. && x < 500., halfway, "still: {still}, at {x}");
            assert_eq!(look.rings.len(), usize::from(still), "the press shown where it's pressed");
            assert!(!still || p.look_at(2.05).scale == 1., "its own size kept through a press");
        }
    }

    #[test]
    fn a_drag_glides_along_its_path() {
        let mut p = BotPointer::default();
        p.play_at(&ev(r#"{"seq": 1, "kind": "hover", "x": 0, "y": 0}"#), 0.);
        p.play_at(
            &ev(r#"{"seq": 2, "kind": "drag", "x": 0, "y": 0, "path": [[0, 0], [100, 0], [100, 100]]}"#),
            0.,
        );
        let mut t = 0.;
        while t < 5. {
            p.look_at(t);
            t += 0.05;
        }
        assert_eq!(p.look_at(t).at, Some((100., 100.)));
    }

    #[test]
    fn glow_is_strongest_at_edges() {
        let px = glow_frame(200, 100, (1., 0.5, 0.), 1.);
        let alpha = |x: usize, y: usize| px[(y * 200 + x) * 4 + 3];
        assert!(alpha(0, 50) > alpha(20, 50));
        assert_eq!(alpha(100, 50), 0);
        assert!(alpha(0, 0) >= alpha(0, 50));
    }

    #[test]
    fn tokens_read() {
        assert!(tokens().arrow.len() >= 3);
        assert!(tokens().glow_reach > 0.);
    }
}
