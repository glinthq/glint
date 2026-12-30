//! Comment-preserving edits of JSONC files (the settings UI writing one key, importers
//! merging into `settings.json` / `keymap.json`) and atomic file writes.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use glint_platform::Platform;
use jsonc_parser::cst::{CstInputValue, CstObject, CstObjectProp, CstRootNode};
use serde_json::Value;

use crate::diagnostic::Diagnostic;
use crate::jsonc::{BOM, parse_options};
use crate::keymap::KeymapEntry;

fn to_input(value: &Value) -> CstInputValue {
    match value {
        Value::Null => CstInputValue::Null,
        Value::Bool(b) => CstInputValue::Bool(*b),
        Value::Number(n) => CstInputValue::Number(n.to_string()),
        Value::String(s) => CstInputValue::String(s.clone()),
        Value::Array(items) => CstInputValue::Array(items.iter().map(to_input).collect()),
        Value::Object(map) => {
            CstInputValue::Object(map.iter().map(|(k, v)| (k.clone(), to_input(v))).collect())
        }
    }
}

/// Splits a leading byte order mark off `text` (it is put back after editing).
fn split_bom(text: &str) -> (&'static str, &str) {
    match text.strip_prefix(BOM) {
        Some(rest) => (BOM, rest),
        None => ("", text),
    }
}

/// Parses `text` (without its BOM) for editing; positions refer to the full `text`.
fn parse_root(text: &str) -> Result<CstRootNode, Diagnostic> {
    let (bom, body) = split_bom(text);
    CstRootNode::parse(body, &parse_options()).map_err(|e| {
        let range = e.range();
        let shift = bom.len();
        Diagnostic::error(
            e.kind().to_string(),
            text,
            range.start + shift..range.end + shift,
        )
    })
}

/// The properties of `object` named `key`, in file order. JSON lets a key appear more
/// than once; the last occurrence is the effective one.
fn props_named(object: &CstObject, key: &str) -> Vec<CstObjectProp> {
    object
        .properties()
        .into_iter()
        .filter(|p| p.decoded_name().as_deref() == Some(key))
        .collect()
}

/// Sets `key` to `value` in settings text, inside the `"[language]"` block when
/// `language` is given. Comments, formatting and other keys are preserved; a new key
/// is appended at the end of its object. When the key appears several times, the last
/// (effective) occurrence is changed and the earlier ones are removed. A leading byte
/// order mark is kept.
pub fn set_setting(
    text: &str,
    key: &str,
    value: &Value,
    language: Option<&str>,
) -> Result<String, Diagnostic> {
    let root = parse_root(text)?;
    let Some(mut object) = root.object_value_or_create() else {
        return Err(Diagnostic::error(
            "A settings file must contain a JSON object",
            text,
            0..0,
        ));
    };
    if let Some(language) = language {
        let block = format!("[{language}]");
        object = match object.object_value_or_create(&block) {
            Some(block) => block,
            None => {
                return Err(Diagnostic::error(
                    format!("`{block}` is not an object"),
                    text,
                    0..0,
                ));
            }
        };
    }
    let mut existing = props_named(&object, key);
    match existing.pop() {
        Some(last) => {
            last.set_value(to_input(value));
            existing.into_iter().for_each(CstObjectProp::remove);
        }
        None => {
            object.append(key, to_input(value));
        }
    }
    Ok(format!("{}{root}", split_bom(text).0))
}

/// Removes `key` (every occurrence; from the `"[language]"` block when given). Missing
/// keys are a no-op.
pub fn remove_setting(text: &str, key: &str, language: Option<&str>) -> Result<String, Diagnostic> {
    let root = parse_root(text)?;
    let Some(mut object) = root.object_value() else {
        return Ok(text.to_string());
    };
    if let Some(language) = language {
        match object.object_value(&format!("[{language}]")) {
            Some(block) => object = block,
            None => return Ok(text.to_string()),
        }
    }
    props_named(&object, key)
        .into_iter()
        .for_each(CstObjectProp::remove);
    Ok(format!("{}{root}", split_bom(text).0))
}

/// Sets the entry `entry` of the object key `key` (`glint.agent.servers.<id>`,
/// `glint.agent.models.<id>`) to `value`, keeping the key's other entries, the
/// formatting and the comments, which writing the whole key with [`set_setting`]
/// would lose. A missing key is created. A key whose value is not an object is an
/// error: it is not Glint's to replace.
pub fn set_setting_entry(
    text: &str,
    key: &str,
    entry: &str,
    value: &Value,
) -> Result<String, Diagnostic> {
    let root = parse_root(text)?;
    let Some(object) = root.object_value_or_create() else {
        return Err(Diagnostic::error(
            "A settings file must contain a JSON object",
            text,
            0..0,
        ));
    };
    let Some(inner) = object.object_value_or_create(key) else {
        return Err(Diagnostic::error(
            format!("`{key}` is not an object"),
            text,
            0..0,
        ));
    };
    let mut existing = props_named(&inner, entry);
    match existing.pop() {
        Some(last) => {
            last.set_value(to_input(value));
            existing.into_iter().for_each(CstObjectProp::remove);
        }
        None => {
            inner.append(entry, to_input(value));
        }
    }
    Ok(format!("{}{root}", split_bom(text).0))
}

