//! Layered settings: defaults < user < project < language blocks.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use glint_platform::error::Shared;
use serde::Deserialize;
use serde_json::{Map, Value};

use super::extension::ExtensionSettings;
use super::model::Settings;
use crate::diagnostic::{Diagnostic, Severity, locate_all};
use crate::jsonc::{JsoncDocument, child_pointer};

/// One configuration layer that comes from a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LayerKind {
    /// `~/.config/glint/settings.json`.
    User,
    /// `<project>/.glint/settings.json`.
    Project,
}

/// Result of (re)loading one layer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReloadReport {
    /// Global keys whose effective value changed (sorted).
    pub changed_keys: Vec<String>,
    /// Language ids whose `"[lang]"` overrides changed (sorted).
    pub changed_languages: Vec<String>,
    /// Problems found in the file. Syntax errors keep the previous ("last good") layer.
    pub diagnostics: Vec<Diagnostic>,
    /// `true` when the file could not be parsed and the previous values were kept.
    pub kept_last_good: bool,
}

/// Validated contents of one settings file.
#[derive(Clone, Debug, Default, PartialEq)]
struct Layer {
    path: Option<PathBuf>,
    /// The text last given, also one that did not parse: read again when the extensions'
    /// keys change.
    text: Option<String>,
    values: Map<String, Value>,
    languages: BTreeMap<String, Map<String, Value>>,
    diagnostics: Vec<Diagnostic>,
}

/// Settings store: owns the layers, keeps the merged typed [`Settings`] up to date and
/// remembers the last good value of every layer.
///
/// All accessors are cheap; [`SettingsStore::for_language`] caches its result until the
/// next change.
#[derive(Debug)]
pub struct SettingsStore {
    default_languages: BTreeMap<String, Map<String, Value>>,
    user: Layer,
    project: Layer,
    extensions: ExtensionSettings,
    merged_values: Map<String, Value>,
    merged: Arc<Settings>,
    language_cache: Mutex<HashMap<String, Arc<Settings>>>,
}

impl Default for SettingsStore {
    fn default() -> Self {
        Self::new()
    }
}

impl SettingsStore {
    /// A store with only the built-in defaults.
    pub fn new() -> Self {
        let mut store = SettingsStore {
            default_languages: default_language_overrides(),
            user: Layer::default(),
            project: Layer::default(),
            extensions: ExtensionSettings::default(),
            merged_values: defaults_map().clone(),
            merged: Arc::new(Settings::default()),
            language_cache: Mutex::new(HashMap::new()),
        };
        store.recompute();
        store
    }

    /// The effective global settings.
    pub fn settings(&self) -> &Settings {
        &self.merged
    }

    /// The effective global settings as a shared pointer.
    pub fn settings_arc(&self) -> Arc<Settings> {
        Arc::clone(&self.merged)
    }

    /// Effective settings for a language id (`"rust"`, `"typescript"`, ...): global
    /// settings plus default, user and project `"[lang]"` blocks, in that order.
    pub fn for_language(&self, language: &str) -> Arc<Settings> {
        let mut cache = match self.language_cache.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(s) = cache.get(language) {
            return Arc::clone(s);
        }
        let mut values = self.merged_values.clone();
        let mut touched = false;
        for overrides in [
            self.default_languages.get(language),
            self.user.languages.get(language),
            self.project.languages.get(language),
        ]
        .into_iter()
        .flatten()
        {
            touched = true;
            merge_into(&mut values, overrides);
        }
        let settings = if touched {
            match Settings::deserialize(Value::Object(values)) {
                Ok(s) => Arc::new(s),
                Err(e) => {
                    log::warn!("language settings for {language} failed to merge: {e}");
                    Arc::clone(&self.merged)
                }
            }
        } else {
            Arc::clone(&self.merged)
        };
        cache.insert(language.to_string(), Arc::clone(&settings));
        settings
    }

    /// The effective global settings with `root`'s `.glint/settings.json` as the project
    /// layer, whichever project this store follows: for a folder that is opening, or open in
    /// another window. A missing or unreadable file, or one that does not parse, is an empty
    /// layer.
    pub fn settings_with_project(&self, root: &Path) -> Arc<Settings> {
        let text = read_optional(&crate::paths::project_settings_path(root))
            .ok()
            .flatten();
        let project = text
            .and_then(|text| parse_layer(&text, &Layer::default(), true, &self.extensions).ok())
            .unwrap_or_default();
        let values = self.merged_with(&project);
        match Settings::deserialize(Value::Object(values)) {
            Ok(settings) => Arc::new(settings),
            // Unreachable in practice: every value was validated on its own.
            Err(e) => {
                log::error!(
                    "project settings of {} failed to merge: {e}",
                    root.display()
                );
                Arc::new(Settings::default())
            }
        }
    }

    /// The project's disabled extensions, or `None` when the folder cannot
    /// authorize any panel. A reply can race a file watcher. Validate the
    /// current file without rebuilding all the merged settings or inheriting
    /// another window's project layer.
    pub fn project_panel_exclusions(&self, root: &Path) -> Option<Vec<String>> {
        const MODE: &str = "glint.smartMode";
        const DISABLED: &str = "glint.extensions.disabled";
        let path = crate::paths::project_settings_path(root);
        let project = match read_optional(&path).ok()? {
            Some(text) => parse_layer(&text, &Layer::default(), true, &self.extensions).ok()?,
            None => Layer::default(),
        };
        if project
            .diagnostics
            .iter()
            .any(|d| matches!(d.key.as_deref(), Some(MODE | DISABLED)))
        {
            return None;
        }
        let smart = project
            .values
            .get(MODE)
            .or_else(|| self.user.values.get(MODE))
            .or_else(|| defaults_map().get(MODE))?
            .as_bool()?;
        if !smart {
            return None;
        }
        match project.values.get(DISABLED) {
            Some(ids) => serde_json::from_value(ids.clone()).ok(),
            None => Some(Vec::new()),
        }
    }

    /// Effective raw JSON value of a global key (known or unknown).
    pub fn value(&self, key: &str) -> Option<&Value> {
        self.merged_values.get(key)
    }

