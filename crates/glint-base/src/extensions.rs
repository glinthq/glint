//! Extensions in the app: the extensions Glint can see, and what their
//! declared parts give the interface — color themes (the theme picker,
//! `workbench.colorTheme`) and file icon themes (`workbench.iconTheme`).
//!
//! Glint sees the VS Code extensions in its own folder
//! (`<config>/extensions`, installed from Open VSX or a `.vsix`) and those
//! already installed in VS Code, Cursor, VSCodium and Windsurf. The list is
//! read when first needed (a few milliseconds: their `package.json` files),
//! again when the theme picker opens, and after an install. An in-memory
//! configuration (tests, screenshots) sees only the extensions given to it
//! ([`set_extensions`]).
//!
//! Glint's own extensions are in `<data>/extensions` ([`glint_extensions::glint::installed`]).
//! Their manifests are read off the UI thread at start ([`load_glint_extensions`]); a broken one is
//! skipped with one line in the log and a note on its Installed row, and never stops Glint from
//! starting. Their themes, icon themes and snippets join the list above, first; their language
//! servers go to every window's servers (`workspace/lsp.rs`). `glint.extensions.disabled` takes an
//! extension's parts away: the user's list everywhere, a project's there too.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use glint_extensions::glint::Listed;
use glint_extensions::glint::installed::Installed;
use glint_extensions::{Extension, IconTheme, IconThemeContribution, ThemeContribution};
use glint_settings::settings::ExtensionSettings;
use glint_theme::{Appearance, Theme};
use glint_ui::FileIconTheme;
use gpui_kit::{App, AppContext as _, Global, SharedString};

use crate::command_hub::{CommandHub, ExtensionCommand};
use crate::followers::Followers;
use crate::{config, followers};

/// "Extensions: Enable Extension".
pub const ENABLE_COMMAND: &str = "glint.extensions.enable";

/// Try Again on a failed download (hidden from ⇧⌘P).
pub const RETRY_COMMAND: &str = "glint.extensions.retryDownload";

/// The Node.js Install Guide (hidden from ⇧⌘P).
pub const NODE_GUIDE_COMMAND: &str = "glint.extensions.nodeInstallGuide";

/// The id `workbench.iconTheme` has for the built-in Seti icons.
pub const SETI: &str = glint_settings::settings::DEFAULT_ICON_THEME;

/// How old the list may be before the theme picker reads it again.
const STALE: Duration = Duration::from_secs(5);

/// The extensions (a GPUI global).
#[derive(Default)]
pub struct Extensions {
    /// When the list was read (`None`: not yet).
    scanned: Option<Instant>,
    /// Given by [`set_extensions`]: never read from disk.
    fixed: bool,
    list: Arc<Vec<Extension>>,
    /// Color themes by lower-case name, as Glint themes (`None`: unreadable).
    themes: HashMap<String, Option<Theme>>,
    /// The file icon theme on the windows: its id and the theme (`None`:
    /// Seti).
    icon_theme: Option<(String, Option<Arc<dyn FileIconTheme>>)>,
}

impl Global for Extensions {}

/// Glint's own extensions, as last read (a GPUI global).
#[derive(Default)]
pub struct GlintExtensions {
    /// Where they are: set by [`set_glint_extensions_dir`] (tests), else the
    /// data folder's `extensions` for a configuration on disk.
    dir: Option<PathBuf>,
    /// What the record lists, read or not.
    listed: Arc<Vec<glint_extensions::glint::Listed>>,
    /// One shared, lazily compiled language per selectable grammar.
    grammars: Vec<Grammar>,
    /// The number of the [`Reading`] that `listed` is from.
    taken: u64,
    /// Given by [`set_glint_extensions`]: never read from disk.
    fixed: bool,
    /// Bumped whenever the list changes: the windows follow it.
    pub generation: u64,
    /// The lists of `glint.extensions.disabled` the theme list and snippets
    /// follow now.
    disabled: Disabled,
    /// What screenshots show as turned off, in place of the settings.
    preview_disabled: Option<Disabled>,
    /// Extensions being uninstalled: their servers stop in every window
    /// before their files go.
    removing: Vec<String>,
    /// The first read at start is under way.
    pending: bool,
}

impl Global for GlintExtensions {}

/// What this Glint is, for a manifest's checks: its version and the
/// languages it detects.
pub fn host() -> glint_extensions::glint::Host {
    glint_extensions::glint::Host::this_glint(
        glint_syntax::LanguageId::ALL
            .iter()
            .map(|language| (language.as_str().to_string(), language.name().to_string()))
            .collect(),
    )
}

/// The folder of Glint's own extensions: `<data>/extensions` for a
/// configuration on disk (`GLINT_DATA_DIR` in a sandboxed run), the folder a
/// test gave, none for an in-memory configuration.
pub fn glint_extensions_dir(cx: &App) -> Option<PathBuf> {
    if let Some(dir) = cx
        .try_global::<GlintExtensions>()
        .and_then(|state| state.dir.clone())
    {
        return Some(dir);
    }
    extensions_dir(cx)?;
    glint_settings::paths::data_dir().map(|data| data.join("extensions"))
}

