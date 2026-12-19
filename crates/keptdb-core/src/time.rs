//! Times are plain integers to the store. These helpers let people write and
//! read them as calendar dates.

/// Milliseconds since 1970 for a `YYYY-MM-DD` date (anything after the date is ignored).
pub fn date_to_ms(date: &str) -> Option<i64> {
    let mut parts = date.get(..10)?.split('-').map(|p| p.parse::<i64>());
    let (y, m, d) = (parts.next()?.ok()?, parts.next()?.ok()?, parts.next()?.ok()?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146_097 + doe - 719_468) * 86_400_000)
}

/// The `YYYY-MM-DD` date of a time in milliseconds since 1970.
pub fn ms_to_date(ms: i64) -> String {
    let z = ms.div_euclid(86_400_000) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    format!("{:04}-{m:02}-{d:02}", yoe + era * 400 + (m <= 2) as i64)
}

/// A time as typed by a person: a whole number, or a `YYYY-MM-DD` date
/// (taken as midnight UTC, in milliseconds since 1970).
pub fn parse_time(text: &str) -> Option<i64> {
    text.parse().ok().or_else(|| date_to_ms(text))
}

/// A time for display. Values large enough to be milliseconds since 1970 are
/// shown as dates; smaller ones are a caller's own units and are shown as numbers.
pub fn show_time(t: i64) -> String {
    if t.abs() >= 1_000_000_000 { ms_to_date(t) } else { t.to_string() }
}
