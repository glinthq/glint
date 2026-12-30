//! UX audit 1-H1, 3-H1: every settings key has a reader somewhere in Glint, or is
//! listed in `NOT_YET_USED_KEYS` (tagged "Soon" on the Settings page, described as not
//! used, and left out of an import). A key that only `glint-settings` knows would show
//! a switch that changes nothing.
//!
//! A key counts as read when the code outside its own declaration touches its field
//! (`.auto_save`) or names the key in a string outside `glint-settings` (keys read as
//! raw JSON, such as `glint.extensions.disabled`). The sources are read as text, the
//! same way `glint-l10n/tests/complete.rs` reads its marks: a rough check, but one that
//! fails the day a new key lands with nothing behind it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use glint_settings::settings::{NOT_YET_USED_KEYS, is_known_key};

/// Where the list lives, for the failure message.
const LIST: &str = "crates/glint-settings/src/settings/store.rs (NOT_YET_USED_KEYS)";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .canonicalize()
        .expect("the repository root")
}

/// Every `.rs` file under `crates/*/src`.
fn sources(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(crates) = std::fs::read_dir(root.join("crates")) else {
        return out;
    };
    let mut stack: Vec<PathBuf> = crates
        .filter_map(Result::ok)
        .map(|entry| entry.path().join("src"))
        .filter(|path| path.is_dir())
        .collect();
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

/// The code a reader can be in: tests cut off (a test that sets a field is not a
/// reader), and comment and attribute lines dropped (`#[serde(rename = "files.eol")]`
/// would otherwise read as `.eol`).
fn code(source: &str) -> String {
    let body = source
        .find("#[cfg(test)]")
        .map_or(source, |at| &source[..at]);
    body.lines()
        .filter(|line| {
            let line = line.trim_start();
            !line.starts_with("//") && !line.starts_with("#[")
        })
        .map(without_strings)
        .collect::<Vec<_>>()
        .join("\n")
}

/// A line with the inside of its string literals removed.
fn without_strings(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_string = false;
    let mut escaped = false;
    for c in line.chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
                out.push(c);
            }
        } else {
            if c == '"' {
                in_string = true;
            }
            out.push(c);
        }
    }
    out
}

/// `(key, field)` for every `#[serde(rename = "key")]` on a `pub field:` of the model.
fn keyed_fields(model: &str) -> Vec<(String, String)> {
    let lines: Vec<&str> = model.lines().collect();
    let mut out = Vec::new();
    for (ix, line) in lines.iter().enumerate() {
        let Some(rest) = line.trim().strip_prefix("#[serde(rename = \"") else {
            continue;
        };
        let Some(end) = rest.find('"') else {
            continue;
        };
        let key = &rest[..end];
        // The item the attribute is on: the next line that is not another attribute
        // or a doc comment. An enum variant's rename has no `pub` there.
        let Some(item) = lines[ix + 1..]
            .iter()
            .map(|l| l.trim())
            .find(|l| !l.starts_with("#[") && !l.starts_with("//"))
        else {
            continue;
        };
        let Some(field) = item
            .strip_prefix("pub ")
            .and_then(|f| f.split(':').next())
            .map(str::trim)
        else {
            continue;
        };
        if field.chars().all(|c| c.is_alphanumeric() || c == '_') {
            out.push((key.to_string(), field.to_string()));
        }
    }
    out
}

/// Whether `code` touches `.field` (and not a longer name that starts with it, or a
/// method of that name). A field of the same name in other code still counts: this
/// check catches a key with nothing behind it at all, not every one.
fn touches(code: &str, field: &str) -> bool {
    let needle = format!(".{field}");
    code.match_indices(&needle).any(|(at, _)| {
        code[at + needle.len()..]
            .chars()
            .next()
            // `.encoding()` is a method of something else, not the field.
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '('))
    })
}

/// The field of `Settings` that holds a key's group (`files.encoding` → `files`), for
/// the groups a listed key can be in.
fn group_of(key: &str) -> Option<&'static str> {
    match key.split('.').next()? {
        "editor" => Some("editor"),
        "files" => Some("files"),
        "search" => Some("search"),
        "explorer" | "git" => Some("explorer"),
        "terminal" => Some("terminal"),
        "workbench" | "window" | "update" => Some("workbench"),
        "glint" => Some("glint"),
        _ => None,
    }
}

#[test]
fn every_key_is_read_or_listed_as_not_yet_used() {
    let root = repo_root();
    let model_path = root.join("crates/glint-settings/src/settings/model.rs");
    let model = std::fs::read_to_string(&model_path).expect("model.rs");
    let fields = keyed_fields(&model);
    assert!(
        fields.len() > 100,
        "the model was not read: {} keyed fields",
        fields.len()
    );

    let settings_crate = root.join("crates/glint-settings");
    let mut code_all = String::new();
    let mut raw_outside = String::new();
    for path in sources(&root) {
        // The screenshot tool and the binaries hold settings files as fixtures; they read
        // nothing, and neither does a `tests.rs` module.
        if path
            .components()
            .any(|c| c.as_os_str() == "bin" || c.as_os_str() == "glint-shot")
            || path.file_name().is_some_and(|name| name == "tests.rs")
        {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        code_all.push_str(&code(&text));
        code_all.push('\n');
        if !path.starts_with(&settings_crate) {
            let body = text
                .find("#[cfg(test)]")
                .map_or(&text[..], |at| &text[..at]);
            raw_outside.push_str(body);
            raw_outside.push('\n');
        }
    }

    let listed: BTreeSet<&str> = NOT_YET_USED_KEYS.iter().copied().collect();
    let mut unread = Vec::new();
    let mut read_but_listed = Vec::new();
    for (key, field) in &fields {
        let named = raw_outside.contains(&format!("\"{key}\""));
        // Loose: any `.field` (a field of the same name elsewhere counts too). Enough to
        // say a key has something behind it; not enough to say a listed key is read
        // now: `search.exclude` shares `exclude` with `files.exclude`, `files.encoding`
        // shares `encoding` with a document's. For that, the settings group's own path
        // (`.files.encoding`) or the key itself must appear.
        let loose = named || touches(&code_all, field);
        let strong = named
            || group_of(key).is_some_and(|group| touches(&code_all, &format!("{group}.{field}")));
        match (listed.contains(key.as_str()), loose, strong) {
            (false, false, _) => unread.push(key.as_str()),
            (true, _, true) => read_but_listed.push(key.as_str()),
            _ => {}
        }
    }
    assert!(
        unread.is_empty(),
        "settings keys nothing in Glint reads: build their behavior, or add them to {LIST}: {unread:?}"
    );
    assert!(
        read_but_listed.is_empty(),
        "settings keys that are read now: take them out of {LIST}: {read_but_listed:?}"
    );
    for key in NOT_YET_USED_KEYS {
        assert!(is_known_key(key), "{key} in {LIST} is not a settings key");
    }
}