/// Uses `dir` as the folder of Glint's own extensions (tests: one folder
/// each) and reads it now.
pub fn set_glint_extensions_dir(dir: PathBuf, cx: &mut App) {
    if !cx.has_global::<GlintExtensions>() {
        cx.set_global(GlintExtensions::default());
    }
    let state = cx.global_mut::<GlintExtensions>();
    state.dir = Some(dir);
    state.fixed = false;
    state.preview_disabled = None;
    reload_glint_extensions(cx);
}

/// Uses `listed` as Glint's own extensions from now on, with `disabled`
/// turned off as the settings would (screenshots, which keep no settings).
pub fn set_glint_extensions(
    listed: Vec<glint_extensions::glint::Listed>,
    disabled: Disabled,
    cx: &mut App,
) {
    let generation = cx
        .try_global::<GlintExtensions>()
        .map_or(0, |state| state.generation);
    cx.set_global(GlintExtensions {
        dir: None,
        grammars: pack_languages(&listed),
        listed: Arc::new(listed),
        taken: 0,
        fixed: true,
        generation: generation + 1,
        disabled: disabled.clone(),
        preview_disabled: Some(disabled),
        removing: Vec::new(),
        pending: false,
    });
    rescan(cx);
    follow(|follow| follow.extension_code, cx);
}

/// Forgets Glint's own extensions (each screenshot starts with none).
pub fn reset_glint_extensions(cx: &mut App) {
    let generation = cx
        .try_global::<GlintExtensions>()
        .map_or(0, |state| state.generation);
    cx.set_global(GlintExtensions {
        generation: generation + 1,
        ..GlintExtensions::default()
    });
    follow(|follow| follow.extension_code, cx);
}

/// Glint's own extensions, as last read.
pub fn glint_extensions(cx: &App) -> Arc<Vec<glint_extensions::glint::Listed>> {
    cx.try_global::<GlintExtensions>()
        .map(|state| state.listed.clone())
        .unwrap_or_default()
}

/// A selectable language and the literal file names and suffixes it claims.
pub struct Grammar {
    extension: String,
    /// The shared grammar. Its patterns are compiled only on a worker's first parse.
    pub language: Arc<glint_syntax::textmate::Language>,
    /// The file association rules from the manifest.
    pub files: glint_extensions::glint::manifest::GrammarLanguage,
}

fn pack_languages(listed: &[Listed]) -> Vec<Grammar> {
    let mut out = Vec::new();
    for extension in listed
        .iter()
        .filter_map(|entry| entry.extension.as_ref().ok())
    {
        let manifest = &extension.manifest;
        if manifest.grammars.is_empty() {
            continue;
        }
        // An index lists the declarations only. All sources come from the checked folder
        // in this one scan, including embedded grammars that never get a picker row.
        let Some(sources) = manifest
            .grammars
            .iter()
            .map(|g| g.source.clone())
            .collect::<Option<Arc<[_]>>>()
        else {
            continue;
        };
        for grammar in &manifest.grammars {
            let Some(files) = &grammar.language else {
                continue;
            };
            out.push(Grammar {
                extension: manifest.id.clone(),
                language: glint_syntax::textmate::Language::new(
                    files.id.clone(),
                    files.label.clone(),
                    glint_syntax::textmate::Comments {
                        line: files.comments.line.clone(),
                        block: files.comments.block.clone(),
                    },
                    grammar.scope_name.clone(),
                    sources.clone(),
                ),
                files: files.clone(),
            });
        }
    }
    out
}

/// Grammars installed and enabled for this folder, in installation order.
pub fn grammars<'a>(root: Option<&Path>, cx: &'a App) -> Vec<&'a Grammar> {
    enabled_grammars(&disabled_for(root, cx), cx)
}

/// The grammars available in a folder whose exclusions the caller already holds.
pub fn enabled_grammars<'a>(disabled: &Disabled, cx: &'a App) -> Vec<&'a Grammar> {
    let Some(state) = cx
        .try_global::<GlintExtensions>()
        .filter(|s| !s.grammars.is_empty())
    else {
        return Vec::new();
    };
    state
        .grammars
        .iter()
        .filter(|item| {
            !disabled.contains(&item.extension) && !state.removing.contains(&item.extension)
        })
        .collect()
}

/// One reading of the extensions on disk ([`read_installed`]).
#[derive(Clone, Debug)]
pub struct Reading {
    /// Which reading it is, counted as each starts.
    number: u64,
    listed: Vec<glint_extensions::glint::Listed>,
}

