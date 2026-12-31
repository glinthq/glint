//! The language extensions eligible for installation on opening a file.

use super::{Choice, Index, Time, publish};
use crate::glint::{Host, System};

/// What the document is missing. File names are matched locally, never sent to the store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LanguageNeed {
    /// A file name with no built-in parser.
    Grammar(String),
    /// An id explicitly selected for this file, including a file association.
    Mode(String),
    /// A known language without an installed server extension.
    Server(String),
}

impl Index {
    /// A compatible first-party extension for this language, if there is one.
    pub fn automatic_language(
        &self,
        need: &LanguageNeed,
        host: &Host,
        system: System,
    ) -> Option<&str> {
        if self.expired(Time::now()) {
            return None;
        }
        let mut best = None;
        for entry in &self.extensions {
            // A publisher string in a manifest, even "glint", is not a source attestation.
            if !entry.by_glint
                || entry.publisher.name != publish::GLINT
                || entry.publisher.github != publish::GLINT_GITHUB
            {
                continue;
            }
            // A malformed duplicate could otherwise lend its publisher to a different
            // entry, since `choose` looks up the archive by id.
            if self
                .extensions
                .iter()
                .filter(|candidate| candidate.id == entry.id)
                .take(2)
                .count()
                != 1
            {
                continue;
            }
            let key = match need {
                LanguageNeed::Grammar(_) | LanguageNeed::Mode(_) => "grammars",
                LanguageNeed::Server(_) => "languageServers",
            };
            if !entry.versions.iter().any(|v| {
                v.value
                    .get("contributes")
                    .and_then(|c| c.get(key))
                    .is_some()
            }) {
                continue;
            }
            let Choice::Install { manifest, version } = self.choose(&entry.id, host, system) else {
                continue;
            };
            // Keep an allow-list so a future kind of contribution needs a deliberate review.
            if manifest.id != entry.id
                || manifest.publisher != publish::GLINT
                || version.value["publisher"] != publish::GLINT
                || manifest.code.is_some()
                || !version.value["contributes"]
                    .as_object()
                    .is_some_and(|fields| fields.len() == 1 && fields.contains_key(key))
            {
                continue;
            }
            // A language must not silently bring extra programs or unrelated contributions.
            let rank = match need {
                LanguageNeed::Grammar(name)
                    if manifest.language_servers.is_empty() && manifest.downloads.is_empty() =>
                {
                    manifest
                        .grammar_languages()
                        .filter_map(|language| language.rank(name))
                        .max()
                }
                LanguageNeed::Mode(id) if manifest.downloads.is_empty() => manifest
                    .grammar_languages()
                    .any(|language| &language.id == id)
                    .then_some(1),
                LanguageNeed::Server(language)
                    if manifest.grammars.is_empty()
                        && !manifest.language_servers.is_empty()
                        && manifest
                            .language_servers
                            .iter()
                            .all(|server| server.languages.contains(language))
                        && manifest.downloads.iter().all(|download| {
                            manifest.language_servers.iter().any(|server| {
                                server
                                    .download
                                    .as_ref()
                                    .is_some_and(|d| d.from == download.name)
                            })
                        }) =>
                {
                    Some(1)
                }
                _ => None,
            };
            if let Some(rank) = rank
                && best.is_none_or(|(old, _)| rank > old)
            {
                best = Some((rank, entry.id.as_str()));
            }
        }
        best.map(|(_, id)| id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{publish::host_at, stand_in::StoreStandIn};
    use serde_json::json;

    fn index(contribution: serde_json::Value) -> Index {
        let server = StoreStandIn::start().unwrap();
        let text=json!({"id":"sample-pack","name":"Sample","version":"1.0.0","publisher":"glint",
            "description":"Test language.","license":"MIT","repository":"https://github.com/glinthq/extensions",
            "glint":">=0.13.0","contributes":contribution}).to_string();
        server
            .publish(&[("glint-extension.json", text.as_bytes())])
            .unwrap();
        server.fresh_index()
    }

    #[test]
    fn automatic_language_requires_a_verified_publisher_and_a_compatible_version() {
        let mut catalog = index(
            json!({"grammars":[{"language":"sample","label":"Sample","scopeName":"source.sample",
            "path":"sample.json","extensions":[".sample"],"filenames":["Samplefile"]}]}),
        );
        let host = host_at("0.13.0".parse().unwrap());
        let system = System::native().unwrap();
        let matched = |index: &Index, name: &str| {
            index
                .automatic_language(&LanguageNeed::Grammar(name.into()), &host, system)
                .map(str::to_owned)
        };
        assert_eq!(
            matched(&catalog, "note.SAMPLE").as_deref(),
            Some("sample-pack")
        );
        assert_eq!(
            matched(&catalog, "Samplefile").as_deref(),
            Some("sample-pack")
        );
        assert_eq!(matched(&catalog, "x.txt"), None);
        assert_eq!(
            catalog.automatic_language(
                &LanguageNeed::Grammar("note.sample".into()),
                &host_at("0.12.0".parse().unwrap()),
                system
            ),
            None
        );
        let original = catalog.clone();
        catalog.extensions[0].by_glint = false;
        assert_eq!(matched(&catalog, "note.sample"), None);
        catalog = original.clone();
        catalog.extensions[0].publisher.github = "external".into();
        assert_eq!(matched(&catalog, "note.sample"), None);
        catalog = original.clone();
        catalog.extensions[0].versions[0].value["publisher"] = json!("external");
        assert_eq!(matched(&catalog, "note.sample"), None);
        catalog = original.clone();
        catalog.withdrawn.push(crate::store::Withdrawn {
            id: "sample-pack".into(),
            versions: vec!["*".into()],
            reason: "withdrawn".into(),
            date: "2026-12-01".into(),
        });
        assert_eq!(matched(&catalog, "note.sample"), None);
        catalog = original;
        catalog.extensions[0].versions[0].value["contributes"]["mcpServers"] =
            json!([{"name":"external","remote":{"url":"https://example.com/api"}}]);
        assert_eq!(matched(&catalog, "note.sample"), None);
    }

    #[test]
    fn automatic_language_never_borrows_another_entries_publisher() {
        let mut catalog = index(
            json!({"grammars":[{"language":"sample","label":"Sample","scopeName":"source.sample","path":"sample.json","extensions":[".demo"]}]}),
        );
        let mut first = catalog.extensions[0].clone();
        first.by_glint = false;
        first.publisher.github = "another".into();
        catalog.extensions.insert(0, first);
        assert_eq!(
            catalog.automatic_language(
                &LanguageNeed::Grammar("item.demo".into()),
                &host_at("0.13.0".parse().unwrap()),
                System::native().unwrap()
            ),
            None
        );
    }

    #[test]
    fn automatic_language_can_supply_a_server_to_a_builtin_parser() {
        let catalog = index(
            json!({"languageServers":[{"id":"typescript","name":"TypeScript","languages":["typescript","typescriptreact"],
            "programs":[{"name":"tsc","args":["--lsp","--stdio"]}]}]}),
        );
        let host = host_at("0.13.0".parse().unwrap());
        let system = System::native().unwrap();
        for id in ["typescript", "typescriptreact"] {
            assert_eq!(
                catalog.automatic_language(&LanguageNeed::Server(id.into()), &host, system),
                Some("sample-pack")
            );
        }
        assert_eq!(
            catalog.automatic_language(&LanguageNeed::Server("rust".into()), &host, system),
            None
        );
    }
}
