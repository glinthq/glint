//! Importers: bring settings and keybindings over from other editors.
//!
//! Everything is local and read-only until [`apply`] is called:
//!
//! 1. [`detect_installed_editors`] (or [`detect_editors`] with an explicit home
//!    directory) finds VS Code, Cursor, Windsurf, VSCodium, Zed, JetBrains IDEs and
//!    Sublime Text configuration on this Mac.
//! 2. [`plan_import`] reads that editor's files and the current Glint files and builds an
//!    [`ImportPlan`]: what maps (`applied`), what has no Glint equivalent (`unmapped`, with
//!    a reason) and what clashes with something the user already set in Glint
//!    (`conflicts`, each with a [`ConflictResolution`] the UI can flip).
//! 3. [`apply`] merges the plan into `settings.json` / `keymap.json`, preserving the
//!    comments and formatting of those files, with atomic writes.
//!
//! VS Code-family settings and keybindings map directly (Glint reuses VS Code keys and
//! command ids) with a small table for the exceptions; Zed, Sublime and JetBrains go
//! through translation tables.

mod detect;
mod jetbrains;
pub mod mcp;
mod sublime;
mod vscode;
mod zed;

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use glint_platform::Platform;
use serde_json::{Map, Value, json};

pub use detect::{
    DetectedEditor, EditorKind, EditorRoots, detect_editors, detect_editors_in, detect_editors_on,
    detect_installed_editors,
};

use crate::commands::{CommandRegistry, DEFAULT_KEYBINDINGS};
use crate::diagnostic::Diagnostic;
use crate::edit::{append_keymap_entries, set_setting, write_atomic};
use crate::jsonc::JsoncDocument;
use crate::keymap::{KeySequence, KeymapEntry, KeymapPreset, WhenExpr};
use crate::paths::ConfigPaths;
use crate::settings::{is_known_key, is_not_yet_used, parse_language_key, validate_value};

/// What to import.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImportOptions {
    /// Global settings (font, indentation, rulers, ...).
    pub settings: bool,
    /// `"[lang]"` blocks and per-language settings.
    pub language_settings: bool,
    /// Keybindings (and the matching keymap preset).
    pub keybindings: bool,
    /// The platform the other editor's files were written on: which of its
    /// per-system settings and keymaps apply, and which default keys Glint compares
    /// with. This machine's, unless a test says otherwise.
    pub platform: Platform,
}

impl Default for ImportOptions {
    fn default() -> Self {
        ImportOptions::on(Platform::native())
    }
}

impl ImportOptions {
    /// Everything, read as `platform` writes it.
    pub fn on(platform: Platform) -> Self {
        ImportOptions {
            settings: true,
            language_settings: true,
            keybindings: true,
            platform,
        }
    }
}

/// The Glint files an import writes to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportTarget {
    /// Glint `settings.json`.
    pub settings: PathBuf,
    /// Glint `keymap.json`.
    pub keymap: PathBuf,
}

impl ImportTarget {
    /// The user files of `paths`.
    pub fn new(paths: &ConfigPaths) -> Self {
        ImportTarget {
            settings: paths.settings(),
            keymap: paths.keymap(),
        }
    }
}

/// One change an import makes.
#[derive(Clone, Debug, PartialEq)]
pub enum ImportEdit {
    /// Set a settings key (inside `"[language]"` when given).
    Setting {
        /// Language block, if any.
        language: Option<String>,
        /// Glint settings key.
        key: String,
        /// Value to write.
        value: Value,
    },
    /// Append a `keymap.json` entry.
    Keybinding(KeymapEntry),
}

impl ImportEdit {
    /// Short human-readable form: `editor.fontSize = 14`, `cmd+d → undo`.
    pub fn describe(&self) -> String {
        match self {
            ImportEdit::Setting {
                language,
                key,
                value,
            } => match language {
                Some(lang) => format!("[{lang}] {key} = {value}"),
                None => format!("{key} = {value}"),
            },
            ImportEdit::Keybinding(entry) => {
                let mut s = format!("{} → {}", entry.key, entry.command);
                if let Some(when) = &entry.when {
                    s.push_str(&format!(" (when {when})"));
                }
                s
            }
        }
    }
}