    /// A declared extension setting outside a project. A shared panel must
    /// not inherit overrides from whichever project was opened last.
    pub fn extension_user_value(&self, key: &str) -> Option<&Value> {
        let schema = self.extensions.schema(key)?;
        self.user
            .values
            .get(key)
            .filter(|value| self.extensions.validate(key, value).is_ok())
            .or_else(|| schema.get("default"))
    }

    /// Raw value of `key` as written in one layer (not merged).
    pub fn layer_value(&self, layer: LayerKind, key: &str) -> Option<&Value> {
        self.layer(layer).values.get(key)
    }

    /// Diagnostics from the last load of `layer`.
    pub fn diagnostics(&self, layer: LayerKind) -> &[Diagnostic] {
        &self.layer(layer).diagnostics
    }

    /// File path of `layer`, when it was loaded from (or bound to) a file.
    pub fn path(&self, layer: LayerKind) -> Option<&Path> {
        self.layer(layer).path.as_deref()
    }

    /// Binds `layer` to `path` and loads it. A missing file is an empty layer, not an
    /// error; an unreadable file is reported and keeps the previous values.
    pub fn load_file(&mut self, layer: LayerKind, path: impl Into<PathBuf>) -> ReloadReport {
        let path = path.into();
        self.layer_mut(layer).path = Some(path.clone());
        match read_optional(&path) {
            Ok(Some(text)) => self.set_text(layer, &text),
            Ok(None) => self.clear(layer),
            Err(e) => self.keep_unreadable(layer, &path, &e.to_string()),
        }
    }

    /// Re-reads `layer` from its bound path (no-op report when unbound).
    pub fn reload(&mut self, layer: LayerKind) -> ReloadReport {
        match self.layer(layer).path.clone() {
            Some(path) => self.load_file(layer, path),
            None => ReloadReport::default(),
        }
    }

    /// Loads `<root>/.glint/settings.json` as the project layer, or clears the project
    /// layer when `root` is `None`.
    pub fn set_project_root(&mut self, root: Option<&Path>) -> ReloadReport {
        match root {
            Some(root) => self.load_file(
                LayerKind::Project,
                crate::paths::project_settings_path(root),
            ),
            None => {
                self.project.path = None;
                self.clear(LayerKind::Project)
            }
        }
    }

    /// Replaces `layer` with the contents of `text` (JSON with comments).
    ///
    /// On a syntax error the previous values are kept and the error is reported with its
    /// line and column. Invalid values of known keys keep that key's previous value.
    pub fn set_text(&mut self, layer: LayerKind, text: &str) -> ReloadReport {
        let previous = self.layer(layer).clone();
        match parse_layer(
            text,
            &previous,
            layer == LayerKind::Project,
            &self.extensions,
        ) {
            Ok(mut new_layer) => {
                new_layer.text = Some(text.to_string());
                new_layer.path = previous.path.clone();
                let diagnostics = new_layer.diagnostics.clone();
                let mut report = self.replace_layer(layer, new_layer);
                report.diagnostics = diagnostics;
                report
            }
            Err(diagnostic) => {
                let kept = self.layer_mut(layer);
                kept.diagnostics = vec![diagnostic.clone()];
                kept.text = Some(text.to_string());
                ReloadReport {
                    diagnostics: vec![diagnostic],
                    kept_last_good: true,
                    ..ReloadReport::default()
                }
            }
        }
    }

    /// Reads the text `layer` has again (its problems, once more); `None` without one.
    pub fn read_again(&mut self, layer: LayerKind) -> Option<ReloadReport> {
        let text = self.layer(layer).text.clone()?;
        Some(self.set_text(layer, &text))
    }

    /// Takes the settings keys the installed extensions add in place of those before, and reads
    /// both files' text again with them: their values are checked now, and a key whose extension
    /// went is unknown again. Nothing happens for the same keys.
    pub fn set_extension_settings(
        &mut self,
        extensions: ExtensionSettings,
    ) -> Vec<(LayerKind, ReloadReport)> {
        if self.extensions == extensions {
            return Vec::new();
        }
        let before = self.merged_values.clone();
        self.extensions = extensions;
        self.recompute();
        let changed = changed_keys(&before, &self.merged_values);
        let mut reports: Vec<(LayerKind, ReloadReport)> = [LayerKind::User, LayerKind::Project]
            .into_iter()
            .filter_map(|layer| Some((layer, self.read_again(layer)?)))
            .collect();
        // The defaults that came or went belong to no file.
        if !changed.is_empty() {
            match reports.first_mut() {
                Some((_, report)) => {
                    report.changed_keys.extend(changed);
                    report.changed_keys.sort();
                    report.changed_keys.dedup();
                }
                None => reports.push((
                    LayerKind::User,
                    ReloadReport {
                        changed_keys: changed,
                        ..ReloadReport::default()
                    },
                )),
            }
        }
        reports
    }

    /// Checks a single value against the typed model, or against its extension's schema
    /// (see [`validate_value`]). `Ok` for unknown keys.
    pub fn validate(&self, key: &str, value: &Value) -> Result<(), ValueError> {
        validate_value(key, value)?;
        self.extensions.validate(key, value)
    }

    /// Empties `layer` (keeps its path binding).
    pub fn clear(&mut self, layer: LayerKind) -> ReloadReport {
        let path = self.layer(layer).path.clone();
        self.replace_layer(
            layer,
            Layer {
                path,
                ..Layer::default()
            },
        )
    }

    /// The file of `layer` at `path` is there but cannot be read, as `error` says: the
    /// previous values are kept and the error is reported.
    pub fn keep_unreadable(&mut self, layer: LayerKind, path: &Path, error: &str) -> ReloadReport {
        let diagnostic = Diagnostic::unreadable(path, error);
        self.layer_mut(layer).diagnostics = vec![diagnostic.clone()];
        ReloadReport {
            diagnostics: vec![diagnostic],
            kept_last_good: true,
            ..ReloadReport::default()
        }
    }

    fn layer(&self, layer: LayerKind) -> &Layer {
        match layer {
            LayerKind::User => &self.user,
            LayerKind::Project => &self.project,
        }
    }

