//! Live settings and keymap.
//!
//! [`init`] starts glint-settings' [`LiveConfig`] on the user directory
//! (`~/.config/glint`, or `$GLINT_CONFIG_DIR`) and stores it in the [`AppConfig`]
//! global. [`start_watching`] polls its reload events on the main thread and applies
//! them, through the application's [`Hooks`]: the theme (`workbench.colorTheme`, `window.autoDetectColorScheme`,
//! `workbench.reduceMotion`, `editor.fontFamily` / `fontSize` / `lineHeight`,
//! `glint.ui.fontFamily`), the
//! GPUI keymap (rebinding on `keymap.json` or preset changes) and the native menu
//! (its key equivalents). Views observe the global (`cx.observe_global::<AppConfig>`)
//! to pick up the other keys (layout tools, terminal style…).

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use glint_settings::settings::ExtensionSettings;
use glint_settings::{
    ConfigEvent, ConfigPaths, Diagnostic, Keymap, LayerKind, LiveConfig, Settings, SettingsStore,
};
use gpui_kit::{App, BorrowAppContext as _, Global};

/// A problem with a configuration file, shown as a notification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigProblem {
    /// `settings.json`, `.glint/settings.json` or `keymap.json`.
    pub file: String,
    /// `3:14: error: …`
    pub message: String,
    /// Error (true) or warning.
    pub error: bool,
}

/// The live configuration (a GPUI global).
pub struct AppConfig {
    live: Option<LiveConfig>,
    settings: Arc<RwLock<SettingsStore>>,
    keymap: Arc<RwLock<Keymap>>,
    paths: Option<ConfigPaths>,
    snapshot: Arc<Settings>,
    problems: Vec<ConfigProblem>,
    project_root: Option<PathBuf>,
    /// Screenshots and tests: never animate.
    pub force_static: bool,
    /// Bumped on every applied change.
    pub version: u64,
    /// The user layer's text when no files are used (in-memory configuration).
    memory_user_text: String,
    /// Glint's extensions were read. Until then a key or a command Glint does not know may be one
    /// of theirs, and nothing is said about it.
    extensions_read: bool,
    /// What was last said about each file: a change to the extensions, which reads the
    /// files' text again, says only what is new.
    said: HashSet<(String, String)>,
}

impl Global for AppConfig {}

impl AppConfig {
    /// An in-memory configuration with defaults (no files, no watcher).
    pub fn in_memory() -> Self {
        let store = SettingsStore::new();
        let snapshot = store.settings_arc();
        Self {
            live: None,
            settings: Arc::new(RwLock::new(store)),
            keymap: Arc::new(RwLock::new(Keymap::default())),
            paths: None,
            snapshot,
            problems: Vec::new(),
            project_root: None,
            force_static: false,
            version: 0,
            memory_user_text: "{\n}\n".into(),
            extensions_read: true,
            said: HashSet::new(),
        }
    }

    /// Starts watching the files under `paths`.
    pub fn live(paths: ConfigPaths) -> anyhow::Result<(Self, Vec<ConfigEvent>)> {
        let (live, initial) = LiveConfig::start(&paths, None)?;
        let settings = Arc::clone(live.settings());
        let keymap = Arc::clone(live.keymap());
        let snapshot = settings
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .settings_arc();
        Ok((
            Self {
                live: Some(live),
                settings,
                keymap,
                paths: Some(paths),
                snapshot,
                problems: Vec::new(),
                project_root: None,
                force_static: false,
                version: 0,
                memory_user_text: "{\n}\n".into(),
                extensions_read: false,
                said: HashSet::new(),
            },
            initial,
        ))
    }

    /// The effective settings (user < project).
    pub fn settings(&self) -> Arc<Settings> {
        Arc::clone(&self.snapshot)
    }

    /// The configuration directory, when files are used.
    pub fn paths(&self) -> Option<&ConfigPaths> {
        self.paths.as_ref()
    }

    /// Adds a problem found outside the settings' own parse (an agent the
    /// ACP registry does not list), shown with the others.
    pub fn report(&mut self, problem: ConfigProblem) {
        self.problems.push(problem);
    }

