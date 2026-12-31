//! The settings keys the installed extensions add: each comes with its schema, a small part of JSON
//! Schema, and is known, checked and shown as Glint's own keys are.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use serde_json::Value;

use super::schema::settings_schema;
use super::store::{ValueError, is_known_key};

/// The settings keys extensions add, each with its schema: `type` (`string`, `number`,
/// `integer`, `boolean` or `array`), `default`, `description`, and `enum`, `minimum`,
/// `maximum` and `items` where they apply.
///
/// ```
/// use glint_settings::settings::{ExtensionSettings, LayerKind, SettingsStore};
/// use serde_json::json;
/// let mut store = SettingsStore::new();
/// store.set_extension_settings(ExtensionSettings::new([(
///     "lua-tools.width".to_string(),
///     json!({ "type": "integer", "minimum": 40, "default": 80, "description": "The width." }),
/// )]));
/// assert_eq!(store.value("lua-tools.width"), Some(&json!(80)));
/// store.set_text(LayerKind::User, r#"{ "lua-tools.width": 100 }"#);
/// assert_eq!(store.value("lua-tools.width"), Some(&json!(100)));
/// ```
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExtensionSettings {
    keys: BTreeMap<String, Value>,
}

impl ExtensionSettings {
    /// The keys with their schemas. A key Glint has itself stays Glint's, and of two
    /// extensions' same key the first is kept: both are said in the log.
    pub fn new(keys: impl IntoIterator<Item = (String, Value)>) -> Self {
        let mut kept = BTreeMap::new();
        for (key, schema) in keys {
            if is_known_key(&key) || key.starts_with('[') {
                log::warn!("an extension's setting {key} is ignored: Glint has it itself");
                continue;
            }
            match kept.entry(key) {
                Entry::Vacant(free) => {
                    free.insert(schema);
                }
                Entry::Occupied(taken) => {
                    log::warn!("a second extension's setting {} is ignored", taken.key());
                }
            }
        }
        ExtensionSettings { keys: kept }
    }

    /// `true` when no extension adds a key.
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// The schema of `key`, when an extension adds it.
    pub fn schema(&self, key: &str) -> Option<&Value> {
        self.keys.get(key)
    }

    /// The keys with their schemas, sorted by key.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.keys.iter().map(|(key, schema)| (key.as_str(), schema))
    }

    /// Checks `value` against the schema of `key`. `Ok` for a key no extension adds.
    pub fn validate(&self, key: &str, value: &Value) -> Result<(), ValueError> {
        self.schema(key)
            .map_or(Ok(()), |schema| check(key, schema, value))
    }

    /// The schema of `settings.json` with these keys beside Glint's own, in the file and in
    /// its `"[language]"` blocks.
    pub fn settings_schema(&self) -> Value {
        let mut root = settings_schema().clone();
        for place in ["/properties", "/definitions/languageOverrides/properties"] {
            if let Some(Value::Object(properties)) = root.pointer_mut(place) {
                for (key, schema) in &self.keys {
                    properties.insert(key.clone(), schema.clone());
                }
            }
        }
        root
    }
}

