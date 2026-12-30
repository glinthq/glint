//! JSON Schema for `settings.json`, generated from the typed model with schemars.
//!
//! The schema is shaped for editor tooling (completion, hover, validation, the generated
//! settings UI): one flat `properties` object keyed by dotted setting names, every
//! property with a `description`, enumerations as `enum` + `enumDescriptions` (the
//! VS Code convention), and `"[lang]"` blocks that accept the same properties.

use std::sync::OnceLock;

use schemars::generate::SchemaSettings;
use serde_json::{Map, Value, json};

use super::model::Settings;

/// Language ids offered as `"[lang]"` completions (the glint-syntax registry ids).
pub const KNOWN_LANGUAGE_IDS: &[&str] = &[
    "rust",
    "typescript",
    "typescriptreact",
    "javascript",
    "python",
    "go",
    "c",
    "cpp",
    "json",
    "jsonc",
    "toml",
    "yaml",
    "markdown",
    "html",
    "css",
    "shellscript",
    "lua",
];

/// Pattern matching language block keys (`"[rust]"`, `"[javascript][typescript]"`).
pub const LANGUAGE_KEY_PATTERN: &str = r"^(\[[^\[\]]+\])+$";

/// The JSON Schema (draft-07) of `settings.json`. Generated once and cached.
pub fn settings_schema() -> &'static Value {
    static SCHEMA: OnceLock<Value> = OnceLock::new();
    SCHEMA.get_or_init(build_settings_schema)
}

/// The schema of a single setting (`None` for unknown keys).
pub fn setting_schema(key: &str) -> Option<&'static Value> {
    settings_schema().get("properties")?.get(key)
}

fn build_settings_schema() -> Value {
    let generator = SchemaSettings::draft07()
        .with(|s| s.inline_subschemas = true)
        .into_generator();
    let mut root = generator.into_root_schema_for::<Settings>().to_value();
    normalize(&mut root);
    mark_not_yet_used(&mut root);

    let properties = root
        .get("properties")
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));

    let Some(obj) = root.as_object_mut() else {
        return root;
    };
    obj.insert("title".into(), json!("Glint settings"));
    obj.insert(
        "description".into(),
        json!("Glint user or project settings (JSON with comments)."),
    );
    obj.insert("allowComments".into(), json!(true));
    obj.insert("allowTrailingCommas".into(), json!(true));
    obj.remove("required");

    let overrides = json!({
        "type": "object",
        "description": "Settings that apply only to files of this language.",
        "properties": properties,
    });
    obj.insert(
        "definitions".into(),
        json!({ "languageOverrides": overrides }),
    );
    obj.insert(
        "patternProperties".into(),
        json!({ LANGUAGE_KEY_PATTERN: { "$ref": "#/definitions/languageOverrides" } }),
    );
    if let Some(Value::Object(props)) = obj.get_mut("properties") {
        for lang in KNOWN_LANGUAGE_IDS {
            props.insert(
                format!("[{lang}]"),
                json!({
                    "$ref": "#/definitions/languageOverrides",
                    "description": format!("Settings for {lang} files."),
                }),
            );
        }
    }
    root
}

/// The sentence a key Glint keeps but does not act on yet ends its description with,
/// so the hover in `settings.json` and the Settings page never promise a behavior.
pub const NOT_YET_USED_NOTE: &str = "Glint does not use this setting yet.";

fn mark_not_yet_used(root: &mut Value) {
    let Some(Value::Object(props)) = root.get_mut("properties") else {
        return;
    };
    for key in super::store::NOT_YET_USED_KEYS {
        let Some(Value::Object(schema)) = props.get_mut(*key) else {
            continue;
        };
        let description = match schema.get("description").and_then(Value::as_str) {
            Some(text) if !text.is_empty() => format!("{text} {NOT_YET_USED_NOTE}"),
            _ => NOT_YET_USED_NOTE.to_string(),
        };
        schema.insert("description".into(), Value::String(description));
    }
}

/// Rewrites schemars output into the editor-friendly shape described in the module docs.
fn normalize(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for child in map.values_mut() {
                normalize(child);
            }
            consts_to_enum(map);
        }
        Value::Array(items) => items.iter_mut().for_each(normalize),
        _ => {}
    }
}

/// `{"oneOf": [{"const": "a", "description": "A"}, ...]}` →
/// `{"type": "string", "enum": ["a", ...], "enumDescriptions": ["A", ...]}`.
fn consts_to_enum(map: &mut Map<String, Value>) {
    let Some(Value::Array(variants)) = map.get("oneOf") else {
        return;
    };
    let mut values = Vec::with_capacity(variants.len());
    let mut descriptions = Vec::with_capacity(variants.len());
    for variant in variants {
        let Some(v) = variant.as_object() else {
            return;
        };
        let constant = match (v.get("const"), v.get("enum")) {
            (Some(c), _) => c.clone(),
            (None, Some(Value::Array(e))) if e.len() == 1 => e[0].clone(),
            _ => return,
        };
        if !constant.is_string() {
            return;
        }
        values.push(constant);
        descriptions.push(v.get("description").cloned().unwrap_or(json!("")));
    }
    map.remove("oneOf");
    map.insert("type".into(), json!("string"));
    map.insert("enum".into(), Value::Array(values));
    map.insert("enumDescriptions".into(), Value::Array(descriptions));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::store::{is_known_key, known_keys};

    /// The schema is what the settings file completes and the Settings tab lists: every key is in
    /// it with what it does, and nothing else is. A key has a dot, as VS Code's do; `locale` is the
    /// one of theirs without.
    #[test]
    fn every_key_has_a_schema_with_description() {
        let properties = settings_schema()["properties"].as_object().expect("object");
        for key in known_keys() {
            let property = properties.get(key).unwrap_or(&Value::Null);
            let description = property["description"].as_str().unwrap_or_default();
            assert!(!description.is_empty(), "{key} says nothing");
            assert!(key.contains('.') || key == "locale", "{key} has no dot");
        }
        for key in properties.keys() {
            assert!(is_known_key(key) || key.starts_with('['), "{key} is no key");
        }
    }

    /// schemars writes an enumeration with described values as a `oneOf` of constants, which
    /// neither VS Code's completions nor the Settings tab take for a list to choose from.
    #[test]
    fn enumerations_are_enums_with_descriptions() {
        fn constants(schema: &Value) -> bool {
            let listed = schema["oneOf"].as_array();
            listed.is_some_and(|all| all.iter().all(|one| one.get("const").is_some()))
                || schema
                    .as_object()
                    .is_some_and(|map| map.values().any(constants))
                || schema
                    .as_array()
                    .is_some_and(|list| list.iter().any(constants))
        }
        let blinking = setting_schema("editor.cursorBlinking").expect("a schema");
        let values = json!(["blink", "smooth", "phase", "expand", "solid"]);
        assert_eq!(blinking["enum"], values);
        let described = blinking["enumDescriptions"].as_array().map(Vec::len);
        assert_eq!(described, Some(5));
        assert_eq!(blinking["default"], "smooth");
        assert!(!constants(settings_schema()));
    }
}