    /// Takes the problems collected since the last call.
    pub fn take_problems(&mut self) -> Vec<ConfigProblem> {
        std::mem::take(&mut self.problems)
    }

    fn refresh_snapshot(&mut self) {
        self.snapshot = self
            .settings
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .settings_arc();
    }

    /// The settings, for threads that read them without the UI (an extension's).
    pub fn shared_settings(&self) -> Arc<RwLock<SettingsStore>> {
        Arc::clone(&self.settings)
    }

    /// Keeps what `event` says about its file, to be shown.
    fn record(&mut self, event: &ConfigEvent) {
        let (file, _) = said_by(event);
        self.said.retain(|(said, _)| said != file);
        self.say(event, |_| true);
    }

    /// Keeps what a change to the extensions made new in what `event` says: the files are
    /// the same, so what was said before is not said again. A key or a command is unknown
    /// news only at the `first` read; later its extension was uninstalled, which the person
    /// just did.
    fn record_contributed(&mut self, event: &ConfigEvent, first: bool) {
        self.say(event, |diagnostic| first || !diagnostic.unknown);
    }

    fn say(&mut self, event: &ConfigEvent, wanted: impl Fn(&Diagnostic) -> bool) {
        let (file, diagnostics) = said_by(event);
        for diagnostic in diagnostics {
            if (diagnostic.unknown && !self.extensions_read) || !wanted(diagnostic) {
                continue;
            }
            let message = diagnostic.to_string();
            if self.said.insert((file.to_string(), message.clone())) {
                self.problems.push(ConfigProblem {
                    file: file.to_string(),
                    message,
                    error: diagnostic.severity == glint_settings::Severity::Error,
                });
            }
        }
    }
}

/// The file `event` is about, and the problems found in it.
fn said_by(event: &ConfigEvent) -> (&'static str, &[Diagnostic]) {
    match event {
        ConfigEvent::Settings { layer, report } => (
            match layer {
                LayerKind::Project => ".glint/settings.json",
                _ => "settings.json",
            },
            &report.diagnostics,
        ),
        ConfigEvent::Keymap { report } => ("keymap.json", &report.diagnostics),
    }
}

/// What a batch of reload events requires.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Effects {
    /// The theme must be rebuilt.
    pub theme: bool,
    /// The GPUI keymap must be rebuilt.
    pub keymap: bool,
    /// The interface language may have changed (`locale`).
    pub locale: bool,
}

/// What the application does when the settings change: the settings are below everything that
/// reads them, so `glint_app::app` gives them these. Without them only the values change.
#[derive(Clone, Copy)]
pub struct Hooks {
    /// Builds and installs the theme again.
    pub theme: fn(&mut App),
    /// A batch of changes was applied; whether a settings file was among them.
    pub applied: fn(Effects, bool, &mut App),
    /// These keys changed in the files, after `applied` and the windows' refresh.
    pub keys_changed: fn(&[&str], &mut App),
}

impl Global for Hooks {}

/// Builds the theme again from the current settings.
pub fn rebuild_theme(cx: &mut App) {
    if let Some(hooks) = cx.try_global::<Hooks>().copied() {
        (hooks.theme)(cx);
    }
}

/// Classifies reload events (pure).
pub fn effects_of(events: &[ConfigEvent]) -> Effects {
    let mut effects = Effects::default();
    for event in events {
        match event {
            ConfigEvent::Settings { report, .. } => {
                for key in &report.changed_keys {
                    if key.starts_with("workbench.")
                        || key.starts_with("window.")
                        || key.starts_with("glint.theme.")
                        || key == "glint.ui.fontFamily"
                        || key == "editor.fontFamily"
                        || key == "editor.fontSize"
                        || key == "editor.lineHeight"
                    {
                        effects.theme = true;
                    }
                    if key == "glint.keymap.preset" {
                        effects.keymap = true;
                    }
                    if key == "locale" {
                        effects.locale = true;
                    }
                }
            }
            ConfigEvent::Keymap { .. } => effects.keymap = true,
        }
    }
    effects
}

