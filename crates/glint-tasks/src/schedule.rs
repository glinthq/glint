//! When a template repeats: reading `every:` and working out the times it is due.
//!
//! `every:` takes an interval (`30m`, `2h`, at least five minutes, counted from the last
//! time the schedule was due) or days and a local time (`day 09:00`, `weekdays 09:00`,
//! `mon,thu 09:00`). Times are instants in seconds since 1970 (UTC); the days and the hour
//! are the [`Zone`]'s local time, the computer's in the app ([`LocalZone`]) and a fixed one
//! in tests. A local time that a clock change skips is due at the first minute after it that
//! exists; one that comes twice is due at the first.

use std::fmt;

use chrono::{Datelike as _, Duration, NaiveDate, NaiveDateTime, NaiveTime, Timelike as _};

/// The shortest interval `every:` takes, in minutes.
pub const MIN_INTERVAL_MINUTES: u32 = 5;

/// The most due times [`Every::due`] counts when the clock jumped: a template closed for
/// years still makes one run, and counting further would only cost time.
pub const MAX_COUNTED: u32 = 10_000;

/// A time zone: the offset from UTC, in seconds, at an instant.
pub trait Zone {
    /// The offset east of UTC, in seconds, at `utc` (seconds since 1970).
    fn offset_at(&self, utc: i64) -> i32;
}

/// The computer's own time zone.
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalZone;

impl Zone for LocalZone {
    fn offset_at(&self, utc: i64) -> i32 {
        use chrono::{Offset as _, TimeZone as _};
        match chrono::DateTime::from_timestamp(utc, 0) {
            Some(at) => chrono::Local
                .offset_from_utc_datetime(&at.naive_utc())
                .fix()
                .local_minus_utc(),
            None => 0,
        }
    }
}

/// A zone that is always `0` seconds east of UTC, or any fixed offset.
#[derive(Clone, Copy, Debug, Default)]
pub struct FixedZone(pub i32);

impl Zone for FixedZone {
    fn offset_at(&self, _utc: i64) -> i32 {
        self.0
    }
}

/// When a template repeats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Every {
    /// Every this many minutes, counted from the last time it was due.
    Interval {
        /// Minutes, at least [`MIN_INTERVAL_MINUTES`].
        minutes: u32,
    },
    /// On some days of the week at a local time.
    Days {
        /// Bit 0 is Monday, bit 6 Sunday.
        days: u8,
        /// The hour, 0–23.
        hour: u8,
        /// The minute, 0–59.
        minute: u8,
    },
}

/// Why `every:` could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EveryError {
    /// The value is not one of the forms.
    Unreadable(String),
    /// An interval under five minutes.
    TooShort(String),
}

impl fmt::Display for EveryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EveryError::Unreadable(value) => write!(
                f,
                "can't read '{value}': write 30m, 2h, day 09:00, weekdays 09:00 or mon,thu 09:00"
            ),
            EveryError::TooShort(value) => {
                write!(
                    f,
                    "'{value}' is too often: at least {MIN_INTERVAL_MINUTES}m"
                )
            }
        }
    }
}

impl std::error::Error for EveryError {}

const DAY_NAMES: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
const EVERY_DAY: u8 = 0b111_1111;
const WEEKDAYS: u8 = 0b001_1111;

impl Every {
    /// Reads `every:`'s value.
    pub fn parse(text: &str) -> Result<Every, EveryError> {
        let value = text.trim();
        let unreadable = || EveryError::Unreadable(value.to_owned());
        let lower = value.to_ascii_lowercase();
        if let Some(minutes) = interval_minutes(&lower) {
            let minutes = minutes.ok_or_else(unreadable)?;
            if minutes < MIN_INTERVAL_MINUTES {
                return Err(EveryError::TooShort(value.to_owned()));
            }
            return Ok(Every::Interval { minutes });
        }
        let (days, time) = lower
            .split_once(char::is_whitespace)
            .ok_or_else(unreadable)?;
        let days = match days.trim() {
            "day" | "daily" => EVERY_DAY,
            "weekdays" => WEEKDAYS,
            list => {
                let mut mask = 0u8;
                for name in list.split(',') {
                    let at = DAY_NAMES
                        .iter()
                        .position(|d| *d == name.trim())
                        .ok_or_else(unreadable)?;
                    mask |= 1 << at;
                }
                mask
            }
        };
        let (hour, minute) = clock_time(time.trim()).ok_or_else(unreadable)?;
        Ok(Every::Days { days, hour, minute })
    }