    fn layer_mut(&mut self, layer: LayerKind) -> &mut Layer {
        match layer {
            LayerKind::User => &mut self.user,
            LayerKind::Project => &mut self.project,
        }
    }

    fn replace_layer(&mut self, layer: LayerKind, new_layer: Layer) -> ReloadReport {
        let old_values = self.merged_values.clone();
        let old_layer = std::mem::replace(self.layer_mut(layer), new_layer);
        self.recompute();

        let changed_keys = changed_keys(&old_values, &self.merged_values);
        let new_languages = &self.layer(layer).languages;
        let changed_languages: Vec<String> = old_layer
            .languages
            .keys()
            .chain(new_languages.keys())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter(|lang| old_layer.languages.get(*lang) != new_languages.get(*lang))
            .cloned()
            .collect();
        ReloadReport {
            changed_keys,
            changed_languages,
            diagnostics: Vec::new(),
            kept_last_good: false,
        }
    }

    /// The defaults (Glint's and the extensions'), the user's values and `project`'s.
    fn merged_with(&self, project: &Layer) -> Map<String, Value> {
        let mut values = defaults_map().clone();
        merge_into(&mut values, &self.user.values);
        merge_into(&mut values, &project.values);
        for (key, schema) in self.extensions.iter() {
            // A file that no longer parses keeps values this extension never checked.
            let written = [&project.values, &self.user.values]
                .into_iter()
                .filter_map(|layer| layer.get(key))
                .find(|value| self.extensions.validate(key, value).is_ok());
            match written.or_else(|| schema.get("default")) {
                Some(value) => values.insert(key.to_string(), value.clone()),
                None => values.remove(key),
            };
        }
        values
    }

    fn recompute(&mut self) {
        let values = self.merged_with(&self.project);
        match Settings::deserialize(Value::Object(values.clone())) {
            Ok(settings) => {
                self.merged = Arc::new(settings);
                self.merged_values = values;
            }
            // Unreachable in practice: every value was validated on its own.
            Err(e) => log::error!("merged settings failed to deserialize: {e}"),
        }
        match self.language_cache.lock() {
            Ok(mut cache) => cache.clear(),
            Err(poisoned) => poisoned.into_inner().clear(),
        }
    }
}

/// The text of the file at `path`; `None` when there is no such file.
pub(crate) fn read_optional(path: &Path) -> io::Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn changed_keys(old: &Map<String, Value>, new: &Map<String, Value>) -> Vec<String> {
    old.keys()
        .chain(new.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|k| old.get(*k) != new.get(*k))
        .cloned()
        .collect()
}

/// Merges `overrides` into `base`. Object-valued settings whose default is an object
/// (`files.exclude`, `files.associations`, ...) merge member-wise, like VS Code;
/// everything else is replaced.
pub(crate) fn merge_into(base: &mut Map<String, Value>, overrides: &Map<String, Value>) {
    for (key, value) in overrides {
        match (base.get_mut(key), value) {
            (Some(Value::Object(existing)), Value::Object(new)) if is_mergeable(key) => {
                for (k, v) in new {
                    existing.insert(k.clone(), v.clone());
                }
            }
            _ => {
                base.insert(key.clone(), value.clone());
            }
        }
    }
}

fn is_mergeable(key: &str) -> bool {
    matches!(defaults_map().get(key), Some(Value::Object(_)))
}

/// The flat map of all default values (`"editor.fontSize": 13`, ...).
pub fn defaults_map() -> &'static Map<String, Value> {
    static DEFAULTS: OnceLock<Map<String, Value>> = OnceLock::new();
    DEFAULTS.get_or_init(|| match serde_json::to_value(Settings::default()) {
        Ok(Value::Object(map)) => map,
        // Serializing plain data cannot fail; keep the store usable if it ever does.
        _ => Map::new(),
    })
}

/// Settings that choose programs or their environment for this machine. VS Code
/// scopes these as `machine`: a folder's `.glint/settings.json` cannot set them (a
/// cloned repository must not pick the shell Glint runs), only the user file can.
pub const MACHINE_SCOPED_KEYS: &[&str] = &[
    "glint.terminal.shell",
    "glint.extensions.autoInstallLanguages",
    "glint.lsp.servers",
    // The programs the agent chat runs, and the registry that names some of them: what runs when a
    // message is sent is the person's choice.
    "glint.agent.claudePath",
    "glint.agent.codexPath",
    "glint.agent.cursorPath",
    "glint.agent.servers",
    "glint.agent.registry",
    // The accounts the agents run with and the folders they keep them in: a cloned repository does
    // not choose whose account runs, nor a folder to read.
    "glint.agent.profiles",
    // The machines task chats run on and the `ssh` that reaches them: a cloned repository does not
    // send work, or its own program, to another computer.
    "glint.machines",
    "glint.sshPath",
    // The one of them that chats go to.
    "glint.agent.machine",
    // Whether this computer runs programs for another Glint, where, and on which port: a cloned
    // repository does not open this computer to anyone.
    "glint.host.enabled",
    "glint.host.folder",
    "glint.host.background",
    "glint.host.port",
    // Whether it takes tasks only when nobody uses it, and where it keeps their output.
    "glint.host.onlyWhenIdle",
    "glint.host.sessionLog",
    // The programs a terminal chat runs.
    "glint.agent.terminalCommands",
    // The MCP servers every agent chat is given: each names a program to run or a place to send
    // headers, so a cloned repository cannot add one this way (its `.mcp.json` waits for trust and
    // a yes instead).
    "glint.mcp.servers",
    "glint.mcp.projectServers",
    // Where Glint reads the MCP Registry from: a cloned repository does not point the Extensions
    // view at a list of its own choosing.
    "glint.mcp.registryUrl",
    // The server the person's YouTrack token is sent to: a cloned repository must not name another
    // one.
    "glint.youtrack.url",
    // Where Glint writes agent chats' worktrees: a cloned repository must not point it elsewhere.
    "glint.agent.worktreeFolder",
    // Whether Glint reads every chat for search and keeps their text in its data folder: the
    // person's data, which a cloned repository does not delete.
    "glint.agent.searchChatText",
    // Whether Glint sends Claude Code's sign-in token to Anthropic for the plan's usage: a cloned
    // repository does not turn that on.
    "glint.agent.usageLimits",
    // The program that formats on every save.
    "prettier.prettierPath",
    // The interface language is the person's, as VS Code keeps it in `argv.json`: a cloned
    // repository does not switch it.
    "locale",
    "terminal.integrated.env.osx",
    "terminal.integrated.profiles.osx",
    "terminal.integrated.defaultProfile.osx",
    "terminal.integrated.env.linux",
    "terminal.integrated.profiles.linux",
    "terminal.integrated.defaultProfile.linux",
    "terminal.integrated.env.windows",
    "terminal.integrated.profiles.windows",
    "terminal.integrated.defaultProfile.windows",
];

