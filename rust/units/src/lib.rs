//! Sizes and ages as every app and the host write them: one scale for each way a size is said, one for an age, one
//! for a time in full. The words round a size (schema/copy's) are client_core::size's.

/// How a size is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bytes {
    /// Kubernetes' own: 1.5GiB, by 1024.
    Iec,
    /// What's stored or downloaded, as the system's own file manager counts it: 12 KB, 1.5 GB, by 1000.
    Decimal,
    /// A machine's or a process's memory and disk: 340 MB, 1.2 GB, by 1024.
    Memory,
    /// How much a process's memory changed: Memory's, with kB under a MB.
    Change,
    /// A picture's: 340 kB, 1.2 MB, by 1024.
    Image,
}

const K: f64 = 1024.;

/// A size's number and its unit.
pub fn scale(n: f64, style: Bytes) -> (String, &'static str) {
    let n = n.max(0.);
    let (base, units): (f64, [&'static str; 5]) = match style {
        Bytes::Change if n < K * 10. => return (format!("{:.1}", n / K), "kB"),
        // (under a kB is still 1 kB; what would round to 1024 is said as the next unit's 1.0)
        Bytes::Image if n > 0. && n < K => return ("1".into(), "kB"),
        Bytes::Change | Bytes::Image if n < K * K - K / 2. => return (format!("{:.0}", n / K), "kB"),
        Bytes::Image => return (format!("{:.1}", n / (K * K)), "MB"),
        Bytes::Memory | Bytes::Change if n < K * K * K - K * K / 2. => return (format!("{:.0}", n / (K * K)), "MB"),
        Bytes::Memory | Bytes::Change => return (format!("{:.1}", n / (K * K * K)), "GB"),
        Bytes::Iec => (K, ["B", "KiB", "MiB", "GiB", "TiB"]),
        Bytes::Decimal => (1000., ["bytes", "KB", "MB", "GB", "TB"]),
    };
    let short = style == Bytes::Decimal;
    let (mut v, mut i) = (n, 0);
    // (999.6 KB rounds to 1000: said as the next unit's 1.0)
    while i < units.len() - 1 && v >= if short && i > 0 { base - 0.5 } else { base } {
        v /= base;
        i += 1;
    }
    let whole = i == 0 || (short && v >= 9.95);
    (if whole { format!("{v:.0}") } else { format!("{v:.1}") }, units[i])
}

/// A size as Kubernetes writes one (1.2GiB), N/A without a number.
pub fn iec(n: Option<f64>) -> String {
    n.map_or_else(|| "N/A".to_owned(), |n| {
        let (number, unit) = scale(n, Bytes::Iec);
        number + unit
    })
}

/// An age as kubectl writes one, closer the younger it is: 45s, 3m05s (under ten minutes), 42m, 5h07m (under a day),
/// then 3d.
pub fn age(seconds: f64) -> String {
    match seconds.max(0.) as i64 {
        s if s < 60 => format!("{s}s"),
        s if s < 600 => format!("{}m{:02}s", s / 60, s % 60),
        s if s < 3600 => format!("{}m", s / 60),
        s if s < 86400 => format!("{}h{:02}m", s / 3600, s % 3600 / 60),
        s => format!("{}d", s / 86400),
    }
}

/// A time in full, local: 00:00 Mon 4th May 2020 (ordinal: a day of the month as it's said, 4th).
pub fn full_time(at: f64, ordinal: impl Fn(i64) -> String) -> String {
    let Ok(at) = jiff::Timestamp::from_second(at.floor() as i64) else { return String::new() };
    let z = at.to_zoned(jiff::tz::TimeZone::system());
    format!("{} {} {}", z.strftime("%H:%M %a"), ordinal(z.day().into()), z.strftime("%B %Y"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_by_style() {
        let said = |n: f64, style| {
            let (number, unit) = scale(n, style);
            format!("{number} {unit}")
        };
        assert_eq!(said(999., Bytes::Decimal), "999 bytes");
        assert_eq!(said(1500., Bytes::Decimal), "1.5 KB");
        assert_eq!(said(12_400., Bytes::Decimal), "12 KB");
        assert_eq!(said(999_600., Bytes::Decimal), "1.0 MB");
        assert_eq!(said(2.5e9, Bytes::Decimal), "2.5 GB");
        assert_eq!(said(600_000_000., Bytes::Memory), "572 MB");
        assert_eq!(said(2_576_980_378., Bytes::Memory), "2.4 GB");
        assert_eq!(said(600., Bytes::Change), "0.6 kB");
        assert_eq!(said(86_016., Bytes::Change), "84 kB");
        assert_eq!(said(1_048_575., Bytes::Image), "1.0 MB");
        assert_eq!((said(0., Bytes::Image), said(300., Bytes::Image)), ("0 kB".into(), "1 kB".into()));
        assert_eq!(said(1_073_741_823., Bytes::Memory), "1.0 GB");
        assert_eq!(said(-5., Bytes::Decimal), "0 bytes");
        assert_eq!((iec(Some(1_288_490_189.)), iec(Some(12.)), iec(None)), ("1.2GiB".into(), "12B".into(), "N/A".into()));
    }

    #[test]
    fn ages_and_times() {
        let ages = [45.9, 185., 2520., 18420., 3. * 86400., -5.].map(age);
        assert_eq!(ages, ["45s", "3m05s", "42m", "5h07m", "3d", "0s"]);
        assert!(full_time(1_588_550_400., |d| format!("{d}th")).ends_with("May 2020"));
    }
}
