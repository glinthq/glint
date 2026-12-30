//! What the tests of the settings files share.

use glint_settings::Diagnostic;
use glint_settings::settings::{LayerKind, SettingsStore};
use serde_json::{Value, json};

/// A store whose person's file sets `key` to `value`, and the problems of that file.
pub fn with(key: &str, value: &Value) -> (SettingsStore, Vec<Diagnostic>) {
    let mut store = SettingsStore::new();
    let report = store.set_text(LayerKind::User, &json!({ key: value }).to_string());
    (store, report.diagnostics)
}
