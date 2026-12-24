//! The glow round a page's or terminal's edges while a Bot is at its tools there (emissionpointer.glow_frame and
//! multiplexterm.Glow): in the accent, fading in, held a while after the last request, fading out. Emission's page,
//! the Browser panel and Multiplex's terminals draw it from here.

use std::time::Duration;

use crate::rt::Instant;

/// The tokens it's drawn by (vignette.*): read by the frontend from schema/tokens.
#[derive(Clone, Copy, Debug)]
pub struct GlowTokens {
    pub fade_in: f64,
    pub fade_out: f64,
    pub hold: f64,
    /// How far in from the edges it reaches, in points.
    pub reach: f64,
    /// How strong it is at the edge itself, 0 to 1.
    pub strength: f64,
}

impl Default for GlowTokens {
    fn default() -> Self {
        static DESIGN: std::sync::OnceLock<GlowTokens> = std::sync::OnceLock::new();
        *DESIGN.get_or_init(|| {
            let doc: serde_json::Value = baude_wire::tokens::DOCUMENTS
                .iter()
                .find(|(name, _)| *name == "base.tokens.json")
                .and_then(|(_, text)| serde_json::from_str(text).ok())
                .expect("base design tokens");
            let value = |key: &str| {
                let token = &doc["vignette"][key]["$value"];
                token
                    .as_f64()
                    .or_else(|| token["value"].as_f64())
                    .expect("numeric vignette token")
            };
            Self {
                fade_in: value("fade-in"),
                fade_out: value("fade-out"),
                hold: value("hold"),
                reach: value("reach"),
                strength: value("strength"),
            }
        })
    }
}

#[derive(Clone, Debug)]
pub struct Glow {
    pub tokens: GlowTokens,
    pub level: f64,
    until: Option<Instant>,
    last: Option<Instant>,
}

impl Glow {
    pub fn new(tokens: GlowTokens) -> Self {
        Self {
            tokens,
            level: 0.0,
            until: None,
            last: None,
        }
    }

    /// Glowing for hold seconds more at least (each request holds it on again).
    pub fn on(&mut self) {
        self.on_for(self.tokens.hold);
    }

    pub fn on_for(&mut self, hold: f64) {
        let until = Instant::now() + Duration::from_secs_f64(hold);
        self.until = Some(self.until.map_or(until, |u| u.max(until)));
        self.last.get_or_insert_with(Instant::now);
    }

    pub fn glowing(&self) -> bool {
        self.until.is_some_and(|u| Instant::now() < u)
    }

    /// A frame on: its level moved toward on or off. False once it's off and settled (no more ticks needed).
    pub fn tick(&mut self) -> bool {
        let now = Instant::now();
        let dt = self
            .last
            .map_or(0.0, |l| now.duration_since(l).as_secs_f64());
        self.last = Some(now);
        let want = if self.glowing() { 1.0 } else { 0.0 };
        self.level = if want > self.level {
            (self.level + dt / self.tokens.fade_in).min(want)
        } else {
            (self.level - dt / self.tokens.fade_out).max(want)
        };
        if self.level == 0.0 && want == 0.0 {
            self.last = None;
            return false;
        }
        true
    }
}

/// The glow's strength d points in from an edge: strong at it, nothing by reach in.
pub fn glow_at(tokens: &GlowTokens, d: f64) -> f64 {
    if d < tokens.reach {
        tokens.strength * (1.0 - d / tokens.reach).powf(2.4)
    } else {
        0.0
    }
}

/// The glow for a page w × h pixels (scale pixels a point), RGBA premultiplied, row by row: each pixel as strong as
/// its two nearest edges make it together, so its corners are as soft as its sides.
pub fn glow_frame(
    tokens: &GlowTokens,
    w: usize,
    h: usize,
    rgb: (f64, f64, f64),
    scale: f64,
) -> Vec<u8> {
    let reach = ((tokens.reach * scale) as usize).min(w / 2).min(h / 2);
    let edge: Vec<f64> = (0..reach)
        .map(|i| glow_at(tokens, i as f64 / scale))
        .collect();
    let pixel = |a: f64| -> [u8; 4] {
        [
            (rgb.0 * 255.0 * a).round() as u8,
            (rgb.1 * 255.0 * a).round() as u8,
            (rgb.2 * 255.0 * a).round() as u8,
            (255.0 * a).round() as u8,
        ]
    };
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        let dy = y.min(h - 1 - y);
        let ey = if dy < reach { edge[dy] } else { 0.0 };
        for x in 0..w {
            let dx = x.min(w - 1 - x);
            let ex = if dx < reach { edge[dx] } else { 0.0 };
            let a = 1.0 - (1.0 - ex) * (1.0 - ey);
            if a > 0.0 {
                out[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&pixel(a));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strong_at_the_edge_nothing_in_the_middle() {
        let t = GlowTokens::default();
        let frame = glow_frame(&t, 200, 120, (1.0, 0.0, 0.0), 1.0);
        let at = |x: usize, y: usize| frame[(y * 200 + x) * 4 + 3];
        assert_eq!(at(0, 60), (t.strength * 255.0).round() as u8);
        assert_eq!(at(100, 60), 0);
        assert!(at(0, 0) > at(0, 60));
    }
}
