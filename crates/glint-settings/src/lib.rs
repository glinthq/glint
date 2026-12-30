//! # glint-settings
//!
//! UI-independent configuration for Glint: settings, keymaps, command ids, JSON Schema
//! and importers from other editors. No GPUI dependency; background work uses plain
//! threads and channels.
//!
//! | Module | What it does |
//! |---|---|
//! | [`settings`] | Typed [`Settings`] with VS Code key names (`editor.fontSize`) and Glint keys (`glint.layout.left`); layered [`SettingsStore`] (defaults < user < project < `"[lang]"` blocks) that keeps the last good values on errors; JSON Schema for completion |
//! | [`keymap`] | `keymap.json` in VS Code format (`-command` removals), `when`-clause parser, presets (VS Code, JetBrains, Sublime, Zed) |
//! | [`commands`] | Command registry with stable ids (VS Code ids where an equivalent exists), titles, categories and default macOS keybindings |
//! | [`watch`] | Hot reload: [`LiveConfig`] watches the files with `notify` and reports changed keys |
//! | [`import`] | Detect VS Code, Cursor, Windsurf, VSCodium, Zed, JetBrains IDEs and Sublime Text; plan an import ([`import::ImportPlan`]) and [`import::apply`] it, preserving comments |
//! | [`jsonc`], [`edit`] | JSON with comments: parsing with byte spans, comment-preserving edits, atomic writes |
//! | [`diagnostic`] | Errors and warnings with line/column |
//!
//! ## Files
//!
//! - `~/.config/glint/settings.json`, `keymap.json`, `themes/*.json` ([`ConfigPaths`]);
//! - `<project>/.glint/settings.json` ([`paths::project_settings_path`]).
//!
//! All are JSON with `//` comments and trailing commas (a UTF-8 byte order mark is
//! accepted). Syntax errors keep the previous values and are reported with line and
//! column; an invalid value of one key (wrong type, or out of the schema's range such as
//! `editor.tabSize: 0`) keeps that key's previous value; unknown keys are warnings.
//! Overlapping `"[lang]"` blocks apply in file order.
//!
//! ## Notes for the editor and the app shell
//!
//! - Typed values: `store.for_language(lang_id)` for anything per-language (tab size,
//!   rulers, word wrap); [`settings::EditorSettings::line_height_px`] resolves
//!   `editor.lineHeight`; [`settings::GlintSettings::island_layout`] gives the island
//!   tabs with each tool once.
//! - Keys: [`Keymap::bindings`] with [`KeySequence::to_gpui`] for `gpui::KeyBinding`
//!   (GPUI decides which one a pressed key runs), [`Keymap::primary_keys`] for the key
//!   shown next to a command.
//! - Writing: the settings UI edits one key with [`edit::set_setting`] and saves with
//!   [`edit::write_atomic`] (comments, BOM and symlinked files are preserved); the
//!   watcher then reloads it.
//!
//! ## Example
//!
//! ```
//! use glint_settings::keymap::Keymap;
//! use glint_settings::settings::{LayerKind, SettingsStore, setting_schema};
//! use glint_settings::{CommandRegistry, Platform};
//!
//! // Settings: defaults < user < project < "[lang]".
//! let mut store = SettingsStore::new();
//! let report = store.set_text(LayerKind::User, r#"{
//!     // comments and trailing commas are fine
//!     "editor.fontSize": 14,
//!     "[rust]": { "editor.rulers": [100] },
//! }"#);
//! assert_eq!(report.changed_keys, ["editor.fontSize"]);
//! assert_eq!(store.settings().editor.font_size, 14.0);
//! assert_eq!(store.settings().editor.line_height_px(), 22.0);
//! assert_eq!(store.for_language("rust").editor.ruler_columns().collect::<Vec<_>>(), [100]);
//!
//! // Errors point at the exact position and keep the last good values.
//! let report = store.set_text(LayerKind::User, "{\n  \"editor.fontSize\": 15,,\n}");
//! assert!(report.kept_last_good);
//! assert_eq!(report.diagnostics[0].position.line, 2);
//! assert_eq!(store.settings().editor.font_size, 14.0);
//!
//! // Schema for completion and the settings UI.
//! let blink = setting_schema("editor.cursorBlinking").unwrap();
//! assert_eq!(blink["default"], "smooth");
//!
//! // Keymap: the preset from settings plus keymap.json.
//! let mut keymap = Keymap::new(store.settings().glint.keymap_preset, Platform::Mac);
//! keymap.set_user_text(r#"[{ "key": "ctrl+t", "command": "workbench.action.terminal.new" }]"#);
//! let own = keymap.bindings().last().unwrap();
//! assert_eq!(own.command, "workbench.action.terminal.new");
//! assert_eq!(own.keys.to_gpui(), "ctrl-t");
//!
//! // Islands: each tool at most once, first place wins.
//! let layout = store.settings().glint.island_layout();
//! use glint_settings::settings::Tool;
//! assert_eq!(layout.right, [Tool::Task, Tool::Outline]);
//!
//! // Commands: titles and the key to show next to them.
//! let save = CommandRegistry::global().get("workbench.action.files.save").unwrap();
//! assert_eq!(save.palette_label_on(Platform::Mac), "File: Save");
//! assert_eq!(keymap.primary_keys(&save.id).unwrap().to_gpui(), "cmd-s");
//!
//! // The same preset as Windows and Linux have it.
//! let pc = Keymap::new(store.settings().glint.keymap_preset, Platform::Windows);
//! assert_eq!(pc.primary_keys(&save.id).unwrap().to_gpui(), "ctrl-s");
//! ```
//!
//! ## Hot reload
//!
//! ```no_run
//! use glint_settings::{ConfigPaths, LiveConfig};
//! let paths = ConfigPaths::user().expect("home directory");
//! let (live, initial_reports) = LiveConfig::start(&paths, None).expect("watcher");
//! // On a background task: every event carries the changed keys and diagnostics.
//! for event in live.events().iter() {
//!     println!("{event:?}");
//! }
//! ```
//!
//! ## Importing from another editor
//!
//! ```no_run
//! use glint_settings::import::{apply, detect_installed_editors, plan_import, ImportOptions, ImportTarget};
//! use glint_settings::ConfigPaths;
//! let target = ImportTarget::new(&ConfigPaths::user().expect("home directory"));
//! for editor in detect_installed_editors() {
//!     let plan = plan_import(&editor, &ImportOptions::default(), &target);
//!     println!("{}: {} mapped, {} unmapped, {} conflicts",
//!         plan.source_name, plan.applied.len(), plan.unmapped.len(), plan.conflicts.len());
//!     // ...show the preview, let the user resolve conflicts, then:
//!     apply(&plan).expect("write settings");
//! }
//! ```

#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

pub mod commands;
pub mod diagnostic;
pub mod edit;
pub mod import;
pub mod jsonc;
pub mod keymap;
pub mod paths;
pub mod settings;
pub mod watch;

/// The bodies of the fuzz targets (`fuzz/`): built for tests and with the `fuzzing` feature only.
#[cfg(any(test, feature = "fuzzing"))]
#[doc(hidden)]
pub mod fuzzing;

pub use commands::{Category, CommandInfo, CommandRegistry};
pub use diagnostic::{Diagnostic, LineColumn, Severity};
pub use glint_platform::Platform;
pub use keymap::{KeyBinding, KeySequence, Keymap, KeymapPreset, Keystroke, WhenExpr};
pub use paths::ConfigPaths;
pub use settings::{LayerKind, ReloadReport, Settings, SettingsStore};
pub use watch::{ConfigEvent, LiveConfig};

#[cfg(test)]
pub(crate) mod test_support;