/// Starts the live configuration from `$GLINT_CONFIG_DIR` / `~/.config/glint`, falling
/// back to defaults (with a problem report) when the directory cannot be watched.
pub fn init(cx: &mut App) {
    let config = match ConfigPaths::user() {
        Some(paths) => match AppConfig::live(paths) {
            Ok((mut config, initial)) => {
                for event in &initial {
                    config.record(event);
                }
                config
            }
            Err(error) => {
                let mut config = AppConfig::in_memory();
                config.problems.push(ConfigProblem {
                    file: "settings.json".into(),
                    message: format!("cannot watch the configuration: {error:#}"),
                    error: true,
                });
                config
            }
        },
        None => AppConfig::in_memory(),
    };
    cx.set_global(config);
    sync_platform(cx);
}

/// Installs an in-memory configuration with defaults (screenshots, tests).
///
/// Tests and screenshots are written with macOS keys (`cmd-p`) and labels (⌘P), so
/// unless a platform was pinned before (`glint_theme::set_platform`, for a scene of
/// the Windows or Linux interface), this pins macOS whatever machine runs them.
pub fn init_static(cx: &mut App) {
    if !glint_theme::is_platform_pinned(cx) {
        glint_theme::set_platform(glint_theme::Platform::Mac, cx);
    }
    let mut config = AppConfig::in_memory();
    config.force_static = true;
    cx.set_global(config);
    sync_platform(cx);
    // Tests and scenes ask no one for the agents' limits: `ask` is the default.
    glint_agent_ui::agent::usage::set_offline(true, cx);
}

/// Sets a configuration in memory when there is none yet (tests, scenes).
pub fn ensure(cx: &mut App) {
    if !cx.has_global::<AppConfig>() {
        cx.set_global(AppConfig::in_memory());
        sync_platform(cx);
    }
}

/// Gives the keymap the default keys of the application's platform
/// ([`glint_theme::platform`]). Returns whether that changed it.
pub fn sync_platform(cx: &mut App) -> bool {
    let platform = glint_theme::platform(cx);
    let config = cx.global::<AppConfig>();
    let mut keymap = config
        .keymap
        .write()
        .unwrap_or_else(PoisonError::into_inner);
    let changed = keymap.platform() != platform;
    keymap.set_platform(platform);
    changed
}

/// The effective settings. Their project layer is the one of the project opened last
/// (any window's); what belongs to one folder, such as its file filters, reads
/// [`settings_for_project`]. Work uses `Workspace::work_settings` for the folder it shows.
pub fn settings(cx: &App) -> Arc<Settings> {
    if cx.has_global::<AppConfig>() {
        cx.global::<AppConfig>().settings()
    } else {
        Arc::new(Settings::default())
    }
}

/// The effective settings of the folder at `root`: the user's with its own
/// `.glint/settings.json` on top. The settings of [`settings`] follow one project, the one
/// opened last; a folder that is opening, or open in another window, reads its own layer
/// from its file.
pub fn settings_for_project(root: &Path, cx: &App) -> Arc<Settings> {
    let Some(config) = cx.try_global::<AppConfig>() else {
        return Arc::new(Settings::default());
    };
    if config.project_root.as_deref() == Some(root) {
        return config.settings();
    }
    config
        .settings
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .settings_with_project(root)
}

/// The effective settings for files of `language` (VS Code `"[rust]": { … }` blocks
/// on top of the global settings).
pub fn language_settings(language: Option<&str>, cx: &App) -> Arc<Settings> {
    let Some(language) = language else {
        return settings(cx);
    };
    if !cx.has_global::<AppConfig>() {
        return Arc::new(Settings::default());
    }
    cx.global::<AppConfig>()
        .settings
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .for_language(language)
}

/// A copy of the effective keymap.
pub fn keymap(cx: &App) -> Keymap {
    if cx.has_global::<AppConfig>() {
        cx.global::<AppConfig>()
            .keymap
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    } else {
        Keymap::new(Default::default(), glint_theme::platform(cx))
    }
}

