//! Reading `every:` and the times a template is due, in a fixed time zone.

use chrono::NaiveDateTime;
use glint_tasks::schedule::{Every, EveryError, FixedZone, Zone, format_local, parse_local};

/// Central Europe in 2026: +1 in winter, +2 from 29 March 01:00 UTC to 25 October 01:00 UTC.
struct Berlin;

const SPRING: i64 = 1_774_746_000; // 2026-03-29 01:00:00 UTC
const AUTUMN: i64 = 1_792_890_000; // 2026-10-25 01:00:00 UTC

impl Zone for Berlin {
    fn offset_at(&self, utc: i64) -> i32 {
        if (SPRING..AUTUMN).contains(&utc) {
            7_200
        } else {
            3_600
        }
    }
}

fn utc(text: &str) -> i64 {
    NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M")
        .expect("a time")
        .and_utc()
        .timestamp()
}

fn local(at: i64, zone: &dyn Zone) -> String {
    format_local(at, zone)
}

/// The five forms are read, and said back the short way; what is none of them says which value and
/// why.
#[test]
fn every_is_read_or_refused() {
    let minutes = |minutes| Every::Interval { minutes };
    let days = |days, hour, minute| Every::Days { days, hour, minute };
    for (text, every, said) in [
        ("30m", minutes(30), "30m"),
        ("5m", minutes(5), "5m"),
        ("2h", minutes(120), "2h"),
        ("day 09:00", days(0b111_1111, 9, 0), "day 09:00"),
        ("Daily 9:05", days(0b111_1111, 9, 5), "day 09:05"),
        ("weekdays 23:59", days(0b001_1111, 23, 59), "weekdays 23:59"),
        ("mon 09:00", days(0b000_0001, 9, 0), "mon 09:00"),
        ("sun,thu 09:00", days(0b100_1000, 9, 0), "thu,sun 09:00"),
    ] {
        assert_eq!(Every::parse(text), Ok(every), "{text}");
        assert_eq!(every.describe(), said, "{text}");
    }
    let too_short = EveryError::TooShort("4m".into());
    assert_eq!(Every::parse("4m"), Err(too_short));
    for text in [
        "dayly 9",
        "25:00",
        "day 24:00",
        "day 09:60",
        "mon,may 09:00",
    ] {
        let err = Every::parse(text).expect_err(text);
        assert_eq!(err, EveryError::Unreadable(text.into()));
        assert!(err.to_string().contains(&format!("'{text}'")), "{err}");
    }
}

/// The next due time of each form, across a week end and a month end.
#[test]
fn next_times() {
    let zone = FixedZone(0);
    // Thursday 2026-12-31 10:00 UTC.
    let now = utc("2026-12-31 10:00");
    let next = |text: &str, after: i64| {
        local(
            Every::parse(text).expect("parses").next_after(after, &zone),
            &zone,
        )
    };
    assert_eq!(next("30m", now), "2026-12-31 10:30");
    assert_eq!(next("2h", utc("2026-12-31 23:00")), "2027-01-01 01:00");
    // Already past 09:00 today: tomorrow, which is the next month and year.
    assert_eq!(next("day 09:00", now), "2027-01-01 09:00");
    assert_eq!(next("day 11:00", now), "2026-12-31 11:00");
    // Exactly at a due time: the next one, not the same.
    assert_eq!(
        next("day 09:00", utc("2027-01-01 09:00")),
        "2027-01-02 09:00"
    );
    // Friday the 1st, then over the week end to Monday the 4th.
    assert_eq!(next("weekdays 09:00", now), "2027-01-01 09:00");
    assert_eq!(
        next("weekdays 09:00", utc("2027-01-01 09:00")),
        "2027-01-04 09:00"
    );
    // Monday and Thursday: Thursday the 31st is past, so Monday the 4th, then Thursday 7th.
    assert_eq!(next("mon,thu 09:00", now), "2027-01-04 09:00");
    assert_eq!(
        next("mon,thu 09:00", utc("2027-01-04 09:00")),
        "2027-01-07 09:00"
    );
    assert_eq!(next("sun 23:30", now), "2027-01-03 23:30");
    // The next three times, as the panel shows them.
    let three: Vec<String> = Every::parse("weekdays 09:00")
        .expect("parses")
        .next_times(now, 3, &zone)
        .into_iter()
        .map(|t| local(t, &zone))
        .collect();
    assert_eq!(
        three,
        ["2027-01-01 09:00", "2027-01-04 09:00", "2027-01-05 09:00"]
    );
    // Due times passed: the latest and how many.
    let due = Every::parse("day 09:00")
        .expect("parses")
        .due(utc("2026-12-28 09:00"), now, &zone)
        .expect("due");
    assert_eq!(local(due.at, &zone), "2026-12-31 09:00");
    assert_eq!(due.count, 3);
    let interval = Every::parse("30m")
        .expect("parses")
        .due(utc("2026-12-31 08:00"), now, &zone)
        .expect("due");
    assert_eq!(local(interval.at, &zone), "2026-12-31 10:00");
    assert_eq!(interval.count, 4);
    assert_eq!(
        Every::parse("day 09:00")
            .expect("parses")
            .due(utc("2026-12-31 09:00"), now, &zone),
        None
    );
}

/// A local time a clock change skips is due at the first minute after it; one it repeats is due
/// once, at the first.
#[test]
fn dst_gap_and_overlap() {
    let zone = Berlin;
    // 29 March: 02:00 local jumps to 03:00, so 02:30 does not exist.
    let gap = Every::parse("day 02:30").expect("parses");
    let before = parse_local("2026-03-28 12:00", &zone).expect("a time");
    let at = gap.next_after(before, &zone);
    assert_eq!(local(at, &zone), "2026-03-29 03:00");
    assert_eq!(at, utc("2026-03-29 01:00"));
    // The next day is normal again.
    assert_eq!(local(gap.next_after(at, &zone), &zone), "2026-03-30 02:30");

    // 25 October: 03:00 local goes back to 02:00, so 02:30 comes twice; the first counts.
    let twice = Every::parse("day 02:30").expect("parses");
    let before = parse_local("2026-10-24 12:00", &zone).expect("a time");
    let first = twice.next_after(before, &zone);
    assert_eq!(first, utc("2026-10-25 00:30"));
    assert_eq!(local(first, &zone), "2026-10-25 02:30");
    // The second 02:30 makes no second run that day.
    let next = twice.next_after(first, &zone);
    assert_eq!(local(next, &zone), "2026-10-26 02:30");
    assert_eq!(next, utc("2026-10-26 01:30"));

    // A line's time reads back to the same instant, through both changes.
    for text in ["2026-03-29 03:00", "2026-10-25 02:30", "2026-07-01 09:00"] {
        let at = parse_local(text, &zone).expect("a time");
        assert_eq!(local(at, &zone), text);
    }
    // An interval counts real minutes across the change.
    let hourly = Every::parse("1h").expect("parses");
    let at = parse_local("2026-03-29 01:30", &zone).expect("a time");
    assert_eq!(
        local(hourly.next_after(at, &zone), &zone),
        "2026-03-29 03:30"
    );
}