/// `true` for keys only the user settings may set (see [`MACHINE_SCOPED_KEYS`]).
pub fn is_machine_scoped(key: &str) -> bool {
    MACHINE_SCOPED_KEYS.contains(&key)
}

/// Keys Glint accepts and checks but does not act on yet: VS Code's names, kept so a
/// settings file written for VS Code stays valid and the value is there when the
/// behavior is built. Nothing may claim they work (OWNER-PRINCIPLES "nothing may
/// mislead"), so the Settings page tags them "Soon", their schema description says so,
/// and an import lists them as not carried over. `tests/every_key_is_read.rs` fails
/// when a key has no reader and is not here, and when a key here gains one.
pub const NOT_YET_USED_KEYS: &[&str] = &[
    "editor.bracketPairColorization.enabled",
    "editor.codeLens",
    "editor.formatOnPaste",
    "editor.inlayHints.enabled",
    "editor.mouseWheelZoom",
    "editor.multiCursorModifier",
    "editor.stickyScroll.enabled",
    "explorer.compactFolders",
    "explorer.confirmDragAndDrop",
    "files.autoSave",
    "files.autoSaveDelay",
    "files.encoding",
    "files.eol",
    "files.hotExit",
    "files.watcherExclude",
    "git.autofetch",
    "git.enabled",
    "search.exclude",
    "search.smartCase",
    "search.useIgnoreFiles",
];

/// `true` for a key Glint keeps but does not act on yet (see [`NOT_YET_USED_KEYS`]).
pub fn is_not_yet_used(key: &str) -> bool {
    NOT_YET_USED_KEYS.contains(&key)
}

/// `true` when `key` is a Glint settings key.
pub fn is_known_key(key: &str) -> bool {
    defaults_map().contains_key(key)
}

/// All Glint settings keys, sorted (independent of `serde_json`'s `preserve_order`
/// feature, which other crates in the build may enable).
pub fn known_keys() -> impl Iterator<Item = &'static str> {
    static KEYS: OnceLock<Vec<&'static str>> = OnceLock::new();
    KEYS.get_or_init(|| {
        let mut keys: Vec<&'static str> = defaults_map().keys().map(String::as_str).collect();
        keys.sort_unstable();
        keys
    })
    .iter()
    .copied()
}

/// Parses a language block key: `"[rust]"` → `["rust"]`,
/// `"[javascript][typescript]"` → `["javascript", "typescript"]`.
pub fn parse_language_key(key: &str) -> Option<Vec<String>> {
    let inner = key.strip_prefix('[')?.strip_suffix(']')?;
    let ids: Vec<String> = inner.split("][").map(str::to_string).collect();
    let valid = ids
        .iter()
        .all(|id| !id.is_empty() && !id.contains(['[', ']']) && !id.trim().is_empty());
    valid.then_some(ids)
}

/// Built-in per-language defaults (same spirit as VS Code's).
fn default_language_overrides() -> BTreeMap<String, Map<String, Value>> {
    let entries: [(&str, &[(&str, Value)]); 4] = [
        ("markdown", &[("editor.wordWrap", Value::from("on"))]),
        (
            "yaml",
            &[
                ("editor.tabSize", Value::from(2)),
                ("editor.insertSpaces", Value::from(true)),
            ],
        ),
        ("go", &[("editor.insertSpaces", Value::from(false))]),
        ("makefile", &[("editor.insertSpaces", Value::from(false))]),
    ];
    entries
        .into_iter()
        .map(|(lang, values)| {
            let map = values
                .iter()
                .map(|(k, v)| ((*k).to_string(), v.clone()))
                .collect();
            (lang.to_string(), map)
        })
        .collect()
}

/// Why a settings key does not take a value.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ValueError {
    /// It is of another type than the key's.
    #[error("{}", clean_serde_message(&source.to_string()))]
    Type {
        /// The key.
        key: String,
        /// What serde said.
        source: Shared<serde_json::Error>,
    },
    /// A number out of the bounds the key's schema gives.
    #[error("{}", out_of_range(*value, *min, *max))]
    Range {
        /// The key.
        key: String,
        /// The number.
        value: f64,
        /// The least it takes, if it has one.
        min: Option<f64>,
        /// The most it takes, if it has one.
        max: Option<f64>,
    },
    /// It is of another type than the schema of an extension's key says.
    #[error("value must be {wanted}")]
    Kind {
        /// The key.
        key: String,
        /// The type it takes, in words.
        wanted: &'static str,
    },
    /// It is none of the values an extension's key takes.
    #[error("{value} is not one of {}", allowed.iter().map(Value::to_string).collect::<Vec<_>>().join(", "))]
    NotListed {
        /// The key.
        key: String,
        /// The value.
        value: Value,
        /// The values it takes.
        allowed: Vec<Value>,
    },
    /// An item of a list is wrong.
    #[error("item {number}: {source}")]
    Item {
        /// Which, from one.
        number: usize,
        /// What is wrong with it.
        source: Box<ValueError>,
    },
}

fn out_of_range(n: f64, min: Option<f64>, max: Option<f64>) -> String {
    match (min, max) {
        (Some(min), Some(max)) => format!("{n} is out of range ({min} to {max})"),
        (Some(min), None) => format!("{n} is below the minimum {min}"),
        (None, Some(max)) => format!("{n} is above the maximum {max}"),
        (None, None) => format!("{n} is not a finite number"),
    }
}

