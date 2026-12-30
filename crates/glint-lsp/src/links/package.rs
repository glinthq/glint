//! Packages in `node_modules`, types first, as TypeScript finds them: a package's
//! `exports` (with the conditions `types`, `import`, `require`, `default`), else its
//! `types`, else `@types/<name>`, else its `main` or `index`.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::module::{as_file, path_or_folder};
use super::{Resolver, ancestors, file};

/// The conditions of an `exports` entry Glint follows, in the order it prefers them:
/// declarations first, as TypeScript does.
const CONDITIONS: [&str; 5] = ["types", "import", "require", "default", "node"];

impl Resolver {
    /// The file of package `specifier` (`react`, `@scope/pkg`, `pkg/sub/path`), looked for
    /// in `node_modules` from `dir` up.
    pub(super) fn package(&mut self, specifier: &str, dir: &Path) -> Option<PathBuf> {
        let (name, subpath) = split(specifier)?;
        for up in ancestors(dir) {
            let modules = up.join("node_modules");
            if !modules.is_dir() {
                continue;
            }
            let package = modules.join(name);
            let types = modules.join("@types").join(types_name(name));
            // The package's declarations, then `@types`, then what runs.
            let tries = [(&package, true), (&types, true), (&package, false)];
            for (folder, declarations) in tries {
                if folder.is_dir()
                    && let Some(found) = self.in_package(folder, subpath, declarations)
                {
                    return Some(found);
                }
            }
        }
        None
    }

    /// The file `subpath` (`""` for the package itself) names in `package`: declarations
    /// only when `types`, else what runs.
    fn in_package(&mut self, package: &Path, subpath: &str, types: bool) -> Option<PathBuf> {
        let manifest = self.json(&package.join("package.json"));
        if let Some(exports) = manifest.as_ref().and_then(|m| m.get("exports")) {
            // A package with `exports` allows nothing else from outside.
            let key = if subpath.is_empty() {
                ".".to_string()
            } else {
                format!("./{subpath}")
            };
            let target = exported(exports, &key)?;
            return declared(&package.join(target), types);
        }
        if !subpath.is_empty() {
            let found = path_or_folder(self, &package.join(subpath))?;
            return (!types || is_declaration(&found)).then_some(found);
        }
        let fields: &[&str] = if types {
            &["types", "typings", "main"]
        } else {
            &["main"]
        };
        for field in fields {
            let Some(entry) = manifest
                .as_ref()
                .and_then(|m| m.get(*field))
                .and_then(Value::as_str)
            else {
                continue;
            };
            if let Some(found) = declared(&package.join(entry), types) {
                return Some(found);
            }
        }
        let index = as_file(&package.join("index"))?;
        (!types || is_declaration(&index)).then_some(index)
    }
}

/// The package name and the path in it: `@scope/pkg/a/b` → (`@scope/pkg`, `a/b`).
fn split(specifier: &str) -> Option<(&str, &str)> {
    let mut parts = specifier.splitn(if specifier.starts_with('@') { 3 } else { 2 }, '/');
    let first = parts.next()?;
    let (name_len, rest) = if first.starts_with('@') {
        let second = parts.next()?;
        (first.len() + 1 + second.len(), parts.next().unwrap_or(""))
    } else {
        (first.len(), parts.next().unwrap_or(""))
    };
    let name = &specifier[..name_len];
    (!name.is_empty()).then_some((name, rest.trim_end_matches('/')))
}

/// The folder of a package's types in `@types`: `@scope/pkg` is `scope__pkg`.
fn types_name(name: &str) -> String {
    match name.strip_prefix('@') {
        Some(scoped) => scoped.replacen('/', "__", 1),
        None => name.to_string(),
    }
}

fn is_declaration(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    [".d.ts", ".d.mts", ".d.cts"]
        .iter()
        .any(|suffix| name.ends_with(suffix))
}

/// The file at `path` (a package's entry), its declarations first: `index.js` is read as
/// `index.d.ts` when there is one. With `types`, only declarations.
fn declared(path: &Path, types: bool) -> Option<PathBuf> {
    let found = as_file(path)?;
    if is_declaration(&found) {
        return Some(found);
    }
    let declaration = match found.extension().and_then(|e| e.to_str()) {
        Some("js" | "jsx") => found.with_extension("d.ts"),
        Some("mjs") => found.with_extension("d.mts"),
        Some("cjs") => found.with_extension("d.cts"),
        _ => PathBuf::new(),
    };
    if let Some(declaration) = file(declaration) {
        return Some(declaration);
    }
    (!types).then_some(found)
}

/// What `exports` gives for `key` (`.`, `./sub`): the exact entry, else the pattern with
/// the longest prefix (`./icons/*`), its `*` replaced.
fn exported(exports: &Value, key: &str) -> Option<String> {
    let map = match exports {
        Value::Object(map) if map.keys().any(|k| k.starts_with('.')) => map,
        // A string, a list or conditions alone are the package's own entry.
        _ => return (key == ".").then(|| chosen(exports)).flatten(),
    };
    if let Some(entry) = map.get(key) {
        return chosen(entry);
    }
    let (pattern, entry) = map
        .iter()
        .filter_map(|(pattern, entry)| {
            let (prefix, suffix) = pattern.split_once('*')?;
            let middle = key.strip_prefix(prefix)?.strip_suffix(suffix)?;
            Some(((prefix.len(), middle.to_string()), entry))
        })
        .max_by_key(|((prefix, _), _)| *prefix)?;
    let target = chosen(entry)?;
    Some(target.replace('*', &pattern.1))
}

/// The target of one `exports` entry: a string, the first of a list that has one, or the
/// first of [`CONDITIONS`] an object has.
fn chosen(entry: &Value) -> Option<String> {
    match entry {
        Value::String(target) => Some(target.clone()),
        Value::Array(entries) => entries.iter().find_map(chosen),
        Value::Object(conditions) => CONDITIONS
            .iter()
            .find_map(|condition| conditions.get(*condition).and_then(chosen)),
        _ => None,
    }
}