/// Removes the entry `entry` of the object key `key` (every occurrence), keeping
/// the rest. A missing key or entry is a no-op.
pub fn remove_setting_entry(text: &str, key: &str, entry: &str) -> Result<String, Diagnostic> {
    let root = parse_root(text)?;
    let Some(inner) = root
        .object_value()
        .and_then(|object| object.object_value(key))
    else {
        return Ok(text.to_string());
    };
    let existing = props_named(&inner, entry);
    if existing.is_empty() {
        return Ok(text.to_string());
    }
    existing.into_iter().for_each(CstObjectProp::remove);
    Ok(format!("{}{root}", split_bom(text).0))
}

/// Appends keybindings to `keymap.json` text, preserving existing entries and comments.
pub fn append_keymap_entries(text: &str, entries: &[KeymapEntry]) -> Result<String, Diagnostic> {
    let root = parse_root(text)?;
    let Some(array) = root.array_value_or_create() else {
        return Err(Diagnostic::error(
            "keymap.json must contain an array of keybindings",
            text,
            0..0,
        ));
    };
    for entry in entries {
        let mut fields = vec![
            ("key".to_string(), CstInputValue::String(entry.key.clone())),
            (
                "command".to_string(),
                CstInputValue::String(entry.command.clone()),
            ),
        ];
        if let Some(when) = &entry.when {
            fields.push(("when".to_string(), CstInputValue::String(when.clone())));
        }
        if let Some(args) = &entry.args {
            fields.push(("args".to_string(), to_input(args)));
        }
        array.append(CstInputValue::Object(fields));
    }
    Ok(format!("{}{root}", split_bom(text).0))
}

/// Writes `contents` to `path` atomically: a temporary file in the same directory is
/// written, synced and renamed over the target. Parent directories are created.
///
/// When `path` is a symbolic link (a settings file kept in a dotfiles repository), the
/// file it points to is replaced and the link is kept.
pub fn write_atomic(path: &Path, contents: &str) -> io::Result<()> {
    let resolved;
    let path = match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            resolved = resolve_symlink(path)?;
            resolved.as_path()
        }
        _ => path,
    };
    let dir = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    fs::create_dir_all(dir)?;
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "config".into());
    // Unique per process and per call, so concurrent writers never share a temp file.
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    // `create_new`: never follow or truncate something already at the temp name (a
    // leftover or a planted symlink); pick the next name instead.
    let mut attempt = 0;
    let (tmp, mut file) = loop {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = dir.join(format!(".{file_name}.glint-tmp-{}-{n}", std::process::id()));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => break (candidate, file),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && attempt < 16 => attempt += 1,
            Err(e) => return Err(e),
        }
    };
    let result = (|| {
        file.write_all(contents.as_bytes())?;
        file.sync_all()?;
        // Keep the original permissions when replacing a file.
        if let Ok(meta) = fs::metadata(path) {
            fs::set_permissions(&tmp, meta.permissions())?;
        }
        replacing(Platform::native(), || fs::rename(&tmp, path))
    })();
    if result.is_err()
        && let Err(error) = fs::remove_file(&tmp)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("could not remove {:?}: {error}", tmp);
    }
    result
}

/// Runs `rename`, which puts a finished file in another's place, again while Windows refuses it.
///
/// Windows refuses for as long as anyone has the old file open or is replacing it too: another
/// window of Glint, another writer, an antivirus reading what was just written. That passes in
/// milliseconds, and without a second try the person's change would be lost. A file that may
/// really not be replaced gives the same error, so the tries end after a quarter of a second.
fn replacing(platform: Platform, mut rename: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    let mut pause = Duration::from_millis(1);
    loop {
        match rename() {
            Err(error)
                if platform == Platform::Windows
                    && matches!(
                        error.raw_os_error(),
                        Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION)
                    )
                    && pause <= Duration::from_millis(128) =>
            {
                std::thread::sleep(pause);
                pause *= 2;
            }
            result => return result,
        }
    }
}

