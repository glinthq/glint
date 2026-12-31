//! How the parts of a chat that serde cannot write by itself go into a chat's record
//! ([`crate::remote_chat`]): a moment on this run's clock, and a path.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use glint_platform::num::saturate;

/// `moment` as milliseconds since 1970: the clock an [`Instant`] is read from means nothing in the
/// next run.
fn to_millis(moment: Instant) -> u64 {
    let (now, today) = (Instant::now(), SystemTime::now());
    let at = match now.checked_duration_since(moment) {
        Some(ago) => today.checked_sub(ago),
        None => today.checked_add(moment.saturating_duration_since(now)),
    };
    millis(at.unwrap_or(today))
}

/// The moment `at` milliseconds since 1970 on this run's clock; now for one the clock does not
/// reach back to.
fn from_millis(at: u64) -> Instant {
    let (now, today) = (Instant::now(), millis(SystemTime::now()));
    let moment = match today.checked_sub(at) {
        Some(ago) => now.checked_sub(Duration::from_millis(ago)),
        None => now.checked_add(Duration::from_millis(at.saturating_sub(today))),
    };
    moment.unwrap_or(now)
}

/// `time` as milliseconds since 1970.
pub(crate) fn millis(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map(|since| saturate(since.as_millis()))
        .unwrap_or_default()
}

/// An `Option<Instant>` (`#[serde(with = "saved::moment")]`).
pub(crate) mod moment {
    use std::time::Instant;

    use serde::{Deserialize as _, Deserializer, Serialize as _, Serializer};

    pub(crate) fn serialize<S: Serializer>(
        moment: &Option<Instant>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        moment.map(super::to_millis).serialize(serializer)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Instant>, D::Error> {
        Ok(Option::deserialize(deserializer)?.map(super::from_millis))
    }
}

/// Entries with the moment each began (`#[serde(with = "saved::moments")]`).
pub(crate) mod moments {
    use std::time::Instant;

    use serde::{Deserialize as _, Deserializer, Serializer};

    use crate::thread::EntryId;

    pub(crate) fn serialize<S: Serializer>(
        moments: &[(EntryId, Instant)],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(moments.iter().map(|(id, at)| (id, super::to_millis(*at))))
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<(EntryId, Instant)>, D::Error> {
        let moments = Vec::<(EntryId, u64)>::deserialize(deserializer)?;
        Ok(moments
            .into_iter()
            .map(|(id, at)| (id, super::from_millis(at)))
            .collect())
    }
}

/// A path as text (`#[serde(with = "saved::path")]`): serde refuses one that is not Unicode, and a
/// chat's whole record would fail over one attachment.
pub(crate) mod path {
    use std::path::{Path, PathBuf};

    use serde::{Deserialize as _, Deserializer, Serializer};

    pub(crate) fn serialize<S: Serializer>(path: &Path, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&path.to_string_lossy())
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<PathBuf, D::Error> {
        String::deserialize(deserializer).map(PathBuf::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A moment survives to the next run's clock, past ones and those to come.
    #[test]
    fn a_moment_keeps_its_distance_from_now() {
        let now = Instant::now();
        let hour = Duration::from_secs(3600);
        let near = |a: Instant, b: Instant| {
            a.max(b).saturating_duration_since(a.min(b)) < Duration::from_secs(5)
        };
        for moment in [now, now - Duration::from_secs(90), now + hour] {
            assert!(near(from_millis(to_millis(moment)), moment), "{moment:?}");
        }
        // Long before this machine was started: a clock that cannot say so says now.
        assert!(from_millis(0) <= Instant::now());
    }
}
