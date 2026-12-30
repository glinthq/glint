//! Which language a file is in: the language chosen for it in this session (the
//! language picker), then `files.associations`, then detection by name, extension and
//! `#!` line (glint-syntax).
//!
//! `files.associations` works as in VS Code: `{"*.example": "dotenv", "**/conf/*.cfg":
//! "ini", "Jenkinsfile": "groovy"}`. A pattern without `/` matches the file name; one
//! with `/` matches the whole path (`**` crosses folders, `*` and `?` do not, `{a,b}`
//! picks one). `"plaintext"` turns a language off.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use glint_syntax::LanguageId;
use gpui_kit::{App, Global};

/// VS Code's id for "no language".
pub const PLAIN_TEXT_ID: &str = "plaintext";

/// Languages chosen per file in this session (the picker's choice), as VS Code keeps a
/// language mode per open model. `None` = Plain Text.
#[derive(Default)]
pub struct LanguageOverrides(HashMap<PathBuf, Option<LanguageId>>);

impl Global for LanguageOverrides {}

/// The language chosen for `path` in this session, if one was.
pub fn chosen(path: &Path, cx: &App) -> Option<Option<LanguageId>> {
    cx.try_global::<LanguageOverrides>()?.0.get(path).copied()
}

/// Chooses `language` for `path` (`None` = Plain Text), or forgets the choice
/// (`choice: None`, "Auto Detect").
pub fn choose(path: &Path, choice: Option<Option<LanguageId>>, cx: &mut App) {
    let overrides = &mut cx.default_global::<LanguageOverrides>().0;
    match choice {
        Some(language) => {
            overrides.insert(path.to_path_buf(), language);
        }
        None => {
            overrides.remove(path);
        }
    }
}

/// The language `path` gets: chosen in this session, else `files.associations`, else
/// `detected` (glint-syntax's detection by name, extension and `#!` line).
pub fn language_for(path: &Path, detected: Option<LanguageId>, cx: &App) -> Option<LanguageId> {
    if let Some(chosen) = chosen(path, cx) {
        return chosen;
    }
    let associations = &glint_base::config::settings(cx).files.associations;
    associated(path, associations).unwrap_or(detected)
}

/// Gives `document` the language its file should have (see [`language_for`]) when it
/// has another one. Called when a file is read or renamed, a language is chosen, or the
/// settings change. Untitled documents keep theirs.
pub fn apply(document: &gpui_kit::Entity<glint_editor::Document>, cx: &mut App) {
    let (path, current, loading) = {
        let doc = document.read(cx);
        (
            doc.path().map(Path::to_path_buf),
            doc.language(),
            doc.is_loading(),
        )
    };
    let Some(path) = path.filter(|_| !loading) else {
        return;
    };
    let detected = glint_editor::io::detect_language(&path, document.read(cx).text());
    let wanted = language_for(&path, detected, cx);
    if wanted != current {
        document.update(cx, |doc, cx| doc.set_language(wanted, cx));
    }
}

/// The language `files.associations` gives `path` (`Some(None)` = Plain Text). The
/// longest matching pattern wins, as in VS Code (`**/settings/*.example` over
/// `*.example`).
pub fn associated(
    path: &Path,
    associations: &BTreeMap<String, String>,
) -> Option<Option<LanguageId>> {
    let full = path.to_string_lossy().replace('\\', "/");
    let name = path.file_name()?.to_string_lossy();
    let mut found: Option<(usize, Option<LanguageId>)> = None;
    for (pattern, id) in associations {
        let subject = if pattern.contains('/') {
            full.as_str()
        } else {
            name.as_ref()
        };
        let pattern = pattern.strip_prefix("./").unwrap_or(pattern);
        if !glob_match(pattern, subject) && !glob_match(&format!("**/{pattern}"), subject) {
            continue;
        }
        let language = if id == PLAIN_TEXT_ID {
            Some(None)
        } else {
            LanguageId::from_id(id).map(Some)
        };
        if let Some(language) = language
            && found.is_none_or(|(len, _)| pattern.len() > len)
        {
            found = Some((pattern.len(), language));
        }
    }
    found.map(|(_, language)| language)
}

