//! The settings UI, generated from the `glint_settings` JSON schema: one search
//! across every key, sections in a left navigation, a control per value type
//! (switch, number, text, segmented control or dropdown for enums, list
//! editors for arrays), **User | Workspace** scopes, and an "Edit in
//! settings.json" link on every row.
//!
//! JSON stays the source of truth: every change is written straight into the
//! scope's `settings.json` with `glint_settings::edit::set_setting` (comments
//! and formatting preserved) and an atomic write; the app's settings watcher
//! then reloads it. Each write starts from the file as it is on disk at that
//! moment, so edits made in the editor are never overwritten. Empty number or
//! text fields remove the key (they never write `""`). Values are validated with `glint_settings::settings::validate_value`
//! before they are written.
//!
//! ```ignore
//! use glint_tools::settings_view::{SettingsPaths, SettingsView, SettingsViewEvent};
//! let paths = SettingsPaths {
//!     user: glint_settings::ConfigPaths::user().expect("home").settings(),
//!     workspace: project_root.map(glint_settings::paths::project_settings_path),
//! };
//! let view = cx.new(|cx| SettingsView::new(paths, window, cx));
//! cx.subscribe(&view, |_, _, event: &SettingsViewEvent, cx| match event {
//!     SettingsViewEvent::OpenSettingsJson { scope, key } => { /* open the file at key */ }
//!     _ => {}
//! }).detach();
//! // After the watcher reports a change made elsewhere:
//! view.update(cx, |view, cx| view.reload(window, cx));
//! ```

use glint_theme::Platform;
use std::collections::HashMap;
use std::path::PathBuf;

use glint_kit::badge::Badge;
use glint_kit::button::Button;
use glint_kit::dropdown_menu::DropdownMenu as _;
use glint_kit::input::Input;
use glint_kit::menu::PopupMenuItem;
use glint_kit::select::{Select, SelectOption, SelectSize};
use glint_kit::switch::Switch;
use glint_settings::edit::{remove_setting, set_setting, write_atomic};
use glint_settings::jsonc::parse_jsonc;
use glint_settings::settings::{ExtensionSettings, ValueError, settings_schema, validate_value};
use glint_ui::{Chip, HighlightedLabel, IconButton, IconName, SegmentedControl, Tone, icon};
use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::{
    Action, AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, InteractiveElement, IntoElement, KeyBinding, ParentElement, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use serde_json::{Map, Value};

use crate::errors::saying;
use crate::structure::filter_match;

/// Key context of the settings view.
pub const KEY_CONTEXT: &str = "SettingsEditor";

gpui_kit::actions!(
    glint_settings_view,
    [
        /// Focus the search field (`settings.action.search`).
        FocusSettingsSearch,
        /// Switch between User and Workspace (`settings.switchScope`).
        SwitchScope,
        /// Clear the search (`settings.action.clearSearchResults`).
        ClearSettingsSearch,
    ]
);

/// Command ids handled by the settings view.
pub fn command_actions() -> Vec<(&'static str, Box<dyn Action>)> {
    vec![
        ("settings.action.search", Box::new(FocusSettingsSearch)),
        ("settings.switchScope", Box::new(SwitchScope)),
        (
            "settings.action.clearSearchResults",
            Box::new(ClearSettingsSearch),
        ),
    ]
}

/// Default key bindings, on `platform`, of the settings view.
pub fn key_bindings(platform: Platform) -> Vec<KeyBinding> {
    vec![
        KeyBinding::new(
            platform.pick("cmd-f", "ctrl-f"),
            FocusSettingsSearch,
            Some(KEY_CONTEXT),
        ),
        KeyBinding::new("escape", ClearSettingsSearch, Some(KEY_CONTEXT)),
    ]
}

// ---------------------------------------------------------------- model ----

/// How a setting is edited.
#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    /// `boolean`.
    Switch,
    /// `integer` / `number`, with schema bounds.
    Number {
        /// Whole numbers only.
        integer: bool,
        /// `minimum`.
        min: Option<f64>,
        /// `maximum`.
        max: Option<f64>,
    },
    /// `string` (or `string | null` when `nullable`: empty removes the key).
    Text {
        /// Accepts `null` (empty input).
        nullable: bool,
    },
    /// A string enum.
    Enum {
        /// The values.
        values: Vec<String>,
        /// Per-value descriptions (may be empty).
        descriptions: Vec<String>,
    },
    /// An array of enum strings (ordered, unique): chips + add menu.
    EnumList {
        /// Allowed values.
        values: Vec<String>,
    },
    /// An array of plain values (strings or numbers): chips + add field.
    List {
        /// Items are numbers.
        numeric: bool,
    },
    /// Objects and unions: shown as JSON, edited in settings.json.
    Json,
}

/// One setting from the schema.
#[derive(Clone, Debug, PartialEq)]
pub struct SettingDef {
    /// Dotted key (`editor.fontSize`).
    pub key: String,
    /// Section title (`Editor`).
    pub section: String,
    /// Human title (`Font Size`, `Integrated › Font Size`).
    pub title: String,
    /// Schema description.
    pub description: String,
    /// Schema default.
    pub default: Value,
    /// The control.
    pub control: Control,
    /// Glint keeps the key but does not act on it yet: the row is tagged "Soon".
    pub not_yet_used: bool,
}

const SECTION_ORDER: &[(&str, &str)] = &[
    ("editor", "Editor"),
    ("files", "Files"),
    ("workbench", "Workbench"),
    ("explorer", "Explorer"),
    ("search", "Search"),
    ("terminal", "Terminal"),
    ("git", "Git"),
    ("scm", "Git"),
    ("window", "Window"),
    ("glint", "Glint"),
];

/// "cursorBlinking" → "Cursor Blinking".
pub fn humanize(segment: &str) -> String {
    let mut out = String::new();
    let mut prev_lower = false;
    for (ix, ch) in segment.chars().enumerate() {
        if ch == '_' || ch == '-' {
            out.push(' ');
            prev_lower = false;
            continue;
        }
        if ch.is_uppercase() && prev_lower {
            out.push(' ');
        }
        if ix == 0 || out.ends_with(' ') {
            out.extend(ch.to_uppercase());
        } else {
            out.push(ch);
        }
        prev_lower = ch.is_lowercase() || ch.is_ascii_digit();
    }
    out
}

/// "editor.cursorBlinking" → "Cursor Blinking";
/// "terminal.integrated.fontSize" → "Integrated › Font Size".
pub fn title_for(key: &str) -> String {
    let parts: Vec<&str> = key.split('.').skip(1).collect();
    match parts.as_slice() {
        [] => humanize(key),
        [last] => humanize(last),
        [rest @ .., last] => {
            let category: Vec<String> = rest.iter().map(|p| humanize(p)).collect();
            format!("{} › {}", category.join(" › "), humanize(last))
        }
    }
}