/// Reads what is installed in `root` (off the UI thread).
pub fn read_installed(root: &Path, host: &glint_extensions::glint::Host) -> Reading {
    static STARTED: AtomicU64 = AtomicU64::new(0);
    // Counted before it reads: whoever changes an extension reads after the change, so the
    // reading that started last has seen every change that ended.
    let number = STARTED.fetch_add(1, Ordering::Relaxed) + 1;
    Reading {
        number,
        listed: glint_extensions::glint::installed::list(root, host),
    }
}

/// Takes `reading` as Glint's own extensions (read off the UI thread): the
/// theme list, snippets and the windows' servers follow. One that started
/// before the reading already taken is dropped: two installs that end together
/// each read the list, and the earlier reading may have found the other
/// extension half replaced.
pub fn glint_extensions_read(reading: Reading, cx: &mut App) {
    if !cx.has_global::<GlintExtensions>() {
        cx.set_global(GlintExtensions::default());
    }
    let state = cx.global::<GlintExtensions>();
    if state.fixed || reading.number < state.taken {
        return;
    }
    let Reading { number, listed } = reading;
    for broken in &listed {
        if let Err(why) = &broken.extension {
            log::warn!("extension {}: {why}", broken.record.id);
        }
    }
    let themed_before = uses_glint_theme(cx);
    let state = cx.global_mut::<GlintExtensions>();
    state.pending = false;
    state.taken = number;
    state.grammars = pack_languages(&listed);
    state.listed = Arc::new(listed);
    state
        .removing
        .retain(|id| state.listed.iter().any(|listed| listed.record.id == *id));
    state.generation += 1;
    rescan(cx);
    // Their snippets; connectors' servers join the MCP list, or leave it; their code, commands and
    // settings.
    follow(|follow| follow.extensions, cx);
    // A color or icon theme of an extension in the settings applies now, or
    // falls back when its extension went. Nothing else is touched.
    if themed_before || uses_glint_theme(cx) {
        config::rebuild_theme(cx);
        apply_icon_theme(cx);
    }
    // With an extension from the store installed, the store is looked at once a day; with none,
    // never by itself.
    followers::tell(|follow| follow.extensions_read, cx);
}

/// Those of `listed` that could be read, are not turned off by the user and are not being
/// uninstalled.
pub fn switched_on<'a>(listed: &'a [Listed], cx: &App) -> Vec<&'a Installed> {
    let off = disabled(cx).user;
    let removing = removing(cx);
    listed
        .iter()
        .filter_map(|listed| listed.extension.as_ref().ok())
        .filter(|extension| {
            let id = &extension.manifest.id;
            !off.contains(id) && !removing.contains(id)
        })
        .collect()
}

/// Runs `then`, the step that follows the extensions that changed, and takes the commands (in ⇧⌘P
/// and `keymap.json`) and the settings keys they bring in place of those before.
fn follow(then: fn(&Followers) -> followers::Then, cx: &mut App) {
    followers::tell(then, cx);
    let listed = glint_extensions(cx);
    let installed: Vec<&Installed> = listed
        .iter()
        .filter_map(|listed| listed.extension.as_ref().ok())
        .collect();
    let commands = switched_on(&listed, cx)
        .into_iter()
        .flat_map(extension_commands)
        .collect();
    let commands_changed = cx
        .default_global::<CommandHub>()
        .set_extension_commands(commands);
    config::set_extension_contributions(
        ExtensionSettings::new(installed.iter().flat_map(|extension| {
            extension
                .manifest
                .configuration
                .iter()
                .map(|key| (key.key.clone(), key.schema.clone()))
        })),
        // A command of an extension that is off is known: its key does nothing until it is on.
        installed
            .iter()
            .flat_map(|extension| {
                let manifest = &extension.manifest;
                manifest
                    .commands
                    .iter()
                    .map(|c| c.id.clone())
                    .chain(
                        manifest
                            .editable_views
                            .values()
                            .flatten()
                            .map(|a| a.id.clone()),
                    )
                    .chain(manifest.panels.iter().map(|p| p.id.clone()))
            })
            .collect::<BTreeSet<String>>(),
        commands_changed,
        glint_extensions_pending(cx),
        cx,
    );
}

// Two groups can legitimately have the same choice, such as a color.
fn view_label(name: &str, group: Option<&str>, title: &str) -> String {
    match group {
        Some(group) => format!("{name}: {group} — {title}"),
        None => format!("{name}: {title}"),
    }
}

