//! What the store's check does for the extensions installed from it: a newer version this Glint
//! runs with no new permission is installed without a word (with `extensions.autoUpdate`), one that
//! asks for more waits for the person, and a withdrawn version is left even with auto-update off. A
//! folder extension of the same id is the author's own and is never touched; only records from the
//! store are planned. A tool an earlier Glint installed counts as older than any version in the
//! store, whatever its number, which is the program's own.

use super::index::{Choice, Index};
use super::permissions;
use crate::glint::download::System;
use crate::glint::installed::{Origin, Record};
use crate::glint::manifest::Host;
use crate::glint::permissions::{Sentence, sentences};

/// One thing the check does for one extension.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Install `to` without a word.
    Update {
        /// The extension.
        id: String,
        /// Its name.
        name: String,
        /// The version installed.
        from: String,
        /// The version to install.
        to: String,
    },
    /// `to` waits for Update: `extensions.autoUpdate` is off.
    Waits {
        /// The extension.
        id: String,
        /// Its name.
        name: String,
        /// The version installed.
        from: String,
        /// The version waiting.
        to: String,
    },
    /// `to` asks for more than the person accepted: it waits for their OK.
    AsksForMore {
        /// The extension.
        id: String,
        /// Its name.
        name: String,
        /// The version installed.
        from: String,
        /// The version waiting.
        to: String,
        /// The sentences with a new identity.
        new: Vec<Sentence>,
    },
    /// The installed version is withdrawn, and `to` asks for nothing new:
    /// Glint moves to it.
    LeaveWithdrawn {
        /// The extension.
        id: String,
        /// Its name.
        name: String,
        /// The version installed (withdrawn).
        from: String,
        /// The version to install.
        to: String,
        /// Why it was withdrawn.
        reason: String,
    },
    /// The installed version is withdrawn and `to` asks for more: the
    /// extension is uninstalled all the same, and Review is offered on `to`.
    RemoveThenReview {
        /// The extension.
        id: String,
        /// Its name.
        name: String,
        /// Why it was withdrawn.
        reason: String,
        /// The version offered for review.
        to: String,
        /// Its sentences with a new identity.
        new: Vec<Sentence>,
    },
    /// The installed version is withdrawn and there is nothing to move to:
    /// the extension is uninstalled.
    Remove {
        /// The extension.
        id: String,
        /// Its name.
        name: String,
        /// Why it was withdrawn.
        reason: String,
    },
}

impl Step {
    /// The extension it is about.
    pub fn id(&self) -> &str {
        match self {
            Step::Update { id, .. }
            | Step::Waits { id, .. }
            | Step::AsksForMore { id, .. }
            | Step::LeaveWithdrawn { id, .. }
            | Step::RemoveThenReview { id, .. }
            | Step::Remove { id, .. } => id,
        }
    }
}