/// Follows a chain of symbolic links (possibly dangling) to the final path.
fn resolve_symlink(path: &Path) -> io::Result<PathBuf> {
    let mut current = path.to_path_buf();
    for _ in 0..32 {
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let target = fs::read_link(&current)?;
                current = match current.parent() {
                    Some(parent) if target.is_relative() => parent.join(target),
                    _ => target,
                };
            }
            _ => return Ok(current),
        }
    }
    Err(io::Error::other(format!(
        "too many levels of symbolic links: {}",
        path.display()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The whole text after each edit: the person's comments, order and spacing stay.
    #[test]
    fn one_key_changes_and_the_rest_of_the_file_stays() {
        let file = "{\n  // font\n  \"x\": 13, // inline\n  \"a\": true\n}\n";
        let twice = "{ \"x\": 13, \"a\": 1, \"x\": 14 }";
        let odd = json!({ "a\"b": "c\nd\t\\ \u{1F600}", "n": [-1.5e-3, false] });
        let binding = |when: Option<&str>, args| KeymapEntry {
            key: "cmd+d".into(),
            command: "undo".into(),
            when: when.map(Into::into),
            args,
        };
        let bindings = [
            binding(None, None),
            binding(Some("editorFocus"), Some(json!({ "n": 1 }))),
        ];
        for (edited, after) in [
            (
                set_setting(file, "x", &json!(15), None),
                "{\n  // font\n  \"x\": 15, // inline\n  \"a\": true\n}\n",
            ),
            (
                set_setting(file, "b", &json!({ "**/c": true }), None),
                "{\n  // font\n  \"x\": 13, // inline\n  \"a\": true,\n  \"b\": {\n    \"**/c\": true\n  }\n}\n",
            ),
            (
                set_setting("", "x", &json!(2), Some("rust")),
                "{\n  \"[rust]\": {\n    \"x\": 2\n  }\n}\n",
            ),
            (
                set_setting(
                    "{ \"[rust]\": { \"x\": 1 } }",
                    "x",
                    &json!(null),
                    Some("rust"),
                ),
                "{ \"[rust]\": { \"x\": null } }",
            ),
            (
                remove_setting("{ \"[rust]\": { \"x\": 1, \"b\": 2 } }", "x", Some("rust")),
                "{ \"[rust]\": { \"b\": 2 } }",
            ),
            (
                remove_setting("{ \"x\": 1 }", "x", Some("go")),
                "{ \"x\": 1 }",
            ),
            (remove_setting("", "x", None), ""),
            // Written twice: the last one is in effect.
            (
                set_setting(twice, "x", &json!(20), None),
                "{ \"a\": 1, \"x\": 20 }",
            ),
            (remove_setting(twice, "x", None), "{ \"a\": 1 }"),
            (
                set_setting("\u{feff}{\r\n  \"a\": 1\r\n}\r\n", "b", &json!("é"), None),
                "\u{feff}{\r\n  \"a\": 1,\r\n  \"b\": \"é\"\r\n}\r\n",
            ),
            (
                remove_setting("\u{feff}{ \"a\": 1 }", "a", None),
                "\u{feff}{}",
            ),
            (
                set_setting("{ \"x\": 1 }", "x", &odd, None),
                "{ \"x\": {\n    \"a\\\"b\": \"c\\nd\\t\\\\ \u{1F600}\",\n    \"n\": [-0.0015, false]\n  } }",
            ),
            (
                append_keymap_entries("[\n  // mine\n  { \"key\": \"cmd+t\" }\n]", &bindings),
                "[\n  // mine\n  { \"key\": \"cmd+t\" },\n  {\n    \"key\": \"cmd+d\",\n    \"command\": \"undo\"\n  },\n  {\n    \"key\": \"cmd+d\",\n    \"command\": \"undo\",\n    \"when\": \"editorFocus\",\n    \"args\": {\n      \"n\": 1\n    }\n  }\n]",
            ),
            (
                append_keymap_entries("", &bindings[..1]),
                "[\n  {\n    \"key\": \"cmd+d\",\n    \"command\": \"undo\"\n  }\n]\n",
            ),
            (append_keymap_entries("\u{feff}[]", &[]), "\u{feff}[]"),
        ] {
            assert_eq!(edited.expect("an edit"), after);
        }
        for (refused, why) in [
            (
                set_setting("\u{feff}{\n  oops\n}", "x", &json!(1), None),
                "2:3: error: Expected string for object property",
            ),
            (
                set_setting("[1]", "x", &json!(1), None),
                "1:1: error: A settings file must contain a JSON object",
            ),
            (
                set_setting("{ \"[go]\": 1 }", "x", &json!(1), Some("go")),
                "1:1: error: `[go]` is not an object",
            ),
            (
                append_keymap_entries("{}", &[]),
                "1:1: error: keymap.json must contain an array of keybindings",
            ),
        ] {
            assert_eq!(refused.expect_err(why).to_string(), why);
        }
    }

    /// One agent added or removed, or a model picked for it, changes one entry of an object key.
    #[test]
    fn one_entry_of_an_object_key_changes() {
        let file = "{\n  \"k\": {\n    // by hand\n    \"b\": { \"n\": 1 }, // mine\n    \"c\": 2 // too\n  },\n  \"x\": 13\n}\n";
        for (edited, after) in [
            (
                set_setting_entry(file, "k", "d", &json!({})),
                "{\n  \"k\": {\n    // by hand\n    \"b\": { \"n\": 1 }, // mine\n    \"c\": 2, // too\n    \"d\": {}\n  },\n  \"x\": 13\n}\n",
            ),
            (
                set_setting_entry(file, "k", "b", &json!(3)),
                "{\n  \"k\": {\n    // by hand\n    \"b\": 3, // mine\n    \"c\": 2 // too\n  },\n  \"x\": 13\n}\n",
            ),
            (
                remove_setting_entry(file, "k", "b"),
                "{\n  \"k\": {\n    // by hand\n    \"c\": 2 // too\n  },\n  \"x\": 13\n}\n",
            ),
            (remove_setting_entry(file, "k", "gone"), file),
            (remove_setting_entry("{}", "k", "b"), "{}"),
            (
                set_setting_entry("", "k", "b", &json!("fast")),
                "{\n  \"k\": {\n    \"b\": \"fast\"\n  }\n}\n",
            ),
            // Written twice: the last one is in effect.
            (
                set_setting_entry("{ \"k\": { \"b\": 1, \"b\": 2 } }", "k", "b", &json!(3)),
                "{ \"k\": { \"b\": 3 } }",
            ),
            (
                remove_setting_entry("{ \"k\": { \"b\": 1, \"b\": 2 } }", "k", "b"),
                "{ \"k\": {} }",
            ),
        ] {
            assert_eq!(edited.expect("an edit"), after);
        }
        // A key that holds no object is not Glint's to turn into one.
        let refused = set_setting_entry("{ \"k\": 1 }", "k", "b", &json!(1));
        assert_eq!(
            refused.expect_err("no object").to_string(),
            "1:1: error: `k` is not an object"
        );
    }

    /// A link into a dotfiles repository stays a link, and its file keeps who may read it.
    #[cfg(unix)]
    #[test]
    fn atomic_write_keeps_symlinks() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};
        let dir = crate::test_support::TempDir::new("edit-link");
        let real = dir.write("dotfiles/settings.json", "{}");
        fs::set_permissions(&real, fs::Permissions::from_mode(0o600)).expect("chmod");
        let link = dir
            .write("config/other.json", "")
            .with_file_name("settings.json");
        symlink("../dotfiles/settings.json", &link).expect("symlink");
        write_atomic(&link, "{ \"a\": 1 }").expect("write through link");
        let target = fs::read_link(&link).expect("still a link");
        assert_eq!(target, Path::new("../dotfiles/settings.json"));
        assert_eq!(fs::read_to_string(&real).expect("read"), "{ \"a\": 1 }");
        let mode = fs::metadata(&real).expect("metadata").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn a_replace_that_windows_refuses_for_a_moment_is_tried_again() {
        let refused_first = |platform, times: usize, code: i32| {
            let mut calls = 0;
            let result = replacing(platform, || {
                calls += 1;
                if calls <= times {
                    Err(io::Error::from_raw_os_error(code))
                } else {
                    Ok(())
                }
            });
            (result.map_err(|error| error.raw_os_error()), calls)
        };
        // Another writer is replacing the file, or has it open.
        assert_eq!(refused_first(Platform::Windows, 2, 5), (Ok(()), 3));
        assert_eq!(refused_first(Platform::Windows, 2, 32), (Ok(()), 3));
        // Refused for good: the error comes back after a few tries.
        assert_eq!(
            refused_first(Platform::Windows, usize::MAX, 5),
            (Err(Some(5)), 9)
        );
        // Another error, and another system, are not tried again.
        assert_eq!(
            refused_first(Platform::Windows, 2, 112),
            (Err(Some(112)), 1)
        );
        assert_eq!(refused_first(Platform::Linux, 2, 5), (Err(Some(5)), 1));
    }

    #[test]
    fn atomic_writes_create_the_folder_and_never_mix() {
        let dir = crate::test_support::TempDir::new("edit-race");
        let path = dir.path().join("a/b/settings.json");
        let bodies: Vec<String> = (0..8).map(|n| n.to_string().repeat(10_000)).collect();
        std::thread::scope(|scope| {
            for body in &bodies {
                scope.spawn(|| (0..20).for_each(|_| write_atomic(&path, body).expect("write")));
            }
        });
        let text = fs::read_to_string(&path).expect("read");
        assert!(bodies.contains(&text), "the whole text of one writer");
        let folder = path.parent().expect("parent");
        assert_eq!(fs::read_dir(folder).expect("list").count(), 1, "leftovers");
    }
}
