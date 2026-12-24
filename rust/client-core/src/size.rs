//! Sizes as the apps say them: baude_units' scale, its units in schema/copy's words. The one way every page, dialog
//! and list writes a number of bytes.

pub use baude_units::{Bytes, iec};

use crate::copy::say;

/// A size said, – where it isn't known.
pub fn said(n: Option<f64>, style: Bytes) -> String {
    let Some(n) = n else { return "–".into() };
    let (number, unit) = baude_units::scale(n, style);
    match (style, unit) {
        (Bytes::Iec, _) => number + unit,
        (Bytes::File | Bytes::Decimal, _) => format!("{number} {unit}"),
        (_, "kB") => say("images.size_kb", &[("kb", number.into())]),
        (_, "GB") => say("telemetry.size_gb", &[("gb", number.into())]),
        _ => say("images.size_mb", &[("mb", number.into())]),
    }
}

/// How much a size changed: +380 kB, −1.2 GB.
pub fn change(n: Option<f64>) -> String {
    let sign = match n {
        Some(n) if n > 0. => "+",
        Some(n) if n < 0. => "−",
        _ => "",
    };
    format!("{sign}{}", said(n.map(f64::abs), Bytes::Change))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_said_in_the_copys_words() {
        assert_eq!(said(None, Bytes::Memory), "–");
        assert_eq!(said(Some(1.5e9), Bytes::Decimal), "1.5 GB");
        assert_eq!(said(Some(350_000.), Bytes::Image), "342 kB");
        assert_eq!((change(Some(-2048.)), change(Some(389_120.)), change(Some(0.))), ("−2.0 kB".into(), "+380 kB".into(), "0.0 kB".into()));
    }
}
