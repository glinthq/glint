//! The plan's windows as the agents report them, each account's its own.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use glint_agent::Agent;
use glint_agent::usage::*;
use serde_json::json;

fn at(seconds: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(seconds)
}

/// A window of `kind` seen at the second `seen`, which resets at the second 1,000.
fn window(kind: WindowKind, used: Option<f32>, seen: u64) -> Window {
    Window {
        kind,
        status: LimitStatus::Allowed,
        used,
        resets_at: Some(at(1_000)),
        seen_at: at(seen),
        source: Source::Chat,
    }
}

/// An account's windows are its own, whichever of its chats reports them. The tightest window and
/// the tightest account come first; an agent without a plan Glint reads has none.
#[test]
fn each_account_has_its_own_windows_tightest_first() {
    use Agent::{Claude, Codex, Cursor};
    use WindowKind::{FiveHour, Weekly};
    let mut usage = Usage::default();
    for (seen, (agent, profile, kind, used)) in (1..).zip([
        (Claude, None, FiveHour, 0.2),
        (Claude, None, Weekly, 0.7),
        (Codex, None, FiveHour, 0.9),
        (Cursor, None, FiveHour, 1.0),
        (Claude, Some("personal"), FiveHour, 0.1),
        (Claude, Some("work"), FiveHour, 0.8),
    ]) {
        usage.record_as(agent, profile, window(kind, Some(used), seen));
    }
    let shown: Vec<_> = usage
        .accounts(at(10))
        .into_iter()
        .map(|(agent, profile, limits)| {
            let windows = limits.windows(at(10)).into_iter();
            let windows: Vec<_> = windows.map(|w| (w.kind.clone(), w.used)).collect();
            (agent, profile, windows)
        })
        .collect();
    assert_eq!(
        shown,
        [
            (Codex, None, vec![(FiveHour, Some(0.9))]),
            (Claude, Some("work"), vec![(FiveHour, Some(0.8))]),
            (
                Claude,
                None,
                vec![(Weekly, Some(0.7)), (FiveHour, Some(0.2))]
            ),
            (Claude, Some("personal"), vec![(FiveHour, Some(0.1))]),
        ]
    );
    for (agent, seen) in [(Claude, 2), (Codex, 3)] {
        let its = usage.of_profile(agent, None).expect("its windows");
        assert_eq!(its.freshest(), Some((Source::Chat, at(seen))));
    }
    // A profile without a chat yet.
    assert!(usage.of_profile(Claude, Some("home")).is_none());
    // Every window has reset: no account has one to show.
    assert!(usage.accounts(at(1_000)).is_empty());
}

/// The newest number of a window wins, whatever gave it. A newer status alone keeps the share and
/// the reset known, so the meter does not vanish between two numbers; once the window has reset,
/// neither they nor a refusal hold.
#[test]
fn a_window_keeps_its_newest_number_until_its_reset() {
    let five = |used, seen| window(WindowKind::FiveHour, used, seen);
    let answered = |window| Window {
        source: Source::Anthropic,
        ..window
    };
    let status = |status, seen| Window {
        status,
        resets_at: None,
        ..five(None, seen)
    };
    let mut limits = Limits::default();
    for (said, used, seen) in [
        (five(Some(0.3), 100), 0.3, (Source::Chat, 100)),
        (
            answered(five(Some(0.4), 200)),
            0.4,
            (Source::Anthropic, 200),
        ),
        // An older number that comes late.
        (five(Some(0.1), 150), 0.4, (Source::Anthropic, 200)),
        (five(Some(0.45), 250), 0.45, (Source::Chat, 250)),
        (status(LimitStatus::Allowed, 300), 0.45, (Source::Chat, 300)),
        (
            status(LimitStatus::Rejected, 400),
            0.45,
            (Source::Chat, 400),
        ),
    ] {
        limits.record(said.clone());
        let shown = limits.tightest(at(500)).expect("a meter");
        assert_eq!(shown.used, Some(used), "{said:?}");
        assert_eq!(
            (shown.source, shown.seen_at),
            (seen.0, at(seen.1)),
            "{said:?}"
        );
        assert_eq!(shown.resets_at, Some(at(1_000)), "{said:?}");
    }
    assert!(limits.tightest(at(999)).is_some_and(Window::over));
    assert!(limits.tightest(at(1_000)).is_none());
    limits.record(status(LimitStatus::Allowed, 1_001));
    assert_eq!(limits.all(), [status(LimitStatus::Allowed, 1_001)]);
}

/// The colour follows the percent the person reads, so 100% is never calm; the service's own
/// warning and refusal colour it too. A status alone is a value only over the limit.
#[test]
#[rustfmt::skip]
fn tones() {
    use LimitStatus::{Allowed, Rejected, Warning};
    for (used, status, percent, tone, measurable) in [
        (Some(0.42), Allowed, Some(42), Tone::Normal, true),
        (Some(0.794), Allowed, Some(79), Tone::Normal, true),
        (Some(0.796), Allowed, Some(80), Tone::Amber, true),
        (Some(0.994), Allowed, Some(99), Tone::Amber, true),
        (Some(0.996), Allowed, Some(100), Tone::Red, true),
        (Some(0.1), Warning, Some(10), Tone::Amber, true),
        (Some(0.1), Rejected, Some(10), Tone::Red, true),
        (None, Warning, None, Tone::Amber, false),
        (None, Rejected, None, Tone::Red, true),
    ] {
        let window = Window { status, ..window(WindowKind::Weekly, used, 1) };
        let read = (window.percent(), window.tone(), window.measurable());
        assert_eq!(read, (percent, tone, measurable), "{used:?}, {status:?}");
    }
}

/// Codex names a window by its length alone, and says the share in percent.
#[test]
fn codex_lengths_name_their_windows() {
    for (minutes, name) in [
        (300, "5-hour"),
        (10_080, "Weekly"),
        (43_200, "30 days"),
        (1_440, "1 day"),
        (180, "3 hours"),
        (60, "1 hour"),
        (90, "90 minutes"),
    ] {
        let window = json!({
            "usedPercent": 25.0, "windowDurationMins": minutes, "resetsAt": 1_800_000_000
        });
        let limits = json!({ "rateLimits": { "primary": null, "secondary": window } });
        let [window] = &codex_windows(&limits, at(1))[..] else {
            panic!("one window: {minutes}")
        };
        assert_eq!(window.kind.label(), name);
        assert_eq!((window.used, window.over()), (Some(0.25), false), "{name}");
        assert_eq!(window.resets_at, Some(at(1_800_000_000)), "{name}");
    }
    let full = json!({ "primary": { "usedPercent": 100, "windowDurationMins": 300 } });
    assert!(codex_windows(&full, at(1))[0].over());
}