/// The key shown next to a command (popup, menus, tooltips), in GPUI syntax.
pub fn key_for_command(command: &str, cx: &App) -> Option<String> {
    if !cx.has_global::<AppConfig>() {
        return None;
    }
    let keymap = cx
        .global::<AppConfig>()
        .keymap
        .read()
        .unwrap_or_else(PoisonError::into_inner);
    keymap.primary_keys(command).map(|k| k.to_gpui())
}

/// The key of `command` as the application's platform writes it (`⇧⌘P`,
/// `Ctrl+Shift+P`), for text that names a shortcut.
pub fn key_text_for_command(command: &str, cx: &App) -> Option<String> {
    key_for_command(command, cx).map(|keys| glint_ui::key_text(&keys, cx))
}

/// `label` followed by the key of `command`, when it has one (tooltips: "Restore  ⇧⌘'").
pub fn label_with_key(label: &str, command: &str, cx: &App) -> gpui_kit::SharedString {
    match key_text_for_command(command, cx) {
        Some(key) => format!("{label}  {key}").into(),
        None => label.to_string().into(),
    }
}

/// Opens or closes a project: loads `.glint/settings.json` and watches it.
pub fn set_project_root(root: Option<&Path>, cx: &mut App) {
    ensure(cx);
    let config = cx.global::<AppConfig>();
    if config.project_root.as_deref() == root {
        return;
    }
    let report = match &config.live {
        Some(live) => live.set_project_root(root),
        None => config
            .settings
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .set_project_root(root),
    };
    let event = ConfigEvent::Settings {
        layer: LayerKind::Project,
        report,
    };
    cx.global_mut::<AppConfig>().project_root = root.map(Path::to_path_buf);
    // Same path as a file change: snapshot, theme, keymap preset, menus.
    apply_events(&[event], cx);
}

/// Re-reads the project's `.glint/settings.json` (the settings editor wrote it).
pub fn reload_project_settings(cx: &mut App) {
    ensure(cx);
    let report = cx
        .global::<AppConfig>()
        .settings
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .reload(LayerKind::Project);
    apply_events(
        &[ConfigEvent::Settings {
            layer: LayerKind::Project,
            report,
        }],
        cx,
    );
}

/// Polls the watcher's reload events on the main thread and applies them.
pub fn start_watching(cx: &mut App) {
    ensure(cx);
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            let watching = cx.update(|cx| {
                let config = cx.global::<AppConfig>();
                let Some(live) = &config.live else {
                    return false;
                };
                let events: Vec<ConfigEvent> = live.events().try_iter().collect();
                if !events.is_empty() {
                    apply_events(&events, cx);
                }
                true
            });
            if !watching {
                break;
            }
        }
    })
    .detach();
}

/// Takes the settings keys and the commands of the installed extensions in place of those before.
/// Their values in the files are checked now, and bindings of their commands work.
/// `commands_changed`: the commands to bind changed though their ids did not (an extension was
/// turned off or on, or a command got another name). While the extensions are still being read
/// (`pending`), what none of these brings is not called unknown yet.
pub fn set_extension_contributions(
    settings: ExtensionSettings,
    commands: BTreeSet<String>,
    commands_changed: bool,
    pending: bool,
    cx: &mut App,
) {
    ensure(cx);
    let config = cx.global_mut::<AppConfig>();
    let first = !pending && !std::mem::replace(&mut config.extensions_read, true);
    let mut events: Vec<ConfigEvent> = {
        let mut store = config
            .settings
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let mut reports = store.set_extension_settings(settings);
        if first && reports.is_empty() {
            // Nothing they bring: what was held back about the files is said now.
            reports = [LayerKind::User, LayerKind::Project]
                .into_iter()
                .filter_map(|layer| Some((layer, store.read_again(layer)?)))
                .collect();
        }
        reports
            .into_iter()
            .map(|(layer, report)| ConfigEvent::Settings { layer, report })
            .collect()
    };
    {
        let mut keymap = config
            .keymap
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let report = keymap.set_extension_commands(commands).or_else(|| {
            (first || commands_changed).then(|| glint_settings::keymap::KeymapReport {
                diagnostics: keymap.diagnostics().to_vec(),
                ..Default::default()
            })
        });
        if let Some(report) = report {
            events.push(ConfigEvent::Keymap { report });
        }
    }
    if events.is_empty() {
        return;
    }
    for event in &events {
        config.record_contributed(event, first);
    }
    apply_recorded(&events, cx);
}