fn extension_commands(extension: &Installed) -> impl Iterator<Item = ExtensionCommand> + '_ {
    let manifest = &extension.manifest;
    let commands = manifest.commands.iter().map(|command| {
        let category = command.category.as_deref().unwrap_or(&manifest.name);
        ExtensionCommand {
            view: None,
            id: command.id.clone(),
            extension: manifest.id.clone(),
            label: format!("{category}: {}", command.title),
            label_ru: command.ru.as_ref().map(|ru| {
                let category = ru.category.as_deref().unwrap_or(category);
                format!("{category}: {}", ru.title)
            }),
        }
    });
    let commands = commands.chain(manifest.editable_views.iter().flat_map(
        move |(view, actions)| {
            actions.iter().map(move |action| ExtensionCommand {
                view: Some(view.clone()),
                id: action.id.clone(),
                extension: manifest.id.clone(),
                label: view_label(&manifest.name, action.group.as_deref(), &action.title),
                label_ru: action.ru.as_ref().map(|title| {
                    view_label(
                        &manifest.name,
                        action.group_ru.as_deref().or(action.group.as_deref()),
                        title,
                    )
                }),
            })
        },
    ));
    commands.chain(manifest.panels.iter().map(|panel| {
        ExtensionCommand {
            view: None,
            id: panel.id.clone(),
            extension: manifest.id.clone(),
            label: format!("{}: {}", manifest.name, panel.title),
            label_ru: panel
                .ru
                .as_ref()
                .map(|title| format!("{}: {title}", manifest.name)),
        }
    }))
}

/// Whether the settings' color theme or file icon theme is one a Glint
/// extension gives.
fn uses_glint_theme(cx: &App) -> bool {
    let settings = config::settings(cx);
    let color = settings.workbench.color_theme.trim().to_lowercase();
    let icons = &settings.workbench.icon_theme;
    glint_extensions(cx)
        .iter()
        .filter_map(|listed| listed.extension.as_ref().ok())
        .any(|installed| {
            installed
                .manifest
                .themes
                .iter()
                .any(|theme| theme.label.to_lowercase() == color)
                || installed
                    .manifest
                    .icon_themes
                    .iter()
                    .any(|theme| &theme.id == icons)
        })
}

/// Marks the Glint extension `id` as being uninstalled: every window's
/// servers of it stop before its files are removed.
pub fn mark_removing(id: &str, cx: &mut App) {
    if !cx.has_global::<GlintExtensions>() {
        cx.set_global(GlintExtensions::default());
    }
    let state = cx.global_mut::<GlintExtensions>();
    if !state.removing.iter().any(|removing| removing == id) {
        state.removing.push(id.to_string());
    }
    state.generation += 1;
    // Its code is asked nothing more.
    follow(|follow| follow.extension_code, cx);
}

/// The uninstall of `id` ended (removed or not): it is no longer marked.
pub fn unmark_removing(id: &str, cx: &mut App) {
    if let Some(state) = cx.try_global::<GlintExtensions>()
        && state.removing.iter().any(|removing| removing == id)
    {
        let state = cx.global_mut::<GlintExtensions>();
        state.removing.retain(|removing| removing != id);
        state.generation += 1;
        // One that stayed has its connectors' servers back too, also when the reading that
        // came with it is dropped for a later one.
        follow(|follow| follow.extensions, cx);
    }
}

/// The Glint extensions being uninstalled.
pub fn removing(cx: &App) -> Vec<String> {
    cx.try_global::<GlintExtensions>()
        .map(|state| state.removing.clone())
        .unwrap_or_default()
}

/// Reads Glint's own extensions off the UI thread (at start): the tools Glint 0.5 and 0.6 installed
/// become their extensions first, then their manifests are read, and what a stopped install or
/// download left is removed.
pub fn load_glint_extensions(cx: &mut App) {
    let Some(dir) = glint_extensions_dir(cx) else {
        return;
    };
    if !cx.has_global::<GlintExtensions>() {
        cx.set_global(GlintExtensions::default());
    }
    cx.global_mut::<GlintExtensions>().pending = true;
    let host = host();
    let task = cx.background_spawn(async move {
        for tool in glint_extensions::tools::migrate(&dir, &host) {
            log::info!(
                "extensions: {} of an earlier Glint is its extension now",
                tool.name()
            );
        }
        let reading = read_installed(&dir, &host);
        // Nothing runs yet: an older download a removal left goes now.
        let left = glint_extensions::glint::installed::tidy(&dir, &reading.listed);
        for path in left {
            log::info!("extensions: {} is still in use", path.display());
        }
        reading
    });
    cx.spawn(async move |cx| {
        let reading = task.await;
        cx.update(|cx| glint_extensions_read(reading, cx));
    })
    .detach();
}

/// Reads Glint's own extensions again, now (after an install, an uninstall,
/// in tests).
pub fn reload_glint_extensions(cx: &mut App) {
    let Some(dir) = glint_extensions_dir(cx) else {
        return;
    };
    let reading = read_installed(&dir, &host());
    glint_extensions_read(reading, cx);
}

/// The extensions turned off by `glint.extensions.disabled`: the user's
/// list, and the open project's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Disabled {
    /// In the user's settings: off everywhere.
    pub user: Vec<String>,
    /// In the project's `.glint/settings.json`: off there too.
    pub project: Vec<String>,
}

