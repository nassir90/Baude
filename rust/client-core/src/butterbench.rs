//! ButterBench's inputs (rust/parity/butterbench): how a probe scrolls the chat, as where the input's got to at each
//! moment (px, up negative). The probe steps the chat by that each frame; the judge compares what's on screen with it.
//! Every head plays the same profiles, by the same names, from here (frontend-gtk's butterbench.rs, shared).

/// A ButterBench input.
#[derive(Clone, Debug, PartialEq)]
pub enum Profile {
    /// Up at px_per_s for secs, then down as long.
    Steady { px_per_s: f64, secs: f64 },
    /// Speed swinging smoothly between ±px_per_s through nought, a whole swing each period, for secs.
    Varying { px_per_s: f64, period: f64, secs: f64 },
    /// Flicks: each starts at px_per_s and dies away as kinetic scrolling does (time constant tau), every gap seconds,
    /// `count` up then `count` down.
    Fling { px_per_s: f64, tau: f64, gap: f64, count: u32 },
    /// A mouse wheel's notches: px a notch, every gap seconds, for secs up then secs down.
    Wheel { px: f64, gap: f64, secs: f64 },
}

impl Profile {
    /// steady:V:S, slow, fast, varying, fling, wheel; from a scene, butterbench:PROFILE, or scrollprobe:V:S (steady's).
    pub fn from_scene(scene: &str) -> Option<Self> {
        match scene.strip_prefix("butterbench:") {
            Some(spec) => Self::parse(spec),
            None => Self::parse(&format!("steady:{}", scene.strip_prefix("scrollprobe:")?)),
        }
    }

    /// steady:V:S, slow, fast, varying, fling, wheel.
    pub fn parse(spec: &str) -> Option<Self> {
        let mut it = spec.split(':');
        let name = it.next()?;
        let mut num = |or: f64| it.next().and_then(|v| v.parse::<f64>().ok()).unwrap_or(or);
        Some(match name {
            "steady" => Self::Steady { px_per_s: num(1500.0), secs: num(4.0) },
            "slow" => Self::Steady { px_per_s: 300.0, secs: 3.0 },
            "fast" => Self::Steady { px_per_s: 4000.0, secs: 2.0 },
            "varying" => Self::Varying { px_per_s: num(2500.0), period: num(3.0), secs: num(9.0) },
            "fling" => Self::Fling { px_per_s: num(5000.0), tau: num(0.325), gap: num(1.4), count: num(3.0) as u32 },
            "wheel" => Self::Wheel { px: num(80.0), gap: num(0.1), secs: num(3.0) },
            _ => return None,
        })
    }

    pub fn name(&self) -> String {
        format!("{self:?}")
    }

    /// How long it runs, s.
    pub fn seconds(&self) -> f64 {
        match *self {
            Self::Steady { secs, .. } | Self::Wheel { secs, .. } => 2.0 * secs,
            Self::Varying { secs, .. } => secs,
            Self::Fling { gap, count, .. } => 2.0 * f64::from(count) * gap,
        }
    }

    /// Where the input's got to at t seconds, px (up negative).
    pub fn position(&self, t: f64) -> f64 {
        let t = t.clamp(0.0, self.seconds());
        match *self {
            Self::Steady { px_per_s, secs } => -px_per_s * t.min(secs) + px_per_s * (t - secs).max(0.0),
            // (v = -V sin(2πt/P): x = V P/2π (cos(2πt/P) - 1))
            Self::Varying { px_per_s, period, .. } => {
                let w = std::f64::consts::TAU / period;
                px_per_s / w * ((w * t).cos() - 1.0)
            }
            Self::Fling { px_per_s, tau, gap, count } => {
                // (each flick's distance: V tau (1 - e^(-s/tau)), s its time since it began)
                let (mut x, n) = (0.0, (t / gap).floor() as u32);
                for k in 0..=n.min(2 * count - 1) {
                    let since = (t - f64::from(k) * gap).min(gap);
                    if since < 0.0 {
                        break;
                    }
                    let dir = if k < count { -1.0 } else { 1.0 };
                    x += dir * px_per_s * tau * (1.0 - (-since / tau).exp());
                }
                x
            }
            Self::Wheel { px, gap, secs } => {
                let notches = |s: f64| (s / gap).floor() * px;
                -notches(t.min(secs)) + notches((t - secs).max(0.0))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_go_and_come_back() {
        for spec in ["steady:1000:2", "varying:2000:2:4", "fling", "wheel"] {
            let p = Profile::parse(spec).unwrap();
            let end = p.position(p.seconds());
            assert!(end.abs() < 40.0, "{spec} ends at {end}");
            assert!(p.position(p.seconds() / 4.0) < -100.0, "{spec} goes up first");
        }
        assert_eq!(Profile::parse("steady:1000:2").unwrap().position(1.0), -1000.0);
    }
}