/// Applies reload events: snapshot, theme, keymap, menus.
pub fn apply_events(events: &[ConfigEvent], cx: &mut App) {
    cx.update_global::<AppConfig, _>(|config, _| {
        for event in events {
            config.record(event);
        }
    });
    apply_recorded(events, cx);
    // A key of an extension: what its code told its servers may differ now.
    let changed: Vec<&str> = events
        .iter()
        .filter_map(|event| match event {
            ConfigEvent::Settings { report, .. } => Some(&report.changed_keys),
            ConfigEvent::Keymap { .. } => None,
        })
        .flatten()
        .map(String::as_str)
        .collect();
    if let Some(hooks) = cx.try_global::<Hooks>().copied() {
        (hooks.keys_changed)(&changed, cx);
    }
}

/// [`apply_events`] once what the events say is kept.
fn apply_recorded(events: &[ConfigEvent], cx: &mut App) {
    let mut effects = effects_of(events);
    cx.update_global::<AppConfig, _>(|config, _| {
        config.refresh_snapshot();
        config.version += 1;
        // `glint.keymap.preset` may come from any layer (the project's included,
        // which the watcher's applier does not see): keep the keymap in sync.
        let preset = config.snapshot.glint.keymap_preset;
        let mut keymap = config
            .keymap
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if keymap.preset() != preset {
            keymap.set_preset(preset);
            effects.keymap = true;
        }
    });
    if let Some(hooks) = cx.try_global::<Hooks>().copied() {
        let settings = events
            .iter()
            .any(|event| matches!(event, ConfigEvent::Settings { .. }));
        (hooks.applied)(effects, settings, cx);
    }
    cx.refresh_windows();
}

/// Replaces the user keymap with `keymap.json` text and rebinds (what a file change
/// does; also for tests and a future keymap editor).
pub fn set_keymap_text(text: &str, cx: &mut App) {
    ensure(cx);
    let report = cx
        .global::<AppConfig>()
        .keymap
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .set_user_text(text);
    apply_events(&[ConfigEvent::Keymap { report }], cx);
}

/// Replaces the user settings layer with `settings.json` text and applies it.
pub fn set_user_settings_text(text: &str, cx: &mut App) {
    ensure(cx);
    if cx.global::<AppConfig>().paths().is_none() {
        cx.global_mut::<AppConfig>().memory_user_text = text.to_string();
    }
    let report = cx
        .global::<AppConfig>()
        .settings
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .set_text(LayerKind::User, text);
    apply_events(
        &[ConfigEvent::Settings {
            layer: LayerKind::User,
            report,
        }],
        cx,
    );
}

/// The families of a CSS-like `editor.fontFamily` list, in its order, without the generic
/// `monospace` (Glint's own fallbacks stand for it).
pub fn font_families(list: &str) -> impl Iterator<Item = &str> {
    list.split(',')
        .map(|f| f.trim().trim_matches(|c| c == '\'' || c == '"').trim())
        .filter(|f| !f.is_empty() && !f.eq_ignore_ascii_case("monospace"))
}

/// The first family of a CSS-like `editor.fontFamily` list.
pub fn primary_font_family(list: &str) -> Option<String> {
    font_families(list).next().map(str::to_string)
}

/// The text of the user settings.json (the in-memory copy when there is no file).
// Settings files are small JSON files in Glint's config folders, and callers need the value now;
// reading them in the background would let a setting race the code that asked for it.
#[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
pub fn user_settings_text(cx: &App) -> Option<String> {
    let config = cx.try_global::<AppConfig>()?;
    match config.paths().map(ConfigPaths::settings) {
        Some(path) => std::fs::read_to_string(path).ok(),
        None => Some(config.memory_user_text.clone()),
    }
}

