//! Pure presentation helpers ported from the old app.js. They compile under both features and are
//! tested natively. Times are shown in the browser's local time: the client passes its UTC offset.

/// The six workflow stages, in order.
pub const STAGES: [&str; 6] = ["plan", "design", "build", "test", "deploy", "maintain"];

/// The tab a key press selects in a WAI-ARIA tablist of `count` tabs (R6): arrows wrap, Home and
/// End jump, any other key keeps `current`.
pub fn next_tab(current: usize, key: &str, count: usize) -> usize {
    if count == 0 {
        return current;
    }
    match key {
        "ArrowRight" => (current + 1) % count,
        "ArrowLeft" => (current + count - 1) % count,
        "Home" => 0,
        "End" => count - 1,
        _ => current,
    }
}

/// Milliseconds since the epoch of an RFC 3339 time (`2026-01-02T03:04:05.678Z`, `…+02:00`, or no
/// zone = UTC); `None` when it is not one.
pub fn parse_ts(ts: &str) -> Option<f64> {
    let b = ts.as_bytes();
    let num = |from: usize, len: usize| -> Option<i64> {
        let s = ts.get(from..from + len)?;
        s.bytes().all(|c| c.is_ascii_digit()).then(|| s.parse().ok())?
    };
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't' | b' ') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let (y, mo, d, h, mi, s) = (num(0, 4)?, num(5, 2)?, num(8, 2)?, num(11, 2)?, num(14, 2)?, num(17, 2)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 60 {
        return None;
    }
    let mut i = 19;
    let mut frac: f64 = 0.0;
    if b.get(i) == Some(&b'.') {
        let start = i + 1;
        i = start;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        frac = format!("0.{}", &ts[start..i]).parse().ok()?;
    }
    let offset_min = match &ts[i..] {
        "" | "Z" | "z" => 0,
        z if z.len() == 6 && matches!(z.as_bytes()[0], b'+' | b'-') && z.as_bytes()[3] == b':' => {
            let m = num(i + 1, 2)? * 60 + num(i + 4, 2)?;
            if z.starts_with('-') { -m } else { m }
        }
        _ => return None,
    };
    let days = days_from_civil(y, mo, d);
    let secs = days * 86_400 + h * 3600 + mi * 60 + s - offset_min * 60;
    Some(secs as f64 * 1000.0 + (frac * 1000.0).round())
}

/// Days since 1970-01-01 of a proleptic Gregorian date (H. Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date of a day number (inverse of `days_from_civil`).
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// `YYYY-MM-DD HH:MM:SS` in local time (`offset_min` east of UTC).
pub fn fmt_ms(ms: f64, offset_min: i32) -> String {
    let secs = (ms / 1000.0).floor() as i64 + i64::from(offset_min) * 60;
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    let t = secs.rem_euclid(86_400);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}", t / 3600, t % 3600 / 60, t % 60)
}

/// `fmt_ms` of an RFC 3339 string; empty when it is not one.
pub fn fmt(ts: &str, offset_min: i32) -> String {
    parse_ts(ts).map(|ms| fmt_ms(ms, offset_min)).unwrap_or_default()
}

/// `Times: local, UTC+hh:mm`.
pub fn tz_label(offset_min: i32) -> String {
    let sign = if offset_min < 0 { '-' } else { '+' };
    let a = offset_min.unsigned_abs();
    format!("Times: local, UTC{sign}{:02}:{:02}", a / 60, a % 60)
}

/// A duration: `950 ms`, `12 s`, `3 m 4 s`, `2 h 5 m`.
pub fn dur(ms: f64) -> String {
    let ms = ms.max(0.0).round() as u64;
    if ms < 1000 {
        return format!("{ms} ms");
    }
    let s = ms / 1000;
    match s {
        0..=59 => format!("{s} s"),
        60..=3599 => format!("{} m {} s", s / 60, s % 60),
        _ => format!("{} h {} m", s / 3600, s % 3600 / 60),
    }
}