    /// The value as `every:` writes it, the short way: `30m`, `2h`, `day 09:00`,
    /// `weekdays 09:00`, `mon,thu 09:00`.
    pub fn describe(&self) -> String {
        match *self {
            Every::Interval { minutes } if minutes % 60 == 0 => format!("{}h", minutes / 60),
            Every::Interval { minutes } => format!("{minutes}m"),
            Every::Days { days, hour, minute } => {
                let days = match days {
                    EVERY_DAY => "day".to_owned(),
                    WEEKDAYS => "weekdays".to_owned(),
                    mask => (0..7)
                        .filter(|i| mask & (1 << i) != 0)
                        .map(|i| DAY_NAMES[i])
                        .collect::<Vec<_>>()
                        .join(","),
                };
                format!("{days} {hour:02}:{minute:02}")
            }
        }
    }

    /// The first time it is due after `after` (strictly).
    pub fn next_after(&self, after: i64, zone: &dyn Zone) -> i64 {
        match *self {
            Every::Interval { minutes } => after + i64::from(minutes) * 60,
            Every::Days { days, hour, minute } => {
                let start = local_of(after, zone).date();
                let time = NaiveTime::from_hms_opt(u32::from(hour), u32::from(minute), 0)
                    .unwrap_or(NaiveTime::MIN);
                // Eight days reach the same weekday again; two more cover a clock change
                // that moved a due time back over `after`.
                for offset in 0..10 {
                    let Some(date) = start.checked_add_signed(Duration::days(offset)) else {
                        break;
                    };
                    let weekday = date.weekday().num_days_from_monday();
                    if days & (1 << weekday) == 0 {
                        continue;
                    }
                    let at = resolve(date.and_time(time), zone);
                    if at > after {
                        return at;
                    }
                }
                // No day set: never (a mask of 0 is not parsed, so this is not reached).
                i64::MAX
            }
        }
    }

    /// The next `count` due times after `after`.
    pub fn next_times(&self, after: i64, count: usize, zone: &dyn Zone) -> Vec<i64> {
        let mut out = Vec::with_capacity(count);
        let mut at = after;
        for _ in 0..count {
            at = self.next_after(at, zone);
            if at == i64::MAX {
                break;
            }
            out.push(at);
        }
        out
    }

    /// The due times passed since `last` (the last time it was due) up to `now`: the latest
    /// of them and how many there were, or `None` when none passed.
    pub fn due(&self, last: i64, now: i64, zone: &dyn Zone) -> Option<Due> {
        let first = self.next_after(last, zone);
        if first > now {
            return None;
        }
        if let Every::Interval { minutes } = *self {
            let step = i64::from(minutes) * 60;
            let count = (now - last) / step;
            return Some(Due {
                at: last + count * step,
                count: u32::try_from(count).unwrap_or(u32::MAX).min(MAX_COUNTED),
            });
        }
        let mut at = first;
        let mut count = 1;
        loop {
            let next = self.next_after(at, zone);
            if next > now {
                break;
            }
            at = next;
            count += 1;
            if count >= MAX_COUNTED {
                // Jump to the latest without counting further.
                while let Some(later) = Some(self.next_after(at, zone)).filter(|n| *n <= now) {
                    at = later;
                }
                break;
            }
        }
        Some(Due { at, count })
    }
}

/// Due times that passed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Due {
    /// The latest of them: the time the run is made for.
    pub at: i64,
    /// How many passed: more than one is a catch-up.
    pub count: u32,
}