/// Checks a single value against the typed model and the numeric bounds of its schema
/// (`editor.tabSize` ≥ 1, `editor.fontSize` 6–100, ...). `Ok` for unknown keys.
pub fn validate_value(key: &str, value: &Value) -> Result<(), ValueError> {
    if !is_known_key(key) {
        return Ok(());
    }
    let mut single = Map::new();
    single.insert(key.to_string(), value.clone());
    Settings::deserialize(Value::Object(single))
        .map(|_| ())
        .map_err(|error| ValueError::Type {
            key: key.to_string(),
            source: error.into(),
        })?;
    check_bounds(key, value)
}

/// Enforces `minimum` / `maximum` of the key's schema on a number (the typed model
/// alone would accept `editor.tabSize: 0` or `editor.fontSize: 1e40`).
fn check_bounds(key: &str, value: &Value) -> Result<(), ValueError> {
    super::schema::setting_schema(key).map_or(Ok(()), |schema| check_range(key, schema, value))
}

/// Enforces the `minimum` / `maximum` of the `schema` of `key` on a number.
pub(super) fn check_range(key: &str, schema: &Value, value: &Value) -> Result<(), ValueError> {
    let Some(n) = value.as_f64() else {
        return Ok(());
    };
    let min = schema.get("minimum").and_then(Value::as_f64);
    let max = schema.get("maximum").and_then(Value::as_f64);
    let out_of_range =
        !n.is_finite() || min.is_some_and(|min| n < min) || max.is_some_and(|max| n > max);
    if !out_of_range {
        return Ok(());
    }
    Err(ValueError::Range {
        key: key.to_string(),
        value: n,
        min,
        max,
    })
}

fn clean_serde_message(message: &str) -> String {
    if message.contains("did not match any variant of untagged enum") {
        "value has the wrong type".to_string()
    } else {
        message.to_string()
    }
}

/// Parses and validates one settings file. `Err` only for errors that make the whole
/// file unusable (syntax, root not an object).
fn machine_scoped_in_project(doc: &JsoncDocument, pointer: &str, key: &str) -> Diagnostic {
    Diagnostic::unlocated(
        Severity::Warning,
        format!("`{key}` can only be set in user settings; it is ignored here"),
        doc.key_range(pointer),
    )
    .with_key(key)
}