/// An item that maps cleanly.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportItem {
    /// What it was in the source editor (`"editor.fontSize"`, `"cmd+d: workspace::Save"`).
    pub source: String,
    /// What Glint will get.
    pub edit: ImportEdit,
    /// Remark for the preview ("approximated", "already in keymap.json", ...).
    pub note: Option<String>,
}

/// Kind of a source item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ItemKind {
    /// A setting.
    Setting,
    /// A keybinding.
    Keybinding,
}

/// An item with no Glint equivalent.
#[derive(Clone, Debug, PartialEq)]
pub struct UnmappedItem {
    /// Setting or keybinding.
    pub kind: ItemKind,
    /// What it was in the source editor.
    pub source: String,
    /// Its value there.
    pub value: Value,
    /// Why it is not imported (English).
    pub reason: String,
}

/// How to resolve a [`Conflict`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ConflictResolution {
    /// Keep what the user already has in Glint (default).
    #[default]
    KeepExisting,
    /// Overwrite with the imported value.
    UseImported,
}

/// An imported item that clashes with the user's current Glint configuration.
#[derive(Clone, Debug, PartialEq)]
pub struct Conflict {
    /// What it was in the source editor.
    pub source: String,
    /// The edit the import would make.
    pub edit: ImportEdit,
    /// The current Glint value (setting value, or the clashing keymap entry).
    pub existing: Value,
    /// What [`apply`] will do.
    pub resolution: ConflictResolution,
}

/// The preview of an import. Nothing is written until [`apply`].
#[derive(Clone, Debug, PartialEq)]
pub struct ImportPlan {
    /// Source editor.
    pub editor: EditorKind,
    /// Display name of the source ("Visual Studio Code", "RustRover 2025.2").
    pub source_name: String,
    /// Where the import writes.
    pub target: ImportTarget,
    /// Items that map cleanly.
    pub applied: Vec<ImportItem>,
    /// Items with no Glint equivalent.
    pub unmapped: Vec<UnmappedItem>,
    /// Items that clash with the current Glint configuration.
    pub conflicts: Vec<Conflict>,
    /// The keymap preset matching the source editor, when keybindings are imported.
    pub preset: Option<KeymapPreset>,
    /// Files that could not be read or parsed (`path:line:col: message`).
    pub problems: Vec<String>,
}

impl ImportPlan {
    /// Sets the resolution of every conflict.
    pub fn resolve_all(&mut self, resolution: ConflictResolution) {
        for c in &mut self.conflicts {
            c.resolution = resolution;
        }
    }

    /// The edits [`apply`] will perform, in order.
    pub fn edits(&self) -> impl Iterator<Item = &ImportEdit> {
        self.applied.iter().map(|i| &i.edit).chain(
            self.conflicts
                .iter()
                .filter(|c| c.resolution == ConflictResolution::UseImported)
                .map(|c| &c.edit),
        )
    }
}

/// What [`apply`] wrote.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ApplyReport {
    /// `settings.json` path when it was written.
    pub settings_written: Option<PathBuf>,
    /// `keymap.json` path when it was written.
    pub keymap_written: Option<PathBuf>,
    /// Number of settings set.
    pub settings_changed: usize,
    /// Number of keybindings appended.
    pub keybindings_added: usize,
}

/// Why [`apply`] failed. Files are written atomically, so a failure leaves each file
/// either fully updated or untouched.
#[derive(Debug)]
pub enum ImportError {
    /// Reading or writing a file failed.
    Io {
        /// The file.
        path: PathBuf,
        /// The error.
        source: io::Error,
    },
    /// The existing Glint file has a syntax error, so it cannot be merged safely.
    Syntax {
        /// The file.
        path: PathBuf,
        /// The error with its position.
        diagnostic: Diagnostic,
    },
}

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImportError::Io { path, source } => write!(f, "{}: {source}", path.display()),
            ImportError::Syntax { path, diagnostic } => {
                write!(f, "{}:{diagnostic}", path.display())
            }
        }
    }
}