/// Writes one key of the user `settings.json` (keeping comments and formatting) and
/// applies it right away. Without a configuration directory (screenshots, tests) the
/// value only applies in memory.
pub fn write_user_setting(key: &str, value: serde_json::Value, cx: &mut App) -> anyhow::Result<()> {
    edit_user_settings(cx, |text| {
        glint_settings::edit::set_setting(text, key, &value, None)
    })
}

/// Removes `key` from the user's settings.json, so its default holds again.
pub fn remove_user_setting(key: &str, cx: &mut App) -> anyhow::Result<()> {
    edit_user_settings(cx, |text| {
        glint_settings::edit::remove_setting(text, key, None)
    })
}

/// Writes the key `key` of the user's settings.json as `change` makes it from what the file
/// holds now (`None`: not set): the entries Glint's model leaves out (a refused profile)
/// stay as written, where a write of the model's value would drop them.
pub fn update_user_setting(
    key: &str,
    change: impl FnOnce(Option<&serde_json::Value>) -> serde_json::Value,
    cx: &mut App,
) -> anyhow::Result<()> {
    edit_user_settings(cx, |text| {
        let current = glint_settings::jsonc::parse_jsonc(text)?;
        let value = change(current.get(key));
        glint_settings::edit::set_setting(text, key, &value, None)
    })
}

/// Writes `value` as the entry `entry` of the object key `key`
/// (`glint.agent.models.gemini`) in the user's settings.json, keeping the
/// other entries, the formatting and the comments; `null` writes `null`.
pub fn write_user_setting_entry(
    key: &str,
    entry: &str,
    value: serde_json::Value,
    cx: &mut App,
) -> anyhow::Result<()> {
    edit_user_settings(cx, |text| {
        glint_settings::edit::set_setting_entry(text, key, entry, &value)
    })
}

/// Removes the entry `entry` of the object key `key` from the user's
/// settings.json, keeping the rest of it.
pub fn remove_user_setting_entry(key: &str, entry: &str, cx: &mut App) -> anyhow::Result<()> {
    edit_user_settings(cx, |text| {
        glint_settings::edit::remove_setting_entry(text, key, entry)
    })
}

/// Writes `agent`'s setting `key` ([`glint_agent::Agent::model_setting`]):
/// a key of its own for a built-in agent, the entry named by its id of the
/// object key for an added one (`glint.agent.models.gemini`).
pub fn write_agent_setting(
    agent: glint_agent::Agent,
    key: &str,
    value: serde_json::Value,
    cx: &mut App,
) -> anyhow::Result<()> {
    if agent.is_built_in() {
        write_user_setting(key, value, cx)
    } else if value.is_null() {
        // Back to the agent's default: its entry goes. `null` in a map of
        // names would make the whole key invalid, every agent's pick lost.
        remove_user_setting_entry(key, agent.as_str(), cx)
    } else {
        write_user_setting_entry(key, agent.as_str(), value, cx)
    }
}

/// Edits the user's settings.json with `change` (the text in, the new text
/// out) and applies the result at once.
// Settings files are small JSON files in Glint's config folders, and callers need the value now;
// reading them in the background would let a setting race the code that asked for it.
#[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
fn edit_user_settings(
    cx: &mut App,
    change: impl FnOnce(&str) -> Result<String, glint_settings::Diagnostic>,
) -> anyhow::Result<()> {
    ensure(cx);
    let path = cx.global::<AppConfig>().paths().map(ConfigPaths::settings);
    let text = match &path {
        // Only a missing file starts from an empty object: an unreadable one (not
        // UTF-8, no permission, a directory…) must never be replaced.
        Some(path) => match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => "{\n}\n".to_string(),
            Err(error) => anyhow::bail!("cannot read {}: {error}", path.display()),
        },
        None => cx.global::<AppConfig>().memory_user_text.clone(),
    };
    let updated = change(&text).map_err(|d| anyhow::anyhow!("{d}"))?;
    match &path {
        Some(path) => {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            glint_settings::edit::write_atomic(path, &updated)?;
        }
        None => cx.global_mut::<AppConfig>().memory_user_text = updated.clone(),
    }
    // Apply right away; the watcher reload that follows is a no-op.
    let report = cx
        .global::<AppConfig>()
        .settings
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .set_text(LayerKind::User, &updated);
    apply_events(
        &[ConfigEvent::Settings {
            layer: LayerKind::User,
            report,
        }],
        cx,
    );
    Ok(())
}

