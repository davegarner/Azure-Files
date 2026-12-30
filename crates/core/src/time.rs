//! Times as the services write them, to and from milliseconds since the Unix
//! epoch. UTC only, which is all they use.

const DAY_SECS: i64 = 86_400;

/// Milliseconds since the Unix epoch, now.
pub(crate) fn now_ms() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
}

/// `2024-01-02T03:04:05.123Z` -> milliseconds since the Unix epoch.
pub(crate) fn rfc3339_to_ms(s: &str) -> Option<i64> {
    let num = |range: std::ops::Range<usize>| s.get(range)?.parse::<i64>().ok();
    let (y, m, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, min, sec) = (num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || !s.ends_with('Z') {
        return None;
    }
    let millis = match s.get(19..s.len() - 1)? {
        "" => 0,
        frac => {
            let frac = frac.strip_prefix('.').filter(|f| !f.is_empty() && f.bytes().all(|b| b.is_ascii_digit()))?;
            let digits: String = frac.chars().chain("000".chars()).take(3).collect();
            digits.parse::<i64>().ok()?
        }
    };
    // Days since the epoch for a proleptic Gregorian date (Howard Hinnant).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 24 + h) * 60 + min) * 60_000 + sec * 1000 + millis)
}

/// Milliseconds since the Unix epoch -> `2024-01-02T03:04:05Z` (whole
/// seconds, rounded down).
pub(crate) fn ms_to_rfc3339(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let (days, rest) = (secs.div_euclid(DAY_SECS), secs.rem_euclid(DAY_SECS));
    // The reverse of the above (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rest / 3600, rest / 60 % 60, rest % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339_times() {
        assert_eq!(rfc3339_to_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(rfc3339_to_ms("2024-01-02T03:04:05Z"), Some(1_704_164_645_000));
        assert_eq!(rfc3339_to_ms("2024-01-02T03:04:05.1234567Z"), Some(1_704_164_645_123));
        assert_eq!(rfc3339_to_ms("2024-02-29T23:59:59.5Z"), Some(1_709_251_199_500));
        assert_eq!(rfc3339_to_ms("1969-12-31T23:59:59Z"), Some(-1000));
        for bad in ["", "2024-01-02", "2024-13-02T03:04:05Z", "2024-01-02T03:04:05+01:00", "2024-01-02T03:04:05.Z"] {
            assert_eq!(rfc3339_to_ms(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn writing_a_time_reverses_reading_it() {
        assert_eq!(ms_to_rfc3339(1_704_164_645_999), "2024-01-02T03:04:05Z");
        // Every 13 hours or so over 60 years, leap days and year ends included.
        for i in 0..40_000i64 {
            let ms = i * 47_111_000;
            assert_eq!(rfc3339_to_ms(&ms_to_rfc3339(ms)), Some(ms));
        }
        assert_eq!(ms_to_rfc3339(-1000), "1969-12-31T23:59:59Z");
    }
}
