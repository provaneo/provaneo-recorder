//! Turning the one timestamp the executor hands in into the seconds GitHub counts in.
//!
//! A step result speaks RFC 3339, because that is what the three schemas carry. GitHub, on
//! the other hand, wants epoch seconds in a JWT claim and answers a rate limit with epoch
//! seconds in `x-ratelimit-reset`. Converting here, from an instant a caller fixes rather
//! than from the system clock, is what keeps a recorded exchange comparable: a caller that
//! reached for the system clock to mint its JWT would produce a different token on every run
//! and a fixture could never pin the request it made.

/// Seconds since 1970-01-01T00:00:00Z, from the `YYYY-MM-DDTHH:MM:SS.sssZ` form the three
/// schemas accept.
///
/// Returns `None` rather than a guess when the string is not that form. A connector that
/// silently fell back to zero would mint a JWT whose `exp` is in 1970, and GitHub would
/// answer 401, which reads in a receipt like a credential problem rather than a clock one.
pub fn epoch_seconds(rfc3339: &str) -> Option<i64> {
    let bytes = rfc3339.as_bytes();
    if bytes.len() < 20 || bytes[4] != b'-' || bytes[7] != b'-' || bytes[10] != b'T' {
        return None;
    }
    if bytes[13] != b':' || bytes[16] != b':' || *bytes.last()? != b'Z' {
        return None;
    }
    let year: i64 = rfc3339.get(0..4)?.parse().ok()?;
    let month: i64 = rfc3339.get(5..7)?.parse().ok()?;
    let day: i64 = rfc3339.get(8..10)?.parse().ok()?;
    let hour: i64 = rfc3339.get(11..13)?.parse().ok()?;
    let minute: i64 = rfc3339.get(14..16)?.parse().ok()?;
    let second: i64 = rfc3339.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second)
}

/// Howard Hinnant's days-from-civil, which is exact for every date a receipt can carry and
/// needs no table. Chosen over a date crate because this is the only date arithmetic in the
/// connector and a dependency here would be read, fairly, as a dependency on a whole calendar.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_instants() {
        assert_eq!(epoch_seconds("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(
            epoch_seconds("2026-12-25T06:11:04.118Z"),
            Some(1_798_179_064)
        );
        // A leap day, because the era arithmetic is the part worth pinning.
        assert_eq!(
            epoch_seconds("2024-02-29T12:00:00.000Z"),
            Some(1_709_208_000)
        );
    }

    #[test]
    fn refuses_what_it_cannot_read() {
        assert_eq!(epoch_seconds(""), None);
        assert_eq!(epoch_seconds("2026-12-25 06:11:04.118Z"), None);
        assert_eq!(epoch_seconds("2026-13-25T06:11:04.118Z"), None);
        assert_eq!(epoch_seconds("2026-12-25T06:11:04.118+00:00"), None);
    }
}
