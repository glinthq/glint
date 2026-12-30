//! What the Release Notes tab shows, apart from how it is drawn (`items/release_notes.rs`): the
//! updater makes one.

use glint_update::Version;
use glint_update::notes::{Notes, VersionNotes};

/// What the tab shows, apart from how it is drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotesPage {
    /// The versions to list, newest first.
    pub notes: Notes,
    /// The version that runs.
    pub running: Version,
    /// An update installed on disk that a restart runs.
    pub pending: Option<Version>,
    /// The version the person ran before the running one, when this one came
    /// as an update.
    pub updated_from: Option<Version>,
    /// The version shown on the right.
    pub selected: Version,
}

impl NotesPage {
    /// A page showing `selected` (the first listed version when `notes` lacks
    /// it).
    pub fn new(
        notes: Notes,
        running: Version,
        pending: Option<Version>,
        updated_from: Option<Version>,
        selected: Version,
    ) -> Self {
        let mut page = Self {
            selected: selected.clone(),
            notes,
            running,
            pending,
            updated_from,
        };
        if !page.select(&selected)
            && let Some(first) = page.notes.versions.first()
        {
            page.selected = first.version.clone();
        }
        page
    }

    /// Shows `version` on the right; `false` when it is not listed.
    pub fn select(&mut self, version: &Version) -> bool {
        let listed = self.notes.get(version).is_some();
        if listed {
            self.selected = version.clone();
        }
        listed
    }

    /// The notes on the right.
    pub fn shown(&self) -> Option<&VersionNotes> {
        self.notes.get(&self.selected)
    }

    /// Whether `version` came with the latest update: newer than the running
    /// one while an update waits, newer than the version before otherwise.
    pub fn is_new(&self, version: &Version) -> bool {
        match (&self.pending, &self.updated_from) {
            (Some(_), _) => *version > self.running,
            (None, Some(from)) => version > from,
            (None, None) => false,
        }
    }

    /// The line above the version's title.
    pub fn kicker(&self, version: &Version) -> String {
        if *version > self.running {
            "New version".into()
        } else if *version == self.running {
            match &self.updated_from {
                Some(from) => format!("Updated from {from}"),
                None => "Current version".into(),
            }
        } else {
            "Earlier version".into()
        }
    }

    /// Whether `version` is the newest listed one (its card has the accent).
    pub fn is_top(&self, version: &Version) -> bool {
        self.notes
            .versions
            .first()
            .is_some_and(|first| first.version == *version)
    }

    /// Whether `version`'s card offers the restart: it is the update that waits.
    pub fn offers_restart(&self, version: &Version) -> bool {
        self.pending.as_ref() == Some(version)
    }

    /// Whether "In detail" is drawn under the card: the shown version has a
    /// detail.
    pub fn shows_detail(&self) -> bool {
        self.shown().is_some_and(|notes| !notes.detail.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTES: &str = "## 0.3.0 — 2026-11-25\n\n- **Language servers:** Rename.\n\nIn detail.\n\n## 0.2.0 — 2026-11-24\n\n- **Linters:** ESLint.\n\n## 0.1.0 — 2026-11-20\n\n- **First release:** Islands.\n";

    #[test]
    fn the_page_says_what_each_version_is() {
        let notes = glint_update::notes::parse(NOTES).expect("notes");
        let v = |text: &str| Version::parse(text).expect("version");
        let earlier = ("Earlier version", false, false);
        // The version that runs, the update that waits, the version before; then what is said of
        // each version, the newest first: the line above it, whether it is new, the restart.
        for (running, pending, before, said) in [
            (
                "0.3.0",
                None,
                Some("0.1.0"),
                [
                    ("Updated from 0.1.0", true, false),
                    ("Earlier version", true, false),
                    earlier,
                ],
            ),
            (
                "0.2.0",
                Some("0.3.0"),
                Some("0.1.0"),
                [
                    ("New version", true, true),
                    ("Updated from 0.1.0", false, false),
                    earlier,
                ],
            ),
            (
                "0.3.0",
                None,
                None,
                [("Current version", false, false), earlier, earlier],
            ),
        ] {
            let (waits, from) = (pending.map(v), before.map(v));
            let page = NotesPage::new(notes.clone(), v(running), waits, from, v("0.3.0"));
            for (ix, (notes, said)) in page.notes.versions.iter().zip(said).enumerate() {
                let version = &notes.version;
                let (kicker, new) = (page.kicker(version), page.is_new(version));
                let of_it = (kicker.as_str(), new, page.offers_restart(version));
                let case = format!("{version} while {running} runs");
                assert_eq!(of_it, said, "{case}");
                assert_eq!(page.is_top(version), ix == 0, "{case}");
            }
        }

        let mut page = NotesPage::new(notes, v("0.3.0"), None, None, v("0.2.5"));
        assert_eq!(page.selected, v("0.3.0"), "0.2.5 is not listed");
        for (picked, listed, shown, detail) in [
            ("0.3.0", true, "0.3.0", "In detail."),
            ("0.1.0", true, "0.1.0", ""),
            ("9.9.9", false, "0.1.0", ""),
        ] {
            assert_eq!(page.select(&v(picked)), listed, "{picked}");
            let notes = page.shown().expect("a version is shown");
            let of_it = (&notes.version, notes.detail.as_str());
            assert_eq!(of_it, (&v(shown), detail), "{picked}");
            assert_eq!(page.shows_detail(), !detail.is_empty(), "{picked}");
        }
    }
}