fn section_for(key: &str) -> String {
    let prefix = key.split('.').next().unwrap_or(key);
    SECTION_ORDER
        .iter()
        .find(|(p, _)| *p == prefix)
        .map(|(_, title)| (*title).to_string())
        .unwrap_or_else(|| humanize(prefix))
}

fn section_rank(section: &str) -> usize {
    SECTION_ORDER
        .iter()
        .position(|(_, title)| *title == section)
        .unwrap_or(SECTION_ORDER.len())
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn control_for(schema: &Value) -> Control {
    let ty = schema.get("type");
    let type_is = |name: &str| match ty {
        Some(Value::String(s)) => s == name,
        Some(Value::Array(types)) => types.iter().any(|t| t == name),
        _ => false,
    };
    let nullable = matches!(ty, Some(Value::Array(types)) if types.iter().any(|t| t == "null"));
    if schema.get("enum").is_some() {
        return Control::Enum {
            values: strings(schema.get("enum")),
            descriptions: strings(schema.get("enumDescriptions")),
        };
    }
    if schema.get("anyOf").is_some() || schema.get("oneOf").is_some() || type_is("object") {
        return Control::Json;
    }
    if type_is("boolean") {
        return Control::Switch;
    }
    if type_is("integer") || type_is("number") {
        return Control::Number {
            integer: type_is("integer"),
            min: schema.get("minimum").and_then(Value::as_f64),
            max: schema.get("maximum").and_then(Value::as_f64),
        };
    }
    if type_is("array") {
        let items = schema.get("items");
        if let Some(values) = items.and_then(|i| i.get("enum")) {
            return Control::EnumList {
                values: strings(Some(values)),
            };
        }
        let numeric = items.is_some_and(|i| {
            let item_type = i.get("type").and_then(Value::as_str);
            let any_int = i
                .get("anyOf")
                .and_then(Value::as_array)
                .is_some_and(|alts| {
                    alts.iter()
                        .any(|a| a.get("type") == Some(&Value::from("integer")))
                });
            matches!(item_type, Some("integer") | Some("number")) || any_int
        });
        return Control::List { numeric };
    }
    if type_is("string") {
        return Control::Text { nullable };
    }
    Control::Json
}

/// Every setting of the schema, grouped by section (in Glint's section order)
/// and sorted by key within a section. Language blocks are left out.
pub fn setting_defs() -> Vec<SettingDef> {
    let Some(properties) = settings_schema()
        .get("properties")
        .and_then(Value::as_object)
    else {
        return Vec::new();
    };
    let mut defs: Vec<SettingDef> = properties
        .iter()
        .filter(|(key, _)| !key.starts_with('['))
        .map(|(key, schema)| def_of(key, section_for(key), schema))
        .collect();
    defs.sort_by(|a, b| {
        section_rank(&a.section)
            .cmp(&section_rank(&b.section))
            .then(a.section.cmp(&b.section))
            .then(a.key.cmp(&b.key))
    });
    defs
}

/// The setting `key` with its `schema`, in `section`.
fn def_of(key: &str, section: String, schema: &Value) -> SettingDef {
    SettingDef {
        key: key.to_string(),
        section,
        title: title_for(key),
        description: schema
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .replace('\n', " "),
        default: schema.get("default").cloned().unwrap_or(Value::Null),
        control: control_for(schema),
        not_yet_used: glint_settings::settings::is_not_yet_used(key),
    }
}

/// The settings an extension adds: a section of their own under its name, after Glint's.
#[derive(Clone, Debug, PartialEq)]
pub struct ExtensionSection {
    /// The extension's id.
    pub id: String,
    /// The extension's name.
    pub name: String,
    /// Its keys with their schemas.
    pub settings: ExtensionSettings,
}

/// The settings of `extensions`, by the extension's name and then by key. An extension named
/// as one of Glint's sections or as another extension has its id in its section's title: its
/// settings never stand among another's.
pub fn extension_defs(extensions: &[ExtensionSection]) -> Vec<SettingDef> {
    if extensions.is_empty() {
        return Vec::new();
    }
    let own = sections_of(&setting_defs());
    let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
    let title = |extension: &ExtensionSection| {
        let taken = own.iter().any(|section| same(section, &extension.name))
            || extensions
                .iter()
                .any(|other| other.id != extension.id && same(&other.name, &extension.name));
        if taken {
            format!("{} ({})", extension.name, extension.id)
        } else {
            extension.name.clone()
        }
    };
    let mut defs: Vec<SettingDef> = extensions
        .iter()
        .flat_map(|extension| {
            let title = title(extension);
            extension
                .settings
                .iter()
                .map(move |(key, schema)| def_of(key, title.clone(), schema))
        })
        .collect();
    defs.sort_by(|a, b| a.section.cmp(&b.section).then(a.key.cmp(&b.key)));
    defs
}

/// Whether `def` matches every word of `query` (key, title, description, enum
/// values; case-insensitive).
pub fn matches_query(def: &SettingDef, query: &str) -> bool {
    let haystack = format!(
        "{} {} {} {}",
        def.key,
        def.title,
        def.description,
        match &def.control {
            Control::Enum { values, .. } | Control::EnumList { values } => values.join(" "),
            _ => String::new(),
        }
    )
    .to_lowercase();
    query
        .split_whitespace()
        .all(|word| haystack.contains(&word.to_lowercase()))
}

/// `text` as a field's placeholder: a field is one line, and a prompt may have several.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What committing a text field does (see [`input_change`]).
#[derive(Clone, Debug, PartialEq)]
enum InputChange {
    /// Nothing to write (empty and unset, or unchanged).
    None,
    /// Write this value (for list editors: the item to add).
    Set(Value),
    /// Remove the key from the scope's file (back to the inherited value).
    Remove,
}

/// Why a field's text is not a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
enum InputError {
    /// The setting takes whole numbers only.
    #[error("Enter a whole number.")]
    NotWhole,
    /// The text is no number.
    #[error("Enter a number.")]
    NotANumber,
}

/// Turns the text of a number, text or list field into the change to write.
/// `current` is the value in the active scope's file. An empty field never
/// writes `""` or `null`: it removes the key (or does nothing when unset), so
/// focusing a field and leaving it never adds junk to settings.json.
fn input_change(
    control: &Control,
    text: &str,
    current: Option<&Value>,
) -> Result<InputChange, InputError> {
    let text = text.trim();
    let unset_or_remove = || {
        if current.is_some() {
            InputChange::Remove
        } else {
            InputChange::None
        }
    };
    let changed = |value: Value| {
        if Some(&value) == current {
            InputChange::None
        } else {
            InputChange::Set(value)
        }
    };
    match control {
        Control::Number { integer, .. } => {
            if text.is_empty() {
                return Ok(unset_or_remove());
            }
            let value = if *integer {
                text.parse::<i64>()
                    .map(Value::from)
                    .map_err(|_| InputError::NotWhole)?
            } else {
                match text.parse::<f64>() {
                    Ok(n) if n.is_finite() => serde_json::Number::from_f64(n)
                        .map(Value::Number)
                        .ok_or(InputError::NotANumber)?,
                    _ => return Err(InputError::NotANumber),
                }
            };
            // `13` and `13.0` are the same setting.
            if let (Some(a), Some(b)) = (value.as_f64(), current.and_then(Value::as_f64))
                && a == b
            {
                return Ok(InputChange::None);
            }
            Ok(changed(value))
        }
        Control::Text { .. } => {
            if text.is_empty() {
                return Ok(unset_or_remove());
            }
            Ok(changed(Value::from(text)))
        }
        Control::List { numeric } => {
            if text.is_empty() {
                return Ok(InputChange::None);
            }
            if *numeric {
                text.parse::<i64>()
                    .map(|n| InputChange::Set(Value::from(n)))
                    .map_err(|_| InputError::NotWhole)
            } else {
                Ok(InputChange::Set(Value::from(text)))
            }
        }
        _ => Ok(InputChange::None),
    }
}

/// Which file a change goes to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Scope {
    /// `~/.config/glint/settings.json`.
    #[default]
    User,
    /// `<project>/.glint/settings.json`.
    Workspace,
}