impl Disabled {
    /// Whether the extension `id` is off here.
    pub fn contains(&self, id: &str) -> bool {
        self.user.iter().chain(&self.project).any(|off| off == id)
    }
}

/// Where extensions' downloads come from (a GPUI global): tests and
/// screenshots give a stand-in on this machine.
pub struct ExtensionSources(pub glint_extensions::tools::Sources);

impl Global for ExtensionSources {}

/// Where extensions' downloads come from: npm's registry and GitHub, or the
/// stand-in a test gave.
pub fn download_sources(cx: &App) -> glint_extensions::tools::Sources {
    cx.try_global::<ExtensionSources>()
        .map(|sources| sources.0.clone())
        .unwrap_or_default()
}

/// A project's `glint.extensions.disabled` was written: every window reads
/// again what its own project turns off (its servers, its Installed rows, its
/// open editors' snippets), as after an install. A window whose project is
/// not the one the settings follow learns of the change only this way.
pub fn disabled_changed(cx: &mut App) {
    if !cx.has_global::<GlintExtensions>() {
        cx.set_global(GlintExtensions::default());
    }
    cx.global_mut::<GlintExtensions>().generation += 1;
}

/// The store's index withdrew versions: every window follows Glint's extensions again, so a server
/// an update kept on its old version stops keeping one that is withdrawn now.
pub fn follow_withdrawn(cx: &mut App) {
    if !cx.has_global::<GlintExtensions>() {
        cx.set_global(GlintExtensions::default());
    }
    cx.global_mut::<GlintExtensions>().generation += 1;
}

/// `glint.extensions.disabled` may have changed (any window's settings
/// change asks): the theme list, the snippets and the themes in use follow,
/// once for every window.
pub fn follow_disabled(cx: &mut App) {
    let now = disabled(cx);
    if !cx.has_global::<GlintExtensions>() {
        cx.set_global(GlintExtensions::default());
    }
    if cx.global::<GlintExtensions>().disabled == now {
        return;
    }
    let themed_before = uses_glint_theme_now(cx);
    cx.global_mut::<GlintExtensions>().disabled = now;
    rescan(cx);
    follow(|follow| follow.extensions, cx);
    // A theme of an extension turned off falls back, as when it is
    // uninstalled; one turned on again comes back.
    if themed_before || uses_glint_theme(cx) {
        config::rebuild_theme(cx);
        apply_icon_theme(cx);
    }
}

/// Whether the theme shown now is one a Glint extension gives (the theme
/// list as last scanned, before a change to what is disabled).
fn uses_glint_theme_now(cx: &App) -> bool {
    let shown = glint_theme::theme(cx).name.to_lowercase();
    cx.try_global::<Extensions>().is_some_and(|state| {
        state
            .list
            .iter()
            .filter(|extension| extension.source == glint_extensions::Source::GlintExtension)
            .any(|extension| {
                extension
                    .manifest
                    .themes
                    .iter()
                    .any(|theme| theme.label.to_lowercase() == shown)
            })
    }) || uses_glint_theme(cx)
}

/// The key that turns extensions off.
pub const DISABLED_KEY: &str = "glint.extensions.disabled";