/// `12,345` (en-US grouping), rounded to a whole number.
pub fn full(n: f64) -> String {
    let v = n.round() as i64;
    let digits = v.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if v < 0 { format!("-{out}") } else { out }
}

/// `950`, `1.2K`, `3.4M`, `5B` (en-US compact notation, at most one decimal).
pub fn compact(n: f64) -> String {
    let a = n.abs();
    let (v, unit) = match a {
        x if x >= 1e12 => (n / 1e12, "T"),
        x if x >= 1e9 => (n / 1e9, "B"),
        x if x >= 1e6 => (n / 1e6, "M"),
        x if x >= 1e3 => (n / 1e3, "K"),
        _ => return format!("{}", n.round()),
    };
    let r = (v * 10.0).round() / 10.0;
    if r.fract() == 0.0 { format!("{r:.0}{unit}") } else { format!("{r:.1}{unit}") }
}

/// A revision for display: the hash part, 10 characters, or `-`.
pub fn short(rev: Option<&str>) -> String {
    match rev {
        Some(r) if !r.is_empty() => r.trim_start_matches("fnv1a64:").chars().take(10).collect(),
        _ => "-".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_tab_keys() {
        assert_eq!(next_tab(7, "ArrowRight", 8), 0);
        assert_eq!(next_tab(0, "ArrowLeft", 8), 7);
        assert_eq!(next_tab(3, "ArrowRight", 8), 4);
        assert_eq!(next_tab(3, "ArrowLeft", 8), 2);
        assert_eq!(next_tab(5, "Home", 8), 0);
        assert_eq!(next_tab(2, "End", 8), 7);
        assert_eq!(next_tab(2, "a", 8), 2);
        assert_eq!(next_tab(1, "ArrowRight", 2), 0);
    }

    #[test]
    fn times_parse_and_format_like_app_js() {
        assert_eq!(parse_ts("1970-01-01T00:00:01Z"), Some(1000.0));
        assert_eq!(parse_ts("2026-01-02T03:04:05.678Z"), Some(1_767_323_045_678.0));
        assert_eq!(parse_ts("2026-01-02T05:04:05+02:00"), parse_ts("2026-01-02T03:04:05Z"));
        assert_eq!(parse_ts("2026-01-02T03:04:05"), parse_ts("2026-01-02T03:04:05Z"));
        assert_eq!(parse_ts("t"), None);
        assert_eq!(parse_ts("2026-13-02T03:04:05Z"), None);
        assert_eq!(fmt("2026-01-02T03:04:05Z", 0), "2026-01-02 03:04:05");
        assert_eq!(fmt("2026-01-02T23:30:00Z", 60), "2026-01-03 00:30:00");
        assert_eq!(fmt("2024-02-29T12:00:00Z", -300), "2024-02-29 07:00:00");
        assert_eq!(fmt("bad", 0), "");
        assert_eq!(tz_label(420), "Times: local, UTC+07:00");
        assert_eq!(tz_label(-210), "Times: local, UTC-03:30");
    }

    #[test]
    fn numbers_format_like_app_js() {
        assert_eq!(dur(950.0), "950 ms");
        assert_eq!(dur(12_400.0), "12 s");
        assert_eq!(dur(184_000.0), "3 m 4 s");
        assert_eq!(dur(7_500_000.0), "2 h 5 m");
        assert_eq!(full(1_234_567.0), "1,234,567");
        assert_eq!(full(999.0), "999");
        assert_eq!(compact(950.0), "950");
        assert_eq!(compact(1_234.0), "1.2K");
        assert_eq!(compact(3_000_000.0), "3M");
        assert_eq!(compact(5_460_000_000.0), "5.5B");
        assert_eq!(short(Some("fnv1a64:0123456789abcdef:12")), "0123456789");
        assert_eq!(short(None), "-");
    }
}
