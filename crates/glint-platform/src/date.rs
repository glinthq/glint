//! A moment as its date and time of day in UTC, for the names of files and the heads of logs.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::num::saturate;

/// `when` in UTC to the second: the date, `between`, and the time of day with `colon` between
/// its parts. Names that begin with it sort by time. A moment before 1970 is 1970's first.
pub fn utc(when: SystemTime, between: &str, colon: &str) -> String {
    let since = when.duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = since.as_secs();
    let (year, month, day) = civil_from_days(saturate(secs / 86_400));
    let rest = secs % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02}{between}{:02}{colon}{:02}{colon}{:02}",
        rest / 3600,
        rest / 60 % 60,
        rest % 60,
    )
}

/// The date of a day counted from 1970-01-01 (Howard Hinnant's `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = saturate(doy - (153 * mp + 2) / 5 + 1);
    let month: u32 = saturate(if mp < 10 { mp + 3 } else { mp - 9 });
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_moment_is_its_date_and_time_in_utc() {
        for (seconds, between, colon, text) in [
            (0, " ", ":", "1970-01-01 00:00:00"),
            (951_782_399, " ", ":", "2000-02-28 23:59:59"),
            (951_782_400, " ", ":", "2000-02-29 00:00:00"),
            (1_704_067_199, " ", ":", "2023-12-31 23:59:59"),
            (1_797_506_553, " ", ":", "2026-12-17 11:22:33"),
            // As a report's name begins, and a performance log's.
            (1_797_506_553, "T", "-", "2026-12-17T11-22-33"),
            (1_797_506_553, "-", "", "2026-12-17-112233"),
            (4_107_542_400, " ", ":", "2100-03-01 00:00:00"),
        ] {
            let when = UNIX_EPOCH + Duration::from_secs(seconds);
            assert_eq!(utc(when, between, colon), text);
        }
    }
}
