//! Typed, layered settings with JSON Schema.

mod extension;
pub mod launch_json;
pub mod mcp_json;
pub mod model;
pub mod schema;
pub mod store;
pub mod worktree_setup;

pub use extension::ExtensionSettings;
pub use model::*;
pub use schema::{KNOWN_LANGUAGE_IDS, LANGUAGE_KEY_PATTERN, setting_schema, settings_schema};
pub use store::{
    LayerKind, MACHINE_SCOPED_KEYS, NOT_YET_USED_KEYS, ReloadReport, SettingsStore, ValueError,
    defaults_map, is_known_key, is_machine_scoped, is_not_yet_used, known_keys, parse_language_key,
    validate_value,
};