/// What the check does for each extension `records` says came from the
/// store, against `index`, on this Glint (`host`) and `system`.
/// `auto_update` is `extensions.autoUpdate`.
pub fn plan(
    index: &Index,
    records: &[Record],
    host: &Host,
    system: System,
    auto_update: bool,
) -> Vec<Step> {
    let mut steps = Vec::new();
    for record in records.iter().filter(|r| r.origin == Origin::Store) {
        let id = record.id.clone();
        // An earlier Glint's: older than any version in the store.
        let installed = semver::Version::parse(&record.version)
            .ok()
            .filter(|_| !record.earlier);
        let next = match index.choose(&record.id, host, system) {
            Choice::Install { version, manifest }
                if version.semver().is_some()
                    && installed
                        .as_ref()
                        .is_none_or(|installed| version.semver().as_ref() > Some(installed)) =>
            {
                let size_of = |name: &str| version.download_size(name, system);
                let said = sentences(&manifest, system, host, &size_of);
                let new: Vec<Sentence> = permissions::new_sentences(&record.accepted, &said)
                    .into_iter()
                    .cloned()
                    .collect();
                Some((version.version.clone(), manifest.name.clone(), new))
            }
            _ => None,
        };
        let name = next
            .as_ref()
            .map(|(_, name, _)| name.clone())
            .or_else(|| index.entry(&record.id).map(|e| e.name().to_string()))
            .unwrap_or_else(|| record.id.clone());
        let from = record.version.clone();
        // An earlier Glint's version is its program's, not a version of the
        // extension: only a withdrawal of every version covers it.
        let version_asked = if record.earlier { "*" } else { &record.version };
        match (index.withdrawn(&record.id, version_asked), next) {
            (Some(withdrawn), Some((to, _, new))) if new.is_empty() => {
                steps.push(Step::LeaveWithdrawn {
                    id,
                    name,
                    from,
                    to,
                    reason: withdrawn.reason.clone(),
                });
            }
            (Some(withdrawn), Some((to, _, new))) => steps.push(Step::RemoveThenReview {
                id,
                name,
                reason: withdrawn.reason.clone(),
                to,
                new,
            }),
            (Some(withdrawn), None) => steps.push(Step::Remove {
                id,
                name,
                reason: withdrawn.reason.clone(),
            }),
            (None, Some((to, _, new))) if !new.is_empty() => steps.push(Step::AsksForMore {
                id,
                name,
                from,
                to,
                new,
            }),
            (None, Some((to, _, _))) if auto_update => {
                steps.push(Step::Update { id, name, from, to })
            }
            (None, Some((to, _, _))) => steps.push(Step::Waits { id, name, from, to }),
            (None, None) => {}
        }
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::super::index::tests::{december_first, entry, manifest, payload, version};
    use super::super::index::{signed_file, verify};
    use super::super::key::SecretKey;
    use super::*;
    use crate::glint::test_host;
    use crate::tools::Arch;
    use glint_platform::Platform;
    use serde_json::json;

    const THEMES: &str = r#", "contributes": { "themes": [{ "label": "Dark", "uiTheme": "vs-dark", "path": "dark.json" }] }"#;
    const MORE: &str = r#", "contributes": { "themes": [{ "label": "Dark", "uiTheme": "vs-dark", "path": "dark.json" }],
        "snippets": [{ "language": "markdown", "path": "notes.json" }] }"#;

    fn record(id: &str, version: &str, origin: Origin) -> Record {
        Record {
            id: id.into(),
            version: version.into(),
            origin,
            accepted: vec!["color themes".into()],
            earlier: false,
        }
    }

    /// A tool an earlier Glint installed is older than any version in the store, whatever its
    /// number; a withdrawal of one of the extension's versions does not touch it, of every version
    /// does.
    #[test]
    fn an_earlier_glints_tool_is_older_than_the_store() {
        let now = december_first();
        let text = payload(
            1,
            now,
            vec![
                entry(
                    "prettier",
                    false,
                    vec![version(
                        manifest("prettier", "1.0.0", ">=0.5.0", THEMES),
                        now,
                    )],
                ),
                entry(
                    "biome",
                    false,
                    vec![version(manifest("biome", "1.0.0", ">=0.5.0", THEMES), now)],
                ),
            ],
            vec![
                // A version of the extension that happens to be the tool's.
                json!({ "id": "prettier", "versions": ["3.7.4"], "reason": "x", "date": "2026-12-03" }),
                json!({ "id": "biome", "versions": ["*"], "reason": "It stole.", "date": "2026-12-03" }),
            ],
        );
        let key = SecretKey::generate().expect("key");
        let index = verify(&signed_file(&text, &key), &key.public_key()).expect("index");
        let earlier = |id: &str, version: &str| Record {
            earlier: true,
            ..record(id, version, Origin::Store)
        };
        let records = [earlier("prettier", "3.7.4"), earlier("biome", "2.2.0")];
        let planned = |auto_update| plan(&index, &records, &test_host(), system(), auto_update);
        assert!(
            matches!(
                &planned(true)[..],
                [
                    Step::Update { id, to, .. },
                    Step::Remove { id: gone, .. },
                ] if id == "prettier" && to == "1.0.0" && gone == "biome"
            ),
            "{:?}",
            planned(true)
        );
        assert!(
            matches!(&planned(false)[0], Step::Waits { id, .. } if id == "prettier"),
            "{:?}",
            planned(false)
        );
        // Not marked, its 3.7.4 is newer than the store's: nothing happens.
        let newer = [record("prettier", "3.7.4", Origin::Store)];
        assert!(
            plan(&index, &newer, &test_host(), system(), true)
                .iter()
                .all(|step| !matches!(step, Step::Update { .. } | Step::Waits { .. }))
        );
    }

    fn system() -> System {
        System::new(Platform::Mac, Arch::Aarch64)
    }

    #[test]
    fn editable_views_wait_for_review_and_the_right_glint() {
        let now = december_first();
        let old = manifest(
            "board",
            "1.0.0",
            ">=0.12.0",
            r#",
            "code": { "api": "0.2", "wasm": "extension.wasm" },
            "contributes": { "views": [
                { "id": "board.view", "title": "Board", "files": ["*.board"] }
            ] }"#,
        );
        let mut next = old.clone();
        next["version"] = json!("1.1.0");
        next["glint"] = json!(">=0.13.0");
        next["code"]["api"] = json!("0.3");
        next["contributes"]["views"][0]["edits"] = json!(true);
        let versions = vec![version(next, now), version(old, now)];
        let text = payload(1, now, vec![entry("board", false, versions)], vec![]);
        let key = SecretKey::generate().expect("key");
        let index = verify(&signed_file(&text, &key), &key.public_key()).expect("index");
        let mut host = Host::new(semver::Version::new(0, 12, 0), Vec::new());
        let Choice::Install { version, manifest } = index.choose("board", &host, system()) else {
            panic!("the last compatible version");
        };
        assert_eq!(version.version, "1.0.0");
        let mut installed = record("board", "1.0.0", Origin::Store);
        installed.accepted =
            permissions::identities(&sentences(&manifest, system(), &host, &|_| None));
        host.version = semver::Version::new(0, 13, 0);
        let steps = plan(&index, &[installed], &host, system(), true);
        assert!(
            matches!(&steps[..], [Step::AsksForMore { new, to, .. }]
            if to == "1.1.0" && new.len() == 1 && new[0].identity == "edits *.board"),
            "{steps:?}"
        );
    }

    #[test]
    fn plans_updates_waits_and_withdrawals() {
        let now = december_first();
        let text = payload(
            1,
            now,
            vec![
                entry(
                    "same",
                    false,
                    vec![version(manifest("same", "1.1.0", ">=0.5.0", THEMES), now)],
                ),
                entry(
                    "more",
                    false,
                    vec![version(manifest("more", "1.1.0", ">=0.5.0", MORE), now)],
                ),
                entry(
                    "future",
                    false,
                    vec![version(manifest("future", "2.0.0", ">=0.9.0", THEMES), now)],
                ),
                entry(
                    "bad",
                    false,
                    vec![
                        version(manifest("bad", "1.1.0", ">=0.5.0", THEMES), now),
                        version(manifest("bad", "1.0.0", ">=0.5.0", THEMES), now),
                    ],
                ),
                entry(
                    "worse",
                    false,
                    vec![
                        version(manifest("worse", "1.1.0", ">=0.5.0", MORE), now),
                        version(manifest("worse", "1.0.0", ">=0.5.0", THEMES), now),
                    ],
                ),
                entry(
                    "gone",
                    false,
                    vec![version(manifest("gone", "1.0.0", ">=0.5.0", THEMES), now)],
                ),
            ],
            vec![
                json!({ "id": "bad", "versions": ["1.0.0"], "reason": "It broke Glint.", "date": "2026-12-03" }),
                json!({ "id": "worse", "versions": ["1.0.0"], "reason": "It stole.", "date": "2026-12-03" }),
                json!({ "id": "gone", "versions": ["*"], "reason": "It destroyed files.", "date": "2026-12-03" }),
            ],
        );
        let key = SecretKey::generate().expect("key");
        let index = verify(&signed_file(&text, &key), &key.public_key()).expect("index");
        let records = vec![
            record("same", "1.0.0", Origin::Store),
            record("more", "1.0.0", Origin::Store),
            record("future", "1.0.0", Origin::Store),
            record("bad", "1.0.0", Origin::Store),
            record("worse", "1.0.0", Origin::Store),
            record("gone", "1.0.0", Origin::Store),
            record("gone", "0.1.0", Origin::Folder("/home/me/gone".into())),
        ];
        let steps = plan(&index, &records, &test_host(), system(), true);
        let short: Vec<(String, &str)> = steps
            .iter()
            .map(|step| {
                let kind = match step {
                    Step::Update { .. } => "update",
                    Step::Waits { .. } => "waits",
                    Step::AsksForMore { .. } => "asks",
                    Step::LeaveWithdrawn { .. } => "leave",
                    Step::RemoveThenReview { .. } => "remove-review",
                    Step::Remove { .. } => "remove",
                };
                (step.id().to_string(), kind)
            })
            .collect();
        assert_eq!(
            short,
            vec![
                ("same".to_string(), "update"),
                ("more".to_string(), "asks"),
                ("bad".to_string(), "leave"),
                ("worse".to_string(), "remove-review"),
                ("gone".to_string(), "remove"),
            ],
            "a version needing a newer Glint is left; a folder extension is not planned"
        );
        let Some(Step::AsksForMore { new, .. }) = steps.iter().find(|s| s.id() == "more") else {
            panic!("more asks");
        };
        assert_eq!(
            new.iter().map(|s| s.identity.as_str()).collect::<Vec<_>>(),
            vec!["snippets"]
        );

        // With auto-update off, the plain update waits; withdrawals act all the same.
        let steps = plan(&index, &records, &test_host(), system(), false);
        assert!(
            steps
                .iter()
                .any(|s| matches!(s, Step::Waits { id, .. } if id == "same"))
        );
        assert!(
            steps
                .iter()
                .any(|s| matches!(s, Step::LeaveWithdrawn { id, .. } if id == "bad"))
        );
        assert!(
            steps
                .iter()
                .any(|s| matches!(s, Step::Remove { id, .. } if id == "gone"))
        );
    }
}