/// `30m` → `Some(Some(30))`, `2h` → `Some(Some(120))`, `xm` → `Some(None)`; `None` when the
/// value is not an interval at all.
fn interval_minutes(value: &str) -> Option<Option<u32>> {
    let (number, factor) = if let Some(n) = value.strip_suffix('m') {
        (n, 1)
    } else {
        (value.strip_suffix('h')?, 60)
    };
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(
        number
            .parse::<u32>()
            .ok()
            .and_then(|n| n.checked_mul(factor)),
    )
}

/// `09:00` → (9, 0); `9:30` too. `None` past 23:59.
fn clock_time(text: &str) -> Option<(u8, u8)> {
    let (hour, minute) = text.split_once(':')?;
    if hour.is_empty() || hour.len() > 2 || minute.len() != 2 {
        return None;
    }
    let hour: u8 = hour.parse().ok()?;
    let minute: u8 = minute.parse().ok()?;
    (hour < 24 && minute < 60).then_some((hour, minute))
}

/// The local date and time of the instant `utc` in `zone`.
pub fn local_of(utc: i64, zone: &dyn Zone) -> NaiveDateTime {
    let local = utc + i64::from(zone.offset_at(utc));
    chrono::DateTime::from_timestamp(local, 0)
        .map(|at| at.naive_utc())
        .unwrap_or_default()
}

/// The first instant whose local time in `zone` is `local`. A time a clock change skipped
/// gives the first minute after it that exists; one that came twice, the first.
pub fn resolve(local: NaiveDateTime, zone: &dyn Zone) -> i64 {
    let mut local = local;
    // A clock moves forward by at most a few hours; give up after a day.
    for _ in 0..(24 * 60) {
        if let Some(at) = exact(local, zone) {
            return at;
        }
        local += Duration::minutes(1);
    }
    naive_seconds(local)
}

/// The earliest instant with exactly this local time, if any.
fn exact(local: NaiveDateTime, zone: &dyn Zone) -> Option<i64> {
    let naive = naive_seconds(local);
    // The offsets in force a day around it cover any clock change of that day.
    let mut offsets = [
        zone.offset_at(naive - 86_400),
        zone.offset_at(naive),
        zone.offset_at(naive + 86_400),
    ];
    offsets.sort_unstable();
    offsets
        .iter()
        .map(|offset| naive - i64::from(*offset))
        .filter(|at| i64::from(zone.offset_at(*at)) == naive - at)
        .min()
}

fn naive_seconds(local: NaiveDateTime) -> i64 {
    local.and_utc().timestamp()
}

/// The instant as a `## Runs` line writes it: `2026-12-17 09:00`, local time.
pub fn format_local(utc: i64, zone: &dyn Zone) -> String {
    local_of(utc, zone).format("%Y-%m-%d %H:%M").to_string()
}

/// The local time of day: `09:00`.
pub fn format_clock(utc: i64, zone: &dyn Zone) -> String {
    let local = local_of(utc, zone);
    format!("{:02}:{:02}", local.hour(), local.minute())
}

/// The local date: `2026-12-17`.
pub fn format_date(utc: i64, zone: &dyn Zone) -> String {
    local_of(utc, zone).format("%Y-%m-%d").to_string()
}

/// A `## Runs` line's time read back as an instant; `None` when it is not `YYYY-MM-DD HH:MM`.
pub fn parse_local(text: &str, zone: &dyn Zone) -> Option<i64> {
    let local = NaiveDateTime::parse_from_str(text.trim(), "%Y-%m-%d %H:%M").ok()?;
    Some(resolve(local, zone))
}

/// How many whole local days lie between `now` and `at` (0 today, 1 tomorrow), for "next
/// tomorrow 09:00".
pub fn days_between(now: i64, at: i64, zone: &dyn Zone) -> i64 {
    let a: NaiveDate = local_of(now, zone).date();
    let b: NaiveDate = local_of(at, zone).date();
    (b - a).num_days()
}

/// The weekday of `at`, 0 for Monday, in local time.
pub fn weekday(at: i64, zone: &dyn Zone) -> u32 {
    local_of(at, zone).weekday().num_days_from_monday()
}

/// Now, in seconds since 1970.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        })
}