fn parse_layer(
    text: &str,
    previous: &Layer,
    project: bool,
    extensions: &ExtensionSettings,
) -> Result<Layer, Diagnostic> {
    let doc = JsoncDocument::parse(text)?;
    let root = match doc.value() {
        Value::Object(map) => map.clone(),
        Value::Null => Map::new(),
        _ => {
            return Err(Diagnostic::error(
                "A settings file must contain a JSON object",
                text,
                doc.value_range(""),
            ));
        }
    };

    // Fast path: everything valid (the common case) needs one deserialize.
    let plain: Map<String, Value> = root
        .iter()
        .filter(|(k, _)| is_known_key(k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let all_plain_valid = plain.iter().all(|(k, v)| check_bounds(k, v).is_ok())
        && Settings::deserialize(Value::Object(plain)).is_ok();

    // File order (not map order, which depends on serde_json features): later
    // `"[lang]"` blocks override earlier ones for the same language.
    let mut entries: Vec<(&String, &Value)> = root.iter().collect();
    entries.sort_by_key(|(key, _)| {
        doc.span(&child_pointer("", key))
            .map_or(usize::MAX, |s| s.value.start)
    });

    let mut layer = Layer::default();
    for (key, value) in entries {
        let pointer = child_pointer("", key);
        if key.starts_with('[') {
            let Some(languages) = parse_language_key(key) else {
                layer.diagnostics.push(
                    Diagnostic::unlocated(
                        Severity::Error,
                        format!("Invalid language block `{key}`: expected `[languageId]`"),
                        doc.key_range(&pointer),
                    )
                    .with_key(key.clone()),
                );
                continue;
            };
            let Value::Object(block) = value else {
                layer.diagnostics.push(
                    Diagnostic::unlocated(
                        Severity::Error,
                        format!("Language block `{key}` must be an object"),
                        doc.value_range(&pointer),
                    )
                    .with_key(key.clone()),
                );
                continue;
            };
            for language in &languages {
                let previous_block = previous.languages.get(language);
                let entry = layer.languages.entry(language.clone()).or_default();
                for (inner_key, inner_value) in block {
                    let inner_pointer = child_pointer(&pointer, inner_key);
                    if project && is_machine_scoped(inner_key) {
                        layer.diagnostics.push(machine_scoped_in_project(
                            &doc,
                            &inner_pointer,
                            inner_key,
                        ));
                        continue;
                    }
                    if inner_key.starts_with('[') {
                        layer.diagnostics.push(
                            Diagnostic::unlocated(
                                Severity::Error,
                                "Language blocks cannot be nested",
                                doc.key_range(&inner_pointer),
                            )
                            .with_key(format!("{key}.{inner_key}")),
                        );
                        continue;
                    }
                    check_entry(
                        &doc,
                        &inner_pointer,
                        inner_key,
                        inner_value,
                        false,
                        previous_block,
                        entry,
                        &mut layer.diagnostics,
                        extensions,
                    );
                }
            }
            continue;
        }
        if project && is_machine_scoped(key) {
            layer
                .diagnostics
                .push(machine_scoped_in_project(&doc, &pointer, key));
            continue;
        }
        check_entry(
            &doc,
            &pointer,
            key,
            value,
            all_plain_valid,
            Some(&previous.values),
            &mut layer.values,
            &mut layer.diagnostics,
            extensions,
        );
    }
    // A profile whose id an added agent has is left out (the agent keeps the id); the file says
    // why.
    if let (Some(Value::Array(profiles)), Some(Value::Object(servers))) = (
        layer.values.get("glint.agent.profiles"),
        layer.values.get("glint.agent.servers"),
    ) {
        let pointer = child_pointer("", "glint.agent.profiles");
        for (index, profile) in profiles.iter().enumerate() {
            if let Some(id) = profile.get("id").and_then(Value::as_str)
                && servers.contains_key(id)
            {
                layer.diagnostics.push(
                    Diagnostic::unlocated(
                        Severity::Warning,
                        format!(
                            "`{id}` names an agent of `glint.agent.servers`; this profile is ignored"
                        ),
                        doc.value_range(&child_pointer(&pointer, &index.to_string())),
                    )
                    .with_key("glint.agent.profiles"),
                );
            }
        }
    }
    // A multi-language key reports duplicates once per language; keep the first.
    dedup_diagnostics(&mut layer.diagnostics);
    // Report in file order, then compute every line/column in one pass.
    layer.diagnostics.sort_by_key(|d| d.range.start);
    locate_all(text, &mut layer.diagnostics);
    Ok(layer)
}

#[allow(clippy::too_many_arguments)] // Internal helper; grouping these adds noise.
fn check_entry(
    doc: &JsoncDocument,
    pointer: &str,
    key: &str,
    value: &Value,
    known_valid: bool,
    previous: Option<&Map<String, Value>>,
    out: &mut Map<String, Value>,
    diagnostics: &mut Vec<Diagnostic>,
    extensions: &ExtensionSettings,
) {
    let of_an_extension = extensions.schema(key).is_some();
    if !is_known_key(key) && !of_an_extension {
        diagnostics.push(
            Diagnostic::unlocated(
                Severity::Warning,
                format!("Unknown setting `{key}`"),
                doc.key_range(pointer),
            )
            .with_key(key)
            .unknown(),
        );
        out.insert(key.to_string(), value.clone());
        return;
    }
    let result = if of_an_extension {
        extensions.validate(key, value)
    } else if known_valid {
        Ok(())
    } else {
        validate_value(key, value)
    };
    match result {
        Ok(()) => {
            out.insert(key.to_string(), value.clone());
            // A map whose model leaves out entries it cannot take says which.
            if key == "glint.agent.servers"
                && let Value::Object(entries) = value
            {
                for id in entries.keys() {
                    if let Some(problem) = super::model::agent_id_problem(id) {
                        diagnostics.push(
                            Diagnostic::unlocated(
                                Severity::Warning,
                                problem,
                                doc.key_range(&child_pointer(pointer, id)),
                            )
                            .with_key(key),
                        );
                    }
                }
            }
            // A setup or cleanup value Glint cannot use runs nothing; the file says why.
            if (key == super::worktree_setup::SETUP_KEY
                || key == super::worktree_setup::CLEANUP_KEY)
                && let Some(problem) = super::worktree_setup::commands_problem(key, value)
            {
                diagnostics.push(
                    Diagnostic::unlocated(Severity::Error, problem, doc.value_range(pointer))
                        .with_key(key),
                );
            }
            if key == "glint.machines" {
                for (index, problem) in super::model::machine_problems(value) {
                    diagnostics.push(
                        Diagnostic::unlocated(
                            Severity::Warning,
                            problem,
                            doc.value_range(&child_pointer(pointer, &index.to_string())),
                        )
                        .with_key(key),
                    );
                }
            }
            if key == "glint.agent.profiles" {
                for (index, problem) in super::model::profile_problems(value) {
                    diagnostics.push(
                        Diagnostic::unlocated(
                            Severity::Warning,
                            problem,
                            doc.value_range(&child_pointer(pointer, &index.to_string())),
                        )
                        .with_key(key),
                    );
                }
            }
            if key == "glint.mcp.servers"
                && let Value::Object(entries) = value
            {
                for (name, entry) in entries {
                    if let Some(problem) = super::model::mcp_server_problem(name, entry) {
                        diagnostics.push(
                            Diagnostic::unlocated(
                                Severity::Warning,
                                problem,
                                doc.value_range(&child_pointer(pointer, name)),
                            )
                            .with_key(key),
                        );
                    }
                }
            }
        }
        Err(message) => {
            let kept = previous.and_then(|p| p.get(key)).cloned();
            let suffix = if kept.is_some() {
                "; keeping the previous value"
            } else {
                "; using the default"
            };
            diagnostics.push(
                Diagnostic::unlocated(
                    Severity::Error,
                    format!("Invalid value for `{key}`: {message}{suffix}"),
                    doc.value_range(pointer),
                )
                .with_key(key),
            );
            if let Some(kept) = kept {
                out.insert(key.to_string(), kept);
            }
        }
    }
}

fn dedup_diagnostics(diagnostics: &mut Vec<Diagnostic>) {
    let mut seen = BTreeSet::new();
    diagnostics.retain(|d| seen.insert((d.range.start, d.range.end, d.message.clone())));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostic::LineColumn;
    use crate::settings::model::*;

    fn words(report: &ReloadReport) -> Vec<String> {
        let problems = report.diagnostics.iter();
        problems.map(ToString::to_string).collect()
    }

    /// A file that does not parse, or holds no object, changes nothing. One wrong entry is said,
    /// with its place, and the others are read.
    #[test]
    fn a_problem_in_the_file_is_said_and_the_rest_holds() {
        let mut store = SettingsStore::new();
        store.set_text(LayerKind::User, r#"{ "editor.fontSize": 15 }"#);
        for (text, problem) in [
            (
                "{\n  \"editor.fontSize\": 16,\n  oops\n}",
                "3:3: error: Expected string for object property",
            ),
            (
                "[1, 2]",
                "1:1: error: A settings file must contain a JSON object",
            ),
        ] {
            let report = store.set_text(LayerKind::User, text);
            assert!(report.kept_last_good && report.changed_keys.is_empty());
            assert_eq!(words(&report), [problem]);
            assert_eq!(store.diagnostics(LayerKind::User), report.diagnostics);
            assert_eq!(store.settings().editor.font_size, 15.0);
        }
        let text = "\u{feff}{\r\n  // Шрифт\r\n  \"editor.fontFamily\": \"Шрифт\",\r\n  \"vim.enable\": true,\r\n  \"[rust]\": 5,\r\n  \"[]\": {},\r\n  \"[a]]\": {},\r\n  \"[a][b]\": { \"[c]\": {} }\r\n}\r\n";
        let report = store.set_text(LayerKind::User, text);
        assert!(!report.kept_last_good);
        assert_eq!(
            words(&report),
            [
                "4:3: warning: Unknown setting `vim.enable`",
                "5:13: error: Language block `[rust]` must be an object",
                "6:3: error: Invalid language block `[]`: expected `[languageId]`",
                "7:3: error: Invalid language block `[a]]`: expected `[languageId]`",
                "8:15: error: Language blocks cannot be nested",
            ]
        );
        assert_eq!(store.settings().editor.font_family, "Шрифт");
        // Kept: an extension that is not read yet may know the key.
        assert_eq!(store.value("vim.enable"), Some(&Value::Bool(true)));
        for empty in ["", "  \n\t", "// nothing\n/* here */"] {
            let report = store.set_text(LayerKind::User, empty);
            assert_eq!(words(&report), [""; 0], "{empty:?}");
            assert_eq!(store.settings(), &Settings::default(), "{empty:?}");
        }
    }

    /// The other keys of the file still change; the one with the wrong value stays as it was, and
    /// in a language's block too.
    #[test]
    fn invalid_value_keeps_previous_value_of_that_key() {
        let mut store = SettingsStore::new();
        let text = r#"{ "editor.fontSize": 15, "editor.tabSize": 2 }"#;
        store.set_text(LayerKind::User, text);
        let text = r#"{
  "editor.fontSize": "big",
  "editor.tabSize": 3,
  "editor.cursorBlinking": "smoth",
  "editor.lineHeight": -1,
  "window.zoomLevel": 100,
  "[go]": { "editor.tabSize": 0 }
}"#;
        let report = store.set_text(LayerKind::User, text);
        assert!(!report.kept_last_good);
        assert_eq!(
            words(&report),
            [
                "2:22: error: Invalid value for `editor.fontSize`: invalid type: string \"big\", expected f32; keeping the previous value",
                "4:28: error: Invalid value for `editor.cursorBlinking`: unknown variant `smoth`, expected one of `blink`, `smooth`, `phase`, `expand`, `solid`; using the default",
                "5:24: error: Invalid value for `editor.lineHeight`: -1 is out of range (0 to 150); using the default",
                "6:23: error: Invalid value for `window.zoomLevel`: 100 is out of range (-8 to 8); using the default",
                "7:31: error: Invalid value for `editor.tabSize`: 0 is out of range (1 to 32); using the default",
            ]
        );
        let settings = store.settings();
        let editor = &settings.editor;
        assert_eq!((editor.font_size, editor.tab_size), (15.0, 3));
        assert_eq!(editor.cursor_blinking, CursorBlinking::Smooth);
        assert_eq!(editor.line_height, 22.0);
        assert_eq!(settings.workbench.zoom_level, 0.0);
        assert_eq!(store.for_language("go").editor.tab_size, 3);
        // What the Settings tab asks of a value before it writes it.
        let tab = |size: i32| validate_value("editor.tabSize", &serde_json::json!(size));
        assert_eq!((tab(1), tab(32)), (Ok(()), Ok(())));
        assert!(tab(0).is_err() && tab(33).is_err());
    }

    #[test]
    fn layering_user_project_language() {
        let mut store = SettingsStore::new();
        let r = store.set_text(
            LayerKind::User,
            r#"{
                // user
                "editor.fontSize": 14,
                "editor.tabSize": 2,
                "[rust]": { "editor.tabSize": 8, "editor.rulers": [100] },
            }"#,
        );
        assert!(r.diagnostics.is_empty(), "{:?}", r.diagnostics);
        assert_eq!(r.changed_keys, vec!["editor.fontSize", "editor.tabSize"]);
        assert_eq!(r.changed_languages, vec!["rust"]);

        let r = store.set_text(
            LayerKind::Project,
            r#"{ "editor.tabSize": 3, "[rust]": { "editor.insertSpaces": false } }"#,
        );
        assert_eq!(r.changed_keys, vec!["editor.tabSize"]);
        assert_eq!(store.settings().editor.tab_size, 3);
        assert_eq!(store.settings().editor.font_size, 14.0);

        let rust = store.for_language("rust");
        assert_eq!(rust.editor.tab_size, 8, "user [rust] beats project global");
        assert!(!rust.editor.insert_spaces);
        assert_eq!(rust.editor.ruler_columns().collect::<Vec<_>>(), vec![100]);
        // Cached instance is reused.
        assert!(Arc::ptr_eq(&rust, &store.for_language("rust")));

        // Built-in language defaults sit below user language blocks but above globals.
        let md = store.for_language("markdown");
        assert_eq!(md.editor.word_wrap, WordWrap::On);
        let py = store.for_language("python");
        assert_eq!(py.editor.tab_size, 3);
    }

    #[test]
    fn object_settings_merge_with_defaults() {
        let mut store = SettingsStore::new();
        store.set_text(
            LayerKind::User,
            r#"{ "files.exclude": { "**/target": true, "**/.git": false } }"#,
        );
        let excluded: Vec<_> = store.settings().files.excluded_globs().collect();
        assert!(excluded.contains(&"**/target"));
        assert!(excluded.contains(&"**/.DS_Store"));
        assert!(!excluded.contains(&"**/.git"));
    }

    #[test]
    fn later_language_blocks_win_in_file_order() {
        let mut store = SettingsStore::new();
        store.set_text(
            LayerKind::User,
            r#"{ "[javascript][typescript]": { "editor.tabSize": 2 }, "[javascript]": { "editor.tabSize": 3 } }"#,
        );
        assert_eq!(store.for_language("javascript").editor.tab_size, 3);
        assert_eq!(store.for_language("typescript").editor.tab_size, 2);
        store.set_text(
            LayerKind::User,
            r#"{ "[javascript]": { "editor.tabSize": 3 }, "[javascript][typescript]": { "editor.tabSize": 2 } }"#,
        );
        assert_eq!(store.for_language("javascript").editor.tab_size, 2);
    }

    #[test]
    fn island_layout_lists_each_tool_once() {
        let mut store = SettingsStore::new();
        let layout = store.settings().glint.island_layout();
        assert_eq!(
            layout.left,
            [Tool::Files, Tool::Git, Tool::Work, Tool::Chats]
        );
        assert_eq!(layout.right, [Tool::Task, Tool::Outline]);
        let r = store.set_text(
            LayerKind::User,
            r#"{ "glint.layout.left": ["files", "git", "files"],
                 "glint.layout.bottom": ["terminal", "git"],
                 "glint.layout.right": ["outline", "terminal", "debug"],
                 "glint.layout.extra": ["nope"] }"#,
        );
        assert_eq!(r.diagnostics.len(), 1, "unknown key warning only");
        let layout = store.settings().glint.island_layout();
        assert_eq!(layout.left, [Tool::Files, Tool::Git]);
        assert_eq!(layout.bottom, [Tool::Terminal]);
        assert_eq!(layout.right, [Tool::Outline, Tool::Debug]);
        let r = store.set_text(
            LayerKind::User,
            r#"{ "glint.layout.left": ["files", "minimap"] }"#,
        );
        assert_eq!(r.diagnostics.len(), 1, "an unknown tool is a wrong value");
        assert_eq!(
            store.settings().glint.island_layout().left,
            [Tool::Files, Tool::Git],
            "previous value kept"
        );
    }

    /// Real VS Code files carry hundreds of extension settings; positions must not be
    /// recomputed from the start of the file for each warning.
    ///
    /// Budget (`cargo perf-test`): 20,000 unknown keys reported in under 1 s.
    #[glint_perf_macros::perf]
    fn many_unknown_keys_are_reported_quickly() {
        let mut text = String::from("{");
        for i in 0..20_000 {
            text.push_str(&format!("\"ext{i}.option\": {i},"));
        }
        text.push_str("\"editor.fontSize\": \"big\"}");
        let r = SettingsStore::new().set_text(LayerKind::User, &text);
        assert_eq!(r.diagnostics.len(), 20_001);
        assert!(
            r.diagnostics
                .windows(2)
                .all(|w| w[0].position <= w[1].position)
        );
        let last = r.diagnostics.last().expect("last");
        assert_eq!(
            last.position,
            LineColumn::of_offset(&text, last.range.start)
        );
    }

    #[test]
    fn clearing_and_files() {
        let dir = crate::test_support::TempDir::new("store");
        let path = dir.path().join("settings.json");
        let mut store = SettingsStore::new();
        let r = store.load_file(LayerKind::User, &path);
        assert!(
            r.changed_keys.is_empty() && r.diagnostics.is_empty(),
            "missing file is empty"
        );
        std::fs::write(&path, r#"{ "editor.fontSize": 18 }"#).expect("write");
        let r = store.reload(LayerKind::User);
        assert_eq!(r.changed_keys, vec!["editor.fontSize"]);
        assert_eq!(store.path(LayerKind::User), Some(path.as_path()));
        let r = store.clear(LayerKind::User);
        assert_eq!(r.changed_keys, vec!["editor.fontSize"]);
        assert_eq!(store.settings().editor.font_size, 13.0);

        let root = dir.path().join("proj");
        std::fs::create_dir_all(root.join(".glint")).expect("mkdir");
        std::fs::write(
            root.join(".glint/settings.json"),
            r#"{ "files.autoSave": "afterDelay" }"#,
        )
        .expect("write");
        store.set_project_root(Some(&root));
        assert_eq!(store.settings().files.auto_save, AutoSave::AfterDelay);
        store.set_project_root(None);
        assert_eq!(store.settings().files.auto_save, AutoSave::Off);
    }

    /// A folder's own settings on top of the user's, whichever project the store follows:
    /// what a folder that is opening, or open in another window, filters its files with.
    #[test]
    fn settings_with_another_projects_layer() {
        let dir = crate::test_support::TempDir::new("store-other-project");
        let mut store = SettingsStore::new();
        store.set_text(
            LayerKind::User,
            r#"{ "editor.fontSize": 18, "files.exclude": { "**/*.tmp": true } }"#,
        );
        let followed = dir.path().join("followed");
        dir.write(
            "followed/.glint/settings.json",
            r#"{ "explorer.excludeGitIgnore": false }"#,
        );
        store.set_project_root(Some(&followed));
        let other = dir.path().join("other");
        dir.write(
            "other/.glint/settings.json",
            r#"// The folder's own.
            { "explorer.excludeGitIgnore": true, "files.exclude": { "**/build": true } }"#,
        );
        let settings = store.settings_with_project(&other);
        assert!(settings.explorer.exclude_git_ignore);
        assert_eq!(settings.editor.font_size, 18.0, "the user's layer under it");
        let excluded: Vec<&str> = settings.files.excluded_globs().collect();
        assert!(
            excluded.contains(&"**/*.tmp") && excluded.contains(&"**/build"),
            "{excluded:?}"
        );
        assert!(
            !store.settings().explorer.exclude_git_ignore,
            "the followed project's layer is left as it is"
        );
        // No file, or one that does not parse: the user's settings alone.
        let bare = store.settings_with_project(&dir.path().join("bare"));
        assert!(!bare.explorer.exclude_git_ignore);
        assert_eq!(bare.editor.font_size, 18.0);
        dir.write("broken/.glint/settings.json", "{ \"explorer.");
        let broken = store.settings_with_project(&dir.path().join("broken"));
        assert_eq!(broken.editor.font_size, 18.0);
    }

    #[test]
    fn line_height_semantics() {
        let mut e = EditorSettings {
            line_height: 0.0,
            ..EditorSettings::default()
        };
        assert_eq!(e.line_height_px(), 20.0);
        e.line_height = 1.5;
        e.font_size = 14.0;
        assert_eq!(e.line_height_px(), 21.0);
        e.line_height = 24.0;
        assert_eq!(e.line_height_px(), 24.0);
    }
}

#[cfg(test)]
mod automatic_language {
    use super::*;
    #[test]
    fn automatic_language_installation_is_the_users_choice() {
        let key = "glint.extensions.autoInstallLanguages";
        assert_eq!(defaults_map().get(key), Some(&Value::Bool(true)));
        assert!(MACHINE_SCOPED_KEYS.contains(&key));
    }
}
