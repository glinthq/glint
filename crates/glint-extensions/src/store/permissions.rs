//! What an update asks for beyond what the person accepted. Two versions' permission sentences are
//! compared by identity: a new host, a new package, repository or asset on the same host, a new
//! program, a new kind of contribution is new; a new version or size of the same thing is not.

use crate::glint::permissions::Sentence;

/// A permission sentence and whether it is new since the version accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marked {
    /// The sentence.
    pub sentence: Sentence,
    /// Whether its identity is not among those accepted: the detail marks it
    /// "new".
    pub new: bool,
}

/// The sentences of `next` whose identity is not in `accepted` (the
/// identities recorded when the installed version was accepted).
pub fn new_sentences<'a>(accepted: &[String], next: &'a [Sentence]) -> Vec<&'a Sentence> {
    next.iter()
        .filter(|sentence| !accepted.contains(&sentence.identity))
        .collect()
}

/// `next`'s sentences, each marked new or not against `accepted`.
pub fn mark(accepted: &[String], next: &[Sentence]) -> Vec<Marked> {
    next.iter()
        .map(|sentence| Marked {
            new: !accepted.contains(&sentence.identity),
            sentence: sentence.clone(),
        })
        .collect()
}

/// The identities of `sentences`.
pub fn identities(sentences: &[Sentence]) -> Vec<String> {
    sentences.iter().map(|s| s.identity.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glint::download::System;
    use crate::glint::manifest::Manifest;
    use crate::glint::permissions::sentences;
    use crate::glint::test_host;
    use crate::tools::Arch;
    use glint_l10n::Locale;
    use glint_platform::Platform;
    use std::path::Path;

    const SHA512: &str = "sha512-gowzar9MwS/aRWp6f3a4KUqzRjAZjOsmGNCM6LcTgXum+dBfgsBVMN+AgvOCCbguXyick6LJhpBszxMebJ8syA==";
    const SHA256: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn system() -> System {
        System::new(Platform::Mac, Arch::Aarch64)
    }

    /// The sentences of a manifest with `downloads` and `contributes`.
    fn said(downloads: &str, contributes: &str) -> Vec<Sentence> {
        let text = format!(
            r#"{{ "id": "notes", "name": "Notes", "version": "1.0.0", "publisher": "me",
               "description": "Notes.", "license": "MIT", "repository": "https://example.com/notes",
               "glint": ">=0.5.0", "contributes": {{ {contributes} }}, "downloads": {{ {downloads} }} }}"#
        );
        let manifest = Manifest::parse(Path::new(""), &text, &test_host()).expect("manifest");
        sentences(&manifest, system(), &test_host(), &|_| None)
    }

    fn npm(package: &str, version: &str) -> String {
        format!(
            r#""ls": {{ "npm": "{package}", "version": "{version}", "program": "bin/ls", "integrity": {{ "macos-aarch64": "{SHA512}" }} }}"#
        )
    }

    fn github(repository: &str, tag: &str, file: &str) -> String {
        format!(
            r#""ls": {{ "github": "{repository}", "tag": "{tag}", "assets": {{ "macos-aarch64": {{ "file": "{file}", "sha256": "{SHA256}", "program": "ls" }} }} }}"#
        )
    }

    const SERVER: &str = r#""languageServers": [{ "id": "notes-ls", "name": "Notes", "languages": ["markdown"], "download": { "from": "ls", "args": [] } }]"#;
    const THEMES: &str =
        r#""themes": [{ "label": "Notes Dark", "uiTheme": "vs-dark", "path": "dark.json" }]"#;
    const SNIPPETS: &str = r#""snippets": [{ "language": "markdown", "path": "notes.json" }]"#;

    fn more(old: &[Sentence], new: &[Sentence]) -> Vec<String> {
        new_sentences(&identities(old), new)
            .into_iter()
            .map(|s| s.identity.clone())
            .collect()
    }

    /// A new host, a new package or repository on the same host, a new program, a new contribution
    /// kind are each found; a new version of the same thing is not.
    #[test]
    fn new_identities_are_found() {
        let first = said(&npm("notes-ls-{npm-os}-{npm-cpu}", "1.0.0"), SERVER);

        // A new version of the same package: nothing new.
        let bumped = said(&npm("notes-ls-{npm-os}-{npm-cpu}", "1.1.0"), SERVER);
        assert_ne!(first, bumped, "the sentences name the version");
        assert!(
            more(&first, &bumped).is_empty(),
            "{:?}",
            more(&first, &bumped)
        );

        // Another package on the same host.
        let moved = said(&npm("other-ls-{npm-os}-{npm-cpu}", "1.0.0"), SERVER);
        assert!(
            more(&first, &moved)
                .contains(&"download registry.npmjs.org other-ls-darwin-arm64".to_string()),
            "{:?}",
            more(&first, &moved)
        );

        // Another host.
        let elsewhere = said(&github("notes/ls", "1.0.0", "ls-1.0.0.tar.gz"), SERVER);
        assert!(
            more(&first, &elsewhere)
                .iter()
                .any(|identity| identity.starts_with("download github.com notes/ls")),
            "{:?}",
            more(&first, &elsewhere)
        );

        // A GitHub release: a new tag of the same asset is not new; another
        // repository on github.com is.
        let release = said(&github("notes/ls", "1.0.0", "ls-1.0.0.tar.gz"), SERVER);
        let next_release = said(&github("notes/ls", "1.1.0", "ls-1.1.0.tar.gz"), SERVER);
        assert!(
            more(&release, &next_release).is_empty(),
            "{:?}",
            more(&release, &next_release)
        );
        let fork = said(&github("someone/ls", "1.1.0", "ls-1.1.0.tar.gz"), SERVER);
        assert!(!more(&release, &fork).is_empty());

        // A new program: the server also runs a program from PATH.
        let with_program = said(
            &npm("notes-ls-{npm-os}-{npm-cpu}", "1.0.0"),
            r#""languageServers": [{ "id": "notes-ls", "name": "Notes", "languages": ["markdown"],
                "programs": [{ "name": "notes-ls", "args": [] }], "download": { "from": "ls", "args": [] } }]"#,
        );
        assert_eq!(
            more(&first, &with_program),
            vec!["runs notes-ls as a language server".to_string()]
        );

        // A new kind of contribution.
        let themed = said(
            &npm("notes-ls-{npm-os}-{npm-cpu}", "1.0.0"),
            &format!("{SERVER}, {THEMES}"),
        );
        assert_eq!(more(&first, &themed), vec!["color themes".to_string()]);
        let snippets = said(
            &npm("notes-ls-{npm-os}-{npm-cpu}", "1.0.0"),
            &format!("{SERVER}, {THEMES}, {SNIPPETS}"),
        );
        assert_eq!(more(&themed, &snippets), vec!["snippets".to_string()]);

        // Marks say which.
        let marked = mark(&identities(&first), &themed);
        assert_eq!(marked.iter().filter(|m| m.new).count(), 1);
        assert!(
            marked
                .iter()
                .any(|m| m.new && m.sentence.text(Locale::En).starts_with("Color themes"))
        );
    }
}