/// The value of `key` in one layer of the settings, before the layers are
/// merged: the user's own, or the open project's `.glint/settings.json`
/// (a list in both adds up, as `glint.extensions.disabled` does).
pub fn layer_value(layer: LayerKind, key: &str, cx: &App) -> Option<serde_json::Value> {
    let config = cx.try_global::<AppConfig>()?;
    config
        .settings
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .layer_value(layer, key)
        .cloned()
}

/// The value of `key` in the project settings of `root` (its
/// `.glint/settings.json`): the open project's layer when `root` is the
/// project the settings follow, else read from its file.
// Settings files are small JSON files in Glint's config folders, and callers need the value now;
// reading them in the background would let a setting race the code that asked for it.
#[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
pub fn project_layer_value(root: &Path, key: &str, cx: &App) -> Option<serde_json::Value> {
    let config = cx.try_global::<AppConfig>()?;
    if config.project_root.as_deref() == Some(root) {
        return layer_value(LayerKind::Project, key, cx);
    }
    let text = std::fs::read_to_string(root.join(".glint").join("settings.json")).ok()?;
    let mut store = SettingsStore::new();
    store.set_text(LayerKind::Project, &text);
    store.layer_value(LayerKind::Project, key).cloned()
}

/// The project's disabled extensions when panels may run. This is read
/// on folder and settings changes, never once per chat or frame. A bad
/// local layer cannot silently lift an earlier restriction.
pub fn panel_exclusions(root: &Path, cx: &App) -> Option<Vec<String>> {
    let mut project = SettingsStore::new();
    let report = project.set_project_root(Some(root));
    if report.kept_last_good
        || report.diagnostics.iter().any(|d| {
            matches!(
                d.key.as_deref(),
                Some("glint.smartMode" | "glint.extensions.disabled")
            )
        })
    {
        return None;
    }
    let smart = project
        .layer_value(LayerKind::Project, "glint.smartMode")
        .and_then(serde_json::Value::as_bool)
        .or_else(|| layer_value(LayerKind::User, "glint.smartMode", cx).and_then(|v| v.as_bool()))
        .unwrap_or(project.settings().glint.smart_mode);
    smart.then(|| project.settings().glint.extensions_disabled.clone())
}

/// Writes one key of the project settings of `root`, its
/// `.glint/settings.json` (keeping comments and formatting; the file is made
/// when there is none), and applies it right away when `root` is the project
/// the settings follow. Another window's project is never written.
// Settings files are small JSON files in Glint's config folders, and callers need the value now;
// reading them in the background would let a setting race the code that asked for it.
#[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
pub fn write_project_setting(
    root: &Path,
    key: &str,
    value: serde_json::Value,
    cx: &mut App,
) -> anyhow::Result<()> {
    ensure(cx);
    let path = root.join(".glint").join("settings.json");
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => "{\n}\n".to_string(),
        Err(error) => anyhow::bail!("cannot read {}: {error}", path.display()),
    };
    let updated = glint_settings::edit::set_setting(&text, key, &value, None)
        .map_err(|d| anyhow::anyhow!("{d}"))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // The settings are the one file of `.glint` that git sees.
    glint_project::glint_folder::ensure_gitignore(root)?;
    glint_settings::edit::write_atomic(&path, &updated)?;
    if cx.global::<AppConfig>().project_root.as_deref() != Some(root) {
        return Ok(());
    }
    let report = cx
        .global::<AppConfig>()
        .settings
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .set_text(LayerKind::Project, &updated);
    apply_events(
        &[ConfigEvent::Settings {
            layer: LayerKind::Project,
            report,
        }],
        cx,
    );
    Ok(())
}