impl Scope {
    /// "User" / "Workspace".
    pub fn label(self) -> &'static str {
        match self {
            Scope::User => "User",
            Scope::Workspace => "Workspace",
        }
    }
}

/// The two settings files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsPaths {
    /// User `settings.json`.
    pub user: PathBuf,
    /// Workspace `.glint/settings.json`, when a folder is open.
    pub workspace: Option<PathBuf>,
}

/// One settings file: its text and parsed top-level values.
#[derive(Clone, Debug, Default)]
struct SettingsFile {
    path: PathBuf,
    text: String,
    values: Map<String, Value>,
    problem: Option<String>,
}

impl SettingsFile {
    fn load(path: PathBuf) -> Self {
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(err) => {
                return Self {
                    problem: Some(format!("{}: {err}", path.display())),
                    path,
                    ..Default::default()
                };
            }
        };
        let (values, problem) = if text.trim().is_empty() {
            (Map::new(), None)
        } else {
            match parse_jsonc(&text) {
                Ok(Value::Object(map)) => (map, None),
                Ok(_) => (
                    Map::new(),
                    Some("settings.json must contain an object".to_string()),
                ),
                Err(diagnostic) => (Map::new(), Some(format!("{}:{diagnostic}", path.display()))),
            }
        };
        Self {
            path,
            text,
            values,
            problem,
        }
    }

    /// Sets (`Some`) or removes (`None`) `key` and writes the file atomically.
    fn write(&mut self, key: &str, value: Option<&Value>) -> anyhow::Result<()> {
        // Start from the file as it is on disk now: it may have been edited in
        // the editor since it was loaded (the watcher's reload can lag behind).
        *self = Self::load(self.path.clone());
        if let Some(problem) = &self.problem {
            return Err(anyhow::Error::msg(problem.clone()));
        }
        let base = if self.text.trim().is_empty() {
            "{\n}\n".to_string()
        } else {
            self.text.clone()
        };
        let next = match value {
            Some(value) => set_setting(&base, key, value, None),
            None => remove_setting(&base, key, None),
        }
        .map_err(|error| saying(error, |d| format!("{}:{d}", self.path.display())))?;
        if next == self.text {
            return Ok(());
        }
        write_atomic(&self.path, &next)
            .map_err(|error| saying(error, |e| format!("{}: {e}", self.path.display())))?;
        *self = Self::load(self.path.clone());
        Ok(())
    }
}

/// Events emitted by [`SettingsView`].
#[derive(Clone, Debug, PartialEq)]
pub enum SettingsViewEvent {
    /// A value was written (`None`: removed, back to the inherited value).
    SettingChanged {
        /// The file.
        scope: Scope,
        /// The key.
        key: String,
        /// The new value.
        value: Option<Value>,
    },
    /// "Edit in settings.json": open the scope's file (at `key` if given).
    OpenSettingsJson {
        /// The file.
        scope: Scope,
        /// The key to reveal.
        key: Option<String>,
    },
    /// Writing failed (also shown on the row).
    Error {
        /// What went wrong.
        message: String,
    },
}

// ----------------------------------------------------------------- view ----

/// The settings view. See the [module docs](self).
pub struct SettingsView {
    focus_handle: FocusHandle,
    defs: Vec<SettingDef>,
    sections: Vec<String>,
    scope: Scope,
    user: SettingsFile,
    workspace: Option<SettingsFile>,
    search: Entity<InputState>,
    inputs: HashMap<String, Entity<InputState>>,
    errors: HashMap<String, String>,
    visible: Vec<usize>,
    active_section: usize,
    scroll: ScrollHandle,
    show_navigation: bool,
    /// How wide the editor was drawn last (zero until known): below
    /// [`NARROW`] the categories give way, as in VS Code's Settings editor.
    width: std::rc::Rc<std::cell::Cell<gpui_kit::Pixels>>,
    /// What the enabled extensions add, after Glint's own `defs`.
    extensions: Vec<ExtensionSection>,
    /// The extensions' fields' events.
    extension_subscriptions: Vec<Subscription>,
    _subscriptions: Vec<Subscription>,
}

/// A Settings editor narrower than this has no room for the categories beside the settings.
const NARROW: gpui_kit::Pixels = px(600.);

/// Whether an editor `width` wide is narrow (a width not known yet is not).
fn narrow_width(width: gpui_kit::Pixels) -> bool {
    width > px(0.) && width < NARROW
}

/// The sections of `defs`, in their order.
fn sections_of(defs: &[SettingDef]) -> Vec<String> {
    let mut sections: Vec<String> = Vec::new();
    for def in defs {
        if !sections.contains(&def.section) {
            sections.push(def.section.clone());
        }
    }
    sections
}

impl EventEmitter<SettingsViewEvent> for SettingsView {}

