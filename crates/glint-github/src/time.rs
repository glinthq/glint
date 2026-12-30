//! Moments as GitHub writes them (RFC 3339, `2026-11-29T10:03:12Z`) and how long things took.
//!
//! GitHub's answers carry their times as text; a job's log starts each line with one, to the
//! tenth of a microsecond. Both are read into whole seconds since 1970 (UTC), which is all the
//! cutting of a log and the "3 min ago" of a row need. (The local time of day a
//! rate limit ends at is `crate::error::clock`'s, through chrono.)

use std::time::{SystemTime, UNIX_EPOCH};

use glint_platform::num::saturate;

/// A moment, in whole seconds since 1970-01-01 UTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(pub i64);

impl Timestamp {
    /// Now, by the system's clock.
    pub fn now() -> Self {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| saturate(d.as_secs()));
        Timestamp(secs)
    }

    /// Reads an RFC 3339 moment: `2026-11-29T10:03:12Z`, with an optional fraction of a
    /// second (dropped) and an offset (`Z`, `+02:00`, `-0800`). `None` for anything else.
    pub fn parse(text: &str) -> Option<Self> {
        let b = text.as_bytes();
        if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't' | b' ') {
            return None;
        }
        if b[13] != b':' || b[16] != b':' {
            return None;
        }
        let year = digits(&b[0..4])?;
        let month = digits(&b[5..7])?;
        let day = digits(&b[8..10])?;
        let hour = digits(&b[11..13])?;
        let minute = digits(&b[14..16])?;
        let second = digits(&b[17..19])?;
        if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 {
            return None;
        }
        // A leap second is read as the last second of its minute.
        let second = second.min(59);
        let mut rest = &b[19..];
        if let Some((&b'.', tail)) = rest.split_first() {
            let n = tail.iter().take_while(|c| c.is_ascii_digit()).count();
            if n == 0 {
                return None;
            }
            rest = &tail[n..];
        }
        let offset = match rest {
            [] | [b'Z'] | [b'z'] => 0,
            [sign @ (b'+' | b'-'), hh @ ..] => {
                let (h, m) = match hh {
                    [h1, h2, b':', m1, m2] | [h1, h2, m1, m2] => {
                        (digits(&[*h1, *h2])?, digits(&[*m1, *m2])?)
                    }
                    [h1, h2] => (digits(&[*h1, *h2])?, 0),
                    _ => return None,
                };
                let secs = (h * 3600 + m * 60) as i64;
                if *sign == b'+' { secs } else { -secs }
            }
            _ => return None,
        };
        let days = days_from_civil(year as i64, month, day);
        let local = days * 86_400 + (hour * 3600 + minute * 60 + second) as i64;
        Some(Timestamp(local - offset))
    }

    /// Seconds from `self` to `later` (negative when `later` is earlier).
    pub fn seconds_until(self, later: Timestamp) -> i64 {
        later.0 - self.0
    }

    /// The moment as GitHub writes it, in UTC: `2026-11-29T10:03:12Z`.
    pub fn rfc3339(self) -> String {
        let days = self.0.div_euclid(86_400);
        let secs = self.0.rem_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        format!(
            "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
            secs / 3600,
            (secs % 3600) / 60,
            secs % 60
        )
    }
}

fn digits(b: &[u8]) -> Option<u32> {
    let mut n = 0u32;
    for c in b {
        if !c.is_ascii_digit() {
            return None;
        }
        n = n * 10 + u32::from(c - b'0');
    }
    Some(n)
}

/// Days from 1970-01-01 to a date of the proleptic Gregorian calendar (Howard Hinnant's
/// `days_from_civil`, public domain).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The date of a day counted from 1970-01-01 (Howard Hinnant's `civil_from_days`, public
/// domain): the inverse of [`days_from_civil`].
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = saturate(doy - (153 * mp + 2) / 5 + 1);
    let month: u32 = saturate(if mp < 10 { mp + 3 } else { mp - 9 });
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// How long something took, as GitHub's pages write it: `42s`, `1m 42s`, `2h 5m`.
pub fn duration(seconds: i64) -> String {
    let s = seconds.max(0);
    if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m {}s", s / 60, s % 60)
    } else {
        format!("{}h {}m", s / 3600, (s % 3600) / 60)
    }
}

/// How long ago `then` was, seen from `now`: `just now`, `3 min ago`, `2 h ago`, `5 days ago`.
pub fn ago(then: Timestamp, now: Timestamp) -> String {
    let s = then.seconds_until(now).max(0);
    if s < 60 {
        "just now".to_string()
    } else if s < 3600 {
        format!("{} min ago", s / 60)
    } else if s < 86_400 {
        format!("{} h ago", s / 3600)
    } else if s < 2 * 86_400 {
        "yesterday".to_string()
    } else {
        format!("{} days ago", s / 86_400)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_rfc_3339() {
        assert_eq!(Timestamp::parse("1970-01-01T00:00:00Z"), Some(Timestamp(0)));
        assert_eq!(
            Timestamp::parse("2026-11-29T10:03:12Z"),
            Some(Timestamp(1_795_946_592))
        );
        // The fraction a log line carries is dropped.
        assert_eq!(
            Timestamp::parse("2026-11-29T10:03:12.6543210Z"),
            Some(Timestamp(1_795_946_592))
        );
        // Offsets move the moment to UTC.
        assert_eq!(
            Timestamp::parse("2026-11-29T02:03:12.000-08:00"),
            Some(Timestamp(1_795_946_592))
        );
        assert_eq!(
            Timestamp::parse("2026-11-29T12:03:12+0200"),
            Some(Timestamp(1_795_946_592))
        );
        assert_eq!(
            Timestamp::parse("2000-02-29T00:00:00Z"),
            Some(Timestamp(951_782_400))
        );
        for bad in [
            "",
            "2026-11-29",
            "2026-13-01T00:00:00Z",
            "2026-11-29T10:03:12Q",
            "x026-11-29T10:03:12Z",
            "2026-11-29T10:03:12.",
        ] {
            assert_eq!(Timestamp::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn writes_durations_and_ages() {
        assert_eq!(duration(0), "0s");
        assert_eq!(duration(42), "42s");
        assert_eq!(duration(102), "1m 42s");
        assert_eq!(duration(7500), "2h 5m");
        assert_eq!(duration(-3), "0s");
        let now = Timestamp(10_000_000);
        assert_eq!(ago(Timestamp(now.0 - 20), now), "just now");
        assert_eq!(ago(Timestamp(now.0 - 180), now), "3 min ago");
        assert_eq!(ago(Timestamp(now.0 - 7300), now), "2 h ago");
        assert_eq!(ago(Timestamp(now.0 - 90_000), now), "yesterday");
        assert_eq!(ago(Timestamp(now.0 - 5 * 86_400), now), "5 days ago");
        // A clock a little behind GitHub's is "just now", not the future.
        assert_eq!(ago(Timestamp(now.0 + 30), now), "just now");
    }
}