impl std::error::Error for ImportError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ImportError::Io { source, .. } => Some(source),
            ImportError::Syntax { diagnostic, .. } => Some(diagnostic),
        }
    }
}

/// Reads `editor`'s files and the current Glint files and plans the import.
pub fn plan_import(
    editor: &DetectedEditor,
    options: &ImportOptions,
    target: &ImportTarget,
) -> ImportPlan {
    let mut problems = Vec::new();
    let existing = Existing::load(target, &mut problems);
    let mut builder = PlanBuilder::new(editor, target, &existing, options.platform);
    builder.plan.problems = problems;
    match editor.kind {
        EditorKind::VsCode | EditorKind::Cursor | EditorKind::Windsurf | EditorKind::VsCodium => {
            vscode::plan(&mut builder, editor, options);
        }
        EditorKind::Zed => zed::plan(&mut builder, editor, options),
        EditorKind::Sublime => sublime::plan(&mut builder, editor, options),
        EditorKind::JetBrains => jetbrains::plan(&mut builder, editor, options),
    }
    builder.finish()
}

/// Writes the plan into the target files, merging with what is there and preserving
/// comments. Keybindings already present are not duplicated.
pub fn apply(plan: &ImportPlan) -> Result<ApplyReport, ImportError> {
    let mut report = ApplyReport::default();
    let mut settings_edits = Vec::new();
    let mut keymap_entries = Vec::new();
    for edit in plan.edits() {
        match edit {
            ImportEdit::Setting {
                language,
                key,
                value,
            } => settings_edits.push((language.as_deref(), key.as_str(), value)),
            ImportEdit::Keybinding(entry) => keymap_entries.push(entry.clone()),
        }
    }

    if !settings_edits.is_empty() {
        let path = &plan.target.settings;
        let original = read_or_default(path, SETTINGS_HEADER)?;
        let mut text = original.clone();
        for (language, key, value) in settings_edits {
            let next = set_setting(&text, key, value, language).map_err(|diagnostic| {
                ImportError::Syntax {
                    path: path.clone(),
                    diagnostic,
                }
            })?;
            if next != text {
                report.settings_changed += 1;
                text = next;
            }
        }
        if text != original || !path.exists() {
            write_atomic(path, &ensure_trailing_newline(text)).map_err(|source| {
                ImportError::Io {
                    path: path.clone(),
                    source,
                }
            })?;
            report.settings_written = Some(path.clone());
        }
    }

    if !keymap_entries.is_empty() {
        let path = &plan.target.keymap;
        let original = read_or_default(path, KEYMAP_HEADER)?;
        let present: Vec<KeymapEntry> = JsoncDocument::parse(&original)
            .map(|doc| keymap_entries_of(doc.value()))
            .map_err(|diagnostic| ImportError::Syntax {
                path: path.clone(),
                diagnostic,
            })?;
        let mut fresh: Vec<KeymapEntry> = Vec::new();
        for entry in keymap_entries {
            let duplicate = present
                .iter()
                .chain(fresh.iter())
                .any(|p| same_entry(p, &entry));
            if !duplicate {
                fresh.push(entry);
            }
        }
        if !fresh.is_empty() {
            let text = append_keymap_entries(&original, &fresh).map_err(|diagnostic| {
                ImportError::Syntax {
                    path: path.clone(),
                    diagnostic,
                }
            })?;
            write_atomic(path, &ensure_trailing_newline(text)).map_err(|source| {
                ImportError::Io {
                    path: path.clone(),
                    source,
                }
            })?;
            report.keymap_written = Some(path.clone());
            report.keybindings_added = fresh.len();
        }
    }
    Ok(report)
}