impl Focusable for SettingsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl SettingsView {
    /// A settings view over `paths` (missing files are created on first write).
    pub fn new(paths: SettingsPaths, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let defs = setting_defs();
        let sections = sections_of(&defs);
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(glint_l10n::tr!(glint_ui::locale(cx), "Search settings"))
        });
        let mut subscriptions =
            vec![
                cx.subscribe_in(&search, window, |this, _, event: &InputEvent, _, cx| {
                    if let InputEvent::Change = event {
                        this.refilter(cx);
                    }
                }),
            ];
        let mut inputs = HashMap::new();
        subscriptions.extend(Self::add_inputs(&defs, &mut inputs, window, cx));
        let mut view = Self {
            focus_handle: cx.focus_handle(),
            defs,
            sections,
            scope: Scope::User,
            user: SettingsFile::load(paths.user),
            workspace: paths.workspace.map(SettingsFile::load),
            search,
            inputs,
            errors: HashMap::new(),
            visible: Vec::new(),
            active_section: 0,
            scroll: ScrollHandle::new(),
            show_navigation: true,
            width: Default::default(),
            extensions: Vec::new(),
            extension_subscriptions: Vec::new(),
            _subscriptions: subscriptions,
        };
        view.refilter(cx);
        view.sync_inputs(window, cx);
        view
    }

    /// The text fields of `defs`, put into `inputs`, and what hears them.
    fn add_inputs(
        defs: &[SettingDef],
        inputs: &mut HashMap<String, Entity<InputState>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Subscription> {
        let mut subscriptions = Vec::new();
        let locale = glint_ui::locale(cx);
        for def in defs {
            let placeholder = match &def.control {
                Control::Number { .. } | Control::Text { .. } => match &def.default {
                    Value::Null => glint_l10n::tr!(locale, "default").to_string(),
                    Value::String(s) if s.is_empty() => {
                        glint_l10n::tr!(locale, "default").to_string()
                    }
                    Value::String(s) => one_line(s),
                    other => other.to_string(),
                },
                Control::List { .. } => glint_l10n::tr!(locale, "Add item").to_string(),
                _ => continue,
            };
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
            let key = def.key.clone();
            subscriptions.push(cx.subscribe_in(
                &input,
                window,
                move |this, input, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.commit_input(&key, input, window, cx),
                    InputEvent::Blur => {
                        let is_list = this
                            .def(&key)
                            .is_some_and(|d| matches!(d.control, Control::List { .. }));
                        if !is_list {
                            this.commit_input(&key, input, window, cx);
                        }
                    }
                    _ => {}
                },
            ));
            inputs.insert(def.key.clone(), input);
        }
        subscriptions
    }

    /// Shows the settings of `extensions` after Glint's own, in place of those before. Nothing
    /// happens for the same ones.
    pub fn set_extensions(
        &mut self,
        extensions: Vec<ExtensionSection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.extensions == extensions {
            return;
        }
        let gone: Vec<String> = self
            .extensions
            .iter()
            .flat_map(|extension| extension.settings.iter())
            .map(|(key, _)| key.to_string())
            .collect();
        self.defs.retain(|def| !gone.contains(&def.key));
        for key in &gone {
            self.inputs.remove(key);
            self.errors.remove(key);
        }
        let added = extension_defs(&extensions);
        self.extension_subscriptions = Self::add_inputs(&added, &mut self.inputs, window, cx);
        self.defs.extend(added);
        self.extensions = extensions;
        self.sections = sections_of(&self.defs);
        self.active_section = self
            .active_section
            .min(self.sections.len().saturating_sub(1));
        self.refilter(cx);
        self.sync_inputs(window, cx);
    }

    /// Checks `value` as `settings.json` would.
    fn check(&self, key: &str, value: &Value) -> Result<(), ValueError> {
        validate_value(key, value)?;
        self.extensions
            .iter()
            .try_for_each(|extension| extension.settings.validate(key, value))
    }

    /// Re-reads both files (call after the watcher reports a change).
    pub fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.user = SettingsFile::load(self.user.path.clone());
        self.workspace = self
            .workspace
            .as_ref()
            .map(|w| SettingsFile::load(w.path.clone()));
        self.sync_inputs(window, cx);
        cx.notify();
    }

    /// Switches the scope that edits go to.
    pub fn set_scope(&mut self, scope: Scope, window: &mut Window, cx: &mut Context<Self>) {
        if scope == Scope::Workspace && self.workspace.is_none() {
            return;
        }
        self.scope = scope;
        self.errors.clear();
        self.sync_inputs(window, cx);
        cx.notify();
    }

    /// The active scope.
    pub fn scope(&self) -> Scope {
        self.scope
    }

    /// Shows or hides the section navigation (hide it in narrow islands).
    pub fn set_show_navigation(&mut self, show: bool, cx: &mut Context<Self>) {
        self.show_navigation = show;
        cx.notify();
    }

    /// Replaces the search text.
    pub fn set_search(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.to_string();
        self.search
            .update(cx, |state, cx| state.set_value(text, window, cx));
        self.refilter(cx);
    }

    /// Keys of the rows that match the search, in display order.
    pub fn visible_keys(&self) -> Vec<&str> {
        self.visible
            .iter()
            .map(|&ix| self.defs[ix].key.as_str())
            .collect()
    }

    /// Number of settings in the schema.
    pub fn total(&self) -> usize {
        self.defs.len()
    }

    /// The value written in `scope`'s file, if any.
    pub fn scope_value(&self, scope: Scope, key: &str) -> Option<&Value> {
        self.file(scope).and_then(|f| f.values.get(key))
    }

    /// The value in effect for the active scope: the scope's file, else (for the
    /// workspace) the user file, else the schema default.
    pub fn effective_value(&self, key: &str) -> Value {
        let own = self.scope_value(self.scope, key);
        let inherited = match self.scope {
            Scope::Workspace => self.scope_value(Scope::User, key),
            Scope::User => None,
        };
        own.or(inherited)
            .cloned()
            .or_else(|| self.def(key).map(|d| d.default.clone()))
            .unwrap_or(Value::Null)
    }

    /// The validation or write error shown on `key`'s row.
    pub fn error_for(&self, key: &str) -> Option<&str> {
        self.errors.get(key).map(String::as_str)
    }

    /// Writes `value` for `key` into the active scope's file (`None` removes the
    /// key). Invalid values are rejected and reported on the row.
    pub fn set_value(&mut self, key: &str, value: Option<Value>, cx: &mut Context<Self>) {
        if let Some(value) = &value
            && let Err(error) = self.check(key, value)
        {
            self.errors.insert(key.to_string(), error.to_string());
            cx.notify();
            return;
        }
        let scope = self.scope;
        let result = match self.file_mut(scope) {
            Some(file) => file.write(key, value.as_ref()),
            None => Err(anyhow::anyhow!("No workspace folder is open.")),
        };
        match result {
            Ok(()) => {
                self.errors.remove(key);
                cx.emit(SettingsViewEvent::SettingChanged {
                    scope,
                    key: key.to_string(),
                    value,
                });
            }
            Err(error) => {
                let message = error.to_string();
                self.errors.insert(key.to_string(), message.clone());
                cx.emit(SettingsViewEvent::Error { message });
            }
        }
        cx.notify();
    }

    fn file(&self, scope: Scope) -> Option<&SettingsFile> {
        match scope {
            Scope::User => Some(&self.user),
            Scope::Workspace => self.workspace.as_ref(),
        }
    }

    fn file_mut(&mut self, scope: Scope) -> Option<&mut SettingsFile> {
        match scope {
            Scope::User => Some(&mut self.user),
            Scope::Workspace => self.workspace.as_mut(),
        }
    }

    fn def(&self, key: &str) -> Option<&SettingDef> {
        self.defs.iter().find(|d| d.key == key)
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().trim().to_string();
        self.visible = (0..self.defs.len())
            .filter(|&ix| query.is_empty() || matches_query(&self.defs[ix], &query))
            .collect();
        cx.notify();
    }

    /// Puts the active scope's values into the text inputs.
    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let display = |value: Option<&Value>| match value {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Null) | None => String::new(),
            Some(other) => other.to_string(),
        };
        let updates: Vec<(Entity<InputState>, String, Option<String>)> = self
            .defs
            .iter()
            .filter_map(|def| {
                let input = self.inputs.get(&def.key)?.clone();
                if matches!(def.control, Control::List { .. }) {
                    return Some((input, String::new(), None));
                }
                let text = display(self.scope_value(self.scope, &def.key));
                // The placeholder shows what applies when this scope leaves the key unset.
                let inherited = match self.scope {
                    Scope::Workspace => self.scope_value(Scope::User, &def.key),
                    Scope::User => None,
                }
                .unwrap_or(&def.default);
                let placeholder = match display(Some(inherited)) {
                    empty if empty.is_empty() => "default".to_string(),
                    other => one_line(&other),
                };
                Some((input, text, Some(placeholder)))
            })
            .collect();
        for (input, text, placeholder) in updates {
            input.update(cx, |state, cx| {
                if state.value().as_ref() != text {
                    state.set_value(text, window, cx);
                }
                if let Some(placeholder) = placeholder {
                    state.set_placeholder(placeholder, window, cx);
                }
            });
        }
    }

    fn commit_input(
        &mut self,
        key: &str,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(def) = self.def(key).cloned() else {
            return;
        };
        let text = input.read(cx).value().to_string();
        let current = self.scope_value(self.scope, key).cloned();
        match input_change(&def.control, &text, current.as_ref()) {
            Err(error) => {
                self.errors.insert(key.to_string(), error.to_string());
                cx.notify();
            }
            Ok(InputChange::None) => {
                if self.errors.remove(key).is_some() {
                    cx.notify();
                }
            }
            Ok(InputChange::Remove) => self.set_value(key, None, cx),
            Ok(InputChange::Set(value)) => {
                if let Control::List { .. } = def.control {
                    let mut items = self
                        .effective_value(key)
                        .as_array()
                        .cloned()
                        .unwrap_or_default();
                    if !items.contains(&value) {
                        items.push(value);
                        self.set_value(key, Some(Value::Array(items)), cx);
                    }
                    input.update(cx, |state, cx| state.set_value("", window, cx));
                } else {
                    self.set_value(key, Some(value), cx);
                }
            }
        }
    }

    fn remove_list_item(&mut self, key: &str, item: &Value, cx: &mut Context<Self>) {
        let items: Vec<Value> = self
            .effective_value(key)
            .as_array()
            .map(|a| a.iter().filter(|v| *v != item).cloned().collect())
            .unwrap_or_default();
        self.set_value(key, Some(Value::Array(items)), cx);
    }

    // ----- rendering -----

    fn render_control(&self, def: &SettingDef, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let value = self.effective_value(&def.key);
        let key = def.key.clone();
        match &def.control {
            Control::Switch => {
                let checked = value.as_bool().unwrap_or(false);
                Switch::new(SharedString::from(format!("switch-{key}")))
                    .checked(checked)
                    .on_change(cx.listener(move |this, checked: &bool, _, cx| {
                        this.set_value(&key, Some(Value::Bool(*checked)), cx)
                    }))
                    .into_any_element()
            }
            Control::Number { .. } | Control::Text { .. } => {
                let wide = matches!(def.control, Control::Text { .. });
                match self.inputs.get(&def.key) {
                    Some(input) => div()
                        .w(if wide { px(320.) } else { px(140.) })
                        .child(Input::new(input))
                        .into_any_element(),
                    None => div().into_any_element(),
                }
            }
            Control::Enum { values, .. } => {
                let current = value.as_str().unwrap_or_default().to_string();
                let labels: Vec<String> = values.iter().map(|v| display_enum(v)).collect();
                let short =
                    values.len() <= 4 && labels.iter().map(String::len).sum::<usize>() <= 26;
                if short {
                    let selected = values.iter().position(|v| *v == current).unwrap_or(0);
                    let values = values.clone();
                    SegmentedControl::new(SharedString::from(format!("seg-{key}")), labels)
                        .selected(selected)
                        .on_select({
                            let this = cx.entity().downgrade();
                            move |ix, _, cx| {
                                if let Some(v) = values.get(ix) {
                                    let v = v.clone();
                                    let key = key.clone();
                                    this.update(cx, |this, cx| {
                                        this.set_value(&key, Some(Value::String(v)), cx)
                                    })
                                    .ok();
                                }
                            }
                        })
                        .into_any_element()
                } else {
                    let selected = values.iter().position(|v| *v == current);
                    let values = values.clone();
                    Select::new(SharedString::from(format!("enum-{key}")))
                        .size(SelectSize::Sm)
                        .accessibility_label(def.title.clone())
                        .options(labels.into_iter().map(SelectOption::new))
                        .selected(selected)
                        // A value that is not one of the list, written in settings.json by hand.
                        .placeholder(display_enum(&current))
                        .on_change(cx.listener(move |this, ix: &usize, _, cx| {
                            if let Some(value) = values.get(*ix) {
                                this.set_value(&key, Some(Value::String(value.clone())), cx);
                            }
                        }))
                        .into_any_element()
                }
            }
            Control::EnumList { values } => {
                let items = strings(Some(&value));
                let remaining: Vec<String> = values
                    .iter()
                    .filter(|v| !items.contains(v))
                    .cloned()
                    .collect();
                let this = cx.entity().downgrade();
                let chips = items.iter().map(|item| {
                    let owned_key = key.clone();
                    let item_value = Value::from(item.clone());
                    list_chip(
                        &key,
                        item,
                        cx.listener(move |this, _, _, cx| {
                            this.remove_list_item(&owned_key, &item_value, cx)
                        }),
                    )
                });
                let add_key = key.clone();
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .children(chips)
                    .when(!remaining.is_empty(), |this_div| {
                        this_div.child(
                            Button::new(SharedString::from(format!("add-{add_key}")))
                                .ghost()
                                .xsmall()
                                .icon(IconName::Plus)
                                .label(glint_l10n::tr!(glint_ui::locale(cx), "Add"))
                                .dropdown_menu(move |mut menu, _, _| {
                                    for value in &remaining {
                                        let this = this.clone();
                                        let key = add_key.clone();
                                        let v = value.clone();
                                        menu =
                                            menu.item(PopupMenuItem::new(value.clone()).on_click(
                                                move |_, _, cx| {
                                                    let v = v.clone();
                                                    this.update(cx, |this, cx| {
                                                        let mut items = this
                                                            .effective_value(&key)
                                                            .as_array()
                                                            .cloned()
                                                            .unwrap_or_default();
                                                        items.push(Value::String(v));
                                                        this.set_value(
                                                            &key,
                                                            Some(Value::Array(items)),
                                                            cx,
                                                        )
                                                    })
                                                    .ok();
                                                },
                                            ));
                                    }
                                    menu
                                }),
                        )
                    })
                    .into_any_element()
            }
            Control::List { .. } => {
                let items: Vec<Value> = value.as_array().cloned().unwrap_or_default();
                let chips = items.iter().map(|item| {
                    let key = key.clone();
                    let label = match item {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    };
                    let item = item.clone();
                    let owned_key = key.clone();
                    list_chip(
                        &key,
                        &label,
                        cx.listener(move |this, _, _, cx| {
                            this.remove_list_item(&owned_key, &item, cx)
                        }),
                    )
                });
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .children(chips)
                    .when_some(self.inputs.get(&def.key), |this, input| {
                        this.child(div().w(px(140.)).child(Input::new(input)))
                    })
                    .into_any_element()
            }
            Control::Json => {
                let text = compact_json(&value);
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        Badge::new()
                            .secondary()
                            .max_w(px(420.))
                            .font_family(t.font.code_family)
                            .child(div().min_w_0().truncate().child(text)),
                    )
                    .into_any_element()
            }
        }
    }

    fn render_row(&self, ix: usize, query: &str, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let def = &self.defs[ix];
        let key = def.key.clone();
        let own = self.scope_value(self.scope, &def.key).is_some();
        let other_scope = match self.scope {
            Scope::User => Scope::Workspace,
            Scope::Workspace => Scope::User,
        };
        let elsewhere = self.scope_value(other_scope, &def.key).is_some();
        let title_matches = if query.is_empty() {
            Vec::new()
        } else {
            filter_match(&def.title, query)
                .filter(|m| !m.is_empty() && m.windows(2).all(|w| w[1] == w[0] + 1))
                .unwrap_or_default()
        };
        let error = self.errors.get(&def.key).cloned();
        let scope = self.scope;
        let link_key = key.clone();
        let reset_key = key.clone();
        div()
            .id(SharedString::from(format!("setting-{key}")))
            .flex()
            .flex_col()
            .gap(px(6.))
            .px(px(16.))
            .py(px(12.))
            .border_b_1()
            .border_color(t.border.divider)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    // The title ends in "…" rather than running past the row.
                    .child(
                        div()
                            .debug_selector(|| "setting-title".into())
                            .min_w_0()
                            .truncate()
                            .child(
                                HighlightedLabel::from_char_indices(
                                    def.title.clone(),
                                    &title_matches,
                                )
                                .color(t.text.primary),
                            ),
                    )
                    // Kept, not acted on yet: the switch must not read as a behavior.
                    .when(def.not_yet_used, |this| {
                        this.child(
                            div()
                                .debug_selector(|| "setting-soon".into())
                                .flex_none()
                                .child(crate::ui::soon_tag(&t, glint_ui::locale(cx))),
                        )
                    })
                    .when(own, |this| {
                        this.child(Chip::new("Modified").tone(Tone::Accent))
                    })
                    .when(elsewhere, |this| {
                        this.child(Chip::new(match other_scope {
                            Scope::Workspace => "Overridden in Workspace",
                            Scope::User => "Set in User",
                        }))
                    })
                    .child(div().flex_1())
                    .when(own, |this| {
                        this.child(
                            IconButton::new(
                                SharedString::from(format!("reset-{key}")),
                                IconName::RotateCcw,
                            )
                            .tooltip("Reset to inherited value")
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.set_value(&reset_key, None, cx);
                                    this.sync_inputs(window, cx);
                                },
                            )),
                        )
                    }),
            )
            // The key, then "Edit in settings.json", on a second line when the
            // row is narrow; a key wider than the row ends in "…".
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(8.))
                    .text_size(t.font.ui_size_sm)
                    .child(
                        div()
                            .debug_selector(|| "setting-key".into())
                            .max_w_full()
                            .min_w_0()
                            .truncate()
                            .text_color(t.text.faint)
                            .child(def.key.clone()),
                    )
                    .child(div().text_color(t.editor.line_number).child("·"))
                    .child(
                        glint_kit::link::Link::new(SharedString::from(format!("edit-json-{key}")))
                            .inline(true)
                            .child("Edit in settings.json")
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(SettingsViewEvent::OpenSettingsJson {
                                    scope,
                                    key: Some(link_key.clone()),
                                })
                            })),
                    ),
            )
            .when(!def.description.is_empty(), |this| {
                this.child(
                    div()
                        .max_w(px(640.))
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.muted)
                        // The setting's own words in the app's language, where it has them.
                        .child(SharedString::from(
                            glint_l10n::setting_description(
                                glint_ui::locale(cx),
                                &def.key,
                                &def.description,
                            )
                            .to_string(),
                        )),
                )
            })
            .child(
                div()
                    .pt(px(2.))
                    .flex()
                    .items_center()
                    .child(self.render_control(def, cx)),
            )
            .when_some(error, |this, error| {
                this.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.status.error)
                        .child(icon(IconName::CircleAlert, px(12.), t.status.error))
                        .child(error),
                )
            })
            .into_any_element()
    }
}

