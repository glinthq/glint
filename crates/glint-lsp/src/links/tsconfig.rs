//! The `tsconfig.json` or `jsconfig.json` that governs a file: its `compilerOptions.paths`
//! and `baseUrl`, through `extends`, or through `references` when it has none of its own
//! (a solution configuration such as Vite's, whose `files` is empty).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;

use super::{Resolver, ancestors};

/// The configuration names a folder may have, in the order TypeScript's server reads them.
const NAMES: [&str; 2] = ["tsconfig.json", "jsconfig.json"];

/// How many configurations an `extends` chain may have (a guard against a cycle).
const MAX_CHAIN: usize = 8;

/// What a configuration says about module specifiers.
#[derive(Debug, Default)]
pub(super) struct Config {
    /// `paths` patterns and their substitutions, in the file's order.
    paths: Vec<(String, Vec<String>)>,
    /// The folder `paths` substitutions are relative to: `baseUrl`, else the folder of
    /// the configuration that has `paths`.
    paths_base: PathBuf,
    /// `baseUrl`, as a folder.
    pub(super) base_url: Option<PathBuf>,
}

impl Config {
    /// Where `paths` sends `specifier`: an exact pattern's substitutions, else those of
    /// the `*` pattern with the longest prefix, `*` replaced by what it matched.
    pub(super) fn candidates(&self, specifier: &str) -> Vec<PathBuf> {
        let substitutions = |list: &[String], star: &str| -> Vec<PathBuf> {
            list.iter()
                .map(|s| self.paths_base.join(s.replace('*', star)))
                .collect()
        };
        if let Some((_, list)) = self.paths.iter().find(|(pattern, _)| pattern == specifier) {
            return substitutions(list, "");
        }
        self.paths
            .iter()
            .filter_map(|(pattern, list)| {
                let (prefix, suffix) = pattern.split_once('*')?;
                let star = specifier.strip_prefix(prefix)?.strip_suffix(suffix)?;
                Some((prefix.len(), list, star))
            })
            .max_by_key(|(prefix, _, _)| *prefix)
            .map(|(_, list, star)| substitutions(list, star))
            .unwrap_or_default()
    }

    fn says_anything(&self) -> bool {
        !self.paths.is_empty() || self.base_url.is_some()
    }
}

impl Resolver {
    /// The configuration of the nearest folder from `from`'s up to the project root that
    /// has one (any folder up, without a root).
    pub(super) fn config_for(&mut self, from: &Path) -> Option<Arc<Config>> {
        let dir = from.parent()?;
        let root = self.root.clone();
        for up in ancestors(dir) {
            if let Some(known) = self.configs.get(up) {
                return known.clone();
            }
            if let Some(path) = NAMES.iter().map(|name| up.join(name)).find(|p| p.is_file()) {
                let config = self.config_at(&path).map(Arc::new);
                self.configs.insert(dir.to_path_buf(), config.clone());
                return config;
            }
            if root.as_deref() == Some(up) {
                break;
            }
        }
        self.configs.insert(dir.to_path_buf(), None);
        None
    }

    /// The configuration at `path`: its own `paths` and `baseUrl` with what it extends,
    /// else the first of its references that says something.
    fn config_at(&mut self, path: &Path) -> Option<Config> {
        let own = self.chain(path);
        if own.says_anything() {
            return Some(own);
        }
        let json = self.json(path)?;
        let dir = path.parent()?;
        let references: Vec<PathBuf> = json
            .get("references")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|r| r.get("path").and_then(Value::as_str))
            .map(|r| {
                let path = dir.join(r);
                if path.is_dir() {
                    path.join("tsconfig.json")
                } else {
                    path
                }
            })
            .collect();
        references
            .iter()
            .map(|reference| self.chain(reference))
            .find(Config::says_anything)
    }

    /// `paths` and `baseUrl` of the configuration at `path` and of those it extends, the
    /// nearest one's value winning for each.
    fn chain(&mut self, path: &Path) -> Config {
        let mut config = Config::default();
        let mut have_paths = false;
        let mut have_base = false;
        let mut next = Some(path.to_path_buf());
        for _ in 0..MAX_CHAIN {
            let Some(path) = next.take() else { break };
            let Some(json) = self.json(&path) else { break };
            let Some(dir) = path.parent() else { break };
            let options = json.get("compilerOptions");
            if !have_base
                && let Some(base) = options
                    .and_then(|o| o.get("baseUrl"))
                    .and_then(Value::as_str)
            {
                config.base_url = Some(dir.join(base));
                have_base = true;
            }
            if !have_paths
                && let Some(paths) = options
                    .and_then(|o| o.get("paths"))
                    .and_then(Value::as_object)
            {
                config.paths = paths
                    .iter()
                    .map(|(pattern, list)| {
                        let list = list
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect();
                        (pattern.clone(), list)
                    })
                    .collect();
                config.paths_base = dir.to_path_buf();
                have_paths = true;
            }
            next = extended(&json, dir);
        }
        // `paths` are relative to `baseUrl` when there is one.
        if let Some(base) = &config.base_url {
            config.paths_base = base.clone();
        }
        config
    }
}

/// The configuration `json` (in `dir`) extends: a path (`./base`, `../tsconfig.base.json`)
/// or a package's (`@tsconfig/node20/tsconfig.json`); the first of a list.
fn extended(json: &Value, dir: &Path) -> Option<PathBuf> {
    let name = match json.get("extends")? {
        Value::String(name) => name.as_str(),
        Value::Array(names) => names.first()?.as_str()?,
        _ => return None,
    };
    let with_json = |path: PathBuf| {
        if path.is_file() {
            Some(path)
        } else {
            let mut named = path.into_os_string();
            named.push(".json");
            let named = PathBuf::from(named);
            named.is_file().then_some(named)
        }
    };
    if name.starts_with('.') || Path::new(name).is_absolute() {
        return with_json(dir.join(name));
    }
    ancestors(dir).find_map(|up| {
        let package = up.join("node_modules").join(name);
        with_json(package.clone()).or_else(|| {
            let inside = package.join("tsconfig.json");
            inside.is_file().then_some(inside)
        })
    })
}