/// What `glint.extensions.disabled` says in each layer: the two lists add up
/// (a project cannot turn on what the user turned off).
pub fn disabled(cx: &App) -> Disabled {
    if let Some(preview) = cx
        .try_global::<GlintExtensions>()
        .and_then(|state| state.preview_disabled.clone())
    {
        return preview;
    }
    let list = |layer| {
        config::layer_value(layer, DISABLED_KEY, cx)
            .and_then(|value| value.as_array().cloned())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    Disabled {
        user: list(glint_settings::LayerKind::User),
        project: list(glint_settings::LayerKind::Project),
    }
}

/// What `glint.extensions.disabled` says for the window of the project at
/// `root`: the user's list, and that project's own (the settings follow the
/// project opened last, which may be another window's).
pub fn disabled_for(root: Option<&Path>, cx: &App) -> Disabled {
    let mut off = disabled(cx);
    if cx
        .try_global::<GlintExtensions>()
        .is_some_and(|state| state.preview_disabled.is_some())
    {
        return off;
    }
    off.project = root
        .and_then(|root| config::project_layer_value(root, DISABLED_KEY, cx))
        .and_then(|value| value.as_array().cloned())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    off
}

/// Whether Glint's own extensions are being read for the first time (at
/// start): a window's servers wait for them, so a file does not get Glint's
/// own server for a moment and the extension's after.
pub fn glint_extensions_pending(cx: &App) -> bool {
    cx.try_global::<GlintExtensions>()
        .is_some_and(|state| state.pending)
}

/// Glint's own extensions folder (none for an in-memory configuration).
pub fn extensions_dir(cx: &App) -> Option<PathBuf> {
    cx.try_global::<config::AppConfig>()
        .and_then(|config| config.paths())
        .map(|paths| paths.dir().join("extensions"))
}

/// Uses `list` as the extensions from now on (tests, screenshots).
pub fn set_extensions(list: Vec<Extension>, cx: &mut App) {
    cx.set_global(Extensions {
        scanned: Some(Instant::now()),
        fixed: true,
        list: Arc::new(list),
        ..Extensions::default()
    });
}

/// Reads the list of extensions again (not for a list given by
/// [`set_extensions`]).
pub fn rescan(cx: &mut App) {
    if !cx.has_global::<Extensions>() {
        cx.set_global(Extensions::default());
    }
    if cx.global::<Extensions>().fixed {
        return;
    }
    let glint = extensions_dir(cx);
    let others = match glint {
        // A configuration on disk: the app as people run it.
        Some(_) => dirs::home_dir()
            .map(|home| glint_extensions::other_editors(&home))
            .unwrap_or_default(),
        None => Vec::new(),
    };
    // The user's list turns an extension's themes off everywhere; a
    // project's only in its window (`color_themes_for`, `icon_themes_for`).
    let off = disabled(cx);
    let list = glint_extensions::sources::scan_with_glint(
        &glint_extensions(cx),
        &|id| off.user.iter().any(|user| user == id),
        glint.as_deref(),
        &others,
    );
    let state = cx.global_mut::<Extensions>();
    state.scanned = Some(Instant::now());
    state.list = Arc::new(list);
    state.themes.clear();
}

/// Reads the list again if it is older than a few seconds (the theme picker
/// opening: an extension installed in VS Code meanwhile shows up).
pub fn rescan_if_stale(cx: &mut App) {
    let fresh = cx
        .try_global::<Extensions>()
        .and_then(|state| state.scanned)
        .is_some_and(|scanned| scanned.elapsed() < STALE);
    if !fresh {
        rescan(cx);
    }
}

/// The extensions, read the first time.
pub fn extensions(cx: &mut App) -> Arc<Vec<Extension>> {
    let scanned = cx
        .try_global::<Extensions>()
        .is_some_and(|state| state.scanned.is_some());
    if !scanned {
        rescan(cx);
    }
    cx.global::<Extensions>().list.clone()
}

/// A color theme an extension contributes.
#[derive(Clone, Debug)]
pub struct ColorThemeEntry {
    /// Its name (`workbench.colorTheme`).
    pub label: String,
    /// Light or dark (its `uiTheme`).
    pub appearance: Appearance,
    /// The extension's display name.
    pub extension: SharedString,
    /// The Glint extension that gives it, by id (none for a VS Code one).
    pub glint_extension: Option<String>,
}

/// A file icon theme an extension contributes.
#[derive(Clone, Debug)]
pub struct IconThemeEntry {
    /// Its id (`workbench.iconTheme`).
    pub id: String,
    /// Its name.
    pub label: String,
    /// The extension's display name (`None`: built in).
    pub extension: Option<SharedString>,
    /// The Glint extension that gives it, by id (none for a VS Code one or
    /// a built-in theme).
    pub glint_extension: Option<String>,
}

fn color_contributions(
    list: &[Extension],
) -> impl Iterator<Item = (&ThemeContribution, &Extension)> {
    list.iter().flat_map(|extension| {
        extension
            .manifest
            .themes
            .iter()
            .map(move |theme| (theme, extension))
    })
}

fn icon_contributions(
    list: &[Extension],
) -> impl Iterator<Item = (&IconThemeContribution, &Extension)> {
    list.iter().flat_map(|extension| {
        extension
            .manifest
            .icon_themes
            .iter()
            .map(move |theme| (theme, extension))
    })
}

/// Every color theme the extensions contribute (the first of a name wins).
pub fn color_themes(cx: &mut App) -> Vec<ColorThemeEntry> {
    let list = extensions(cx);
    let mut seen = std::collections::HashSet::new();
    color_contributions(&list)
        .filter(|(theme, _)| seen.insert(theme.label.to_lowercase()))
        .map(|(theme, extension)| ColorThemeEntry {
            label: theme.label.clone(),
            appearance: if theme.is_light() {
                Appearance::Light
            } else {
                Appearance::Dark
            },
            extension: extension.manifest.display_name.clone().into(),
            glint_extension: glint_id(extension),
        })
        .collect()
}

/// The id of `extension` when it is one of Glint's own.
fn glint_id(extension: &Extension) -> Option<String> {
    (extension.source == glint_extensions::Source::GlintExtension)
        .then(|| extension.manifest.id.clone())
}

/// The color themes a window of the project at `root` offers: those of
/// [`color_themes`] but the ones of extensions that project turns off. The
/// theme in use stays: it is one for the whole app, and the picker shows it
/// selected.
pub fn color_themes_for(root: Option<&Path>, cx: &mut App) -> Vec<ColorThemeEntry> {
    let off = disabled_for(root, cx);
    let in_use = glint_theme::theme(cx).name.to_lowercase();
    color_themes(cx)
        .into_iter()
        .filter(|theme| {
            theme.label.to_lowercase() == in_use
                || !theme
                    .glint_extension
                    .as_ref()
                    .is_some_and(|id| off.contains(id))
        })
        .collect()
}

/// The file icon themes a window of the project at `root` offers: those of
/// [`icon_themes`] but the ones of extensions that project turns off. The
/// icon theme in use stays, as the color theme does.
pub fn icon_themes_for(root: Option<&Path>, cx: &mut App) -> Vec<IconThemeEntry> {
    let off = disabled_for(root, cx);
    let in_use = config::settings(cx).workbench.icon_theme.clone();
    icon_themes(cx)
        .into_iter()
        .filter(|theme| {
            theme.id == in_use
                || !theme
                    .glint_extension
                    .as_ref()
                    .is_some_and(|id| off.contains(id))
        })
        .collect()
}

/// The Glint extensions whose snippets a window of the project at `root`
/// does not offer: those it turns off, the user's list with the project's.
pub fn hidden_in(root: Option<&Path>, cx: &App) -> Vec<String> {
    let off = disabled_for(root, cx);
    off.user.into_iter().chain(off.project).collect()
}

/// The color theme called `name` (any case) as a Glint theme, read the first
/// time it is asked for; `None` when no extension has it or it cannot be
/// read.
pub fn theme_named(name: &str, cx: &mut App) -> Option<Theme> {
    let key = name.trim().to_lowercase();
    if key.is_empty() {
        return None;
    }
    if let Some(cached) = cx
        .try_global::<Extensions>()
        .and_then(|state| state.themes.get(&key))
    {
        return cached.clone();
    }
    let list = extensions(cx);
    let contribution = color_contributions(&list)
        .find(|(theme, _)| theme.label.to_lowercase() == key)
        .map(|(theme, _)| theme.clone())?;
    let theme = match glint_extensions::color_theme::read(&contribution) {
        Ok(read) => Some(glint_theme::vscode::theme(&vscode_theme(&read))),
        Err(error) => {
            log::warn!("color theme {:?}: {error}", contribution.label);
            None
        }
    };
    cx.global_mut::<Extensions>()
        .themes
        .insert(key, theme.clone());
    theme
}

/// A theme as an extension writes it, with its colors read.
fn vscode_theme(
    theme: &glint_extensions::color_theme::ColorTheme,
) -> glint_theme::vscode::VsCodeTheme {
    glint_theme::vscode::VsCodeTheme::from_text(
        &theme.name,
        theme.light,
        theme
            .colors
            .iter()
            .map(|(key, color)| (key.as_str(), color.as_str())),
        theme
            .token_colors
            .iter()
            .map(|rule| (rule.scopes.clone(), rule.foreground.as_deref())),
        theme
            .semantic_token_colors
            .iter()
            .map(|(key, color)| (key.as_str(), color.as_str())),
    )
}

/// Every file icon theme: Seti (built in), then the extensions' (the first of
/// an id wins).
pub fn icon_themes(cx: &mut App) -> Vec<IconThemeEntry> {
    let list = extensions(cx);
    let mut seen = std::collections::HashSet::from([SETI.to_string()]);
    let mut entries = vec![IconThemeEntry {
        id: SETI.into(),
        label: "Seti (Visual Studio Code)".into(),
        extension: None,
        glint_extension: None,
    }];
    entries.extend(
        icon_contributions(&list)
            .filter(|(theme, _)| seen.insert(theme.id.clone()))
            .map(|(theme, extension)| IconThemeEntry {
                id: theme.id.clone(),
                label: theme.label.clone(),
                extension: Some(extension.manifest.display_name.clone().into()),
                glint_extension: glint_id(extension),
            }),
    );
    entries
}

/// A file icon theme of an extension, for the icons.
struct ExtensionIcons(IconTheme);

impl FileIconTheme for ExtensionIcons {
    fn file(&self, name: &str, language: Option<&str>, light: bool) -> Option<Arc<Path>> {
        self.0.file(name, language, light)
    }

    fn folder(&self, name: &str, open: bool, root: bool, light: bool) -> Option<Arc<Path>> {
        self.0.folder(name, open, root, light)
    }
}

/// Puts the file icon theme `id` on the windows (Seti for its own id, or one
/// no extension has or that cannot be read). Returns whether it is the theme
/// asked for.
pub fn show_icon_theme(id: &str, cx: &mut App) -> bool {
    if let Some((shown, _)) = cx
        .try_global::<Extensions>()
        .and_then(|state| state.icon_theme.as_ref())
        && shown == id
    {
        return true;
    }
    let theme: Option<Arc<dyn FileIconTheme>> = if id == SETI || id.is_empty() {
        None
    } else {
        let list = extensions(cx);
        icon_contributions(&list)
            .find(|(theme, _)| theme.id == id)
            .and_then(|(contribution, _)| match IconTheme::read(contribution) {
                Ok(theme) => Some(Arc::new(ExtensionIcons(theme)) as Arc<dyn FileIconTheme>),
                Err(error) => {
                    log::warn!("file icon theme {id:?}: {error}");
                    None
                }
            })
    };
    let found = theme.is_some() || id == SETI || id.is_empty();
    if !cx.has_global::<Extensions>() {
        cx.set_global(Extensions::default());
    }
    glint_ui::set_file_icon_theme(theme.clone(), cx);
    cx.global_mut::<Extensions>().icon_theme = Some((id.to_string(), theme));
    cx.refresh_windows();
    found
}

/// Puts the settings' file icon theme (`workbench.iconTheme`) on the windows.
pub fn apply_icon_theme(cx: &mut App) {
    let id = config::settings(cx).workbench.icon_theme.clone();
    show_icon_theme(&id, cx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_extensions::{Manifest, Source};
    use gpui_kit::TestAppContext;

    /// An extension in a temp folder with a color theme and an icon theme.
    fn extension(dir: &Path) -> Extension {
        let write = |rel: &str, text: &str| {
            let path = dir.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write(
            "package.json",
            r#"{ "publisher": "acme", "name": "night", "version": "1.0.0", "displayName": "Acme Night",
                 "contributes": {
                   "themes": [{ "label": "Acme Night", "uiTheme": "vs-dark", "path": "./themes/night.json" },
                              { "label": "Acme Day", "uiTheme": "vs", "path": "./themes/missing.json" }],
                   "iconThemes": [{ "id": "acme-icons", "label": "Acme Icons", "path": "./icons/theme.json" }]
                 } }"#,
        );
        write(
            "themes/night.json",
            r##"{ "colors": { "editor.background": "#101820", "editor.foreground": "#e0e0e0" },
                  "tokenColors": [{ "scope": "keyword", "settings": { "foreground": "#ff8800" } }] }"##,
        );
        write(
            "icons/theme.json",
            r#"{ "iconDefinitions": { "f": { "iconPath": "./f.svg" }, "rs": { "iconPath": "./rs.svg" } },
                 "file": "f", "fileExtensions": { "rs": "rs" } }"#,
        );
        Extension {
            manifest: Manifest::read(dir).unwrap(),
            dir: dir.to_path_buf(),
            source: Source::Glint,
        }
    }

    fn temp(name: &str) -> PathBuf {
        let dir = glint_platform::temp::run_dir(&format!("glint-app-extensions-{name}"));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[gpui_kit::test]
    fn color_themes_are_listed_and_read_once(cx: &mut TestAppContext) {
        let dir = temp("color");
        cx.update(|cx| {
            set_extensions(vec![extension(&dir)], cx);
            let entries = color_themes(cx);
            let labels: Vec<_> = entries.iter().map(|e| e.label.as_str()).collect();
            assert_eq!(labels, ["Acme Night", "Acme Day"]);
            assert_eq!(entries[1].appearance, Appearance::Light);
            assert_eq!(entries[0].extension.as_ref(), "Acme Night");
            let theme = theme_named("acme night", cx).expect("read");
            assert_eq!(theme.name.as_ref(), "Acme Night");
            assert_eq!(theme.editor.background, glint_theme::hex(0x101820));
            assert_eq!(theme.syntax.keyword, glint_theme::hex(0xFF8800));
            assert!(theme_named("Acme Day", cx).is_none(), "its file is missing");
            assert!(theme_named("Nobody's Theme", cx).is_none());
            // Cached: the file going away changes nothing.
            std::fs::remove_file(dir.join("themes/night.json")).unwrap();
            assert!(theme_named("Acme Night", cx).is_some());
        });
        std::fs::remove_dir_all(&dir).ok();
    }

    #[gpui_kit::test]
    fn icon_themes_start_with_seti_and_switch(cx: &mut TestAppContext) {
        let dir = temp("icons");
        cx.update(|cx| {
            set_extensions(vec![extension(&dir)], cx);
            let ids: Vec<_> = icon_themes(cx).into_iter().map(|e| e.id).collect();
            assert_eq!(ids, [SETI, "acme-icons"]);
            assert!(show_icon_theme("acme-icons", cx));
            let theme = glint_ui::file_icon_theme(cx).expect("an icon theme");
            let rs = theme.file("main.rs", None, false).unwrap();
            assert!(rs.ends_with(Path::new("icons").join("rs.svg")));
            assert!(!show_icon_theme("no-such-icons", cx));
            assert!(
                glint_ui::file_icon_theme(cx).is_none(),
                "Seti for an unknown id"
            );
            assert!(show_icon_theme(SETI, cx));
            assert!(glint_ui::file_icon_theme(cx).is_none());
        });
        std::fs::remove_dir_all(&dir).ok();
    }
}