/// The pattern "Configure File Association" writes for `path`: `*.ext`, or the file
/// name for a file without an extension (`Makefile`, `.env`).
pub fn association_pattern(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy();
    match name.rfind('.') {
        Some(dot) if dot > 0 && dot + 1 < name.len() => Some(format!("*{}", &name[dot..])),
        _ => Some(name.into_owned()),
    }
}

/// Matches `text` against a glob: `**` any run of characters (folders too), `*` any
/// run without `/`, `?` one character but `/`, `{a,b}` alternatives (not nested).
pub fn glob_match(pattern: &str, text: &str) -> bool {
    expand_braces(pattern)
        .iter()
        .any(|p| match_from(p.as_bytes(), text.as_bytes()))
}

fn expand_braces(pattern: &str) -> Vec<String> {
    let (Some(open), Some(close)) = (pattern.find('{'), pattern.find('}')) else {
        return vec![pattern.to_string()];
    };
    if close < open {
        return vec![pattern.to_string()];
    }
    let (head, rest) = pattern.split_at(open);
    let body = &rest[1..close - open];
    let tail = &rest[close - open + 1..];
    body.split(',')
        .flat_map(|alt| expand_braces(&format!("{head}{alt}{tail}")))
        .collect()
}

fn match_from(p: &[u8], t: &[u8]) -> bool {
    match p.first() {
        None => t.is_empty(),
        Some(b'*') if p.get(1) == Some(&b'*') => {
            // `**/` also matches no folder at all.
            let rest = &p[2..];
            let rest_no_slash = rest.strip_prefix(b"/").unwrap_or(rest);
            (0..=t.len()).any(|i| match_from(rest, &t[i..]))
                || (0..=t.len()).any(|i| match_from(rest_no_slash, &t[i..]))
        }
        Some(b'*') => {
            let rest = &p[1..];
            for i in 0..=t.len() {
                if match_from(rest, &t[i..]) {
                    return true;
                }
                if t.get(i) == Some(&b'/') {
                    break;
                }
            }
            false
        }
        Some(b'?') => t.first().is_some_and(|c| *c != b'/') && match_from(&p[1..], &t[1..]),
        Some(c) => t.first() == Some(c) && match_from(&p[1..], &t[1..]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn globs_follow_vscode() {
        assert!(glob_match("*.example", "app.env.example"));
        assert!(!glob_match("*.example", "src/app.example"), "* stops at /");
        assert!(glob_match("**/*.example", "src/app.example"));
        assert!(glob_match("**/conf/*.cfg", "a/b/conf/x.cfg"));
        assert!(glob_match("**/conf/*.cfg", "conf/x.cfg"));
        assert!(glob_match("*.{yml,yaml}", "ci.yaml"));
        assert!(glob_match("file?.txt", "file1.txt"));
        assert!(!glob_match("file?.txt", "file12.txt"));
        assert!(glob_match("Jenkinsfile", "Jenkinsfile"));
    }

    #[test]
    fn associations_pick_a_language_the_longest_pattern_wins() {
        let assoc = map(&[
            ("*.example", "json"),
            ("**/settings/*.example", "yaml"),
            ("Jenkinsfile", "plaintext"),
            ("*.weird", "no-such-language"),
        ]);
        let path = Path::new("/p/app.example");
        assert_eq!(associated(path, &assoc), Some(Some(LanguageId::Json)));
        let nested = Path::new("/p/settings/app.example");
        assert_eq!(
            associated(nested, &assoc),
            Some(Some(LanguageId::Yaml)),
            "the longer (path) pattern wins"
        );
        assert_eq!(associated(Path::new("/p/Jenkinsfile"), &assoc), Some(None));
        assert_eq!(associated(Path::new("/p/x.weird"), &assoc), None);
        assert_eq!(associated(Path::new("/p/main.rs"), &assoc), None);
    }

    #[test]
    fn the_association_pattern_is_the_extension_or_the_name() {
        assert_eq!(
            association_pattern(Path::new("/p/.env.example")).as_deref(),
            Some("*.example")
        );
        assert_eq!(
            association_pattern(Path::new("/p/Makefile")).as_deref(),
            Some("Makefile")
        );
        assert_eq!(
            association_pattern(Path::new("/p/.env")).as_deref(),
            Some(".env")
        );
    }
}