fn display_enum(value: &str) -> String {
    match value {
        "\n" => "\\n (LF)".to_string(),
        "\r\n" => "\\r\\n (CRLF)".to_string(),
        other => other.to_string(),
    }
}

fn compact_json(value: &Value) -> String {
    let text = serde_json::to_string(value).unwrap_or_default();
    if text.chars().count() > 80 {
        let cut: String = text.chars().take(78).collect();
        format!("{cut}…")
    } else {
        text
    }
}

fn list_chip(
    key: &str,
    label: &str,
    on_remove: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    Badge::new()
        .secondary()
        // As high as the button in it.
        .h(px(22.))
        .pr(px(1.))
        .child(label.to_string())
        .child(
            IconButton::new(
                SharedString::from(format!("remove-{key}-{label}")),
                IconName::X,
            )
            .size(glint_ui::IconButtonSize::Small)
            .tooltip("Remove")
            .on_click(on_remove),
        )
        .into_any_element()
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let query = self.search.read(cx).value().trim().to_string();
        // Rows grouped by section, with a header per section.
        let mut children: Vec<AnyElement> = Vec::new();
        let mut section_child: HashMap<String, usize> = HashMap::new();
        let mut current: Option<&str> = None;
        let visible = self.visible.clone();
        for &ix in &visible {
            let section = self.defs[ix].section.clone();
            if current != Some(section.as_str()) {
                section_child.insert(section.clone(), children.len());
                children.push(
                    div()
                        .px(px(16.))
                        .pt(px(18.))
                        .pb(px(6.))
                        .text_size(t.font.ui_size_lg)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text.primary)
                        .child(section)
                        .into_any_element(),
                );
                current = Some(self.defs[ix].section.as_str());
            }
            children.push(self.render_row(ix, &query, cx));
        }
        if children.is_empty() {
            children.push(
                div()
                    .px(px(16.))
                    .py(px(24.))
                    .text_color(t.text.faint)
                    .child(format!("No settings match '{query}'."))
                    .into_any_element(),
            );
        }
        let count_label = if query.is_empty() {
            format!("{} settings", self.defs.len())
        } else {
            format!("{} of {}", self.visible.len(), self.defs.len())
        };
        let has_workspace = self.workspace.is_some();
        let problem = self.file(self.scope).and_then(|f| f.problem.clone());
        let narrow = narrow_width(self.width.get());
        let nav = (self.show_navigation && !narrow).then(|| {
            let sections = self.sections.clone();
            div()
                .debug_selector(|| "settings-categories".into())
                .flex()
                .flex_col()
                .flex_none()
                .w(px(180.))
                .py(px(8.))
                .px(px(6.))
                .gap(px(1.))
                .border_r_1()
                .border_color(t.border.divider)
                .children(sections.into_iter().enumerate().map(|(ix, section)| {
                    let target = section_child.get(&section).copied();
                    let active = self.active_section == ix && target.is_some();
                    let hover = t.surface.hover;
                    div()
                        .id(("settings-nav", ix))
                        .flex()
                        .items_center()
                        .h(px(28.))
                        .px(px(10.))
                        .rounded(t.radius.sm)
                        .text_size(t.font.ui_size)
                        .cursor_pointer()
                        .map(|this| {
                            if active {
                                crate::ui::selected_row(this, &t).text_color(t.text.primary)
                            } else if target.is_none() {
                                this.text_color(t.text.faint)
                            } else {
                                this.text_color(t.text.muted).hover(move |s| s.bg(hover))
                            }
                        })
                        .child(section)
                        .when_some(target, |this, target| {
                            this.on_click(cx.listener(move |this, _, _, cx| {
                                this.active_section = ix;
                                this.scroll.scroll_to_item(target);
                                cx.notify();
                            }))
                        })
                }))
        });
        // The search field and the scope switch on one line, the switch on
        // a second one when the field would get less than 200px.
        let header = div()
            .flex()
            .flex_wrap()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .px(px(16.))
            .py(px(10.))
            .border_b_1()
            .border_color(t.border.divider)
            .child(
                div()
                    .debug_selector(|| "settings-search".into())
                    .flex_1()
                    .min_w(px(200.))
                    .max_w(px(560.))
                    .child(
                        Input::new(&self.search)
                            .prefix(icon(IconName::Search, px(14.), t.text.faint))
                            .suffix(
                                div()
                                    .debug_selector(|| "settings-search-count".into())
                                    .text_size(t.font.ui_size_sm)
                                    .text_color(t.text.faint)
                                    .child(count_label),
                            ),
                    ),
            )
            .child(
                div()
                    .ml_auto()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        SegmentedControl::new(
                            "settings-scope",
                            if has_workspace {
                                vec!["User", "Workspace"]
                            } else {
                                vec!["User"]
                            },
                        )
                        .selected(usize::from(self.scope == Scope::Workspace))
                        .on_select({
                            let this = cx.entity().downgrade();
                            move |ix, window, cx| {
                                let scope = if ix == 1 {
                                    Scope::Workspace
                                } else {
                                    Scope::User
                                };
                                this.update(cx, |this, cx| this.set_scope(scope, window, cx))
                                    .ok();
                            }
                        }),
                    )
                    .child(
                        IconButton::new("settings-open-json", IconName::FileText)
                            .tooltip("Open settings.json")
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.emit(SettingsViewEvent::OpenSettingsJson {
                                    scope: this.scope,
                                    key: None,
                                })
                            })),
                    ),
            );
        div()
            .id("settings-view")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .font_family(t.font.ui_family.clone())
            .text_size(t.font.ui_size)
            .text_color(t.text.secondary)
            .on_action(cx.listener(|this, _: &FocusSettingsSearch, window, cx| {
                this.search.update(cx, |state, cx| state.focus(window, cx));
            }))
            .on_action(cx.listener(|this, _: &SwitchScope, window, cx| {
                let next = match this.scope {
                    Scope::User => Scope::Workspace,
                    Scope::Workspace => Scope::User,
                };
                this.set_scope(next, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ClearSettingsSearch, window, cx| {
                this.set_search("", window, cx);
            }))
            .relative()
            // How wide the editor is: the next frame lays it out for that.
            .child({
                let measured = self.width.clone();
                let view = cx.entity_id();
                gpui_kit::canvas(
                    move |bounds, window, cx| {
                        let was = measured.replace(bounds.size.width);
                        if narrow_width(was) != narrow_width(bounds.size.width) {
                            cx.notify(view);
                            window.refresh();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full()
            })
            .child(header)
            .when_some(problem, |this, problem| {
                this.child(crate::ui::ErrorBanner::new(format!(
                    "{problem} — showing defaults; fix the file in settings.json."
                )))
            })
            .child(
                div().flex().flex_1().min_h_0().children(nav).child(
                    div()
                        .id("settings-rows")
                        .flex_1()
                        .min_w_0()
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .pb(px(24.))
                        .children(children),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each kind of schema has its control, and a key Glint keeps but does not act on yet says so
    /// (UX audit 1-H1).
    #[test]
    fn schema_maps_onto_rows() {
        let number = |min, max| Control::Number {
            integer: true,
            min: Some(min),
            max: Some(max),
        };
        let strings = |values: &[&str]| Vec::from_iter(values.iter().map(|v| v.to_string()));
        let defs = setting_defs();
        for (key, section, title, control) in [
            (
                "editor.formatOnSave",
                "Editor",
                "Format On Save",
                Control::Switch,
            ),
            ("editor.tabSize", "Editor", "Tab Size", number(1., 32.)),
            (
                "editor.rulers",
                "Editor",
                "Rulers",
                Control::List { numeric: true },
            ),
            ("files.exclude", "Files", "Exclude", Control::Json),
            (
                "glint.terminal.shell",
                "Glint",
                "Terminal › Shell",
                Control::Text { nullable: true },
            ),
        ] {
            let def = defs.iter().find(|def| def.key == key).expect(key);
            assert_eq!((&*def.section, &*def.title), (section, title), "{key}");
            assert_eq!(def.control, control, "{key}");
        }
        let control = |key: &str| {
            let def = defs.iter().find(|def| def.key == key).expect(key);
            def.control.clone()
        };
        match control("editor.cursorBlinking") {
            Control::Enum { values, .. } => {
                assert_eq!(
                    values,
                    strings(&["blink", "smooth", "phase", "expand", "solid"])
                )
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            control("glint.layout.left"),
            Control::EnumList { .. }
        ));
        assert_eq!(defs[0].section, "Editor", "it comes first");
        // What is set for one language is edited in the file.
        assert!(!defs.iter().any(|def| def.key.starts_with('[')));

        use glint_settings::settings::{NOT_YET_USED_KEYS, schema::NOT_YET_USED_NOTE};
        for def in &defs {
            let not_yet = NOT_YET_USED_KEYS.contains(&def.key.as_str());
            assert_eq!(def.not_yet_used, not_yet, "{}", def.key);
            assert_eq!(
                def.description.ends_with(NOT_YET_USED_NOTE),
                not_yet,
                "{}",
                def.key
            );
        }
    }

    /// An extension's settings are in a section of its name, with the control their schema asks
    /// for. One named as a section of Glint's, or as another extension, does not put its settings
    /// among theirs.
    #[test]
    fn extension_settings_have_a_section() {
        let extension = |id: &str, name: &str, settings: &[(&str, Value)]| ExtensionSection {
            id: id.into(),
            name: name.into(),
            settings: ExtensionSettings::new(
                settings
                    .iter()
                    .map(|(key, schema)| (format!("{id}.{key}"), schema.clone())),
            ),
        };
        let on = [(
            "on",
            serde_json::json!({ "type": "boolean", "default": true, "description": "On." }),
        )];
        let style = [
            (
                "style",
                serde_json::json!({ "type": "string", "enum": ["std", "compact"],
                    "default": "std", "description": "How it formats." }),
            ),
            (
                "lineWidth",
                serde_json::json!({ "type": "integer", "minimum": 40, "default": 80,
                    "description": "The width." }),
            ),
        ];
        let defs = extension_defs(&[
            extension("their-editor", "editor", &on),
            extension("lua-a", "Lua", &on),
            extension("lua-b", "Lua", &on),
            extension("shell", "Shell Tools", &style),
        ]);
        assert_eq!(
            sections_of(&defs),
            [
                "Lua (lua-a)",
                "Lua (lua-b)",
                "Shell Tools",
                "editor (their-editor)"
            ]
        );
        let [width, style] = &defs[2..4] else {
            panic!("{defs:?}");
        };
        assert_eq!(
            (&*width.title, &width.default),
            ("Line Width", &Value::from(80))
        );
        assert_eq!(
            width.control,
            Control::Number {
                integer: true,
                min: Some(40.),
                max: None
            }
        );
        assert!(
            matches!(&style.control, Control::Enum { values, .. } if *values == ["std", "compact"])
        );
        assert_eq!(style.default, "std");
    }

    /// What a field writes when it is left: nothing when it is empty or as it was, and nothing at
    /// all for what is no number.
    #[test]
    #[rustfmt::skip]
    fn settings_inputs_parse_without_junk_writes() {
        use InputChange::{None as Nothing, Remove, Set};
        let text = Control::Text { nullable: false };
        let whole = Control::Number { integer: true, min: None, max: None };
        let number = Control::Number { integer: false, min: None, max: None };
        let list = Control::List { numeric: true };
        for (control, typed, now, change) in [
            (&text, "", None, Ok(Nothing)),
            (&text, "", Some(Value::from("Menlo")), Ok(Remove)),
            (&text, "  Menlo ", None, Ok(Set(Value::from("Menlo")))),
            (&number, "1e400", None, Err(InputError::NotANumber)),
            (&number, "NaN", None, Err(InputError::NotANumber)),
            (&number, "13.5", Some(Value::from(13.5)), Ok(Nothing)),
            // `13` and `13.0` are the same setting.
            (&number, "13", Some(Value::from(13)), Ok(Nothing)),
            (&whole, "4.5", None, Err(InputError::NotWhole)),
            (&whole, "４", None, Err(InputError::NotWhole)),
            (&whole, " 12 ", None, Ok(Set(Value::from(12)))),
            (&list, "", None, Ok(Nothing)),
        ] {
            assert_eq!(input_change(control, typed, now.as_ref()), change, "{typed:?} in {control:?}");
        }
    }

    #[test]
    fn search_matches_every_word() {
        let hits = |query: &str| {
            let defs = setting_defs();
            let found = defs.into_iter().filter(|def| matches_query(def, query));
            Vec::from_iter(found.map(|def| def.key))
        };
        let blinking = hits("blink cursor");
        assert!(blinking.contains(&"editor.cursorBlinking".to_string()));
        assert!(!blinking.contains(&"editor.cursorStyle".to_string()));
        // A value of a setting finds it too.
        assert_eq!(hits("phase"), ["editor.cursorBlinking"]);
    }
}
