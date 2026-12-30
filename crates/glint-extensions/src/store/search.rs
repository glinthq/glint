//! Search over the store's index, in Glint, as the person types: by name, id, description,
//! keywords, the languages an extension serves and a connector's tools, so typing "tsx" finds
//! TypeScript. With nothing typed, Glint's own extensions come first, then the rest by name.

use super::index::{Entry, Index};
use crate::glint::manifest::Host;

/// How well one field matched a word: lower is better.
fn rank(field: &str, word: &str, whole: u32, prefix: u32, inside: u32) -> Option<u32> {
    let field = field.to_lowercase();
    if field == word {
        Some(whole)
    } else if field.starts_with(word) || field.split([' ', '-']).any(|part| part.starts_with(word))
    {
        Some(prefix)
    } else if field.contains(word) {
        Some(inside)
    } else {
        None
    }
}

/// How well `entry` matches `word`, or `None` when it does not.
fn score(entry: &Entry, word: &str, host: &Host) -> Option<u32> {
    let mut best = [
        rank(entry.name(), word, 0, 1, 3),
        rank(&entry.id, word, 0, 2, 4),
    ]
    .into_iter()
    .flatten()
    .min();
    let mut consider = |value: Option<u32>| {
        if let Some(value) = value {
            best = Some(best.map_or(value, |best| best.min(value)));
        }
    };
    for keyword in entry.keywords() {
        consider(rank(&keyword, word, 2, 4, 6));
    }
    for language in entry.languages() {
        consider(rank(&language, word, 2, 4, 6));
        consider(rank(host.language_name(&language), word, 2, 4, 6));
    }
    // A connector's tools: "issues" finds a server with `list_issues`.
    for tool in entry.mcp_tools() {
        consider(rank(&tool.replace('_', " "), word, 3, 5, 7));
    }
    consider(rank(entry.field("description"), word, 5, 5, 7));
    best
}

/// The extensions of `index` that match `query` (every word of it), best
/// first; with nothing typed, Glint's own first, then by name.
pub fn search<'a>(index: &'a Index, query: &str, host: &Host) -> Vec<&'a Entry> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut found: Vec<(u32, &Entry)> = index
        .extensions
        .iter()
        .filter(|entry| !entry.versions.is_empty())
        .filter_map(|entry| {
            let mut total = 0;
            for word in &words {
                total += score(entry, word, host)?;
            }
            Some((total, entry))
        })
        .collect();
    found.sort_by(|(a_score, a), (b_score, b)| {
        a_score
            .cmp(b_score)
            .then(b.by_glint.cmp(&a.by_glint))
            .then_with(|| a.name().to_lowercase().cmp(&b.name().to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
    found.into_iter().map(|(_, entry)| entry).collect()
}

#[cfg(test)]
mod tests {
    use super::super::index::tests::{december_first, entry, manifest, payload, version};
    use super::super::index::{signed_file, verify};
    use super::super::key::SecretKey;
    use super::*;
    use crate::glint::test_host;

    fn index() -> Index {
        let now = december_first();
        let typescript = manifest(
            "typescript",
            "1.0.0",
            ">=0.5.0",
            r#", "keywords": ["javascript", "node"], "contributes": { "languageServers": [{ "id": "typescript", "name": "TypeScript",
                "languages": ["typescript", "typescriptreact", "javascript", "javascriptreact"], "programs": [{ "name": "tsc", "args": [] }] }] }"#,
        );
        let mut typescript = typescript;
        typescript["name"] = "TypeScript and JavaScript".into();
        let mut zebra = manifest("zebra", "1.0.0", ">=0.5.0", r#", "keywords": ["stripes"]"#);
        zebra["name"] = "Zebra Theme".into();
        zebra["description"] = "A striped color theme.".into();
        let mut alpha = manifest("alpha", "1.0.0", ">=0.5.0", "");
        alpha["name"] = "Alpha Notes".into();
        alpha["description"] = "Writes markdown notes.".into();
        let mut rust = manifest("rust-tools", "1.0.0", ">=0.5.0", "");
        rust["name"] = "Rust Tools".into();
        let text = payload(
            1,
            now,
            vec![
                entry("zebra", false, vec![version(zebra, now)]),
                entry("typescript", true, vec![version(typescript, now)]),
                entry("alpha", false, vec![version(alpha, now)]),
                entry("rust-tools", true, vec![version(rust, now)]),
            ],
            vec![],
        );
        let key = SecretKey::generate().expect("key");
        verify(&signed_file(&text, &key), &key.public_key()).expect("index")
    }

    fn ids(entries: Vec<&Entry>) -> Vec<&str> {
        entries.into_iter().map(|entry| entry.id.as_str()).collect()
    }

    /// Search finds by name, id, description, keywords and language; with nothing typed, Glint's
    /// own first, then by name.
    #[test]
    fn finds_and_orders() {
        let index = index();
        let host = test_host();
        assert_eq!(
            ids(search(&index, "", &host)),
            vec!["rust-tools", "typescript", "alpha", "zebra"],
            "Glint's own first, then by name"
        );
        assert_eq!(
            ids(search(&index, "zebra", &host)),
            vec!["zebra"],
            "by name"
        );
        assert_eq!(
            ids(search(&index, "rust-tools", &host)),
            vec!["rust-tools"],
            "by id"
        );
        assert_eq!(
            ids(search(&index, "striped", &host)),
            vec!["zebra"],
            "by description"
        );
        assert_eq!(
            ids(search(&index, "stripes", &host)),
            vec!["zebra"],
            "by keyword"
        );
        assert_eq!(
            ids(search(&index, "javascriptreact", &host)),
            vec!["typescript"],
            "by language id"
        );
        assert_eq!(
            ids(search(&index, "jsx", &host)),
            vec!["typescript"],
            "by language name (JavaScript JSX)"
        );
        assert_eq!(ids(search(&index, "TYPESCRIPT", &host)), vec!["typescript"]);
        assert_eq!(
            ids(search(&index, "markdown notes", &host)),
            vec!["alpha"],
            "every word"
        );
        assert!(search(&index, "nothing-like-this", &host).is_empty());
        // A name match ranks above a description match.
        assert_eq!(ids(search(&index, "notes", &host)).first(), Some(&"alpha"));
    }
}