/// Ensures a configuration file exists (with a short commented template) and
/// returns its path, for "Open Settings" / "Open Keymap".
pub fn ensure_config_file(path: &Path, template: &str) -> std::io::Result<PathBuf> {
    if !path.exists() {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        glint_settings::edit::write_atomic(path, template)?;
    }
    Ok(path.to_path_buf())
}

/// Template of a new `settings.json`.
pub const SETTINGS_TEMPLATE: &str =
    "// Glint settings (JSON with comments). Keys follow VS Code names.\n{\n}\n";
/// Template of a new `keymap.json`.
pub const KEYMAP_TEMPLATE: &str = "// Glint keybindings in VS Code format: [{ \"key\": \"cmd+e\", \"command\": \"workbench.action.quickOpen\" }]\n[\n]\n";

#[cfg(test)]
mod tests {
    use super::*;
    use glint_settings::ReloadReport;

    /// A project setting goes to the window's own project, not to the project the settings follow
    /// (the one opened last).
    #[gpui_kit::test]
    fn a_project_setting_goes_to_its_own_project(cx: &mut gpui_kit::TestAppContext) {
        let dir = glint_platform::temp::run_dir("glint-app-config-project-setting");
        std::fs::remove_dir_all(&dir).ok();
        let (a, b) = (dir.join("a"), dir.join("b"));
        std::fs::create_dir_all(&a).expect("a");
        std::fs::create_dir_all(&b).expect("b");
        cx.update(|cx| {
            init_static(cx);
            set_project_root(Some(&b), cx);
            write_project_setting(
                &a,
                "glint.extensions.disabled",
                serde_json::json!(["x"]),
                cx,
            )
            .expect("written");
            assert!(!b.join(".glint").join("settings.json").exists(), "not B's");
            assert_eq!(
                layer_value(LayerKind::Project, "glint.extensions.disabled", cx),
                None
            );
            assert_eq!(
                project_layer_value(&a, "glint.extensions.disabled", cx),
                Some(serde_json::json!(["x"]))
            );
            // B's own: written and applied.
            write_project_setting(
                &b,
                "glint.extensions.disabled",
                serde_json::json!(["y"]),
                cx,
            )
            .expect("written");
            assert_eq!(
                layer_value(LayerKind::Project, "glint.extensions.disabled", cx),
                Some(serde_json::json!(["y"]))
            );
        });
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A new value shows at once: the theme, the keys or the language is made again.
    #[test]
    fn effects_classify_changed_keys() {
        let nothing = Effects::default();
        let theme = Effects {
            theme: true,
            ..nothing
        };
        let keymap = Effects {
            keymap: true,
            ..nothing
        };
        let locale = Effects {
            locale: true,
            ..nothing
        };
        for (key, want) in [
            ("editor.tabSize", nothing),
            ("workbench.colorTheme", theme),
            ("window.autoDetectColorScheme", theme),
            ("glint.theme.baseColor", theme),
            ("glint.ui.fontFamily", theme),
            ("editor.fontFamily", theme),
            ("editor.fontSize", theme),
            ("editor.lineHeight", theme),
            ("glint.keymap.preset", keymap),
            ("locale", locale),
        ] {
            let event = ConfigEvent::Settings {
                layer: LayerKind::User,
                report: ReloadReport {
                    changed_keys: vec![key.to_string()],
                    ..Default::default()
                },
            };
            assert_eq!(effects_of(&[event]), want, "{key}");
        }
        let event = ConfigEvent::Keymap {
            report: Default::default(),
        };
        assert_eq!(effects_of(&[event]), keymap);
    }

    #[test]
    fn ensure_config_file_creates_once() {
        let dir = glint_platform::temp::run_dir("glint-app-config");
        let path = dir.join("nested/settings.json");
        std::fs::remove_dir_all(&dir).ok();
        ensure_config_file(&path, SETTINGS_TEMPLATE).expect("create");
        std::fs::write(&path, "{ \"editor.fontSize\": 14 }").expect("write");
        ensure_config_file(&path, SETTINGS_TEMPLATE).expect("exists");
        assert!(std::fs::read_to_string(&path).expect("read").contains("14"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