const SETTINGS_HEADER: &str = "// Glint settings (JSON with comments). \"Open Settings\" in the command palette lists every key.\n{\n}\n";
const KEYMAP_HEADER: &str =
    "// Glint keybindings, applied on top of the keymap preset (VS Code format).\n[\n]\n";

fn read_or_default(path: &Path, default: &str) -> Result<String, ImportError> {
    match fs::read_to_string(path) {
        Ok(text) if text.trim().is_empty() => Ok(default.to_string()),
        Ok(text) => Ok(text),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(default.to_string()),
        Err(source) => Err(ImportError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

fn ensure_trailing_newline(mut text: String) -> String {
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text
}

fn keymap_entries_of(value: &Value) -> Vec<KeymapEntry> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|v| serde_json::from_value::<KeymapEntry>(v.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

/// Canonical `(key, when)` of an entry, so `"cmd+shift+p"` equals `"shift+cmd+p"`.
fn canonical_key_when(entry: &KeymapEntry) -> (String, Option<String>) {
    let key = KeySequence::parse(&entry.key)
        .map(|k| k.to_vscode())
        .unwrap_or_else(|_| entry.key.trim().to_string());
    let when = entry
        .when
        .as_deref()
        .filter(|w| !w.trim().is_empty())
        .map(|w| {
            WhenExpr::parse(w)
                .map(|e| e.to_string())
                .unwrap_or_else(|_| w.trim().to_string())
        });
    (key, when)
}

fn same_entry(a: &KeymapEntry, b: &KeymapEntry) -> bool {
    a.command == b.command && a.args == b.args && canonical_key_when(a) == canonical_key_when(b)
}

/// The current Glint configuration an import is merged into.
#[derive(Debug, Default)]
pub(crate) struct Existing {
    settings: Map<String, Value>,
    languages: BTreeMap<String, Map<String, Value>>,
    keymap: Vec<KeymapEntry>,
}

impl Existing {
    fn load(target: &ImportTarget, problems: &mut Vec<String>) -> Self {
        let mut existing = Existing::default();
        if let Some(value) = read_jsonc(&target.settings, problems)
            && let Value::Object(map) = value
        {
            for (key, value) in map {
                match (parse_language_key(&key), value) {
                    (Some(langs), Value::Object(block)) => {
                        for lang in langs {
                            existing
                                .languages
                                .entry(lang)
                                .or_default()
                                .extend(block.clone());
                        }
                    }
                    (_, value) => {
                        existing.settings.insert(key, value);
                    }
                }
            }
        }
        if let Some(value) = read_jsonc(&target.keymap, problems) {
            existing.keymap = keymap_entries_of(&value);
        }
        existing
    }

    fn setting(&self, language: Option<&str>, key: &str) -> Option<&Value> {
        match language {
            Some(lang) => self.languages.get(lang)?.get(key),
            None => self.settings.get(key),
        }
    }
}

/// Reads and parses a JSONC file; `None` when missing or broken (broken files are
/// reported in `problems`).
pub(crate) fn read_jsonc(path: &Path, problems: &mut Vec<String>) -> Option<Value> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(e) => {
            problems.push(format!("{}: {e}", path.display()));
            return None;
        }
    };
    match JsoncDocument::parse(&text) {
        Ok(doc) => Some(doc.into_value()),
        Err(d) => {
            problems.push(format!("{}:{d}", path.display()));
            None
        }
    }
}

/// Reads a text file; `None` when missing (other errors go to `problems`).
pub(crate) fn read_text(path: &Path, problems: &mut Vec<String>) -> Option<String> {
    match fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => {
            problems.push(format!("{}: {e}", path.display()));
            None
        }
    }
}

struct PendingSetting {
    source: String,
    language: Option<String>,
    key: String,
    value: Value,
    note: Option<String>,
}

/// Accumulates a plan, classifying items as they are added.
pub(crate) struct PlanBuilder<'a> {
    /// The platform the source editor's files were written on.
    pub(crate) platform: Platform,
    existing: &'a Existing,
    plan: ImportPlan,
    settings: Vec<PendingSetting>,
    settings_index: HashMap<(Option<String>, String), usize>,
}