/// Whether `value` is one the `schema` of `key` takes.
fn check(key: &str, schema: &Value, value: &Value) -> Result<(), ValueError> {
    let kind = schema
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let (fits, wanted) = match kind {
        "string" => (value.is_string(), "a string"),
        "boolean" => (value.is_boolean(), "true or false"),
        "number" => (value.is_number(), "a number"),
        "integer" => (value.is_i64() || value.is_u64(), "a whole number"),
        "array" => (value.is_array(), "a list"),
        // A schema with another type was refused with the manifest.
        _ => (true, ""),
    };
    if !fits {
        return Err(ValueError::Kind {
            key: key.to_string(),
            wanted,
        });
    }
    if let Some(allowed) = schema.get("enum").and_then(Value::as_array)
        && !allowed.contains(value)
    {
        return Err(ValueError::NotListed {
            key: key.to_string(),
            value: value.clone(),
            allowed: allowed.clone(),
        });
    }
    if value.is_number() {
        super::store::check_range(key, schema, value)?;
    }
    if let (Some(items), Some(item)) = (value.as_array(), schema.get("items")) {
        for (index, value) in items.iter().enumerate() {
            check(key, item, value).map_err(|error| ValueError::Item {
                number: index + 1,
                source: Box::new(error),
            })?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::{LayerKind, SettingsStore};
    use super::*;

    fn lua() -> ExtensionSettings {
        ExtensionSettings::new([
            (
                "lua-tools.style".to_string(),
                json!({ "type": "string", "enum": ["std", "compact"], "default": "std",
                    "description": "How it formats." }),
            ),
            (
                "lua-tools.width".to_string(),
                json!({ "type": "integer", "minimum": 40, "maximum": 200, "default": 80,
                    "description": "The width of a line." }),
            ),
            (
                "lua-tools.globals".to_string(),
                json!({ "type": "array", "items": { "type": "string" }, "default": [],
                    "description": "Names it knows." }),
            ),
            // Glint's own key: ignored.
            (
                "editor.tabSize".to_string(),
                json!({ "type": "string", "default": "x", "description": "No." }),
            ),
        ])
    }

    #[test]
    fn panel_settings_never_include_the_last_projects_override() {
        let mut store = SettingsStore::new();
        store.set_extension_settings(lua());
        store.set_text(LayerKind::Project, r#"{"lua-tools.width":120}"#);
        assert_eq!(store.value("lua-tools.width"), Some(&json!(120)));
        assert_eq!(
            store.extension_user_value("lua-tools.width"),
            Some(&json!(80))
        );
        store.set_text(LayerKind::User, r#"{"lua-tools.width":90}"#);
        assert_eq!(
            store.extension_user_value("lua-tools.width"),
            Some(&json!(90))
        );
        assert_eq!(store.extension_user_value("editor.tabSize"), None);
        assert_eq!(store.value("lua-tools.width"), Some(&json!(120)));
    }

    /// An extension's keys are in the schema, checked in settings.json with a position, have their
    /// defaults, and go with the extension.
    #[test]
    fn extension_configuration_in_the_schema() {
        let mut store = SettingsStore::new();
        let text = r#"{
  "lua-tools.style": "wide",
  "lua-tools.width": 100,
  "lua-tools.globals": ["vim", 3],
  "other.key": 1
}"#;
        let report = store.set_text(LayerKind::User, text);
        assert_eq!(report.diagnostics.len(), 4, "{:?}", report.diagnostics);
        assert!(
            report
                .diagnostics
                .iter()
                .all(|d| d.unknown && d.message.starts_with("Unknown setting"))
        );

        // The extension is read after the file: the file is checked again.
        let reports = store.set_extension_settings(lua());
        let said: Vec<String> = reports
            .iter()
            .flat_map(|(_, report)| &report.diagnostics)
            .map(ToString::to_string)
            .collect();
        assert_eq!(said.len(), 3, "{said:?}");
        assert!(
            said[0].starts_with("2:22: error: ")
                && said[0].contains("lua-tools.style")
                && said[0].contains(r#""wide" is not one of "std", "compact""#),
            "{said:?}"
        );
        assert!(
            said[1].contains("item 2: value must be a string"),
            "{said:?}"
        );
        assert!(said[2].contains("Unknown setting `other.key`"), "{said:?}");
        // Wrong values give the default; right ones hold; Glint's own key is Glint's.
        assert_eq!(store.value("lua-tools.style"), Some(&json!("std")));
        assert_eq!(store.value("lua-tools.width"), Some(&json!(100)));
        assert_eq!(store.value("lua-tools.globals"), Some(&json!([])));
        assert_eq!(store.settings().editor.tab_size, 4);

        // A later wrong value keeps the last good one, and the project's is over the user's.
        let report = store.set_text(LayerKind::User, r#"{ "lua-tools.width": 5 }"#);
        assert_eq!(report.diagnostics.len(), 1);
        assert_eq!(store.value("lua-tools.width"), Some(&json!(100)));
        store.set_text(LayerKind::Project, r#"{ "lua-tools.width": 120 }"#);
        assert_eq!(store.value("lua-tools.width"), Some(&json!(120)));

        // The schema has them, in the file and in a language's block.
        let schema = lua().settings_schema();
        assert_eq!(
            schema["properties"]["lua-tools.style"]["enum"],
            json!(["std", "compact"])
        );
        assert_eq!(schema["properties"]["editor.tabSize"]["type"], "integer");
        assert!(
            schema["definitions"]["languageOverrides"]["properties"]["lua-tools.width"].is_object()
        );

        // Uninstalled: unknown again, with no default.
        store.set_text(LayerKind::Project, "{}");
        store.set_text(LayerKind::User, "{}");
        store.set_extension_settings(ExtensionSettings::default());
        assert_eq!(store.value("lua-tools.width"), None);
    }

    /// A file that does not parse keeps its last good values when the extensions change.
    #[test]
    fn a_broken_file_keeps_its_values_when_extensions_change() {
        let mut store = SettingsStore::new();
        store.set_text(LayerKind::User, r#"{ "lua-tools.width": "x" }"#);
        store.set_text(LayerKind::User, "{ broken");
        let reports = store.set_extension_settings(lua());
        assert!(reports.iter().any(|(_, report)| report.kept_last_good));
        // The kept value was never checked by this extension's schema: its default is read.
        assert_eq!(store.value("lua-tools.width"), Some(&json!(80)));
    }
}
