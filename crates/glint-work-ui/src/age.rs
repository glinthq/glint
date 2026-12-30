//! How old something is, or how long it took, in a few characters.

use std::time::{Duration, SystemTime};

use glint_l10n::tr;
use glint_platform::num::saturate;

/// A duration in a few characters, as the chats' ages say them.
pub(crate) fn duration(d: Duration, locale: glint_l10n::Locale) -> String {
    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    match d.as_secs() {
        s if s < MINUTE => tr!(locale, "now", in "age").to_string(),
        s if s < HOUR => tr!(locale, "{n}m", n = s / MINUTE),
        s if s < DAY => tr!(locale, "{n}h", n = s / HOUR),
        s => tr!(locale, "{n}d", n = s / DAY),
    }
}

/// A past chat's age.
pub(crate) fn age(modified: SystemTime, now: SystemTime, locale: glint_l10n::Locale) -> String {
    duration(now.duration_since(modified).unwrap_or_default(), locale)
}

/// When a role finished: its time of day today, else how long ago.
pub(crate) fn when(at: SystemTime, now: SystemTime, locale: glint_l10n::Locale) -> String {
    let today = now
        .duration_since(at)
        .is_ok_and(|ago| ago.as_secs() < 12 * 60 * 60);
    if today {
        clock(at)
    } else {
        crate::list_age(at, now, locale)
    }
}

/// Its time of day here ("14:20").
pub(crate) fn clock(at: SystemTime) -> String {
    let secs = at
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| saturate::<i64>(d.as_secs()));
    glint_tasks::schedule::local_of(secs, &glint_tasks::schedule::LocalZone)
        .format("%H:%M")
        .to_string()
}