impl<'a> PlanBuilder<'a> {
    fn new(
        editor: &DetectedEditor,
        target: &ImportTarget,
        existing: &'a Existing,
        platform: Platform,
    ) -> Self {
        PlanBuilder {
            platform,
            existing,
            plan: ImportPlan {
                editor: editor.kind,
                source_name: editor.name.clone(),
                target: target.clone(),
                applied: Vec::new(),
                unmapped: Vec::new(),
                conflicts: Vec::new(),
                preset: None,
                problems: Vec::new(),
            },
            settings: Vec::new(),
            settings_index: HashMap::new(),
        }
    }

    pub(crate) fn problem(&mut self, message: String) {
        self.plan.problems.push(message);
    }

    /// Plans `key = value`. Later calls for the same key (and language) win.
    pub(crate) fn setting(
        &mut self,
        source: impl Into<String>,
        language: Option<&str>,
        key: &str,
        value: Value,
        note: Option<String>,
    ) {
        let source = source.into();
        if !is_known_key(key) {
            self.unmapped(ItemKind::Setting, source, value, "no Glint equivalent");
            return;
        }
        // A key Glint only keeps would read as moved and then do nothing: say so instead.
        if is_not_yet_used(key) {
            self.unmapped(
                ItemKind::Setting,
                source,
                value,
                "Glint does not use this setting yet",
            );
            return;
        }
        if let Err(message) = validate_value(key, &value) {
            self.unmapped(
                ItemKind::Setting,
                source,
                value,
                format!("value not supported by Glint: {message}"),
            );
            return;
        }
        let pending = PendingSetting {
            source,
            language: language.map(str::to_string),
            key: key.to_string(),
            value,
            note,
        };
        let slot = (pending.language.clone(), pending.key.clone());
        match self.settings_index.get(&slot) {
            Some(&i) => self.settings[i] = pending,
            None => {
                self.settings_index.insert(slot, self.settings.len());
                self.settings.push(pending);
            }
        }
    }

    /// Plans a keybinding (`entry.command` must already be a Glint command id, with an
    /// optional `-` prefix).
    pub(crate) fn keybinding(
        &mut self,
        source: impl Into<String>,
        mut entry: KeymapEntry,
        note: Option<String>,
    ) {
        let source = source.into();
        let original = serde_json::to_value(&entry).unwrap_or(Value::Null);
        if !(entry.is_removal() && entry.key.trim().is_empty()) {
            match KeySequence::parse(&entry.key) {
                Ok(keys) => entry.key = keys.to_vscode(),
                Err(e) => {
                    self.unmapped(
                        ItemKind::Keybinding,
                        source,
                        original,
                        format!("unsupported key: {e}"),
                    );
                    return;
                }
            }
        }
        if let Some(when) = entry.when.take().filter(|w| !w.trim().is_empty()) {
            match WhenExpr::parse(&when) {
                Ok(expr) => entry.when = Some(expr.to_string()),
                Err(e) => {
                    self.unmapped(
                        ItemKind::Keybinding,
                        source,
                        original,
                        format!("unsupported `when` clause: {e}"),
                    );
                    return;
                }
            }
        }
        let duplicate = self.existing.keymap.iter().any(|e| same_entry(e, &entry));
        if duplicate {
            self.plan.applied.push(ImportItem {
                source,
                edit: ImportEdit::Keybinding(entry),
                note: Some("already in keymap.json".into()),
            });
            return;
        }
        if !entry.is_removal() {
            let slot = canonical_key_when(&entry);
            let clash = self.existing.keymap.iter().rev().find(|e| {
                !e.is_removal() && e.command != entry.command && canonical_key_when(e) == slot
            });
            if let Some(clash) = clash {
                let existing = serde_json::to_value(clash).unwrap_or(Value::Null);
                self.plan.conflicts.push(Conflict {
                    source,
                    edit: ImportEdit::Keybinding(entry),
                    existing,
                    resolution: ConflictResolution::KeepExisting,
                });
                return;
            }
        }
        self.plan.applied.push(ImportItem {
            source,
            edit: ImportEdit::Keybinding(entry),
            note,
        });
    }

