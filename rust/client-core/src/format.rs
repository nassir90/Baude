//! The app's one way to say a size, a time of day and a length of time (wording.format_bytes, widgets.clock_when,
//! wording.span): every surface of both frontends says them through these.

use crate::copy::say;

/// How a byte count is said (wording._BYTE_STYLES and its special cases).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ByteStyle {
    /// B, KB, MB… 1024-based, a space before the unit: a file's size.
    File,
    /// B, KiB, MiB… 1024-based, no space.
    Iec,
    /// bytes, KB, MB… 1000-based, a space before the unit.
    Si,
    /// The copy's MB and GB (kB under 1 MiB when signed): a process's memory.
    Memory,
    /// The copy's kB and MB: an image's size.
    Image,
}

/// A byte count as `style` says it (wording.format_bytes); None: unknown. `signed`: a change, with + or −.
pub fn bytes(n: Option<i64>, style: ByteStyle, signed: bool) -> String {
    let Some(n) = n else {
        return match style {
            ByteStyle::Memory | ByteStyle::Image => "–".into(),
            ByteStyle::File | ByteStyle::Si => "?".into(),
            ByteStyle::Iec => "N/A".into(),
        };
    };
    let sign = if !signed {
        ""
    } else if n > 0 {
        "+"
    } else if n < 0 {
        "−"
    } else {
        ""
    };
    let v = if signed {
        n.unsigned_abs() as f64
    } else {
        n.max(0) as f64
    };
    const MIB: f64 = (1u64 << 20) as f64;
    const GIB: f64 = (1u64 << 30) as f64;
    match style {
        ByteStyle::Memory => {
            let said = if signed && v < MIB {
                let kb = v / 1024.0;
                say(
                    "images.size_kb",
                    &[(
                        "kb",
                        if v < 10240.0 {
                            format!("{kb:.1}")
                        } else {
                            format!("{kb:.0}")
                        }
                        .into(),
                    )],
                )
            } else if v >= GIB {
                say(
                    "telemetry.size_gb",
                    &[("gb", format!("{:.1}", v / GIB).into())],
                )
            } else {
                say(
                    "images.size_mb",
                    &[("mb", format!("{:.0}", v / MIB).into())],
                )
            };
            return format!("{sign}{said}");
        }
        ByteStyle::Image => {
            let said = if v >= MIB {
                say(
                    "images.size_mb",
                    &[("mb", format!("{:.1}", v / MIB).into())],
                )
            } else {
                say(
                    "images.size_kb",
                    &[("kb", format!("{:.0}", v / 1024.0).into())],
                )
            };
            return format!("{sign}{said}");
        }
        _ => {}
    }
    let (base, units, sep): (f64, [&str; 5], &str) = match style {
        ByteStyle::Iec => (1024.0, ["B", "KiB", "MiB", "GiB", "TiB"], ""),
        ByteStyle::Si => (1000.0, ["bytes", "KB", "MB", "GB", "TB"], " "),
        _ => (1024.0, ["B", "KB", "MB", "GB", "TB"], " "),
    };
    let compact = style == ByteStyle::Si;
    let (mut v, mut i) = (v, 0);
    while i < units.len() - 1 && v >= if compact && i > 0 { base - 0.5 } else { base } {
        v /= base;
        i += 1;
    }
    if i == 0 || (compact && v >= 9.95) {
        format!("{sign}{v:.0}{sep}{}", units[i])
    } else {
        format!("{sign}{v:.1}{sep}{}", units[i])
    }
}

/// A length of time said short, to the nearest second (wording.span): 45s, 2m 5s, 1h 12m.
pub fn span(seconds: f64) -> String {
    let s = seconds.max(0.0).round() as u64;
    if s >= 3600 {
        say(
            "time.hours_minutes",
            &[
                ("hours", (s / 3600).to_string().into()),
                ("minutes", (s % 3600 / 60).to_string().into()),
            ],
        )
    } else if s >= 60 {
        say(
            "time.minutes_seconds",
            &[
                ("minutes", (s / 60).to_string().into()),
                ("seconds", (s % 60).to_string().into()),
            ],
        )
    } else {
        say("time.seconds", &[("seconds", s.to_string().into())])
    }
}

/// When something was by the clock (widgets.clock_when): 09:12 today, Mon 09:12 in the six days before, else 3 Nov.
/// `at` in seconds since the epoch, said in this machine's time zone.
pub fn clock_when(at: f64) -> String {
    let zone = jiff::tz::TimeZone::system();
    clock_when_in(at, jiff::Timestamp::now(), &zone)
}

/// clock_when as it's said at `now` in `zone` (for tests).
pub fn clock_when_in(at: f64, now: jiff::Timestamp, zone: &jiff::tz::TimeZone) -> String {
    let Ok(stamp) = jiff::Timestamp::from_microsecond((at * 1e6) as i64) else {
        return String::new();
    };
    let at = stamp.to_zoned(zone.clone());
    let today = now.to_zoned(zone.clone()).date();
    let day = at.date();
    if day == today {
        return at.strftime("%H:%M").to_string();
    }
    let days = day
        .until(today)
        .map(|span| span.get_days())
        .unwrap_or(i32::MAX);
    if (0..7).contains(&days) {
        at.strftime("%a %H:%M").to_string()
    } else {
        format!("{} {}", at.day(), at.strftime("%b"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_said_as_python_says_them() {
        assert_eq!(bytes(Some(512), ByteStyle::File, false), "512 B");
        assert_eq!(bytes(Some(1536), ByteStyle::File, false), "1.5 KB");
        assert_eq!(bytes(Some(1536), ByteStyle::Iec, false), "1.5KiB");
        assert_eq!(bytes(Some(999_600), ByteStyle::Si, false), "1.0 MB");
        assert_eq!(bytes(Some(12_000), ByteStyle::Si, false), "12 KB");
        assert_eq!(bytes(Some(800), ByteStyle::Si, false), "800 bytes");
        assert_eq!(bytes(None, ByteStyle::Iec, false), "N/A");
        assert_eq!(bytes(None, ByteStyle::Image, false), "–");
        assert_eq!(bytes(Some(-2048), ByteStyle::Memory, true), "−2.0 kB");
        assert_eq!(bytes(Some(3 << 20), ByteStyle::Image, false), "3.0 MB");
    }

    #[test]
    fn spans_are_short() {
        assert_eq!(span(45.2), "45s");
        assert_eq!(span(125.0), "2m 5s");
        assert_eq!(span(4320.0), "1h 12m");
    }

    #[test]
    fn clock_times_follow_one_rule() {
        let zone = jiff::tz::TimeZone::UTC;
        let now: jiff::Timestamp = "2026-12-06T15:00:00Z".parse().unwrap();
        let at = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_second() as f64;
        assert_eq!(
            clock_when_in(at("2026-12-06T09:12:00Z"), now, &zone),
            "09:12"
        );
        assert_eq!(
            clock_when_in(at("2026-11-30T09:12:00Z"), now, &zone),
            "Mon 09:12"
        );
        assert_eq!(
            clock_when_in(at("2026-11-03T09:12:00Z"), now, &zone),
            "3 Nov"
        );
    }
}