    /// Records an item that is not imported, once: two rules of the other editor can come to
    /// the same line for the person.
    pub(crate) fn unmapped(
        &mut self,
        kind: ItemKind,
        source: impl Into<String>,
        value: Value,
        reason: impl Into<String>,
    ) {
        let item = UnmappedItem {
            kind,
            source: source.into(),
            value,
            reason: reason.into(),
        };
        let says_the_same =
            |other: &UnmappedItem| other.source == item.source && other.reason == item.reason;
        if !self.plan.unmapped.iter().any(says_the_same) {
            self.plan.unmapped.push(item);
        }
    }

    /// Selects the keymap preset matching the source editor. Writes
    /// `glint.keymap.preset` unless it is the default and the user has not chosen
    /// another one.
    pub(crate) fn preset(&mut self, preset: KeymapPreset, source: impl Into<String>) {
        self.plan.preset = Some(preset);
        let explicit = self.existing.setting(None, "glint.keymap.preset").is_some();
        if preset != KeymapPreset::default() || explicit {
            self.setting(
                source,
                None,
                "glint.keymap.preset",
                json!(preset),
                Some(format!(
                    "{} keyboard shortcuts as the base keymap",
                    preset.name()
                )),
            );
        }
    }

    fn finish(mut self) -> ImportPlan {
        for pending in std::mem::take(&mut self.settings) {
            let edit = ImportEdit::Setting {
                language: pending.language.clone(),
                key: pending.key.clone(),
                value: pending.value.clone(),
            };
            match self
                .existing
                .setting(pending.language.as_deref(), &pending.key)
            {
                Some(current) if *current != pending.value => {
                    self.plan.conflicts.push(Conflict {
                        source: pending.source,
                        edit,
                        existing: current.clone(),
                        resolution: ConflictResolution::KeepExisting,
                    });
                }
                _ => self.plan.applied.push(ImportItem {
                    source: pending.source,
                    edit,
                    note: pending.note,
                }),
            }
        }
        // Settings first, then keybindings, as the preview shows them.
        self.plan
            .applied
            .sort_by_key(|item| matches!(item.edit, ImportEdit::Keybinding(_)));
        self.plan
            .conflicts
            .sort_by_key(|item| matches!(item.edit, ImportEdit::Keybinding(_)));
        self.plan
    }
}

/// The `when` clause Glint uses for a command by default (first default binding), used
/// when a source editor's context cannot be translated.
pub(crate) fn default_when(command: &str) -> Option<String> {
    DEFAULT_KEYBINDINGS
        .iter()
        .find(|b| b.command == command)
        .and_then(|b| b.when.map(str::to_string))
}

/// `true` when `id` is a Glint command.
pub(crate) fn is_command(id: &str) -> bool {
    CommandRegistry::global().contains(id)
}

/// Maps a theme name from another editor to the closest Glint theme.
pub(crate) fn approximate_theme(name: &str) -> (&'static str, String) {
    let lower = name.to_lowercase();
    let light = [
        "light", "breakers", "celeste", "sixteen", "day", "latte", "dawn",
    ]
    .iter()
    .any(|w| lower.contains(w));
    let glint = if light {
        crate::settings::DEFAULT_LIGHT_THEME
    } else {
        crate::settings::DEFAULT_DARK_THEME
    };
    (glint, format!("\"{name}\" is approximated by {glint}"))
}

#[cfg(test)]
mod tests;
