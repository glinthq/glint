//! "Extensions": what the Extensions view and window show, as VS Code's Extensions view: one search
//! field with `@` filters ([`crate::extensions_query`]) over three groups.
//!
//! - **Installed**: Glint's own extensions first, then the ones installed by Glint from Open VSX or
//!   a `.vsix` and those of VS Code, Cursor, VSCodium and Windsurf. A store extension has what the
//!   store has to do with it (Stop, Update, Node.js's guide).
//! - **Glint Store**: its extensions that are not installed, over its index
//!   (`crate::extensions_store`).
//! - **Open VSX**: the registry (its most downloaded themes while nothing is
//!   typed), without what is installed. What it answered is kept for the app
//!   (`crate::open_vsx`): a list seen before shows at once, and is asked for
//!   again in the background when over an hour old. An extension a Glint
//!   extension stands in for says so.
//!
//! - **MCP Registry**: servers of the MCP Registry, under `@registry` alone and as a group under
//!   `@mcp` when words are typed; never for plain words. Glint does not review them, and the group
//!   says so first (`crate::mcp_registry`).
//!
//! An extension is listed once. Glint runs no code of a VS Code extension: one
//! that only runs code gives Glint nothing yet, and the list says so.
//!
//! The groups, rows, details, actions and key hints are one piece of content
//! ([`ExtensionsPicker`]) that the view in a side panel and the window both
//! draw (`glint_tabs::items::extensions`); [`ContentHost`] is what drawing it
//! needs of the view.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use glint_agent::mcp::registry::{Choice, Page, RegistryServer};
use glint_extensions::glint::permissions::Sentence;
use glint_extensions::openvsx::{Answer, Listing};
use glint_extensions::store::Time;
use glint_extensions::store::reviews::Stats;
use glint_extensions::{Extension, Source};
use glint_kit::button::Button;
use glint_kit::dropdown_menu::DropdownMenu as _;
use glint_kit::menu::PopupMenuItem;
use glint_kit::tooltip::TooltipTrigger as _;
use glint_l10n::{Locale, tr};
use glint_project::fuzzy_match_paths;
use glint_ui::Says as _;
use glint_ui::picker::KeyHint;
use glint_ui::{
    Chip, HighlightedLabel, IconButtonSize, IconMenuButton, IconName, Tone, ToolRow, icon,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, Div, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, ScrollHandle, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Task, Window, div, px,
};

use crate::dev_tools;
use crate::extensions_query::{Query, registry_category, remote_parts};
use crate::extensions_store::{self as shop, RowState, RowsOf, StoreRow};
use crate::mcp_registry::{RegistrySearch, RegistrySettings};

/// How long typing pauses before Open VSX is asked.
const SEARCH_DELAY: Duration = Duration::from_millis(250);

/// How many results a search shows.
const SEARCH_SIZE: usize = 30;

/// A view that draws the Extensions content: the view in a side panel and the window. The content
/// is the same; only where it is drawn differs.
pub trait ContentHost: Sized + 'static {
    /// The content shown.
    fn content(&self) -> &ExtensionsPicker;
    /// The content shown, to change it.
    fn content_mut(&mut self) -> &mut ExtensionsPicker;
    /// A button of `row` was pressed, or an item of its menu: `action` on it.
    fn press_row(
        &mut self,
        row: RowRef,
        action: ActionKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    );
    /// The MCP Registry's group asks again (`retry`: its Try Again) or for its next page
    /// (its last row was drawn). A page shows one server it already has: it asks nothing.
    fn ask_registry(&mut self, _retry: bool, _window: &mut Window, _cx: &mut Context<Self>) {}
}

/// Which key a button under the tab's details stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetailKey {
    /// ↵: the row's main action.
    Enter,
    /// ⌘↵ (Ctrl+Enter off the Mac): uninstall.
    Secondary,
    /// ⌥↵ (Alt+Enter): disable or enable.
    Alt,
    /// No key: only the gear's menu and the page's button (Show in MCP Servers).
    Menu,
}

impl DetailKey {
    /// The keystroke as the hint line writes it.
    pub fn keystroke(self) -> &'static str {
        match self {
            DetailKey::Enter => "enter",
            DetailKey::Secondary => "secondary-enter",
            DetailKey::Alt => "alt-enter",
            DetailKey::Menu => "",
        }
    }
}

/// What a button under the tab's details does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionKind {
    /// Install it.
    Install,
    /// Show the Glint extension that stands in for an Open VSX row. The button
    /// says what it does, though the hint says "install".
    ShowGlintExtension,
    /// Stop installing it.
    Stop,
    /// Take the update.
    Update,
    /// Pick one of its color themes.
    ChooseTheme,
    /// Pick one of its file icon themes.
    ChooseIcons,
    /// Insert one of its snippets.
    InsertSnippet,
    /// Pick a `.vsix` file.
    InstallVsix,
    /// Node.js's install guide.
    InstallGuide,
    /// Uninstall it.
    Uninstall,
    /// Turn it off in every project.
    Disable,
    /// Turn it on again.
    Enable,
    /// An installed connector's server in MCP Servers.
    ShowInMcpServers,
    /// A token for an installed connector whose server takes one.
    UseToken,
    /// Remove an installed registry server from the person's list.
    Remove,
}

impl ActionKind {
    /// The button's words in `locale`.
    pub fn label(self, locale: Locale) -> &'static str {
        match self {
            ActionKind::Install => tr!(locale, "Install"),
            ActionKind::ShowGlintExtension => tr!(locale, "Show Glint's Extension"),
            ActionKind::Stop => tr!(locale, "Stop"),
            ActionKind::Update => tr!(locale, "Update"),
            ActionKind::ChooseTheme => tr!(locale, "Choose Theme"),
            ActionKind::ChooseIcons => tr!(locale, "Choose Icons"),
            ActionKind::InsertSnippet => tr!(locale, "Insert Snippet"),
            ActionKind::InstallVsix => tr!(locale, "Install from VSIX…"),
            ActionKind::InstallGuide => tr!(locale, "Install Guide"),
            ActionKind::Uninstall => tr!(locale, "Uninstall"),
            ActionKind::Disable => tr!(locale, "Disable"),
            ActionKind::Enable => tr!(locale, "Enable"),
            ActionKind::ShowInMcpServers => tr!(locale, "Show in MCP Servers"),
            ActionKind::UseToken => tr!(locale, "Use a Token…"),
            ActionKind::Remove => tr!(locale, "Remove"),
        }
    }
}

/// A button under the tab's details: an action the hint line names for the
/// selected row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DetailAction {
    /// The key that does it too.
    pub key: DetailKey,
    /// What it does.
    pub kind: ActionKind,
}

/// What the Glint tab asks of the workspace (the picker stays open).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoreAction {
    /// Install the extension.
    Install(String),
    /// Update it (its new permission sentences accepted).
    Update(String),
    /// An update from the permission review, bound to the archive shown.
    ReviewedUpdate {
        /// The extension.
        id: String,
        /// The archive checksum from the reviewed index.
        archive: String,
    },
    /// Stop installing it.
    Stop(String),
    /// Ask the store again.
    TryAgain,
    /// Look for Node.js again.
    CheckNode,
}

/// What the Glint tab shows, as the workspace gives it.
#[derive(Clone, Default)]
pub struct StoreView {
    /// The index shown, if any.
    pub index: Option<Arc<glint_extensions::store::Index>>,
    /// Whether its rows offer Install and Update: fresh, or offline (they
    /// ask the store again); not past its expiry.
    pub can_install: bool,
    /// Asking the store.
    pub loading: bool,
    /// The line above the rows: offline, out of date, could not reach.
    pub line: Option<String>,
    /// Whether Try Again goes beside the line.
    pub retry: bool,
    /// Glint's own extensions installed now.
    pub listed: Arc<Vec<glint_extensions::glint::Listed>>,
    /// Installs under way.
    pub installing: BTreeMap<String, shop::Installing>,
    /// Updates waiting.
    pub waiting: BTreeMap<String, shop::Waiting>,
    /// Glint's extensions folder on this machine, when known.
    pub folder: Option<std::path::PathBuf>,
    /// The system drawn (a screenshot of Windows on a Mac).
    pub platform: Option<glint_platform::Platform>,
    /// Whether Node.js is there (`None`: not looked for yet).
    pub node: Option<bool>,
    /// Installs and ratings, if the store said any.
    pub stats: Option<Arc<BTreeMap<String, Stats>>>,
    /// Whether the store takes sign-ins to rate.
    pub sign_in: bool,
}

impl StoreView {
    /// The system its sizes and sentences are for.
    fn system(&self) -> glint_extensions::glint::System {
        let platform = self
            .platform
            .unwrap_or_else(glint_platform::Platform::native);
        let arch = glint_extensions::tools::Arch::native()
            .unwrap_or(glint_extensions::tools::Arch::X86_64);
        glint_extensions::glint::System::new(platform, arch)
    }

    /// Only a row that presents the new permission can grant it. Bind
    /// the choice to this row's archive before the store refreshes.
    pub(crate) fn update_action(&self, id: &str) -> StoreAction {
        use glint_extensions::glint::permissions::Said;
        if let Some(waiting) = self.waiting.get(id)
            && waiting
                .new
                .iter()
                .any(|s| matches!(s.said, Said::EditsFiles(_)))
            && let Some(index) = &self.index
            && let glint_extensions::store::Choice::Install { version, .. } =
                index.choose(id, &glint_base::extensions::host(), self.system())
            && version.version == waiting.to
        {
            return StoreAction::ReviewedUpdate {
                id: id.to_owned(),
                archive: version.archive.sha256.clone(),
            };
        }
        StoreAction::Update(id.to_owned())
    }

    /// The Glint extension that stands in for the Open VSX extension `id`:
    /// its id and name.
    fn standing_in_for(&self, id: &str) -> Option<(String, String)> {
        let id = id.to_ascii_lowercase();
        self.index
            .as_ref()?
            .extensions
            .iter()
            .find(|entry| entry.stands_in_for().contains(&id))
            .map(|entry| (entry.id.clone(), entry.name().to_string()))
    }
}

/// The Glint tab's view of the store in the app now.
pub fn store_view(cx: &gpui_kit::App) -> StoreView {
    let platform = glint_theme::platform(cx);
    let mut view = StoreView {
        listed: glint_base::extensions::glint_extensions(cx),
        folder: glint_base::extensions::glint_extensions_dir(cx),
        platform: Some(platform),
        node: dev_tools::node(cx),
        ..StoreView::default()
    };
    let Some(state) = shop::peek(cx) else {
        return view;
    };
    view.loading = state.loading;
    view.installing = state.installing.clone();
    view.waiting = state.waiting.clone();
    view.stats = state.stats.clone();
    view.sign_in = state.store.sign_in.is_some();
    if let Some(lookup) = &state.lookup {
        view.index = lookup.index.clone().map(Arc::new);
        // Offline, Install and Update ask the store again when pressed; an
        // index past its expiry offers neither.
        view.can_install = lookup.index.is_some()
            && matches!(
                lookup.state,
                glint_extensions::store::State::Fresh | glint_extensions::store::State::Offline(_)
            );
        view.retry = matches!(
            lookup.state,
            glint_extensions::store::State::Offline(_)
                | glint_extensions::store::State::Unreachable(_)
        );
    }
    view.line = shop::status_line(state.lookup.as_ref(), false);
    view
}

/// Where a Glint extension is turned off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisabledIn {
    /// The user's settings: every project.
    User,
    /// The open project's `.glint/settings.json`.
    Project,
}

/// A Glint extension as the Installed tab shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlintRow {
    /// Its id.
    pub id: String,
    /// Its name (its id for one that does not read).
    pub name: String,
    /// Its version.
    pub version: String,
    /// Who publishes it.
    pub publisher: String,
    /// What it gives: "1 language server: TypeScript · 2 color themes".
    pub gives: String,
    /// Linked from an author's folder.
    pub from_folder: bool,
    /// A tool Glint 0.5 or 0.6 installed.
    pub earlier: bool,
    /// Turned off, and where.
    pub disabled: Option<DisabledIn>,
    /// Why it does not read ("Needs Glint 0.7.0 or newer"), when it does not.
    pub broken: Option<String>,
    /// One line about it.
    pub description: String,
    /// What it may do: its permission sentences, worded when drawn.
    pub permissions: Vec<Sentence>,
    /// Where it lives, as the system writes it.
    pub folder: String,
    /// Its color themes.
    pub themes: usize,
    /// Its file icon themes.
    pub icon_themes: usize,
    /// Whether it gives snippets.
    pub snippets: bool,
    /// The categories of what it gives ([`categories_of`]).
    pub categories: Vec<String>,
    /// The MCP servers it gives: a connector.
    pub mcp_servers: Vec<glint_extensions::glint::manifest::McpServerContribution>,
}

impl GlintRow {
    /// The row's detail: "by glint · 1 language server: TypeScript · from
    /// folder · Disabled".
    pub fn detail(&self) -> String {
        if let Some(why) = &self.broken {
            return why.clone();
        }
        let mut parts = vec![format!("by {}", self.publisher), self.gives.clone()];
        if self.from_folder {
            parts.push("from folder".into());
        }
        if self.earlier {
            parts.push("installed by an earlier Glint".into());
        }
        match self.disabled {
            Some(DisabledIn::User) => parts.push("Disabled".into()),
            Some(DisabledIn::Project) => parts.push("Disabled in this project".into()),
            None => {}
        }
        parts.join(" · ")
    }

    /// What ↵ does: its themes in the theme picker, when it has some and is
    /// on.
    fn uses_themes(&self) -> bool {
        self.disabled.is_none() && self.broken.is_none() && self.themes + self.icon_themes > 0
    }
}

/// The categories of an extension of Glint's, from what it gives: its manifest names none.
fn categories_of(
    themes: bool,
    snippets: bool,
    servers: bool,
    formatters: bool,
    linters: bool,
    mcp: bool,
) -> Vec<String> {
    [
        (themes, "themes"),
        (snippets, "snippets"),
        (servers, "programming languages"),
        (formatters, "formatters"),
        (linters, "linters"),
        (mcp, crate::extensions_query::MCP_SERVERS),
    ]
    .into_iter()
    .filter(|(has, _)| *has)
    .map(|(_, name)| name.to_string())
    .collect()
}

fn manifest_categories(manifest: &glint_extensions::glint::Manifest) -> Vec<String> {
    use glint_extensions::tools::Tool;
    categories_of(
        !manifest.themes.is_empty() || !manifest.icon_themes.is_empty(),
        !manifest.snippets.is_empty(),
        !manifest.language_servers.is_empty() || !manifest.grammars.is_empty(),
        !manifest.formatters.is_empty() || !manifest.tools.is_empty(),
        manifest
            .tools
            .iter()
            .any(|tool| matches!(tool.tool, Tool::Biome | Tool::Ruff)),
        manifest.is_connector(),
    )
}

/// Glint's data folder as `platform` writes it, for an extension's place:
/// `~/Library/Application Support/Glint` on a Mac,
/// `%LOCALAPPDATA%\Glint` on Windows, `~/.local/share/glint` on Linux
/// (`glint_settings::paths::data_dir_on`).
pub fn system_extensions_folder(platform: glint_platform::Platform, id: &str) -> String {
    use glint_platform::Platform;
    let data = match platform {
        Platform::Mac => "~/Library/Application Support",
        Platform::Windows => "%LOCALAPPDATA%",
        Platform::Linux => "~/.local/share",
    };
    let base = glint_settings::paths::BaseDirs {
        home: Some("~".into()),
        config: None,
        data: Some(data.into()),
        cache: None,
    };
    let dir = glint_settings::paths::data_dir_on(platform, &base)
        .map(|dir| dir.to_string_lossy().into_owned())
        .unwrap_or_default();
    let separator = if platform.is_windows() { "\\" } else { "/" };
    // The path was joined with this machine's separator: written again with
    // the system's.
    let dir = dir.replace(['/', '\\'], separator);
    format!("{dir}{separator}extensions{separator}{id}")
}

/// The Installed tab's rows of `listed` (Glint's own extensions, in install
/// order), for `platform`: what `disabled` turns off, the permission
/// sentences for this system, the folder of each (a store extension's under
/// `dir` when Glint's data folder is known, as `platform` writes it when it
/// is not).
pub fn glint_rows_of(
    listed: &[glint_extensions::glint::Listed],
    disabled: &glint_base::extensions::Disabled,
    platform: glint_platform::Platform,
    dir: Option<&std::path::Path>,
) -> Vec<GlintRow> {
    glint_rows_in(listed, disabled, platform, dir, Locale::En)
}

fn glint_rows_in(
    listed: &[glint_extensions::glint::Listed],
    disabled: &glint_base::extensions::Disabled,
    platform: glint_platform::Platform,
    dir: Option<&std::path::Path>,
    locale: Locale,
) -> Vec<GlintRow> {
    use glint_extensions::glint::{Origin, System, permissions};
    let host = glint_base::extensions::host();
    let system = glint_extensions::tools::Arch::native()
        .map(|arch| System::new(platform, arch))
        .unwrap_or(System::new(platform, glint_extensions::tools::Arch::X86_64));
    listed
        .iter()
        .map(|listed| {
            let id = listed.record.id.clone();
            let off = if disabled.user.contains(&id) {
                Some(DisabledIn::User)
            } else if disabled.project.contains(&id) {
                Some(DisabledIn::Project)
            } else {
                None
            };
            let from_folder = matches!(listed.record.origin, Origin::Folder(_));
            let folder = match (&listed.record.origin, dir) {
                (Origin::Folder(folder), _) => glint_base::item::tilde_path(folder),
                (Origin::Store, Some(dir)) => glint_base::item::tilde_path(&dir.join(&id)),
                (Origin::Store, None) => system_extensions_folder(platform, &id),
            };
            match &listed.extension {
                Ok(installed) => {
                    let manifest = &installed.manifest;
                    GlintRow {
                        id,
                        name: manifest.name.clone(),
                        version: manifest.version.clone(),
                        publisher: manifest.publisher.clone(),
                        gives: shop::gives_in(manifest, locale),
                        from_folder,
                        earlier: listed.record.earlier,
                        disabled: off,
                        broken: None,
                        description: manifest.description.clone(),
                        permissions: permissions::sentences(manifest, system, &host, &|_| None),
                        folder,
                        themes: manifest.themes.len(),
                        icon_themes: manifest.icon_themes.len(),
                        snippets: !manifest.snippets.is_empty(),
                        categories: manifest_categories(manifest),
                        mcp_servers: manifest.mcp_servers.clone(),
                    }
                }
                Err(why) => GlintRow {
                    name: id.clone(),
                    id,
                    version: listed.record.version.clone(),
                    publisher: String::new(),
                    gives: String::new(),
                    from_folder,
                    earlier: listed.record.earlier,
                    disabled: off,
                    broken: Some(why.to_string()),
                    description: String::new(),
                    permissions: Vec::new(),
                    folder,
                    themes: 0,
                    icon_themes: 0,
                    snippets: false,
                    categories: Vec::new(),
                    mcp_servers: Vec::new(),
                },
            }
        })
        .collect()
}

/// The Installed tab's rows of Glint's own extensions in the app now, for
/// the window of the project at `root`.
pub fn glint_rows(root: Option<&std::path::Path>, cx: &gpui_kit::App) -> Vec<GlintRow> {
    let platform = glint_theme::platform(cx);
    // This machine's folder is written as it is; another system's (a
    // screenshot of Windows on a Mac) as that system writes it.
    let dir = (platform == glint_platform::Platform::native())
        .then(|| glint_base::extensions::glint_extensions_dir(cx))
        .flatten();
    glint_rows_in(
        &glint_base::extensions::glint_extensions(cx),
        &glint_base::extensions::disabled_for(root, cx),
        platform,
        dir.as_deref(),
        glint_ui::locale(cx),
    )
}

/// What confirming the picker does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExtensionsOutcome {
    /// Download this extension from Open VSX and install it.
    Install(Listing),
    /// Pick an `.vsix` file and install it.
    InstallVsix,
    /// Uninstall the Glint extension with this id.
    UninstallGlint(String),
    /// Turn the Glint extension off in every project, or on again (a row's
    /// gear and a page's button; ⌥↵ goes through `ToggleExtension`).
    SetDisabled {
        /// Its id.
        id: String,
        /// Off.
        disabled: bool,
    },
    /// Uninstall the extension Glint installed with this id.
    Uninstall {
        /// Its id (`publisher.name`).
        id: String,
        /// Its display name.
        name: String,
    },
    /// Show the color themes of this extension (by display name).
    ChooseTheme(String),
    /// Show the file icon themes of this extension (by display name).
    ChooseIconTheme(String),
    /// Show the snippets of the active editor's language.
    InsertSnippet,
    /// The same from an extension's page, which is in front of the editor: the
    /// editor active last comes back first.
    InsertSnippetInLastEditor,
    /// Open Node.js's install guide (a program that needs it).
    NodeGuide,
    /// Something of the Glint tab (the picker stays open).
    Store(StoreAction),
    /// Show the Glint tab on this extension (Open VSX's row of an
    /// extension it stands in for).
    ShowStore(String),
    /// MCP Servers with this server selected (an installed connector's, or a registry
    /// server's).
    ShowInMcpServers(String),
    /// Use a Token… for this server (an installed connector's).
    UseToken(String),
    /// The review of a registry server, before it is installed.
    InstallFromRegistry(Box<RegistryServer>),
    /// Remove the person's server of this name (an installed registry server's gear).
    RemoveMcpServer(String),
    /// A command of the store's sign-in and reviews, with the extension or the review it is about.
    Review {
        /// The command's id.
        command: &'static str,
        /// The extension's id; Report's: the review's.
        id: Option<String>,
    },
    /// Say why an extension gives Glint nothing.
    Unused {
        /// Its display name.
        name: String,
        /// Whether it carries code.
        has_code: bool,
        /// Where it is installed when Glint did not install it.
        source: Option<&'static str>,
    },
}

/// The MCP Registry group's first line, always.
pub const REGISTRY_LINE: &str =
    "From the MCP Registry. Glint does not review these servers. Install only what you trust.";
/// What the MCP Registry group says while it is asked.
pub const REGISTRY_SEARCHING: &str = "Searching the MCP Registry…";
/// What it says while the copy's first whole pass is not finished.
pub const REGISTRY_BUILDING: &str =
    "The MCP Registry's copy is still being built; some servers are missing.";
/// The row that asks for more of its answer when drawn.
pub const REGISTRY_MORE: &str = "Loading more…";
/// Where a registry server's page says it is from.
pub const REGISTRY_FROM: &str = "From the MCP Registry · not reviewed by Glint";

/// Searches Open VSX for [`Query::remote`]'s key: words, a category before
/// them, or nothing for the most downloaded themes. Replaceable in tests.
pub type Search = Arc<dyn Fn(&str) -> anyhow::Result<Vec<Listing>> + Send + Sync>;

/// Replaces the Open VSX search (a GPUI global: tests and screenshots, which
/// never ask the network).
pub struct SearchOverride(pub Search);

impl gpui_kit::Global for SearchOverride {}

/// The Open VSX search the app uses.
pub fn open_vsx_search() -> Search {
    Arc::new(|key: &str| {
        use glint_extensions::openvsx;
        match remote_parts(key) {
            (Some(category), words) => {
                openvsx::search_category(words, &registry_category(category), SEARCH_SIZE)
            }
            (None, words) if words.trim().is_empty() => openvsx::popular("Themes", SEARCH_SIZE),
            (None, words) => openvsx::search(words, SEARCH_SIZE),
        }
        .map_err(anyhow::Error::from)
    })
}

/// The Open VSX extensions being downloaded and installed, by id, in any window
/// (a GPUI global): their rows say so, and are not installed twice.
#[derive(Default)]
pub struct OpenVsxInstalls(pub BTreeSet<String>);

impl gpui_kit::Global for OpenVsxInstalls {}

/// Downloads an extension of Open VSX.
pub type Download = Arc<dyn Fn(&Listing) -> anyhow::Result<Vec<u8>> + Send + Sync>;

/// Replaces the Open VSX download and the folder it is installed into (a GPUI
/// global: tests, which never ask the network).
#[derive(Clone)]
pub struct DownloadOverride {
    /// What downloads.
    pub download: Download,
    /// Where it is installed.
    pub into: PathBuf,
}

impl gpui_kit::Global for DownloadOverride {}

/// What a row is, apart from its place: the selection follows it when what the
/// rows come from changes.
#[derive(Clone, Debug, PartialEq, Eq)]
enum RowKey {
    /// A Glint extension, installed or in the store.
    Extension(String),
    Installed(Source, String),
    Listing(String),
    InstallVsix,
    /// A server of the MCP Registry, by its name there.
    Registry(String),
}

/// A row by what it is: a button or a menu drawn for it acts on it wherever
/// the rows have moved to since.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowRef(RowKey);

impl RowKey {
    /// Whether `other` is the same extension: one installed from Open VSX
    /// moves from its group to Installed.
    fn same(&self, other: &RowKey) -> bool {
        match (self, other) {
            (RowKey::Listing(listing), RowKey::Installed(Source::Glint, id))
            | (RowKey::Installed(Source::Glint, id), RowKey::Listing(listing)) => listing == id,
            _ => self == other,
        }
    }
}

/// Which extension a row or a page is of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExtensionRef {
    /// A Glint extension, installed or in the store.
    Glint(String),
    /// One installed from Open VSX or a `.vsix`, or another editor's.
    Installed {
        /// Where it is installed.
        source: Source,
        /// `publisher.name`.
        id: String,
    },
    /// One of Open VSX that is not installed.
    OpenVsx(Listing),
    /// A server of the MCP Registry.
    Registry(Box<RegistryServer>),
}

/// Where a page's README and changelog are read from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DocumentsFrom {
    /// The extension's folder.
    Folder(PathBuf),
    /// Open VSX's files of this extension.
    OpenVsx {
        /// Its publisher there.
        namespace: String,
        /// Its name there.
        name: String,
    },
    /// Nowhere: Glint's store publishes none.
    Nowhere,
}

/// What a page's head says of its extension.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Head {
    /// Its id, "publisher.name".
    pub id: String,
    /// Its name.
    pub name: String,
    /// Who publishes it.
    pub publisher: String,
    /// Its version, when known.
    pub version: String,
    /// Where it is from: "From Cursor", "Open VSX".
    pub from: String,
    /// How many downloaded it, for an Open VSX one.
    pub downloads: Option<String>,
    /// What it is.
    pub description: String,
    /// What Glint takes of an extension of another editor's kind.
    pub uses: Option<String>,
    /// Where its README and changelog are.
    pub documents: DocumentsFrom,
}

/// Why a page's extension is not listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unlisted {
    /// Still being read.
    Loading,
    /// The store did not answer, and nothing is kept: its line says why.
    Unreachable,
    /// The store lists no such extension.
    Unknown,
    /// Not there any more.
    Gone,
}

/// The groups of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    /// What is installed.
    Installed,
    /// Glint's store, without what is installed.
    Store,
    /// Open VSX, without what is installed.
    OpenVsx,
    /// The MCP Registry's servers.
    Registry,
}

impl Group {
    /// Its name in the saved layout.
    pub fn key(self) -> &'static str {
        match self {
            Group::Installed => "installed",
            Group::Store => "store",
            Group::OpenVsx => "openVsx",
            Group::Registry => "mcpRegistry",
        }
    }

    /// The group saved as `key`.
    pub fn from_key(key: &str) -> Option<Self> {
        [
            Group::Installed,
            Group::Store,
            Group::OpenVsx,
            Group::Registry,
        ]
        .into_iter()
        .find(|group| group.key() == key)
    }
}

/// An installed extension, as the list shows it.
#[derive(Clone, Debug)]
struct Installed {
    id: String,
    name: String,
    publisher: String,
    description: String,
    version: String,
    source: Source,
    themes: usize,
    icon_themes: usize,
    snippets: bool,
    has_code: bool,
    /// The `categories` of its `package.json`, in lower case.
    categories: Vec<String>,
    /// Its folder.
    dir: PathBuf,
}

impl Installed {
    fn new(extension: &Extension) -> Self {
        let m = &extension.manifest;
        Self {
            id: m.id.clone(),
            name: m.display_name.clone(),
            publisher: m.publisher.clone(),
            description: m.description.clone(),
            version: m.version.clone(),
            source: extension.source,
            themes: m.themes.len(),
            icon_themes: m.icon_themes.len(),
            snippets: !m.snippets.is_empty(),
            has_code: m.has_code,
            categories: m.categories.iter().map(|c| c.to_lowercase()).collect(),
            dir: extension.dir.clone(),
        }
    }

    /// What Glint takes from it: "2 color themes · 1 file icon theme".
    fn uses(&self) -> String {
        let count = |n: usize, one: &str| match n {
            0 => None,
            1 => Some(format!("1 {one}")),
            n => Some(format!("{n} {one}s")),
        };
        let parts: Vec<String> = [
            count(self.themes, "color theme"),
            count(self.icon_themes, "file icon theme"),
            self.snippets.then(|| "snippets".to_string()),
        ]
        .into_iter()
        .flatten()
        .collect();
        if !parts.is_empty() {
            parts.join(" · ")
        } else if self.has_code {
            "runs code: not in Glint yet".into()
        } else {
            "nothing Glint uses yet".into()
        }
    }
}

/// What Open VSX said.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Searched {
    /// Asking (for this query).
    Searching,
    /// The answer to this query.
    Done,
    /// It failed.
    Failed(String),
}

#[derive(Clone, Debug)]
enum Row {
    /// A group's heading; a click collapses the group.
    Heading {
        group: Group,
        title: SharedString,
        count: Option<usize>,
    },
    /// What a group says in its place: loading, nothing matches, a footnote.
    Note(SharedString),
    /// The store's line (offline, out of date, not reached), with Try Again.
    StoreLine,
    /// A program of the store's needs Node.js: Check Again.
    CheckNode,
    /// A Glint extension that is installed.
    Glint {
        ix: usize,
        ranges: Vec<Range<usize>>,
    },
    /// An extension installed by Glint from Open VSX or a `.vsix`, or another
    /// editor's.
    Installed {
        ix: usize,
        ranges: Vec<Range<usize>>,
        /// Set where the row is Open VSX's answer, marked as installed: the
        /// listing it shows.
        listing: Option<usize>,
    },
    InstallVsix,
    /// A row of Glint's store that is not installed.
    Store {
        ix: usize,
    },
    /// A row of Open VSX.
    Listing {
        ix: usize,
    },
    /// A server of the MCP Registry.
    Registry {
        ix: usize,
    },
    /// The MCP Registry could not be reached: why, with Try Again.
    RegistryFailed(SharedString),
    /// More of the MCP Registry's answer: drawing it asks for the next page.
    RegistryMore,
}

/// Opens an extension's page in a window, as a preview or to stay.
pub type OpenPage = std::rc::Rc<dyn Fn(ExtensionRef, bool, &mut Window, &mut App)>;
/// Does in a window what a row's button or key asks.
pub type Act = std::rc::Rc<dyn Fn(ExtensionsOutcome, &mut Window, &mut App)>;

/// The window an Extensions view or page belongs to: what it asks of that window (a project
/// window's or the Agents window's, through
/// `glint_app::workspace::extensions_window::ExtensionsWindow`).
#[derive(Clone)]
pub struct ExtensionsHost {
    /// The view was opened: the store is asked for its list and Node.js looked for.
    pub opened: std::rc::Rc<dyn Fn(&mut App)>,
    /// Opens an extension's page, as a preview or to stay.
    pub open_page: OpenPage,
    /// Does what a row's button or key asks.
    pub act: Act,
}

/// What the Extensions view and window show: the groups, their rows, what is
/// selected and what each key does on it. The views draw it.
pub struct ExtensionsPicker {
    host: Option<ExtensionsHost>,
    glint: Vec<GlintRow>,
    installed: Vec<Installed>,
    installed_ids: HashSet<String>,
    listings: Vec<Listing>,
    /// What Open VSX was asked for [`Self::listings`] ([`Query::remote`]).
    listed_key: Option<String>,
    search: Search,
    searched: Searched,
    /// What the search field holds.
    text: String,
    query: Query,
    collapsed: BTreeSet<Group>,
    rows: Vec<Row>,
    selected: usize,
    store: StoreView,
    /// Every extension of the store's list, with its state.
    store_all: Vec<StoreRow>,
    /// The ones the words match.
    store_rows: Vec<StoreRow>,
    /// The store's extension asked for (a notification's Review button): it
    /// stays selected through the list's rebuilds until the person moves.
    store_select: Option<String>,
    /// The Open VSX extensions being installed ([`OpenVsxInstalls`]).
    installing: BTreeSet<String>,
    /// Glint's own extensions are not read yet (a window built at start): the
    /// first row is not yet the one that will be first.
    awaiting_glint: bool,
    /// The person has moved the selection.
    picked: bool,
    /// The MCP Registry: the settings, what was asked and what it answered.
    registry: RegistryState,
}

/// What the MCP Registry's group shows.
struct RegistryState {
    settings: RegistrySettings,
    search: RegistrySearch,
    /// The words its servers answer ([`Query::registry_words`]).
    key: Option<String>,
    servers: Vec<RegistryServer>,
    /// The cursor of the next page.
    next: Option<String>,
    /// Asking for the next page.
    more: bool,
    /// Why the next page could not be had: it is not asked again until Try Again.
    more_failed: Option<String>,
    /// False while the copy's first whole pass is not finished.
    complete: bool,
    searched: Searched,
}

impl Default for RegistryState {
    fn default() -> Self {
        RegistryState {
            settings: RegistrySettings::default(),
            search: std::sync::Arc::new(|_: &str, _: &str, _: Option<&str>| {
                Err(anyhow::anyhow!("Glint asks no MCP Registry here"))
            }),
            key: None,
            servers: Vec::new(),
            next: None,
            more: false,
            more_failed: None,
            complete: true,
            searched: Searched::Searching,
        }
    }
}

/// A question for the MCP Registry, to run off the UI thread ([`ask_registry`]).
#[derive(Clone)]
pub struct RegistryAsk {
    /// The copy's address.
    pub url: String,
    /// The words.
    pub words: String,
    /// The page's cursor; `None` for the first.
    pub cursor: Option<String>,
    /// What asks.
    pub search: RegistrySearch,
}

impl ExtensionsPicker {
    /// The content for the window `host`, listing `extensions` as installed, with an
    /// empty field; `search` asks Open VSX.
    pub fn new(host: Option<ExtensionsHost>, extensions: &[Extension], search: Search) -> Self {
        let (installed, installed_ids) = installed_of(extensions);
        let mut content = Self {
            host,
            glint: Vec::new(),
            installed,
            installed_ids,
            listings: Vec::new(),
            listed_key: Query::default().remote(),
            search,
            searched: Searched::Searching,
            text: String::new(),
            query: Query::default(),
            collapsed: BTreeSet::new(),
            rows: Vec::new(),
            selected: 0,
            store: StoreView::default(),
            store_all: Vec::new(),
            store_rows: Vec::new(),
            store_select: None,
            installing: BTreeSet::new(),
            awaiting_glint: false,
            picked: false,
            registry: RegistryState::default(),
        };
        content.rebuild();
        content
    }

    /// What the search field holds.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// What it asks.
    pub fn query(&self) -> &Query {
        &self.query
    }

    /// Takes what the field holds: the rows follow, the first one selected. A
    /// new question for Open VSX starts from nothing kept ([`Self::narrow`]
    /// brings what is).
    pub fn set_text(&mut self, text: &str) {
        if text == self.text {
            return;
        }
        self.text = text.to_string();
        self.query = Query::parse(text);
        let key = self.query.remote();
        if key.is_some() && key != self.listed_key {
            self.listed_key = key;
            self.listings.clear();
            self.searched = Searched::Searching;
        }
        let words = self.query.registry_words();
        if words.is_some() && words != self.registry.key {
            self.registry.key = words;
            self.registry.servers.clear();
            self.registry.next = None;
            self.registry.more = false;
            self.registry.more_failed = None;
            self.registry.complete = true;
            self.registry.searched = Searched::Searching;
        }
        self.store_select = None;
        self.rebuild();
    }

    /// The collapsed groups.
    pub fn collapsed(&self) -> &BTreeSet<Group> {
        &self.collapsed
    }

    /// Collapses exactly `groups` (a saved layout).
    pub fn set_collapsed(&mut self, groups: BTreeSet<Group>) {
        self.collapsed = groups;
        let selected = self.key_of(self.selected);
        self.rebuild_keeping(selected);
    }

    /// Collapses `group`, or shows it again.
    pub fn toggle_group(&mut self, group: Group) {
        let mut groups = self.collapsed.clone();
        if !groups.remove(&group) {
            groups.insert(group);
        }
        self.set_collapsed(groups);
    }

    /// The group whose heading is row `ix`.
    pub fn heading_group(&self, ix: usize) -> Option<Group> {
        match self.rows.get(ix)? {
            Row::Heading { group, .. } => Some(*group),
            _ => None,
        }
    }

    /// The rows drawn.
    pub fn match_count(&self) -> usize {
        self.rows.len()
    }

    /// The selected row's place.
    pub fn selected_index(&self) -> usize {
        self.selected
    }

    /// Whether the selection can rest on row `ix`: an extension or an action,
    /// not a heading or a note.
    pub fn is_selectable(&self, ix: usize) -> bool {
        self.key_of(ix).is_some()
    }

    /// Whether any row can be selected.
    pub fn has_selection(&self) -> bool {
        self.is_selectable(self.selected)
    }

    /// Whether Glint's own extensions are still being read.
    pub fn set_awaiting_glint(&mut self, pending: bool) {
        self.awaiting_glint = pending;
    }

    /// Whether Open VSX's extension `id` is being installed.
    pub fn is_installing(&self, id: &str) -> bool {
        self.installing.contains(id)
    }

    /// Takes the Open VSX extensions being installed: their rows say so.
    pub fn set_installing(&mut self, ids: BTreeSet<String>) {
        self.installing = ids;
    }

    /// What the row at `ix` is.
    fn key_of(&self, ix: usize) -> Option<RowKey> {
        Some(match self.rows.get(ix)? {
            Row::Heading { .. }
            | Row::Note(_)
            | Row::StoreLine
            | Row::CheckNode
            | Row::RegistryFailed(_)
            | Row::RegistryMore => return None,
            Row::Registry { ix } => RowKey::Registry(self.registry.servers[*ix].name.clone()),
            Row::Glint { ix, .. } => RowKey::Extension(self.glint[*ix].id.clone()),
            Row::Installed { ix, .. } => {
                let extension = &self.installed[*ix];
                RowKey::Installed(extension.source, extension.id.clone())
            }
            Row::Listing { ix } => RowKey::Listing(self.listings[*ix].id()),
            Row::Store { ix } => RowKey::Extension(self.store_rows.get(*ix)?.id.clone()),
            Row::InstallVsix => RowKey::InstallVsix,
        })
    }

    /// Rebuilds the rows after what they come from changed (a setting, an
    /// install, an answer, another window): the selection stays on its row, so
    /// ↵ and ⌘↵ act on what was looked at, or in its place when that row is
    /// gone. `selected` is what was selected, read before the change.
    fn rebuild_keeping(&mut self, selected: Option<RowKey>) {
        let place = self.selected;
        self.rebuild();
        // A row asked for (a Review button) is what `rebuild` selected, when it lists it.
        if self
            .store_select
            .as_ref()
            .is_some_and(|id| self.selected_store().is_some_and(|row| row.id == *id))
        {
            return;
        }
        let Some(key) = selected else {
            return;
        };
        let found =
            (0..self.rows.len()).find(|&ix| self.key_of(ix).is_some_and(|other| other.same(&key)));
        let selectable = |ix: &usize| self.key_of(*ix).is_some();
        let place = place.min(self.rows.len().saturating_sub(1));
        self.selected = found
            .or_else(|| (place..self.rows.len()).find(selectable))
            .or_else(|| (0..place).rev().find(selectable))
            .unwrap_or(0);
    }

    /// The picker with the Glint tab's view of the store.
    pub fn with_store(mut self, store: StoreView) -> Self {
        self.store = store;
        self.rebuild();
        self
    }

    /// What the store shows changed (a look at it, an install's progress): the
    /// rows follow, and the selection stays on its extension.
    pub fn set_store(&mut self, store: StoreView) {
        let row = self.key_of(self.selected);
        let selected = self.selected_store().map(|row| row.id.clone());
        // Only a row asked for, or one the person is on, is held to.
        let held = self.picked || self.store_select.is_some();
        self.store = store;
        self.rebuild_keeping(row);
        if let Some(id) = selected
            && held
            && self.selected_store().is_some_and(|row| row.id == id)
        {
            self.store_select = Some(id);
        }
    }

    /// Whether the installed Glint extension `id` has an update waiting, or
    /// one on its way.
    fn waits(&self, id: &str) -> bool {
        self.store.waiting.contains_key(id) || self.store.installing.contains_key(id)
    }

    /// How many `@updates` lists: the tool's count.
    pub fn updates_count(&self) -> usize {
        self.glint.iter().filter(|row| self.waits(&row.id)).count()
    }

    /// Whether the store's list is here and has no `id`.
    pub fn store_misses(&self, id: &str) -> bool {
        self.store
            .index
            .as_ref()
            .is_some_and(|index| !index.extensions.iter().any(|entry| entry.id == id))
    }

    /// Selects the row of the Glint extension `id`, installed or not, when it
    /// is listed, and keeps it selected through the list's rebuilds until the
    /// person moves.
    pub fn select_store(&mut self, id: &str) {
        // A row asked for is shown: its group opens.
        let group = if self.glint.iter().any(|row| row.id == id) {
            Group::Installed
        } else {
            Group::Store
        };
        if self.collapsed.remove(&group) {
            self.rebuild();
        }
        self.store_select = Some(id.to_string());
        if let Some(ix) = self.extension_row(id) {
            self.selected = ix;
        }
    }

    /// The row of the Glint extension `id`.
    fn extension_row(&self, id: &str) -> Option<usize> {
        let key = RowKey::Extension(id.to_string());
        (0..self.rows.len()).find(|&ix| self.key_of(ix).as_ref() == Some(&key))
    }

    /// The store's state of the installed Glint extension `id`.
    fn store_state(&self, id: &str) -> Option<&StoreRow> {
        self.store_all.iter().find(|row| row.id == id)
    }

    /// The store's row of the extension at row `ix`, installed or not.
    fn store_at(&self, ix: usize) -> Option<&StoreRow> {
        match self.rows.get(ix)? {
            Row::Store { ix } => self.store_rows.get(*ix),
            Row::Glint { ix, .. } => self.store_state(&self.glint[*ix].id),
            _ => None,
        }
    }

    /// The store's row of the selected extension.
    pub fn selected_store(&self) -> Option<&StoreRow> {
        self.store_at(self.selected)
    }

    /// Whether the store has reviews of the Glint extension `id` to show, or takes them: it lists
    /// it, and it counts or signs people in.
    pub fn has_reviews(&self, id: &str) -> bool {
        (self.store.stats.is_some() || self.store.sign_in)
            && self
                .store
                .index
                .as_ref()
                .is_some_and(|index| index.entry(id).is_some())
    }

    /// Whether the store takes sign-ins to rate.
    pub fn takes_sign_ins(&self) -> bool {
        self.store.sign_in
    }

    /// The installs and the rating of the Glint extension `id`, as the store counts them.
    pub fn stats_of(&self, id: &str) -> Option<Stats> {
        self.store.stats.as_ref()?.get(id).copied()
    }

    /// The store's rows the words match (tests).
    pub fn store_rows(&self) -> &[StoreRow] {
        &self.store_rows
    }

    /// The detail of the selected Glint tab row: what it says under the
    /// list (tests read it; the preview draws it).
    pub fn store_detail(&self) -> Option<shop::StoreDetail> {
        self.store_detail_in(Locale::En)
    }

    fn store_detail_in(&self, locale: Locale) -> Option<shop::StoreDetail> {
        let row = self.selected_store()?;
        let index = self.store.index.as_ref()?;
        // Only an update that waits marks its new sentences, against what
        // the person accepted (a withdrawn version's, after Review).
        let accepted = self
            .store
            .waiting
            .get(&row.id)
            .map(|waiting| waiting.accepted.clone());
        let platform = self
            .store
            .platform
            .unwrap_or_else(glint_platform::Platform::native);
        let folder = match &self.store.folder {
            Some(folder) if platform == glint_platform::Platform::native() => {
                glint_base::item::tilde_path(&folder.join(&row.id))
            }
            _ => system_extensions_folder(platform, &row.id),
        };
        shop::store_detail_in(
            index,
            &row.id,
            accepted.as_deref(),
            &glint_base::extensions::host(),
            self.store.system(),
            folder,
            locale,
        )
    }

    /// The picker with Glint's own extensions as `rows`.
    pub fn with_glint(mut self, rows: Vec<GlintRow>) -> Self {
        self.set_glint(rows);
        self
    }

    /// Glint's own extensions changed (installed, uninstalled, disabled):
    /// the rows follow, the selection stays on its extension.
    pub fn set_glint(&mut self, rows: Vec<GlintRow>) {
        let selected = self.key_of(self.selected);
        // The rows of a start, read late, put the first one first: nothing was
        // selected before them.
        let untouched = self.awaiting_glint && !self.picked;
        self.glint = rows;
        if untouched {
            self.rebuild();
        } else {
            self.rebuild_keeping(selected);
        }
    }

    /// The selected Glint extension: its id, and whether it is turned off.
    pub fn selected_glint(&self) -> Option<(String, bool)> {
        self.glint_at(self.selected)
    }

    /// The Glint extension at row `ix`.
    fn glint_at(&self, ix: usize) -> Option<(String, bool)> {
        match self.rows.get(ix)? {
            Row::Glint { ix, .. } => {
                let row = &self.glint[*ix];
                Some((row.id.clone(), row.disabled.is_some()))
            }
            _ => None,
        }
    }

    /// The lines under the list for the selected Glint extension: its
    /// description, what it may do (in `locale`), where it lives, and whether
    /// a setting turns it off (tests read them; the detail draws them).
    pub fn glint_detail(&self, locale: Locale) -> Vec<String> {
        let Some(Row::Glint { ix, .. }) = self.rows.get(self.selected) else {
            return Vec::new();
        };
        let row = &self.glint[*ix];
        let mut lines = Vec::new();
        if let Some(why) = &row.broken {
            lines.push(format!("{} {} does not load: {why}", row.name, row.version));
        } else {
            lines.push(row.description.clone());
            // A connector's tools come before what it may do, and how it signs in after.
            for server in &row.mcp_servers {
                lines.extend(crate::connector_words::tools_line(server, locale));
            }
            lines.extend(row.permissions.iter().map(|sentence| sentence.text(locale)));
            for server in &row.mcp_servers {
                lines.extend(crate::connector_words::signing_in_line(
                    server, &row.name, locale,
                ));
            }
        }
        lines.push(if row.from_folder {
            format!("Linked from {}", row.folder)
        } else {
            format!("Installed in {}", row.folder)
        });
        match row.disabled {
            Some(DisabledIn::User) => lines.push("Disabled in your settings".into()),
            Some(DisabledIn::Project) => lines.push(
                "Disabled in this project's settings (.glint/settings.json), shared if it is \
                 committed"
                    .into(),
            ),
            None => {}
        }
        lines
    }

    fn render_glint_detail(
        &self,
        scroll: Option<&ScrollHandle>,
        cx: &gpui_kit::App,
    ) -> Option<AnyElement> {
        let Some(Row::Glint { ix, .. }) = self.rows.get(self.selected) else {
            return None;
        };
        let row = &self.glint[*ix];
        let t = glint_theme::theme(cx);
        let (small, muted, secondary, warning) = (
            t.font.ui_size_sm,
            t.text.muted,
            t.text.secondary,
            t.status.warning,
        );
        let mut lines = self.glint_detail(glint_ui::locale(cx)).into_iter();
        let first = lines.next().unwrap_or_default();
        let head = if row.broken.is_some() {
            div().text_color(warning).child(first)
        } else {
            div()
                .flex()
                .flex_col()
                .child(div().text_color(secondary).child(format!(
                    "{} {} · by {}",
                    row.name, row.version, row.publisher
                )))
                .child(div().child(first))
        };
        let lines = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .px(px(12.))
            .py(px(4.))
            .child(head)
            .children({
                let rest: Vec<String> = lines.collect();
                let last = rest.len().saturating_sub(1);
                rest.into_iter().enumerate().map(move |(ix, line)| {
                    let line = div().child(line);
                    // Tests scroll to the last line.
                    if ix == last {
                        line.debug_selector(|| "glint-detail-last".into())
                    } else {
                        line
                    }
                })
            });
        // Grows and scrolls as the Glint tab's detail does.
        Some(
            div()
                .id("glint-detail")
                .flex_shrink(1.)
                .min_h_0()
                .overflow_y_scroll()
                .when_some(scroll, |this, scroll| this.track_scroll(scroll))
                .text_size(small)
                .text_color(muted)
                .child(lines)
                .into_any_element(),
        )
    }

    /// What the right of an Open VSX row says: that a Glint extension does
    /// its work, "installed", or how many downloaded it.
    fn listing_note(&self, listing: &Listing, locale: Locale) -> String {
        if let Some((_, name)) = self.store.standing_in_for(&listing.id()) {
            format!("Glint's {name} extension does this")
        } else if self.installing.contains(&listing.id()) {
            tr!(locale, "Installing…").into()
        } else if self.installed_ids.contains(&listing.id()) {
            "installed".into()
        } else {
            format!("↓ {}", downloads(listing.downloads))
        }
    }

    /// The labels of the rows as drawn (tests): a heading after `# `, what a
    /// group says after `~ `.
    pub fn row_labels(&self) -> Vec<String> {
        self.rows
            .iter()
            .map(|row| match row {
                Row::Heading { title, .. } => format!("# {title}"),
                Row::Note(text) => format!("~ {text}"),
                Row::StoreLine => format!("~ {}", self.store.line.clone().unwrap_or_default()),
                Row::CheckNode => "~ Check Again".into(),
                Row::Glint { ix, .. } => self.glint[*ix].name.clone(),
                Row::Installed { ix, listing, .. } => match listing {
                    Some(listing) => self.listings[*listing].display_name.clone(),
                    None => self.installed[*ix].name.clone(),
                },
                Row::Listing { ix } => self.listings[*ix].display_name.clone(),
                Row::Registry { ix } => self.registry.servers[*ix].display_name().to_owned(),
                Row::RegistryFailed(text) => format!("~ {text}"),
                Row::RegistryMore => format!("~ {REGISTRY_MORE}"),
                Row::InstallVsix => "Install from VSIX…".into(),
                Row::Store { ix } => self.store_rows[*ix].name.clone(),
            })
            .collect()
    }

    /// The filter under which `extension`'s row is listed, for its page.
    pub fn page_text(extension: &ExtensionRef) -> &'static str {
        match extension {
            ExtensionRef::Glint(_) => "",
            ExtensionRef::Installed { .. } => "@installed ",
            ExtensionRef::OpenVsx(_) => "@openvsx ",
            ExtensionRef::Registry(_) => "@registry ",
        }
    }

    /// Selects `extension`'s row; false when it is listed nowhere.
    pub fn select_ref(&mut self, extension: &ExtensionRef) -> bool {
        let keys = match extension {
            ExtensionRef::Glint(id) => vec![RowKey::Extension(id.clone())],
            ExtensionRef::Installed { source, id } => {
                vec![RowKey::Installed(*source, id.clone())]
            }
            ExtensionRef::OpenVsx(listing) => vec![RowKey::Listing(listing.id())],
            ExtensionRef::Registry(server) => vec![RowKey::Registry(server.name.clone())],
        };
        let found = (0..self.rows.len()).find(|&ix| {
            self.key_of(ix)
                .is_some_and(|key| keys.iter().any(|wanted| wanted.same(&key)))
        });
        if let Some(ix) = found {
            self.selected = ix;
        }
        found.is_some()
    }

    /// Why `extension`'s row is not listed, when it is not: what the store or
    /// a scan still has to say.
    pub fn unlisted(&self, extension: &ExtensionRef) -> Unlisted {
        let glint = match extension {
            ExtensionRef::Glint(id) => id,
            // The others are read before a page is drawn.
            ExtensionRef::Installed { .. }
            | ExtensionRef::OpenVsx(_)
            | ExtensionRef::Registry(_) => return Unlisted::Gone,
        };
        if self.awaiting_glint || self.store.loading {
            Unlisted::Loading
        } else if self
            .store
            .index
            .as_ref()
            .is_some_and(|_| self.store_misses(glint))
        {
            Unlisted::Unknown
        } else if self.store.line.is_some() {
            Unlisted::Unreachable
        } else {
            Unlisted::Loading
        }
    }

    /// What the page of the selected row says at its head.
    pub fn head(&self) -> Option<Head> {
        let one_line = |text: &str| text.lines().next().unwrap_or_default().to_string();
        Some(match self.rows.get(self.selected)? {
            Row::Glint { ix, .. } => {
                let row = &self.glint[*ix];
                let folder = self
                    .store
                    .listed
                    .iter()
                    .find(|listed| listed.record.id == row.id)
                    .and_then(|listed| listed.extension.as_ref().ok())
                    .map(|installed| installed.dir.clone());
                Head {
                    id: row.id.clone(),
                    name: row.name.clone(),
                    publisher: row.publisher.clone(),
                    version: row.version.clone(),
                    from: if row.from_folder {
                        "from folder".into()
                    } else {
                        "Installed from Glint's store".into()
                    },
                    downloads: None,
                    description: row.description.clone(),
                    uses: Some(row.gives.clone()).filter(|gives| !gives.is_empty()),
                    documents: folder.map_or(DocumentsFrom::Nowhere, DocumentsFrom::Folder),
                }
            }
            Row::Store { ix } => {
                let row = self.store_rows.get(*ix)?;
                Head {
                    id: row.id.clone(),
                    name: row.name.clone(),
                    publisher: row.by.trim_start_matches("by ").to_string(),
                    version: String::new(),
                    from: "Glint Store".into(),
                    downloads: None,
                    description: row.description.clone(),
                    uses: None,
                    documents: DocumentsFrom::Nowhere,
                }
            }
            Row::Installed { ix, .. } => {
                let extension = &self.installed[*ix];
                Head {
                    id: extension.id.clone(),
                    name: extension.name.clone(),
                    publisher: extension.publisher.clone(),
                    version: extension.version.clone(),
                    from: heading(extension.source),
                    downloads: None,
                    description: one_line(&extension.description),
                    uses: Some(extension.uses()),
                    documents: DocumentsFrom::Folder(extension.dir.clone()),
                }
            }
            Row::Listing { ix } => {
                let listing = &self.listings[*ix];
                Head {
                    id: listing.id(),
                    name: listing.display_name.clone(),
                    publisher: listing.namespace.clone(),
                    version: listing.version.clone(),
                    from: "Open VSX".into(),
                    downloads: Some(downloads(listing.downloads)),
                    description: one_line(&listing.description),
                    uses: self
                        .store
                        .standing_in_for(&listing.id())
                        .map(|(_, name)| format!("Glint's {name} extension does this")),
                    documents: DocumentsFrom::OpenVsx {
                        namespace: listing.namespace.clone(),
                        name: listing.name.clone(),
                    },
                }
            }
            Row::Registry { ix } => {
                let server = &self.registry.servers[*ix];
                Head {
                    id: server.name.clone(),
                    name: server.display_name().to_owned(),
                    publisher: server.name.clone(),
                    version: server.version.clone(),
                    from: REGISTRY_FROM.into(),
                    downloads: None,
                    description: one_line(&server.description),
                    uses: None,
                    documents: DocumentsFrom::Nowhere,
                }
            }
            _ => return None,
        })
    }

    /// What the row at `ix` is, for [`Self::select_row`].
    pub fn row_ref(&self, ix: usize) -> Option<RowRef> {
        self.key_of(ix).map(RowRef)
    }

    /// Selects `row`; false when it is not listed any more.
    pub fn select_row(&mut self, row: &RowRef) -> bool {
        let found =
            (0..self.rows.len()).find(|&ix| self.key_of(ix).is_some_and(|key| key.same(&row.0)));
        if let Some(ix) = found {
            self.select(ix);
        }
        found.is_some()
    }

    /// What `action` of the selected row does; `None` when the row has no such
    /// action now.
    pub fn outcome_for(&self, action: ActionKind) -> Option<ExtensionsOutcome> {
        let offered = self
            .detail_actions()
            .into_iter()
            .any(|offered| offered.kind == action);
        if !offered {
            return None;
        }
        let name = || self.head().map(|head| head.name);
        match action {
            ActionKind::Uninstall => self.outcome(true),
            ActionKind::Disable | ActionKind::Enable => {
                self.selected_glint()
                    .map(|(id, disabled)| ExtensionsOutcome::SetDisabled {
                        id,
                        disabled: !disabled,
                    })
            }
            ActionKind::ChooseTheme => name().map(ExtensionsOutcome::ChooseTheme),
            ActionKind::ChooseIcons => name().map(ExtensionsOutcome::ChooseIconTheme),
            ActionKind::InsertSnippet => Some(ExtensionsOutcome::InsertSnippet),
            ActionKind::ShowInMcpServers => self
                .selected_connector_server()
                .or_else(|| self.registry_installed_at(self.selected))
                .map(ExtensionsOutcome::ShowInMcpServers),
            ActionKind::UseToken => self
                .selected_connector_server()
                .map(ExtensionsOutcome::UseToken),
            ActionKind::Remove => self
                .registry_installed_at(self.selected)
                .map(ExtensionsOutcome::RemoveMcpServer),
            ActionKind::Install
            | ActionKind::ShowGlintExtension
            | ActionKind::Stop
            | ActionKind::Update
            | ActionKind::InstallVsix
            | ActionKind::InstallGuide => self.outcome(false),
        }
    }

    /// Which themes, icon themes and snippets row `ix`, installed and on,
    /// gives.
    fn gives_at(&self, ix: usize) -> (bool, bool, bool) {
        match self.rows.get(ix) {
            Some(Row::Glint { ix, .. }) => {
                let row = &self.glint[*ix];
                if row.disabled.is_some() || row.broken.is_some() {
                    return (false, false, false);
                }
                (row.themes > 0, row.icon_themes > 0, row.snippets)
            }
            Some(Row::Installed { ix, .. }) => {
                let extension = &self.installed[*ix];
                (
                    extension.themes > 0,
                    extension.icon_themes > 0,
                    extension.snippets,
                )
            }
            _ => (false, false, false),
        }
    }

    /// The extension the selected row is of.
    pub fn selected_ref(&self) -> Option<ExtensionRef> {
        Some(match self.rows.get(self.selected)? {
            Row::Glint { ix, .. } => ExtensionRef::Glint(self.glint[*ix].id.clone()),
            Row::Store { ix } => ExtensionRef::Glint(self.store_rows.get(*ix)?.id.clone()),
            Row::Installed { ix, .. } => ExtensionRef::Installed {
                source: self.installed[*ix].source,
                id: self.installed[*ix].id.clone(),
            },
            Row::Listing { ix } => ExtensionRef::OpenVsx(self.listings[*ix].clone()),
            Row::Registry { ix } => {
                ExtensionRef::Registry(Box::new(self.registry.servers[*ix].clone()))
            }
            _ => return None,
        })
    }

    /// What the right of the row at `ix` says (tests): an extension's state,
    /// an Open VSX listing's note.
    pub fn row_note(&self, ix: usize) -> Option<String> {
        let state = |row: &StoreRow| match row.state.action() {
            Some(action) => format!("{} · {action}", row.state.note()),
            None => row.state.note(),
        };
        match self.rows.get(ix)? {
            Row::Glint { ix: glint, .. } => {
                let row = &self.glint[*glint];
                // What the store has to do with it is said first.
                Some(match self.store_at(ix) {
                    Some(store) if store.state.action().is_some() => state(store),
                    _ => format!("{} · {}", row.detail(), row.version),
                })
            }
            Row::Listing { ix } => Some(self.listing_note(&self.listings[*ix], Locale::En)),
            Row::Registry { ix } => {
                let server = &self.registry.servers[*ix];
                let how = format!("{} · {}", server.name, server.how_it_runs());
                Some(match self.registry_state_note(server, Locale::En) {
                    Some(state) => format!("{how} · {state}"),
                    None => how,
                })
            }
            Row::Installed {
                listing: Some(_), ..
            } => Some("installed".into()),
            Row::Store { ix } => Some(state(&self.store_rows[*ix])),
            _ => None,
        }
    }

    /// What the right of the selected row says (tests).
    pub fn selected_note(&self) -> Option<String> {
        self.row_note(self.selected)
    }

    /// The selected row's label (tests).
    pub fn selected_label(&self) -> Option<String> {
        self.row_labels().get(self.selected).cloned()
    }

    /// Row `ix` was selected by the person or the keys.
    pub fn select(&mut self, ix: usize) {
        self.picked = true;
        if ix != self.selected {
            self.store_select = None;
        }
        self.selected = ix;
    }

    /// The view or the window was opened, or brought back by its key or a
    /// command: the store is asked for its list (at most once an hour) and
    /// Node.js looked for, unless Open VSX is asked for alone; Open VSX's rows
    /// need a list to point to Glint's extensions (the one kept serves).
    pub fn opened(&self, window: &mut Window, cx: &mut App) {
        let Some(host) = self.host.clone() else {
            return;
        };
        // With a local filter the Installed group is listed, so the store is
        // asked as for it.
        let open_vsx_alone = self.open_vsx_alone();
        let pointers = self.query.remote().is_some();
        window.defer(cx, move |_, cx| {
            if !open_vsx_alone {
                (host.opened)(cx);
            }
            if pointers {
                shop::read_for_pointers(cx);
            }
        });
    }

    /// Takes what the field holds. The answer kept for Open VSX shows at once,
    /// and the question and the search to run come
    /// back when nothing fresh is kept (see [`ask_open_vsx`]).
    pub fn narrow(&mut self, text: &str, cx: &App) -> Option<(String, Search)> {
        self.set_text(text);
        // Open VSX is asked, after a pause in typing, only when nothing is
        // kept or what is kept is over an hour old.
        let key = self.query.remote()?;
        let kept = crate::open_vsx::cached(&key, cx);
        let fresh = kept
            .as_ref()
            .is_some_and(|answer| answer.is_fresh(Time::now()));
        match kept {
            Some(answer) => {
                self.set_listings(&key, Ok(answer.listings));
            }
            None if !matches!(self.searched, Searched::Done) => {
                let selected = self.key_of(self.selected);
                self.searched = Searched::Searching;
                self.rebuild_keeping(selected);
            }
            None => {}
        }
        (!fresh).then(|| (key, self.search.clone()))
    }

    /// Takes what the settings say of the MCP Registry, and how to ask it.
    pub fn set_registry(&mut self, settings: RegistrySettings, search: RegistrySearch) {
        let selected = self.key_of(self.selected);
        if settings.url != self.registry.settings.url {
            // Another copy: what the old one answered is not its answer.
            self.registry.key = None;
            self.registry.servers.clear();
            self.registry.searched = Searched::Searching;
            self.registry.key = self.query.registry_words();
        }
        self.registry.settings = settings;
        self.registry.search = search;
        self.rebuild_keeping(selected);
    }

    /// The MCP Registry's settings as this content has them.
    pub fn registry_settings(&self) -> &RegistrySettings {
        &self.registry.settings
    }

    /// Takes what the field holds for the MCP Registry: the answer kept shows at once,
    /// and the question to ask comes back when nothing fresh is kept, or when the last
    /// question failed and the person asks again (`retry`). Nothing is asked with
    /// `glint.mcp.registry` off.
    pub fn narrow_registry(&mut self, retry: bool, cx: &App) -> Option<RegistryAsk> {
        let words = self.query.registry_words()?;
        if !self.registry.settings.on {
            return None;
        }
        let url = self.registry.settings.url.clone();
        let kept = crate::mcp_registry::cached(&url, &words, cx);
        let fresh = kept.as_ref().is_some_and(|kept| kept.is_fresh());
        let failed = matches!(self.registry.searched, Searched::Failed(_));
        match kept {
            Some(kept) if !(retry && failed) => {
                self.take_registry_page(&words, false, Ok(kept.page));
            }
            _ if retry => {
                let selected = self.key_of(self.selected);
                self.registry.searched = Searched::Searching;
                self.rebuild_keeping(selected);
            }
            _ => {}
        }
        (!fresh || retry).then(|| RegistryAsk {
            url,
            words,
            cursor: None,
            search: self.registry.search.clone(),
        })
    }

    /// The question for the next page of the MCP Registry's answer, when it has one and
    /// it is not being asked already.
    pub fn more_registry(&mut self) -> Option<RegistryAsk> {
        if self.registry.more || self.registry.more_failed.is_some() || !self.registry.settings.on {
            return None;
        }
        let cursor = self.registry.next.clone()?;
        let words = self.registry.key.clone()?;
        self.registry.more = true;
        Some(RegistryAsk {
            url: self.registry.settings.url.clone(),
            words,
            cursor: Some(cursor),
            search: self.registry.search.clone(),
        })
    }

    /// Try Again on a page after the first that failed: the question for it again.
    pub fn retry_more_registry(&mut self) -> Option<RegistryAsk> {
        self.registry.more_failed.take()?;
        let selected = self.key_of(self.selected);
        self.rebuild_keeping(selected);
        self.more_registry()
    }

    /// Whether a page after the first failed and waits for Try Again.
    pub fn registry_more_failed(&self) -> bool {
        self.registry.more_failed.is_some()
    }

    /// The question for the next page was dropped before it was answered: it may be
    /// asked again.
    pub fn drop_more_registry(&mut self) {
        self.registry.more = false;
    }

    /// Takes the MCP Registry's answer to `words` (tests call it directly): a first page
    /// replaces the rows, a later one (`more`) adds to them. A refresh of rows shown that
    /// fails keeps them and says nothing. The selection stays on its row.
    pub fn take_registry_page(&mut self, words: &str, more: bool, found: anyhow::Result<Page>) {
        if self.registry.key.as_deref() != Some(words.trim()) {
            return;
        }
        let shown = self.registry.searched == Searched::Done;
        let selected = self.key_of(self.selected);
        match found {
            Ok(page) => {
                self.registry.more_failed = None;
                if more {
                    self.registry.servers.extend(page.servers);
                } else {
                    self.registry.servers = page.servers;
                }
                self.registry.next = page.next;
                self.registry.complete = page.complete;
                self.registry.searched = Searched::Done;
            }
            Err(error) if more => {
                self.registry.more_failed = Some(error.to_string());
            }
            Err(error) if shown => {
                log::info!("The MCP Registry did not answer again ({error}); its rows stay");
            }
            Err(error) => {
                self.registry.servers.clear();
                self.registry.next = None;
                self.registry.searched = Searched::Failed(error.to_string());
            }
        }
        if more {
            self.registry.more = false;
        }
        self.rebuild_keeping(selected);
    }

    /// Reads the installed extensions again (a `.vsix` installed or removed):
    /// the rows follow, the selection stays on its extension.
    pub fn set_installed(&mut self, extensions: &[Extension]) {
        let selected = self.key_of(self.selected);
        (self.installed, self.installed_ids) = installed_of(extensions);
        self.rebuild_keeping(selected);
    }

    /// The buttons of the selected row: one for each key the hint line names that can act.
    pub fn detail_actions(&self) -> Vec<DetailAction> {
        self.actions_at(self.selected)
    }

    /// The same for row `ix`.
    pub fn actions_at(&self, ix: usize) -> Vec<DetailAction> {
        let mut actions = Vec::new();
        let enter = self
            .outcome_at(ix, false)
            .and_then(|outcome| match outcome {
                ExtensionsOutcome::Install(_) => Some(ActionKind::Install),
                ExtensionsOutcome::ShowStore(_) => Some(ActionKind::ShowGlintExtension),
                ExtensionsOutcome::InstallVsix => Some(ActionKind::InstallVsix),
                ExtensionsOutcome::ChooseTheme(_) => Some(ActionKind::ChooseTheme),
                ExtensionsOutcome::ChooseIconTheme(_) => Some(ActionKind::ChooseIcons),
                ExtensionsOutcome::InsertSnippet | ExtensionsOutcome::InsertSnippetInLastEditor => {
                    Some(ActionKind::InsertSnippet)
                }
                ExtensionsOutcome::NodeGuide => Some(ActionKind::InstallGuide),
                ExtensionsOutcome::Store(StoreAction::Install(_)) => Some(ActionKind::Install),
                ExtensionsOutcome::Store(
                    StoreAction::Update(_) | StoreAction::ReviewedUpdate { .. },
                ) => Some(ActionKind::Update),
                ExtensionsOutcome::Store(StoreAction::Stop(_)) => Some(ActionKind::Stop),
                ExtensionsOutcome::Store(StoreAction::TryAgain | StoreAction::CheckNode)
                | ExtensionsOutcome::Uninstall { .. }
                | ExtensionsOutcome::UninstallGlint(_)
                | ExtensionsOutcome::SetDisabled { .. }
                | ExtensionsOutcome::ShowInMcpServers(_)
                | ExtensionsOutcome::UseToken(_)
                | ExtensionsOutcome::RemoveMcpServer(_)
                | ExtensionsOutcome::Review { .. }
                | ExtensionsOutcome::Unused { .. } => None,
                ExtensionsOutcome::InstallFromRegistry(_) => {
                    // Installed at another version: the registry's is the update.
                    Some(if self.registry_installed_at(ix).is_some() {
                        ActionKind::Update
                    } else {
                        ActionKind::Install
                    })
                }
            });
        actions.extend(enter.map(|kind| DetailAction {
            key: DetailKey::Enter,
            kind,
        }));
        let (themes, icons, snippets) = self.gives_at(ix);
        for (has, kind) in [
            (themes, ActionKind::ChooseTheme),
            (icons, ActionKind::ChooseIcons),
            (snippets, ActionKind::InsertSnippet),
        ] {
            if has && !actions.iter().any(|action| action.kind == kind) {
                actions.push(DetailAction {
                    key: DetailKey::Enter,
                    kind,
                });
            }
        }
        // Only an uninstall counts: on the other rows ⌘↵ does what ↵ does.
        if matches!(
            self.outcome_at(ix, true),
            Some(ExtensionsOutcome::Uninstall { .. } | ExtensionsOutcome::UninstallGlint(_))
        ) {
            actions.push(DetailAction {
                key: DetailKey::Secondary,
                kind: ActionKind::Uninstall,
            });
        }
        if let Some((_, disabled)) = self.glint_at(ix) {
            actions.push(DetailAction {
                key: DetailKey::Alt,
                kind: if disabled {
                    ActionKind::Enable
                } else {
                    ActionKind::Disable
                },
            });
            // An installed connector that is on: its server in MCP Servers.
            if !disabled && self.connector_server_at(ix).is_some() {
                actions.push(DetailAction {
                    key: DetailKey::Menu,
                    kind: ActionKind::ShowInMcpServers,
                });
                // Next to Signing in: a server that takes a token.
                if self.connector_takes_token_at(ix) {
                    actions.push(DetailAction {
                        key: DetailKey::Menu,
                        kind: ActionKind::UseToken,
                    });
                }
            }
        }
        // An installed registry server: its gear shows it in MCP Servers, or removes it.
        if self.registry_installed_at(ix).is_some() {
            for kind in [ActionKind::ShowInMcpServers, ActionKind::Remove] {
                actions.push(DetailAction {
                    key: DetailKey::Menu,
                    kind,
                });
            }
        }
        actions
    }

    /// The name in Glint of the registry server at row `ix`, when it is installed.
    fn registry_installed_at(&self, ix: usize) -> Option<String> {
        match self.rows.get(ix) {
            Some(Row::Registry { ix }) => self
                .registry
                .settings
                .installed
                .get(&self.registry.servers[*ix].name)
                .map(|(name, _)| name.clone()),
            _ => None,
        }
    }

    /// What the right of a registry row says of it: installed, and at which version
    /// when the registry has a newer one.
    fn registry_state_note(&self, server: &RegistryServer, locale: Locale) -> Option<String> {
        let (_, version) = self.registry.settings.installed.get(&server.name)?;
        let installed = tr!(locale, "Installed", in "extension state");
        // The registry's newer version is said by the row's Update button and the page.
        Some(if *version == server.version {
            installed.to_owned()
        } else {
            format!("{installed} {version}")
        })
    }

    /// The (first) server of the installed connector at row `ix`.
    fn connector_server_at(&self, ix: usize) -> Option<String> {
        match self.rows.get(ix) {
            Some(Row::Glint { ix, .. }) => self.glint[*ix]
                .mcp_servers
                .first()
                .map(|server| server.name.clone()),
            _ => None,
        }
    }

    /// Whether the installed connector at row `ix` signs in with a token, alone or
    /// besides OAuth.
    fn connector_takes_token_at(&self, ix: usize) -> bool {
        match self.rows.get(ix) {
            Some(Row::Glint { ix, .. }) => self.glint[*ix]
                .mcp_servers
                .first()
                .and_then(|server| server.sign_in.as_ref())
                .is_some_and(|sign_in| sign_in.token.is_some()),
            _ => false,
        }
    }

    /// The (first) server of the selected row's installed connector.
    pub fn selected_connector_server(&self) -> Option<String> {
        self.connector_server_at(self.selected)
    }

    /// Takes Open VSX's answer to `key` ([`Query::remote`]), kept or new
    /// (tests call it directly). A newer answer to the list shown, a refresh in
    /// the background, keeps the rows it had when it failed and says nothing,
    /// as they are still Open VSX's last answer. So
    /// does an empty list of the most downloaded themes, which are never really
    /// none. The selection stays on its row whatever arrives.
    pub fn set_listings(&mut self, key: &str, found: anyhow::Result<Vec<Listing>>) {
        let key = key.trim();
        // An answer to a question the field no longer asks is dropped.
        if self.listed_key.as_deref() != Some(key) {
            return;
        }
        let shown = self.searched == Searched::Done;
        let selected = self.key_of(self.selected);
        match found {
            Ok(listings) if listings.is_empty() && key.is_empty() && shown => {
                log::info!("Open VSX listed no themes; its last answer stays");
                return;
            }
            Ok(listings) => {
                self.listings = listings;
                self.searched = Searched::Done;
            }
            Err(error) if shown => {
                log::info!("Open VSX did not answer again ({error}); its last answer stays");
                return;
            }
            Err(error) => {
                self.listings.clear();
                self.searched = Searched::Failed(error.to_string());
            }
        }
        self.rebuild_keeping(selected);
    }

    /// The rows from what is known, the first one selected.
    fn rebuild(&mut self) {
        self.read_store();
        self.rows = self.build_rows();
        self.selected = (0..self.rows.len())
            .find(|&ix| self.key_of(ix).is_some())
            .unwrap_or(0);
        if let Some(ix) = self
            .store_select
            .as_ref()
            .and_then(|id| self.extension_row(id))
        {
            self.selected = ix;
        }
    }

    /// The store's rows, all of them and the ones the words match.
    fn read_store(&mut self) {
        let Some(index) = &self.store.index else {
            self.store_all = Vec::new();
            self.store_rows = Vec::new();
            return;
        };
        let host = glint_base::extensions::host();
        let rows = |query: &str| {
            shop::store_rows(RowsOf {
                index,
                can_install: self.store.can_install,
                query,
                listed: &self.store.listed,
                installing: &self.store.installing,
                waiting: &self.store.waiting,
                host: &host,
                system: self.store.system(),
                node: self.store.node,
                stats: self.store.stats.as_deref(),
            })
        };
        let all = rows("");
        let matching = if self.query.words.is_empty() {
            all.clone()
        } else {
            rows(&self.query.words)
        };
        self.store_all = all;
        self.store_rows = matching;
    }

    /// The groups the field asks for, each with its rows or what it says.
    fn build_rows(&self) -> Vec<Row> {
        let query = &self.query;
        if let Some(filter) = &query.unknown {
            return vec![Row::Note(format!("Glint has no {filter} filter.").into())];
        }
        let mut rows = Vec::new();
        let group = |rows: &mut Vec<Row>,
                     group: Group,
                     title: &str,
                     count: Option<usize>,
                     body: Vec<Row>| {
            rows.push(Row::Heading {
                group,
                title: title.to_string().into(),
                count,
            });
            if !self.collapsed.contains(&group) {
                rows.extend(body);
            }
        };
        let note = |text: &str| Row::Note(text.to_string().into());

        let mut installed = self.installed_group();
        let count = installed.len();
        // A source filter asks for that source: what is installed of it is
        // shown, and no empty group. Open VSX asked alone is one list, its
        // answer, with the installed ones marked in it.
        let of_a_source = query.store || query.openvsx || query.popular;
        if !self.open_vsx_alone() && !self.registry_alone() && (!of_a_source || count > 0) {
            if installed.is_empty() {
                installed.push(note(if self.text.trim().is_empty() {
                    "No extensions installed"
                } else {
                    "No extensions match"
                }));
            }
            if query.disabled {
                installed.push(note("Only Glint's extensions can be turned off."));
            }
            if query.updates {
                installed.push(note(
                    "Glint checks for updates of its store's extensions only.",
                ));
            }
            let plain = *query
                == Query {
                    words: query.words.clone(),
                    ..Query::default()
                };
            if plain
                && (query.words.is_empty()
                    || !fuzzy_match_paths(["Install from VSIX…"], &query.words, 1).is_empty())
            {
                installed.push(Row::InstallVsix);
            }
            group(
                &mut rows,
                Group::Installed,
                "Installed",
                Some(count),
                installed,
            );
        }

        if query.lists_store() {
            let (body, count) = self.store_group();
            group(&mut rows, Group::Store, "Glint Store", count, body);
        }

        if let Some(key) = query.remote() {
            let (body, count) = self.open_vsx_group(&key);
            let title = if key.is_empty() {
                "Popular Themes on Open VSX"
            } else {
                "Open VSX"
            };
            group(&mut rows, Group::OpenVsx, title, count, body);
        }

        if let Some(words) = query.registry_words() {
            // Off, it is never asked: `@registry` says so, and `@mcp` lists no group.
            if self.registry.settings.on {
                let (body, count) = self.registry_group(&words);
                group(&mut rows, Group::Registry, "MCP Registry", count, body);
            } else if query.registry {
                rows.push(note("The MCP Registry is off (glint.mcp.registry)."));
            }
        }

        if rows.is_empty() {
            rows.push(note("No extensions match"));
        }
        rows
    }

    /// Whether the field asks for the MCP Registry's answer and nothing else.
    fn registry_alone(&self) -> bool {
        self.query.registry && !self.query.local()
    }

    /// The MCP Registry's answer to `words`, under the line that Glint does not review
    /// these servers.
    fn registry_group(&self, words: &str) -> (Vec<Row>, Option<usize>) {
        let mut rows = vec![Row::Note(REGISTRY_LINE.into())];
        if self.registry.key.as_deref() != Some(words) {
            rows.push(Row::Note(REGISTRY_SEARCHING.into()));
            return (rows, None);
        }
        match &self.registry.searched {
            Searched::Searching => {
                rows.push(Row::Note(REGISTRY_SEARCHING.into()));
                (rows, None)
            }
            Searched::Failed(error) => {
                rows.push(Row::RegistryFailed(
                    format!("Glint could not reach the MCP Registry: {error}.").into(),
                ));
                (rows, None)
            }
            Searched::Done => {
                if !self.registry.complete {
                    rows.push(Row::Note(REGISTRY_BUILDING.into()));
                }
                if self.registry.servers.is_empty() {
                    rows.push(Row::Note("No servers match".into()));
                }
                rows.extend((0..self.registry.servers.len()).map(|ix| Row::Registry { ix }));
                match (&self.registry.next, &self.registry.more_failed) {
                    (Some(_), Some(error)) => rows.push(Row::RegistryFailed(
                        format!("Glint could not load more from the MCP Registry: {error}.").into(),
                    )),
                    (Some(_), None) => rows.push(Row::RegistryMore),
                    _ => {}
                }
                (rows, Some(self.registry.servers.len()))
            }
        }
    }

    /// Whether the field asks for Open VSX's answer and nothing else.
    fn open_vsx_alone(&self) -> bool {
        (self.query.openvsx || self.query.popular) && !self.query.local()
    }

    /// What is installed that the field asks for: Glint's extensions first,
    /// then the others by where they are.
    fn installed_group(&self) -> Vec<Row> {
        let query = &self.query;
        // Open VSX asked alone: what is installed of its answer.
        let of_open_vsx: Option<HashSet<String>> = (query.openvsx || query.popular).then(|| {
            self.listings
                .iter()
                .map(|listing| listing.id().to_ascii_lowercase())
                .collect()
        });
        let words = |name: &str| -> Option<Vec<Range<usize>>> {
            if query.words.is_empty() {
                return Some(Vec::new());
            }
            fuzzy_match_paths([name], &query.words, 1)
                .into_iter()
                .next()
                .map(|found| found.highlight_ranges())
        };
        let categories = |of: &[String]| {
            query.categories.iter().all(|asked| of.contains(asked))
                && (!query.mcp || of.iter().any(|c| c == crate::extensions_query::MCP_SERVERS))
        };
        let in_store = |id: &str| {
            self.store
                .index
                .as_ref()
                .is_some_and(|index| index.extensions.iter().any(|entry| entry.id == id))
        };
        let mut rows = Vec::new();
        if of_open_vsx.is_none() {
            for (ix, row) in self.glint.iter().enumerate() {
                if (query.store && !in_store(&row.id))
                    || (query.enabled && row.disabled.is_some())
                    || (query.disabled && row.disabled.is_none())
                    || (query.updates && !self.waits(&row.id))
                    || !categories(&row.categories)
                {
                    continue;
                }
                if let Some(ranges) = words(&row.name) {
                    rows.push(Row::Glint { ix, ranges });
                }
            }
        }
        // Glint neither turns off nor updates what is not its own, and none of
        // these is from its store.
        if query.disabled || query.updates || query.store_only() {
            return rows;
        }
        for (ix, extension) in self.installed.iter().enumerate() {
            if !categories(&extension.categories) {
                continue;
            }
            let ranges = match &of_open_vsx {
                Some(ids) => ids
                    .contains(&extension.id.to_ascii_lowercase())
                    .then(Vec::new),
                None => words(&extension.name),
            };
            if let Some(ranges) = ranges {
                rows.push(Row::Installed {
                    ix,
                    ranges,
                    listing: None,
                });
            }
        }
        rows
    }

    /// The store's extensions that are not installed, under what the store
    /// says of itself.
    fn store_group(&self) -> (Vec<Row>, Option<usize>) {
        let installed: HashSet<&str> = self.glint.iter().map(|row| row.id.as_str()).collect();
        let found: Vec<Row> = self
            .store_rows
            .iter()
            .enumerate()
            .filter(|(_, row)| !installed.contains(row.id.as_str()))
            .filter(|(_, row)| {
                let of = self.store_categories(&row.id);
                self.query.categories.iter().all(|asked| of.contains(asked))
                    && (!self.query.mcp
                        || of.iter().any(|c| c == crate::extensions_query::MCP_SERVERS))
            })
            .map(|(ix, _)| Row::Store { ix })
            .collect();
        let mut rows = Vec::new();
        if self.store.line.is_some() {
            rows.push(Row::StoreLine);
        }
        let never = self.store.index.is_none() && self.store.line.is_none();
        if self.store.loading || never {
            rows.push(Row::Note("Loading the extension store…".into()));
        }
        if self
            .store_all
            .iter()
            .any(|row| matches!(row.state, RowState::NeedsNode { .. }))
        {
            rows.push(Row::CheckNode);
        }
        let count = self.store.index.is_some().then_some(found.len());
        if found.is_empty() && self.store.index.is_some() && !self.store.loading {
            rows.push(Row::Note("No extensions match".into()));
        }
        rows.extend(found);
        (rows, count)
    }

    /// Open VSX's answer to `key`: asked alone, all of it, the installed ones
    /// marked; beside the other groups, without them (they are under
    /// Installed).
    fn open_vsx_group(&self, key: &str) -> (Vec<Row>, Option<usize>) {
        let note = |text: String| (vec![Row::Note(text.into())], None);
        if self.listed_key.as_deref() != Some(key) {
            return note("Searching…".into());
        }
        match &self.searched {
            Searched::Searching => note("Searching…".into()),
            Searched::Failed(error) => note(format!("Open VSX did not answer: {error}")),
            Searched::Done => {
                let alone = self.open_vsx_alone();
                let found: Vec<Row> = self
                    .listings
                    .iter()
                    .enumerate()
                    .filter_map(|(ix, listing)| {
                        let id = listing.id();
                        // Glint's own copy comes first among the installed.
                        match self.installed.iter().position(|other| other.id == id) {
                            None => Some(Row::Listing { ix }),
                            Some(installed) => alone.then(|| Row::Installed {
                                ix: installed,
                                ranges: Vec::new(),
                                listing: Some(ix),
                            }),
                        }
                    })
                    .collect();
                let count = found.len();
                let mut rows = vec![Row::Note(
                    // About this list only: Glint's own store extensions above do run
                    // code (a language server), so a sentence about Glint as a whole
                    // would be false (UX audit 8-H1).
                    "From these extensions Glint takes only themes and icons".into(),
                )];
                if found.is_empty() {
                    rows.push(Row::Note("No extensions match".into()));
                }
                rows.extend(found);
                (rows, Some(count))
            }
        }
    }

    /// The categories of the store's extension `id`, by what its newest
    /// version gives.
    fn store_categories(&self, id: &str) -> Vec<String> {
        let contributes = self
            .store
            .index
            .as_ref()
            .and_then(|index| index.entry(id))
            .and_then(|entry| entry.newest())
            .and_then(|version| version.value.get("contributes"));
        let Some(contributes) = contributes else {
            return Vec::new();
        };
        let has = |key: &str| {
            contributes
                .get(key)
                .and_then(serde_json::Value::as_array)
                .is_some_and(|list| !list.is_empty())
        };
        let tools: Vec<&str> = contributes
            .get("tools")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|tool| tool.get("id").and_then(serde_json::Value::as_str))
            .collect();
        categories_of(
            has("themes") || has("iconThemes"),
            has("snippets"),
            has("languageServers") || has("grammars"),
            has("formatters") || !tools.is_empty(),
            tools.iter().any(|tool| matches!(*tool, "biome" | "ruff")),
            has("mcpServers"),
        )
    }

    /// What ↵ (`secondary`: ⌘↵) does on the selected row.
    pub fn outcome(&self, secondary: bool) -> Option<ExtensionsOutcome> {
        self.outcome_at(self.selected, secondary)
    }

    /// The same on row `ix`.
    fn outcome_at(&self, ix: usize, secondary: bool) -> Option<ExtensionsOutcome> {
        match self.rows.get(ix)? {
            Row::Heading { .. }
            | Row::Note(_)
            | Row::StoreLine
            | Row::CheckNode
            | Row::RegistryFailed(_)
            | Row::RegistryMore => None,
            Row::Registry { .. } if secondary => self
                .registry_installed_at(ix)
                .map(ExtensionsOutcome::RemoveMcpServer),
            Row::Registry { ix: server } => {
                let server = &self.registry.servers[*server];
                let installed = self.registry.settings.installed.get(&server.name);
                // Installed at the registry's version: nothing to do but look.
                if installed.is_some_and(|(_, version)| *version == server.version) {
                    return None;
                }
                server
                    .plan(Choice::Offered)
                    .ok()
                    .map(|_| ExtensionsOutcome::InstallFromRegistry(Box::new(server.clone())))
            }
            Row::Glint { ix: glint, .. } => {
                let row = &self.glint[*glint];
                if secondary {
                    return Some(ExtensionsOutcome::UninstallGlint(row.id.clone()));
                }
                // What the store has to do with it comes first.
                match self.store_state(&row.id).map(|store| &store.state) {
                    Some(RowState::Installing { .. }) => {
                        Some(ExtensionsOutcome::Store(StoreAction::Stop(row.id.clone())))
                    }
                    Some(RowState::NeedsNode { .. }) => Some(ExtensionsOutcome::NodeGuide),
                    Some(RowState::Installed {
                        update: Some(_), ..
                    }) => Some(ExtensionsOutcome::Store(self.store.update_action(&row.id))),
                    _ if !row.uses_themes() => None,
                    _ if row.themes > 0 => Some(ExtensionsOutcome::ChooseTheme(row.name.clone())),
                    _ => Some(ExtensionsOutcome::ChooseIconTheme(row.name.clone())),
                }
            }
            Row::InstallVsix => Some(ExtensionsOutcome::InstallVsix),
            Row::Store { ix: store } => {
                let row = self.store_rows.get(*store)?;
                if secondary {
                    return row
                        .state
                        .can_uninstall()
                        .then(|| ExtensionsOutcome::UninstallGlint(row.id.clone()));
                }
                match &row.state {
                    RowState::NeedsNode { .. } => Some(ExtensionsOutcome::NodeGuide),
                    RowState::Install { .. } => Some(ExtensionsOutcome::Store(
                        StoreAction::Install(row.id.clone()),
                    )),
                    RowState::Installing { .. } => {
                        Some(ExtensionsOutcome::Store(StoreAction::Stop(row.id.clone())))
                    }
                    RowState::Installed { .. }
                    | RowState::Listed { .. }
                    | RowState::NeedsGlint(_)
                    | RowState::NoBuild => None,
                }
            }
            Row::Listing { .. } if secondary => None,
            Row::Listing { ix: listing } => {
                let listing = &self.listings[*listing];
                match self.store.standing_in_for(&listing.id()) {
                    // A Glint extension does its work.
                    Some((id, _)) => Some(ExtensionsOutcome::ShowStore(id)),
                    // One on its way is not installed twice.
                    None if self.installing.contains(&listing.id()) => None,
                    None => Some(ExtensionsOutcome::Install(listing.clone())),
                }
            }
            Row::Installed { ix: installed, .. } => {
                let extension = &self.installed[*installed];
                let source = (extension.source != Source::Glint).then(|| extension.source.label());
                Some(if secondary {
                    match source {
                        None => ExtensionsOutcome::Uninstall {
                            id: extension.id.clone(),
                            name: extension.name.clone(),
                        },
                        // Not Glint's to remove.
                        Some(_) => ExtensionsOutcome::Unused {
                            name: extension.name.clone(),
                            has_code: false,
                            source,
                        },
                    }
                } else if extension.themes > 0 {
                    ExtensionsOutcome::ChooseTheme(extension.name.clone())
                } else if extension.icon_themes > 0 {
                    ExtensionsOutcome::ChooseIconTheme(extension.name.clone())
                } else if extension.snippets {
                    ExtensionsOutcome::InsertSnippet
                } else {
                    ExtensionsOutcome::Unused {
                        name: extension.name.clone(),
                        has_code: extension.has_code,
                        source: None,
                    }
                })
            }
        }
    }

    /// Has the window open `extension`'s page, as a preview or to stay.
    pub fn open(
        &mut self,
        extension: ExtensionRef,
        preview: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(host) = self.host.clone() {
            window.defer(cx, move |window, cx| {
                (host.open_page)(extension, preview, window, cx)
            });
        }
    }

    /// Has the window do `outcome`, the view staying open.
    pub fn act(&mut self, outcome: ExtensionsOutcome, window: &mut Window, cx: &mut App) {
        if let Some(host) = self.host.clone() {
            window.defer(cx, move |window, cx| (host.act)(outcome, window, cx));
        }
    }
}

/// Asks Open VSX `query` after a pause in typing, keeps the answer and gives it to
/// the content of `V`; `updated` redraws it.
pub fn ask_open_vsx<V: ContentHost>(
    query: String,
    search: Search,
    window: &mut Window,
    cx: &mut Context<V>,
    updated: impl FnOnce(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> Task<()> {
    cx.spawn_in(window, async move |view, cx| {
        cx.background_executor().timer(SEARCH_DELAY).await;
        let asked = Time::now();
        let searched = query.clone();
        let found = cx
            .background_executor()
            .spawn(async move { search(&searched) })
            .await;
        view.update_in(cx, |view, window, cx| {
            if let Ok(listings) = &found {
                let answer = Answer {
                    listings: listings.clone(),
                    asked,
                };
                crate::open_vsx::keep(&query, answer, cx);
            }
            view.content_mut().set_listings(&query, found);
            updated(view, window, cx);
        })
        .ok();
    })
}

/// Asks the MCP Registry `ask` (after a pause in typing for a first page), keeps the
/// answer and gives it to the content of `V`; `updated` redraws it.
pub fn ask_registry<V: ContentHost>(
    ask: RegistryAsk,
    window: &mut Window,
    cx: &mut Context<V>,
    updated: impl FnOnce(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> Task<()> {
    cx.spawn_in(window, async move |view, cx| {
        if ask.cursor.is_none() {
            cx.background_executor().timer(SEARCH_DELAY).await;
        }
        let RegistryAsk {
            url,
            words,
            cursor,
            search,
        } = ask;
        let more = cursor.is_some();
        let (asked_url, asked_words, asked_cursor) = (url.clone(), words.clone(), cursor.clone());
        let found = cx
            .background_executor()
            .spawn(async move { search(&asked_url, &asked_words, asked_cursor.as_deref()) })
            .await;
        view.update_in(cx, |view, window, cx| {
            if let Ok(page) = &found {
                crate::mcp_registry::keep(&url, &words, page.clone(), cursor.as_deref(), cx);
            }
            // The copy changed meanwhile (`glint.mcp.registryUrl`): not its answer.
            if view.content_mut().registry_settings().url != url {
                return;
            }
            view.content_mut().take_registry_page(&words, more, found);
            updated(view, window, cx);
        })
        .ok();
    })
}

/// The VS Code extensions Glint sees, as the Installed tab orders them: Glint's
/// own first, then by editor; by name within each. Glint's own extensions have a
/// group of their own (`with_glint`).
fn installed_of(extensions: &[Extension]) -> (Vec<Installed>, HashSet<String>) {
    let mut installed: Vec<Installed> = extensions
        .iter()
        .filter(|extension| extension.source != Source::GlintExtension)
        .map(Installed::new)
        .collect();
    installed.sort_by_key(|e| (source_order(e.source), e.name.to_lowercase()));
    let ids = installed.iter().map(|e| e.id.clone()).collect();
    (installed, ids)
}

impl ExtensionsPicker {
    /// Above the Glint tab's rows: offline, out of date, or the store could
    /// not be reached, with Try Again where asking again may help.
    /// The sentence that Node.js is missing, then its buttons on a line of
    /// their own: "this computer" off the Mac leaves no room beside it.
    fn render_node_card<V: ContentHost>(&self, name: &str, cx: &mut Context<V>) -> AnyElement {
        let this_computer = glint_theme::platform(cx).this_computer();
        let secondary = glint_theme::theme(cx).text.secondary;
        div()
            .debug_selector(|| "store-node-card".into())
            .flex()
            .flex_col()
            .gap(px(4.))
            .py(px(4.))
            .child(div().text_color(secondary).child(format!(
                "{name} runs with Node.js, which is not installed on {this_computer}.",
            )))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        Button::new("tools-node-guide")
                            .primary()
                            .small()
                            .icon(IconName::ExternalLink)
                            .label("Install Guide")
                            .says(dev_tools::NODE_GUIDE)
                            .on_click(|_, _, cx| cx.open_url(dev_tools::NODE_GUIDE)),
                    )
                    .child(
                        Button::new("tools-check-node")
                            .outline()
                            .small()
                            .label("Check Again")
                            .on_click(cx.listener(|view: &mut V, _, window, cx| {
                                view.content_mut().act(
                                    ExtensionsOutcome::Store(StoreAction::CheckNode),
                                    window,
                                    cx,
                                )
                            })),
                    ),
            )
            .into_any_element()
    }

    /// The line above the Glint tab's rows, with Try Again.
    pub fn render_store_line<V: ContentHost>(&self, cx: &mut Context<V>) -> Option<AnyElement> {
        let line = self.store.line.clone()?;
        let (small, muted) = {
            let t = glint_theme::theme(cx);
            (t.font.ui_size_sm, t.text.muted)
        };
        Some(
            div()
                .flex()
                .w_full()
                .items_center()
                .gap(px(8.))
                .text_size(small)
                .text_color(muted)
                // Too narrow for both, the button goes below the sentence.
                .flex_wrap()
                .child(div().flex_1().min_w(px(160.)).child(line))
                .when(self.store.retry, |this| {
                    let button = Button::new("store-try-again")
                        .outline()
                        .small()
                        .label("Try Again")
                        .on_click(cx.listener(|view: &mut V, _, window, cx| {
                            view.content_mut().act(
                                ExtensionsOutcome::Store(StoreAction::TryAgain),
                                window,
                                cx,
                            )
                        }));
                    this.child(
                        div()
                            .flex_none()
                            .debug_selector(|| "store-try-again".into())
                            .child(button),
                    )
                })
                .into_any_element(),
        )
    }

    /// Under the Glint tab's list, the selected extension: its description,
    /// who publishes it, its licence, version and date, its repository, what
    /// it gives, each tool's licence and maker, where it goes, when Glint
    /// uses its tools, and its permission sentences (an update's new ones
    /// marked "new"); a program that needs Node.js says so with the Install
    /// Guide and Check Again.
    fn render_store_detail<V: ContentHost>(
        &self,
        scroll: Option<&ScrollHandle>,
        cx: &mut Context<V>,
    ) -> Option<AnyElement> {
        let row = self.selected_store()?;
        let detail = self.store_detail_in(glint_ui::locale(cx))?;
        let t = glint_theme::theme(cx);
        let (small, muted, secondary) = (t.font.ui_size_sm, t.text.muted, t.text.secondary);
        let line = |text: String| div().truncate().child(text);
        let locale = glint_ui::locale(cx);
        let repository = detail.repository.clone();
        let shown = repository
            .strip_prefix("https://")
            .unwrap_or(&repository)
            .to_string();
        // What an extension is, where it goes and what it gives come first, in
        // four lines; what its tools are and its permission sentences follow.
        // The box grows with them and then scrolls (the window's limit). The
        // lines are a column of their own height inside the scrolled box, so
        // none of them is squeezed to fit.
        let lines =
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .px(px(12.))
                .child(
                    div()
                        .text_color(secondary)
                        .child(format!("{} · {}", row.name, detail.facts)),
                )
                .child(div().child(detail.description.clone()))
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .min_w_0()
                        .when(!repository.is_empty(), |this| {
                            this.child(
                                glint_kit::link::Link::new("store-repository")
                                    .inline(true)
                                    .flex_none()
                                    .href(repository)
                                    .child(shown),
                            )
                        })
                        .when(!detail.gives.is_empty(), |this| {
                            this.child(line(format!("· {}", detail.gives)))
                        }),
                )
                .child(
                    line(format!("Into {}", detail.folder))
                        .debug_selector(|| "store-detail-folder".into()),
                )
                .children(
                    detail.programs.iter().cloned().map(|program| {
                        line(program).debug_selector(|| "store-detail-program".into())
                    }),
                )
                .children(detail.used.iter().map(|used| div().child(*used)))
                .children(
                    detail
                        .connector
                        .as_ref()
                        .and_then(|server| crate::connector_words::tools_line(server, locale))
                        .map(|tools| {
                            div()
                                .debug_selector(|| "store-detail-tools".into())
                                .child(tools)
                        }),
                )
                .when(matches!(row.state, RowState::NeedsNode { .. }), |this| {
                    this.child(self.render_node_card(&row.name, cx))
                })
                .children(detail.permissions.iter().map(|marked| {
                    div()
                        .debug_selector(|| "store-detail-permission".into())
                        .flex()
                        // The mark keeps its own height beside a sentence of
                        // two lines.
                        .items_start()
                        .gap(px(6.))
                        .child(div().min_w_0().child(marked.sentence.text(locale)))
                        .when(marked.new, |this| {
                            this.child(
                                Chip::new(tr!(locale, "new", in "permission")).tone(Tone::Accent),
                            )
                        })
                }));
        Some(
            div()
                .id("store-detail")
                .flex_shrink(1.)
                .min_h_0()
                .overflow_y_scroll()
                .when_some(scroll, |this, scroll| this.track_scroll(scroll))
                .text_size(small)
                .text_color(muted)
                .child(lines)
                .into_any_element(),
        )
    }
}

fn source_order(source: Source) -> u8 {
    match source {
        Source::GlintExtension => 0,
        Source::Glint => 0,
        Source::VsCode => 1,
        Source::VsCodeInsiders => 2,
        Source::Cursor => 3,
        Source::VsCodium => 4,
        Source::Windsurf => 5,
    }
}

fn heading(source: Source) -> String {
    match source {
        Source::Glint => "Installed in Glint".into(),
        Source::GlintExtension => "Glint Extensions".into(),
        other => format!("From {}", other.label()),
    }
}

/// `7.0M`, `605K`, `950`.
fn downloads(count: u64) -> String {
    match count {
        0..1_000 => count.to_string(),
        1_000..1_000_000 => format!("{}K", count / 1_000),
        _ => format!("{:.1}M", count as f64 / 1_000_000.),
    }
}

impl ExtensionsPicker {
    /// The heading of row `ix`, if it is one.
    pub fn section_header(&self, ix: usize) -> Option<SharedString> {
        match self.rows.get(ix)? {
            Row::Heading { title, .. } => Some(title.clone()),
            _ => None,
        }
    }

    /// The keys that act on the selected row, for the window's hint line.
    pub fn key_hints(&self) -> Vec<KeyHint> {
        let mut hints = Vec::new();
        let outcome = self.outcome(false);
        let uninstall = matches!(
            self.outcome(true),
            Some(ExtensionsOutcome::Uninstall { .. } | ExtensionsOutcome::UninstallGlint(_))
        );
        // Only the keys that act on the row: one that uses nothing or another
        // editor's gets no promise.
        let enter = match (&outcome, self.rows.get(self.selected)) {
            (None | Some(ExtensionsOutcome::Unused { .. }), _) => None,
            (Some(ExtensionsOutcome::Store(StoreAction::Install(_))), _) => Some("install"),
            (
                Some(ExtensionsOutcome::Store(
                    StoreAction::Update(_) | StoreAction::ReviewedUpdate { .. },
                )),
                _,
            ) => Some("update"),
            (Some(ExtensionsOutcome::Store(StoreAction::Stop(_))), _) => Some("stop"),
            (Some(ExtensionsOutcome::NodeGuide), _) => Some("install guide"),
            (_, Some(Row::Listing { .. })) => Some("install"),
            (Some(ExtensionsOutcome::InstallFromRegistry(_)), _) => Some("install"),
            _ => Some("use"),
        };
        if let Some(label) = enter {
            hints.push(KeyHint::new("enter", label));
        }
        // The key off the Mac is Ctrl+Enter.
        if uninstall {
            hints.push(KeyHint::new("secondary-enter", "uninstall"));
        }
        if let Some((_, disabled)) = self.selected_glint() {
            hints.push(KeyHint::new(
                "alt-enter",
                if disabled { "enable" } else { "disable" },
            ));
        }
        hints
    }

    /// Under the window's list, the selected extension's detail, if it has
    /// one; `scroll` follows where it is scrolled to.
    pub fn detail_element<V: ContentHost>(
        &self,
        scroll: Option<&ScrollHandle>,
        cx: &mut Context<V>,
    ) -> Option<AnyElement> {
        match self.rows.get(self.selected)? {
            Row::Glint { ix, .. } => {
                // What waits on the store (an update's new permissions,
                // Node.js) is said with it.
                let waits = matches!(
                    self.store_state(&self.glint[*ix].id).map(|row| &row.state),
                    Some(
                        RowState::Installing { .. }
                            | RowState::NeedsNode { .. }
                            | RowState::Installed {
                                update: Some(_),
                                ..
                            }
                    )
                );
                if waits {
                    self.render_store_detail(scroll, cx)
                } else {
                    self.render_glint_detail(scroll, cx)
                }
            }
            Row::Store { .. } => self.render_store_detail(scroll, cx),
            Row::Registry { ix } => Some(self.render_registry_detail(*ix, cx)),
            _ => None,
        }
    }

    /// A registry server's Details: what it is, where it is from, and exactly what would run or
    /// where it connects, with what it asks for.
    fn render_registry_detail<V: ContentHost>(&self, ix: usize, cx: &mut Context<V>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let locale = glint_ui::locale(cx);
        let server = &self.registry.servers[ix];
        let label = |text: &str| {
            div()
                .w(px(120.))
                .flex_none()
                .text_color(t.text.faint)
                .child(text.to_owned())
        };
        let fact = |name: &str, value: AnyElement| {
            div()
                .flex()
                .gap(px(8.))
                .min_w_0()
                .child(label(name))
                .child(div().flex_1().min_w_0().child(value))
        };
        let link = |url: &str, id: &'static str| {
            glint_kit::link::Link::new(id)
                .inline(true)
                .href(url.to_owned())
                .child(url.to_owned())
                .into_any_element()
        };
        let mut facts: Vec<AnyElement> = Vec::new();
        if let Some(url) = &server.repository {
            facts.push(
                fact(tr!(locale, "Repository"), link(url, "registry-repository"))
                    .into_any_element(),
            );
        }
        if let Some(url) = &server.website {
            facts.push(
                fact(tr!(locale, "Website"), link(url, "registry-website")).into_any_element(),
            );
        }
        if let Some(published) = &server.published {
            let day = published.split('T').next().unwrap_or(published).to_owned();
            facts.push(
                fact(
                    tr!(locale, "Published"),
                    div().child(day).into_any_element(),
                )
                .into_any_element(),
            );
        }
        let installed = self.registry.settings.installed.get(&server.name);
        if let Some((_, version)) = installed.filter(|(_, version)| *version != server.version) {
            facts.push(
                fact(
                    tr!(locale, "Installed"),
                    div()
                        .text_color(t.status.warning)
                        .debug_selector(|| "registry-newer".into())
                        .child(format!(
                            "{version} · {}",
                            tr!(
                                locale,
                                "{version} in the registry",
                                version = server.version
                            )
                        ))
                        .into_any_element(),
                )
                .into_any_element(),
            );
        }
        let plan = server.plan(Choice::Offered);
        let runs = match &plan {
            Ok(plan) => div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .debug_selector(|| "registry-runs".into())
                        .child(registry_runs(plan)),
                )
                .children(
                    plan.reaches
                        .iter()
                        .map(|reach| div().text_color(t.status.warning).child(reach.clone())),
                )
                .children(plan.fields.iter().map(|field| {
                    let mut said = field.label.clone();
                    if field.required {
                        said.push_str(" · required");
                    }
                    if field.secret {
                        said.push_str(" · secret");
                    }
                    if !field.description.is_empty() {
                        said.push_str(&format!(" · {}", field.description));
                    }
                    div().text_color(t.text.muted).child(said)
                }))
                .into_any_element(),
            Err(why) => div()
                .text_color(t.status.warning)
                .debug_selector(|| "registry-not-offered".into())
                .child(why.to_string())
                .into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(12.))
            .py(px(8.))
            .text_size(t.font.ui_size_sm)
            .debug_selector(|| "registry-detail".into())
            .child(div().text_color(t.status.warning).child(REGISTRY_LINE))
            // Its first line is the head's and the row's: only a longer one is said again.
            .when(server.description.trim().lines().count() > 1, |this| {
                this.child(div().child(server.description.clone()))
            })
            .children(facts)
            .child(fact(tr!(locale, "Runs"), runs))
            .into_any_element()
    }

    /// The selected row, apart from its place: another one has other details.
    pub fn selected_row_id(&self) -> String {
        format!("{:?}", self.key_of(self.selected))
    }

    /// What row `ix` says, for one that can be chosen.
    fn row_lines(&self, ix: usize, cx: &App) -> Option<RowLines> {
        let row = self.rows.get(ix)?;
        let locale = glint_ui::locale(cx);
        let t = glint_theme::theme(cx);
        let status = |text: String, color| Some((text, color));
        Some(match row {
            Row::Heading { .. }
            | Row::Note(_)
            | Row::StoreLine
            | Row::CheckNode
            | Row::RegistryFailed(_)
            | Row::RegistryMore => {
                return None;
            }
            Row::Registry { ix: server } => {
                let server = &self.registry.servers[*server];
                let runnable = server.plan(Choice::Offered).is_ok();
                // One Glint cannot run says why where a state goes, which keeps its room.
                let state = if runnable {
                    self.registry_state_note(server, locale)
                        .map(|note| (note, t.text.muted))
                } else {
                    Some((server.how_it_runs(), t.text.muted))
                };
                RowLines {
                    name: server.display_name().to_owned(),
                    ranges: Vec::new(),
                    dim: false,
                    chosen_by: server.name.clone(),
                    description: server.description.clone(),
                    more: [server.how_it_runs(), server.version.clone()].to_vec(),
                    state,
                    marked: false,
                }
            }
            Row::Glint {
                ix: glint, ranges, ..
            } => {
                let row = &self.glint[*glint];
                let off = row.disabled.is_some() || row.broken.is_some();
                let state = self.store_at(ix).map(|row| row.state.clone());
                let said = match (&row.broken, &row.disabled, &state) {
                    (Some(why), _, _) => status(why.clone(), t.status.warning),
                    (None, _, Some(RowState::Installing { received, total })) => {
                        status(shop::progress_text(*received, *total), t.text.faint)
                    }
                    (None, _, Some(state @ RowState::NeedsNode { .. })) => {
                        status(state.note(), t.status.warning)
                    }
                    (None, Some(DisabledIn::User), _) => status("Disabled".into(), t.text.faint),
                    (None, Some(DisabledIn::Project), _) => {
                        status("Disabled in this project".into(), t.text.faint)
                    }
                    (None, None, _) => None,
                };
                let mut from = Vec::new();
                if !row.publisher.is_empty() {
                    from.push(format!("by {}", row.publisher));
                }
                // A connector's row says how it works, as in the store; its version is on its page.
                let connector = row.mcp_servers.first();
                if connector.is_none() {
                    from.push(row.version.clone());
                }
                if row.from_folder {
                    from.push("from folder".into());
                }
                if row.earlier {
                    from.push("installed by an earlier Glint".into());
                }
                from.push(match connector {
                    Some(server) => crate::connector_words::how_server_works(server, locale),
                    None => row.gives.clone(),
                });
                RowLines {
                    name: row.name.clone(),
                    ranges: ranges.clone(),
                    dim: off,
                    chosen_by: String::new(),
                    description: row.description.clone(),
                    more: from,
                    state: said,
                    marked: false,
                }
            }
            Row::Installed {
                listing: Some(listing),
                ..
            } => {
                let listing = &self.listings[*listing];
                RowLines {
                    name: listing.display_name.clone(),
                    ranges: Vec::new(),
                    dim: false,
                    chosen_by: format!(
                        "{} · ↓ {}",
                        listing.namespace,
                        downloads(listing.downloads)
                    ),
                    description: listing.description.clone(),
                    more: vec![listing.version.clone()],
                    state: Some((
                        tr!(locale, "Installed", in "extension state").into(),
                        t.text.muted,
                    )),
                    marked: true,
                }
            }
            Row::Installed {
                ix: installed,
                ranges,
                listing: None,
            } => {
                let extension = &self.installed[*installed];
                let more = vec![
                    extension.publisher.clone(),
                    heading(extension.source),
                    extension.version.clone(),
                    extension.uses(),
                ];
                RowLines {
                    name: extension.name.clone(),
                    ranges: ranges.clone(),
                    dim: false,
                    chosen_by: String::new(),
                    description: extension.description.clone(),
                    more,
                    state: None,
                    marked: false,
                }
            }
            Row::Listing { ix: listing } => {
                let listing = &self.listings[*listing];
                let stands_in = self.store.standing_in_for(&listing.id()).is_some();
                let installing = self.installing.contains(&listing.id());
                RowLines {
                    name: listing.display_name.clone(),
                    ranges: Vec::new(),
                    dim: false,
                    chosen_by: if stands_in {
                        listing.namespace.clone()
                    } else {
                        format!("{} · ↓ {}", listing.namespace, downloads(listing.downloads))
                    },
                    description: listing.description.clone(),
                    more: vec![listing.version.clone()],
                    state: (stands_in || installing)
                        .then(|| (self.listing_note(listing, locale), t.text.faint)),
                    marked: false,
                }
            }
            Row::Store { ix: store } => {
                let row = self.store_rows.get(*store)?;
                let color = match row.state {
                    RowState::NeedsGlint(_) | RowState::NeedsNode { .. } => t.status.warning,
                    _ => t.text.faint,
                };
                RowLines {
                    name: row.name.clone(),
                    ranges: Vec::new(),
                    dim: false,
                    // Whole, before the description: a narrow view cuts the end, and half a number
                    // misleads.
                    chosen_by: shop::row_counts(row.stats).unwrap_or_default(),
                    description: row.description.clone(),
                    more: vec![
                        row.by.clone(),
                        row.version.clone().unwrap_or_default(),
                        match (&row.connector, &row.state) {
                            // A connector's download is its manifest alone, so its size says
                            // nothing.
                            (Some(server), _) => {
                                crate::connector_words::how_server_works(server, locale)
                            }
                            (None, RowState::Install { .. }) => row.state.note(),
                            (None, _) => String::new(),
                        },
                    ],
                    state: match &row.state {
                        // Install says it: at the row's end.
                        RowState::Install { .. } => None,
                        state => status(state.note(), color),
                    },
                    marked: false,
                }
            }
            Row::InstallVsix => RowLines {
                name: "Install from VSIX…".into(),
                ranges: Vec::new(),
                dim: false,
                chosen_by: String::new(),
                description: "a .vsix file on this computer".into(),
                more: Vec::new(),
                state: None,
                marked: false,
            },
        })
    }

    /// The second line of row `ix`, without its state, and what the words' tooltip says.
    pub fn row_about(&self, ix: usize, cx: &App) -> Option<(String, String)> {
        self.row_lines(ix, cx).map(|line| line.about())
    }

    /// Row `ix` as one of a tool's rows, for one that can be chosen: its name, with its state and
    /// the buttons that act; under it what one chooses by, then what it is. Who made it, its
    /// version and what it gives are in the words' tooltip and on its page. `look` says what the
    /// buttons say there. `None` for a heading and a note ([`Self::note_element`]).
    pub fn tool_row<V: ContentHost>(
        &self,
        ix: usize,
        id: impl Into<ElementId>,
        look: RowLook,
        cx: &mut Context<V>,
    ) -> Option<ToolRow> {
        let line = self.row_lines(ix, cx)?;
        let row = self.rows.get(ix)?;
        let locale = glint_ui::locale(cx);
        let t = glint_theme::theme(cx).clone();
        let selector = match row {
            Row::Listing { ix }
            | Row::Installed {
                listing: Some(ix), ..
            } => Some(format!("open-vsx-{}", self.listings[*ix].id())),
            Row::Registry { ix } => Some(format!("registry-{}", self.registry.servers[*ix].name)),
            _ => None,
        };
        let mark = match row {
            Row::InstallVsix => icon(IconName::Download, px(14.), t.text.muted).into_any_element(),
            _ => mark(&line.name, &t),
        };
        let name = HighlightedLabel::new(line.name.clone(), line.ranges.clone());
        let name = if line.dim {
            name.color(t.text.faint)
        } else {
            name
        };
        let buttons = self.row_buttons(ix, look, cx);
        // A state with no room between the name and the button leads the second line, where it is
        // whole and the description is cut: so does a sentence that says why it cannot run.
        // A button with words takes that room from a short state too.
        let worded = self.actions_at(ix).iter().any(|action| {
            matches!(
                action.kind,
                ActionKind::Install
                    | ActionKind::Update
                    | ActionKind::Stop
                    | ActionKind::InstallGuide
            )
        });
        let room = match (look.narrow, look.tight) {
            (true, _) => 0,
            (false, true) if worded => 0,
            (false, true) => 14,
            (false, false) => 28,
        };
        let long = |state: &str| state.chars().count() > room;
        let asks_for_more = look.tight
            && matches!(
                self.store_at(ix).map(|store| &store.state),
                Some(RowState::Installed {
                    update: Some((_, true)),
                    ..
                })
            );
        let marked = line.marked;
        let (about, more) = line.about();
        let leads = line.state.as_ref().is_some_and(|(state, _)| long(state));
        let state = line.state.map(|(state, color)| {
            div()
                .debug_selector(move || {
                    let what = if marked { "installed" } else { "state" };
                    format!("extensions-row-{ix}-{what}")
                })
                .text_size(t.font.ui_size_sm)
                .text_color(color)
                .child(state)
        });
        let mut leading = Vec::new();
        if asks_for_more {
            let asks = div()
                .debug_selector(move || format!("extensions-row-{ix}-asks-more"))
                .text_color(t.status.warning)
                .child(tr!(locale, "asks for more"));
            leading.push(asks.flex_none());
        }
        let beside = if leads {
            if asks_for_more {
                leading.push(div().flex_none().child("·"));
            }
            // The last of them gives way, with an "…", when the line is short for them all.
            leading.extend(state.map(|state| state.flex_shrink(1.).min_w_0()));
            None
        } else {
            state
        };
        // Told apart from the words after them as the parts of those are.
        let about = if leading.is_empty() || about.is_empty() {
            about
        } else {
            format!("· {about}")
        };
        let tip: SharedString = more.into();
        let tipped = |part: Stateful<Div>| {
            let tip = tip.clone();
            part.when(!tip.is_empty(), |part| {
                part.tip(move |_, _| glint_ui::tooltip(tip.clone()))
            })
        };
        let second = div()
            .flex()
            .min_w_0()
            .gap(px(6.))
            .children(
                leading
                    .into_iter()
                    .map(|state| state.max_w_full().truncate()),
            )
            .child(tipped(
                div()
                    .id(("extensions-row-about", ix))
                    .debug_selector(move || format!("extensions-row-about-{ix}"))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(about),
            ));
        let name = tipped(
            div()
                .id(("extensions-row-name", ix))
                .debug_selector(move || format!("extensions-row-name-{ix}"))
                .flex_1()
                // The name gives way last.
                .min_w(px(60.))
                .truncate()
                .child(name),
        );
        let row = ToolRow::new(id)
            .when_some(selector, |row, selector| {
                // Tests find which rows are drawn by their extension.
                row.debug_selector(move || selector)
            })
            .mark(mark)
            .title(name)
            .when_some(beside, |row, state| {
                row.end(state.flex_shrink(1.).min_w_0().truncate())
            })
            .end(buttons)
            .second(second);
        Some(row)
    }

    /// The buttons of row `ix`: the one that acts, and a gear with the rest of
    /// what applies.
    fn row_buttons<V: ContentHost>(
        &self,
        ix: usize,
        look: RowLook,
        cx: &mut Context<V>,
    ) -> AnyElement {
        let locale = glint_ui::locale(cx);
        let platform = glint_theme::platform(cx);
        // "Install from VSIX…" is its own button: the whole row.
        let Some(row) = self.row_ref(ix) else {
            return div().into_any_element();
        };
        if matches!(self.rows.get(ix), Some(Row::InstallVsix)) {
            return div().into_any_element();
        }
        let (main, rest): (Vec<DetailAction>, Vec<DetailAction>) =
            self.actions_at(ix).into_iter().partition(|action| {
                matches!(
                    action.kind,
                    ActionKind::Install
                        | ActionKind::Update
                        | ActionKind::Stop
                        | ActionKind::InstallGuide
                        | ActionKind::ShowGlintExtension
                )
            });
        // The update says its version; whether it asks for more is said beside.
        let update = match self.store_at(ix).map(|store| &store.state) {
            Some(RowState::Installed {
                update: Some((to, asks)),
                ..
            }) => Some((format!("Update to {to}"), *asks)),
            _ => match self.rows.get(ix) {
                Some(Row::Registry { ix: server }) => {
                    let server = &self.registry.servers[*server];
                    self.registry
                        .settings
                        .installed
                        .get(&server.name)
                        .filter(|(_, version)| *version != server.version)
                        .map(|_| (format!("Update to {}", server.version), false))
                }
                _ => None,
            },
        };
        let asks_more = update.as_ref().is_some_and(|(_, asks)| *asks);
        let more = tr!(locale, "asks for more");
        let main = main.into_iter().next().map(|action| {
            let label: SharedString = match (action.kind, &update) {
                // A narrow row has room for the word alone.
                (ActionKind::Update, Some((update, _))) if !look.narrow => update.clone().into(),
                (ActionKind::InstallGuide, _) if look.narrow => {
                    tr!(locale, "Guide", in "narrow button").into()
                }
                (ActionKind::ShowGlintExtension, _) if look.narrow => {
                    tr!(locale, "Show", in "narrow button").into()
                }
                (kind, _) => kind.label(locale).into(),
            };
            // An update's tooltip says all of it, however short the button.
            let said: SharedString = match (action.kind, &update) {
                (ActionKind::Update, Some((update, true))) => format!("{update} · {more}").into(),
                (ActionKind::Update, Some((update, false))) => update.clone().into(),
                _ => label.clone(),
            };
            let tip = button_tooltip(action, &said, look.enter_acts, platform);
            let name = format!("extensions-row-{ix}-{:?}", action.kind).to_lowercase();
            let row = row.clone();
            let button = Button::new(SharedString::from(name.clone()))
                .outline()
                .xsmall()
                .label(label)
                .says(tip)
                .on_click(cx.listener(move |view: &mut V, _, window, cx| {
                    // The row's click, which opens the extension, is not meant.
                    cx.stop_propagation();
                    view.press_row(row.clone(), action.kind, window, cx);
                }));
            let button = if action.kind == ActionKind::Stop {
                button.outline()
            } else {
                button.primary()
            };
            div().flex_none().debug_selector(move || name).child(button)
        });
        let view = cx.entity();
        let gear = (!rest.is_empty()).then(|| {
            div()
                .id(("extensions-row-gear-area", ix))
                .flex_none()
                .debug_selector(move || format!("extensions-row-gear-{ix}"))
                // Nor is the row's click meant by the gear's.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    IconMenuButton::new(("extensions-row-gear", ix), IconName::Settings)
                        .size(IconButtonSize::Small)
                        .dropdown_menu(move |mut menu, window, _| {
                            for action in &rest {
                                let kind = action.kind;
                                let row = row.clone();
                                menu = menu.item(PopupMenuItem::new(kind.label(locale)).on_click(
                                    window.listener_for(
                                        &view,
                                        move |view: &mut V, _, window, cx| {
                                            view.press_row(row.clone(), kind, window, cx);
                                        },
                                    ),
                                ));
                            }
                            menu
                        }),
                )
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .when(asks_more && !look.tight, |this| {
                this.child(
                    div()
                        .debug_selector(move || format!("extensions-row-{ix}-asks-more"))
                        .text_color(glint_theme::theme(cx).status.warning)
                        .child(more),
                )
            })
            .children(main)
            .children(gear)
            .into_any_element()
    }

    /// The heading of a group at row `ix`: its name, how many it has, and whether it is folded.
    pub fn heading_at(&self, ix: usize) -> Option<(SharedString, Option<usize>, bool)> {
        match self.rows.get(ix)? {
            Row::Heading {
                group,
                title,
                count,
            } => Some((title.clone(), *count, self.collapsed.contains(group))),
            _ => None,
        }
    }

    /// A note, or a line of a group's state, at row `ix`.
    pub fn note_element<V: ContentHost>(&self, ix: usize, cx: &mut Context<V>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let line = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(t.font.ui_size_sm)
            .text_color(t.text.faint);
        match self.rows.get(ix) {
            // A note wraps: it is a sentence.
            // The line that Glint does not review these servers is a warning.
            Some(Row::Note(text)) if text.as_ref() == REGISTRY_LINE => line
                .child(
                    div()
                        .min_w_0()
                        .text_color(t.status.warning)
                        .debug_selector(|| "registry-line".into())
                        .child(text.clone()),
                )
                .into_any_element(),
            Some(Row::Note(text)) => line
                .child(div().min_w_0().child(text.clone()))
                .into_any_element(),
            Some(Row::StoreLine) => self
                .render_store_line(cx)
                .unwrap_or_else(|| line.into_any_element()),
            Some(Row::RegistryFailed(text)) => line
                .flex_wrap()
                .debug_selector(|| "registry-failed".into())
                .child(div().flex_1().min_w(px(160.)).child(text.clone()))
                .child(
                    Button::new("registry-try-again")
                        .outline()
                        .small()
                        .label(tr!(glint_ui::locale(cx), "Try Again"))
                        .on_click(cx.listener(|view: &mut V, _, window, cx| {
                            cx.stop_propagation();
                            view.ask_registry(true, window, cx)
                        })),
                )
                .into_any_element(),
            Some(Row::RegistryMore) => {
                // Drawn means scrolled to: the next page is asked for.
                let view = cx.entity().downgrade();
                line.debug_selector(|| "registry-more".into())
                    .child(REGISTRY_MORE)
                    .child(
                        gpui_kit::canvas(
                            move |_, window, cx| {
                                window.defer(cx, move |window, cx| {
                                    view.update(cx, |view: &mut V, cx| {
                                        view.ask_registry(false, window, cx)
                                    })
                                    .ok();
                                });
                            },
                            |_, _, _, _| {},
                        )
                        .size_0(),
                    )
                    .into_any_element()
            }
            Some(Row::CheckNode) => line
                .flex_wrap()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(160.))
                        .child("Node.js is not installed"),
                )
                .child(
                    Button::new("extensions-check-node")
                        .outline()
                        .small()
                        .label("Check Again")
                        .on_click(cx.listener(|view: &mut V, _, window, cx| {
                            cx.stop_propagation();
                            view.content_mut().act(
                                ExtensionsOutcome::Store(StoreAction::CheckNode),
                                window,
                                cx,
                            )
                        })),
                )
                .into_any_element(),
            _ => line.into_any_element(),
        }
    }
}

/// How a row's buttons are drawn.
#[derive(Clone, Copy, Debug)]
pub struct RowLook {
    /// A narrow panel: short labels.
    pub narrow: bool,
    /// No room for "asks for more" beside the name and the long words of the button.
    pub tight: bool,
    /// ↵ does what the row's button says (the window; in a panel it opens the
    /// extension).
    pub enter_acts: bool,
}

/// A button's tooltip: its words, with its key only where that key does the
/// same: no key that cannot act is named.
fn button_tooltip(
    action: DetailAction,
    label: &str,
    enter_acts: bool,
    platform: glint_platform::Platform,
) -> String {
    // ↵ does the one thing a row's button says, and only in the window; ⌘↵ and
    // ⌥↵ act in both.
    let keyed = match action.key {
        DetailKey::Enter => {
            enter_acts
                && !matches!(
                    action.kind,
                    ActionKind::ChooseTheme | ActionKind::ChooseIcons | ActionKind::InsertSnippet
                )
        }
        DetailKey::Secondary | DetailKey::Alt => true,
        DetailKey::Menu => false,
    };
    if keyed {
        format!(
            "{label}  {}",
            glint_ui::format_keystroke(action.key.keystroke(), platform)
        )
    } else {
        label.to_string()
    }
}

/// What an extension's row says.
struct RowLines {
    name: String,
    /// The matched parts of the name.
    ranges: Vec<Range<usize>>,
    /// Turned off, or not loading.
    dim: bool,
    /// What one chooses it by, before the description: its stars and installs, its publisher.
    chosen_by: String,
    description: String,
    /// What the row has no room for, in the words' tooltip: who made it, its version, what it
    /// gives.
    more: Vec<String>,
    state: Option<(String, gpui_kit::Hsla)>,
    /// The state is the mark of an installed row among Open VSX's.
    marked: bool,
}

impl RowLines {
    /// The second line, and what the words' tooltip says. With nothing to say of the extension,
    /// the line has what the tooltip has.
    fn about(&self) -> (String, String) {
        let join = |parts: &[&str]| {
            let said = parts.iter().filter(|part| !part.is_empty());
            said.copied().collect::<Vec<_>>().join(" · ")
        };
        let more: Vec<&str> = self.more.iter().map(String::as_str).collect();
        let more = join(&more);
        let description = self.description.lines().next().unwrap_or_default();
        let about = join(&[&self.chosen_by, description]);
        (
            if about.is_empty() {
                more.clone()
            } else {
                about
            },
            more,
        )
    }
}

/// What a registry server's Details say it runs: "Runs npx -y … as an MCP server for your
/// agents, …", "Connects your agents to mcp.acme.dev (https://mcp.acme.dev/mcp)".
pub fn registry_runs(plan: &glint_agent::mcp::registry::Plan) -> String {
    match plan.runner {
        glint_agent::mcp::registry::Runner::Remote => {
            format!("{} ({})", plan.what_it_may_do(), plan.summary())
        }
        _ => plan.what_it_may_do(),
    }
}

/// The mark of a row: its initials, in place of an icon (Glint reads no icons yet), in the tile
/// that an agent's logo has in the other tools.
fn mark(name: &str, t: &glint_theme::Theme) -> AnyElement {
    div()
        .flex()
        .flex_none()
        .size_full()
        .items_center()
        .justify_center()
        .rounded(t.radius.md)
        .bg(t.surface.selected)
        .text_size(px(8.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.text.secondary)
        .child(glint_ui::initials(name))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_extensions::Manifest;

    fn extension(source: Source, package: &str) -> Extension {
        let dir = std::path::Path::new("ext");
        Extension {
            manifest: Manifest::parse(dir, package, None).unwrap(),
            dir: dir.to_path_buf(),
            source,
        }
    }

    fn installed() -> Vec<Extension> {
        vec![
            extension(
                Source::VsCode,
                r#"{ "publisher": "rust-lang", "name": "rust-analyzer", "displayName": "rust-analyzer", "version": "0.3.0", "main": "./out/main.js" }"#,
            ),
            extension(
                Source::Glint,
                r#"{ "publisher": "dracula-theme", "name": "theme-dracula", "displayName": "Dracula Theme Official", "version": "2.25.1",
                     "contributes": { "themes": [{ "label": "Dracula Theme", "uiTheme": "vs-dark", "path": "./a.json" },
                                                 { "label": "Dracula Theme Soft", "uiTheme": "vs-dark", "path": "./b.json" }] } }"#,
            ),
            extension(
                Source::Cursor,
                r#"{ "publisher": "pkief", "name": "material-icon-theme", "displayName": "Material Icon Theme", "version": "5.0.0",
                     "main": "./dist/main.js",
                     "contributes": { "iconThemes": [{ "id": "material-icon-theme", "label": "Material Icon Theme", "path": "./i.json" }] } }"#,
            ),
        ]
    }

    fn no_search() -> Search {
        Arc::new(|_: &str| Err(anyhow::anyhow!("offline")))
    }

    /// A page after the first that fails stops asking and says so with Try Again, instead of asking
    /// again on every frame; Try Again asks for it again.
    #[test]
    fn a_failed_page_of_the_registry_stops_asking() {
        let server = |name: &str| {
            glint_agent::mcp::registry::parse_record(&serde_json::json!({
                "server": { "name": name, "description": "x", "version": "1.0.0",
                    "remotes": [{ "type": "streamable-http", "url": "https://a.invalid/mcp" }] },
                "_meta": {}
            }))
            .expect("a record")
        };
        let mut picker = ExtensionsPicker::new(None, &[], no_search());
        picker.set_text("@registry ");
        let first = glint_agent::mcp::registry::Page {
            servers: vec![server("a.b/one")],
            next: Some("30".into()),
            synced_at: None,
            complete: true,
        };
        picker.take_registry_page("", false, Ok(first));
        assert!(
            picker.more_registry().is_some(),
            "the next page is asked for"
        );
        picker.take_registry_page("", true, Err(anyhow::anyhow!("offline")));
        assert!(picker.more_registry().is_none(), "not again by itself");
        let labels = picker.row_labels();
        assert!(
            labels
                .iter()
                .any(|l| l.starts_with("~ Glint could not load more")),
            "{labels:?}"
        );
        assert!(
            !labels.contains(&format!("~ {REGISTRY_MORE}")),
            "{labels:?}"
        );
        assert!(
            picker.retry_more_registry().is_some(),
            "Try Again asks again"
        );
    }

    fn listing(namespace: &str, name: &str, downloads: u64) -> Listing {
        Listing {
            namespace: namespace.into(),
            name: name.into(),
            version: "1.0.0".into(),
            display_name: name.into(),
            description: String::new(),
            downloads,
        }
    }

    /// Glint's own extensions as the record lists them: TypeScript from the
    /// store, an author's theme (disabled for every project), one this
    /// Glint cannot read, snippets disabled in the project, and an enabled
    /// theme.
    fn glint_listed() -> Vec<glint_extensions::glint::Listed> {
        use glint_extensions::glint::installed::{Installed, Listed, Origin, Record};
        use glint_extensions::glint::{Manifest, ReadError};
        let host = glint_base::extensions::host();
        let manifest = |dir: &str, text: &str| {
            Manifest::parse(std::path::Path::new(dir), text, &host).expect("reads")
        };
        let typescript = manifest(
            "/data/extensions/typescript/1.0.0",
            include_str!(
                "../../glint-extensions/tests/fixtures/glint/typescript/glint-extension.json"
            ),
        );
        let small = |id: &str, name: &str, contributes: &str| {
            manifest(
                "/work",
                &format!(
                    r#"{{ "id": "{id}", "name": "{name}", "version": "0.1.0", "publisher": "me",
                         "description": "{name} for Glint.", "license": "MIT",
                         "repository": "https://example.com/{id}", "glint": ">=0.5.0",
                         "contributes": {contributes} }}"#
                ),
            )
        };
        let night = small(
            "night",
            "Night",
            r#"{ "themes": [{ "label": "Night", "uiTheme": "vs-dark", "path": "night.json" }] }"#,
        );
        let snips = small(
            "snips",
            "Snips",
            r#"{ "snippets": [{ "language": "rust", "path": "rust.json" }] }"#,
        );
        let dawn = small(
            "dawn",
            "Dawn",
            r#"{ "themes": [{ "label": "Dawn", "uiTheme": "vs", "path": "dawn.json" }] }"#,
        );
        let record = |id: &str, version: &str, origin: Origin| Record {
            id: id.into(),
            version: version.into(),
            origin,
            accepted: Vec::new(),
            earlier: false,
        };
        let listed = |manifest: Manifest, origin: Origin, dir: &str| Listed {
            record: record(&manifest.id, &manifest.version, origin.clone()),
            extension: Ok(Installed {
                manifest,
                origin,
                dir: dir.into(),
                downloads: "/data/extensions/x/downloads".into(),
                earlier: false,
            }),
        };
        vec![
            listed(
                typescript,
                Origin::Store,
                "/data/extensions/typescript/1.0.0",
            ),
            listed(night, Origin::Folder("/work/night".into()), "/work/night"),
            Listed {
                record: record("future", "2.0.0", Origin::Store),
                extension: Err(ReadError::NeedsGlint {
                    range: ">=9.0.0".into(),
                    minimum: Some("9.0.0".into()),
                }),
            },
            listed(snips, Origin::Store, "/data/extensions/snips/0.1.0"),
            listed(dawn, Origin::Store, "/data/extensions/dawn/0.1.0"),
        ]
    }

    /// The content with the VS Code kind installed.
    fn content() -> ExtensionsPicker {
        ExtensionsPicker::new(None, &installed(), no_search())
    }

    fn glint(disabled: &glint_base::extensions::Disabled) -> Vec<GlintRow> {
        glint_rows_of(
            &glint_listed(),
            disabled,
            glint_platform::Platform::Mac,
            None,
        )
    }

    /// Selects the row labelled `label`.
    fn select(p: &mut ExtensionsPicker, label: &str) -> usize {
        let ix = p
            .row_labels()
            .iter()
            .position(|row| row == label)
            .unwrap_or_else(|| panic!("no {label} in {:?}", p.row_labels()));
        p.selected = ix;
        ix
    }

    /// The labels of the rows under the heading `title`, notes aside.
    fn under(p: &ExtensionsPicker, title: &str) -> Vec<String> {
        p.row_labels()
            .into_iter()
            .skip_while(|label| label != &format!("# {title}"))
            .skip(1)
            .take_while(|label| !label.starts_with("# "))
            .filter(|label| !label.starts_with("~ "))
            .collect()
    }

    /// The store of the tools, with Prettier installed from it.
    fn store_with_prettier_installed() -> (StoreView, Vec<GlintRow>) {
        use glint_extensions::glint::installed::{Installed, Listed, Origin, Record};
        let mut view = tools_store(&[]);
        let manifest = glint_extensions::glint::Manifest::parse(
            std::path::Path::new("/data/extensions/prettier/1.0.0"),
            &tool_extension("prettier", "Prettier", "esbenp.prettier-vscode"),
            &glint_base::extensions::host(),
        )
        .expect("reads");
        let listed = vec![Listed {
            record: Record {
                id: "prettier".into(),
                version: "1.0.0".into(),
                origin: Origin::Store,
                accepted: Vec::new(),
                earlier: false,
            },
            extension: Ok(Installed {
                manifest,
                origin: Origin::Store,
                dir: "/data/extensions/prettier/1.0.0".into(),
                downloads: "/data/extensions/prettier/downloads".into(),
                earlier: false,
            }),
        }];
        let rows = glint_rows_of(
            &listed,
            &glint_base::extensions::Disabled::default(),
            glint_platform::Platform::Mac,
            None,
        );
        view.listed = Arc::new(listed);
        (view, rows)
    }

    /// An empty field lists the three groups in order with their counts, and an extension installed
    /// from the store or from Open VSX is listed once, under Installed, with the store's state.
    #[test]
    fn an_empty_field_lists_three_groups() {
        let (view, rows) = store_with_prettier_installed();
        let mut p = content().with_glint(rows).with_store(view.clone());
        p.set_listings(
            "",
            Ok(vec![
                listing("pkief", "material-icon-theme", 10),
                listing("acme", "nord", 9),
            ]),
        );
        let headings = |p: &ExtensionsPicker| -> Vec<String> {
            let heading = |row: &Row| match row {
                Row::Heading { title, count, .. } => Some(format!("{title} {count:?}")),
                _ => None,
            };
            p.rows.iter().filter_map(heading).collect()
        };
        let groups = [
            "Installed Some(4)",
            "Glint Store Some(2)",
            "Popular Themes on Open VSX Some(1)",
        ];
        assert_eq!(headings(&p), groups);
        assert_eq!(
            under(&p, "Installed"),
            [
                "Prettier",
                "Dracula Theme Official",
                "rust-analyzer",
                "Material Icon Theme",
                "Install from VSIX…"
            ]
        );
        assert_eq!(under(&p, "Glint Store"), ["Biome", "Ruff"]);
        assert_eq!(under(&p, "Popular Themes on Open VSX"), ["nord"]);

        // An update waiting is on the installed row.
        let mut waiting = BTreeMap::new();
        waiting.insert(
            "prettier".to_string(),
            shop::Waiting {
                to: "1.1.0".into(),
                new: Vec::new(),
                accepted: Vec::new(),
            },
        );
        p.set_store(StoreView { waiting, ..view });
        let ix = select(&mut p, "Prettier");
        assert!(
            p.row_note(ix).expect("note").ends_with("Update to 1.1.0"),
            "{:?}",
            p.row_note(ix)
        );
        assert_eq!(
            p.outcome(false),
            Some(ExtensionsOutcome::Store(StoreAction::Update(
                "prettier".into()
            )))
        );

        // A collapsed group keeps its heading and count.
        p.toggle_group(Group::Installed);
        assert_eq!(under(&p, "Installed"), [] as [String; 0]);
        assert_eq!(headings(&p), groups);
        p.toggle_group(Group::Installed);
        assert_eq!(under(&p, "Installed").len(), 5);
    }

    /// What each filter lists, with its footnote.
    #[test]
    fn filters_list_what_they_say() {
        let disabled = glint_base::extensions::Disabled {
            user: vec!["night".into()],
            project: vec!["snips".into()],
        };
        let (view, _) = store_with_prettier_installed();
        let mut p = content()
            .with_glint(glint(&disabled))
            .with_store(view.clone());
        let titles = |p: &ExtensionsPicker| -> Vec<String> {
            p.row_labels()
                .into_iter()
                .filter(|label| label.starts_with("# "))
                .collect()
        };
        p.set_text("@disabled ");
        assert_eq!(titles(&p), ["# Installed"]);
        assert_eq!(under(&p, "Installed"), ["Night", "Snips"]);
        assert!(
            p.row_labels()
                .contains(&"~ Only Glint's extensions can be turned off.".to_string())
        );
        p.set_text("@enabled ");
        assert_eq!(
            under(&p, "Installed"),
            [
                "TypeScript and JavaScript",
                "future",
                "Dawn",
                "Dracula Theme Official",
                "rust-analyzer",
                "Material Icon Theme"
            ],
            "other editors' extensions always count"
        );
        p.set_text("@installed ");
        assert_eq!(under(&p, "Installed").len(), 8);
        p.set_text("@updates ");
        assert_eq!(under(&p, "Installed"), [] as [String; 0]);
        assert!(
            p.row_labels().contains(
                &"~ Glint checks for updates of its store's extensions only.".to_string()
            )
        );
        let mut waiting = BTreeMap::new();
        waiting.insert(
            "dawn".to_string(),
            shop::Waiting {
                to: "1.1.0".into(),
                new: Vec::new(),
                accepted: Vec::new(),
            },
        );
        p.set_store(StoreView { waiting, ..view });
        for filter in ["@updates ", "@outdated "] {
            p.set_text(filter);
            assert_eq!(under(&p, "Installed"), ["Dawn"], "{filter}");
        }

        p.set_text("@store ");
        assert_eq!(titles(&p), ["# Glint Store"], "none installed is of it");
        assert_eq!(under(&p, "Glint Store"), ["Biome", "Prettier", "Ruff"]);

        for filter in ["@popular ", "@openvsx "] {
            p.set_text(filter);
            p.set_listings(
                "",
                Ok(vec![
                    listing("pkief", "material-icon-theme", 10),
                    listing("acme", "nord", 9),
                ]),
            );
            // One list, the installed one marked in it.
            assert_eq!(titles(&p), ["# Popular Themes on Open VSX"], "{filter}");
            assert_eq!(
                under(&p, "Popular Themes on Open VSX"),
                ["material-icon-theme", "nord"],
                "{filter}"
            );
        }

        // One Glint does not have is said, not ignored.
        p.set_text("@recommended ");
        assert_eq!(p.row_labels(), ["~ Glint has no @recommended filter."]);
        assert_eq!(p.outcome(false), None);
        assert_eq!(hints(&p), [] as [&str; 0]);
    }

    #[test]
    fn grammar_packs_belong_to_programming_languages() {
        let manifest = glint_extensions::glint::Manifest::parse(
            std::path::Path::new("pack"),
            r#"{"id":"ada","name":"Ada","version":"1.0.0","publisher":"me",
             "description":"A test pack.","license":"MIT","glint":">=0.5.0",
             "repository":"https://example.com/ada","contributes":{"grammars":[
             {"language":"ada","label":"Ada","scopeName":"source.ada","path":"ada.json","extensions":[".ada"]},
             {"path":"inner.json","scopeName":"source.inner"}]}}"#,
            &glint_base::extensions::host()).expect("language pack");
        assert_eq!(manifest_categories(&manifest), ["programming languages"]);
        assert_eq!(
            crate::extensions_store::gives_in(&manifest, Locale::Ru),
            "Подсветка синтаксиса для Ada"
        );
        assert_eq!(
            crate::extensions_store::gives(&manifest),
            "Syntax highlighting for Ada"
        );
    }

    /// A category is what a Glint extension gives, what another's `package.json` says, and filters
    /// and words add up.
    #[test]
    fn categories_come_from_what_an_extension_gives() {
        let mut vscode = installed();
        vscode.push(extension(
            Source::VsCode,
            r#"{ "publisher": "acme", "name": "go", "displayName": "Acme Go", "version": "1.0.0",
                 "categories": ["Programming Languages", "Linters"], "main": "./m.js" }"#,
        ));
        let mut p = ExtensionsPicker::new(None, &vscode, no_search())
            .with_glint(glint(&glint_base::extensions::Disabled::default()))
            .with_store(tools_store(&[]));
        let mut installed_of = |text: &str| {
            p.set_text(text);
            under(&p, "Installed")
        };
        assert_eq!(installed_of("@category:themes "), ["Night", "Dawn"]);
        assert_eq!(installed_of("@category:snippets "), ["Snips"]);
        assert_eq!(
            installed_of("@category:\"programming languages\" "),
            ["TypeScript and JavaScript", "Acme Go"]
        );
        assert_eq!(installed_of("@category:linters "), ["Acme Go"]);
        assert_eq!(
            installed_of("@category:themes daw"),
            ["Dawn"],
            "and the words"
        );
        assert_eq!(
            installed_of("@installed @category:themes nig"),
            ["Night"],
            "filters add up"
        );
        p.set_text("@category:formatters ");
        assert_eq!(under(&p, "Glint Store"), ["Biome", "Prettier", "Ruff"]);
        p.set_text("@category:linters ");
        assert_eq!(under(&p, "Glint Store"), ["Biome", "Ruff"]);
        p.set_text("@category:themes ");
        assert_eq!(under(&p, "Glint Store"), [] as [String; 0]);
    }

    /// The keys the hint line names, and what it says they do.
    fn hints(p: &ExtensionsPicker) -> Vec<String> {
        p.key_hints()
            .iter()
            .map(|hint| format!("{} {}", hint.keystroke, hint.label))
            .collect()
    }

    /// Glint's extensions stand above the others. Each row says what it gives and whether it is on,
    /// its keys do what the hint line says (⌘↵ uninstalls any of them), and its detail says what it
    /// may do and where it lives.
    #[test]
    fn glints_installed_rows_say_and_do() {
        let disabled = glint_base::extensions::Disabled {
            user: vec!["night".into()],
            project: vec!["snips".into()],
        };
        let mut p = content().with_glint(glint(&disabled));
        assert_eq!(
            under(&p, "Installed"),
            [
                "TypeScript and JavaScript",
                "Night",
                "future",
                "Snips",
                "Dawn",
                "Dracula Theme Official",
                "rust-analyzer",
                "Material Icon Theme",
                "Install from VSIX…",
            ]
        );
        let (off, on) = (
            ["secondary-enter uninstall", "alt-enter enable"],
            ["secondary-enter uninstall", "alt-enter disable"],
        );
        for (id, name, note, enter, keys, detail) in [
            // Without themes ↵ does nothing, and the hint line promises nothing.
            (
                "typescript",
                "TypeScript and JavaScript",
                "by glint · 1 language server: TypeScript · 1.0.0",
                None,
                &on[..],
                &["Installed in ~/Library/Application Support/Glint/extensions/typescript"][..],
            ),
            // The themes of one that is off are gone.
            (
                "night",
                "Night",
                "by me · 1 color theme · from folder · Disabled · 0.1.0",
                None,
                &off,
                &["Linked from /work/night", "Disabled in your settings"],
            ),
            // One this Glint cannot read can still go.
            (
                "future",
                "future",
                "Needs Glint 9.0.0 or newer · 2.0.0",
                None,
                &on,
                &[
                    "future 2.0.0 does not load: Needs Glint 9.0.0 or newer",
                    "Installed in ~/Library/Application Support/Glint/extensions/future",
                ],
            ),
            (
                "snips",
                "Snips",
                "by me · snippets · Disabled in this project · 0.1.0",
                None,
                &off,
                &[
                    "Disabled in this project's settings (.glint/settings.json), shared if it is committed",
                ],
            ),
            // ↵ opens the theme picker on its themes.
            (
                "dawn",
                "Dawn",
                "by me · 1 color theme · 0.1.0",
                Some(ExtensionsOutcome::ChooseTheme("Dawn".into())),
                &["enter use", on[0], on[1]],
                &["Installed in ~/Library/Application Support/Glint/extensions/dawn"],
            ),
        ] {
            let ix = select(&mut p, name);
            assert_eq!(p.row_note(ix).as_deref(), Some(note));
            assert_eq!(p.outcome(false), enter, "↵ on {name}");
            assert_eq!(
                p.outcome(true),
                Some(ExtensionsOutcome::UninstallGlint(id.into()))
            );
            assert_eq!(p.selected_glint().map(|(id, _)| id).as_deref(), Some(id));
            assert_eq!(hints(&p), keys, "{name}");
            let said = p.glint_detail(Locale::En);
            let said: Vec<&str> = said.iter().map(String::as_str).collect();
            assert!(said.ends_with(detail), "{name}: {said:?}");
        }

        // What it may do, in the interface's language.
        select(&mut p, "TypeScript and JavaScript");
        for (locale, downloads, runs) in [
            (
                Locale::En,
                "Downloads typescript-darwin-",
                "in trusted folders, with your user's rights",
            ),
            (
                Locale::Ru,
                "Скачивает typescript-darwin-",
                "в доверенных папках с правами вашего пользователя",
            ),
        ] {
            let detail = p.glint_detail(locale);
            assert_eq!(
                detail[0],
                "Completions, problems, go to definition and rename for TypeScript and JavaScript, with TypeScript 7."
            );
            assert!(detail[1].starts_with(downloads), "{detail:?}");
            assert!(detail[2].ends_with(runs), "{detail:?}");
        }

        // The folder as each system writes it.
        for (platform, folder) in [
            (
                glint_platform::Platform::Windows,
                "Installed in %LOCALAPPDATA%\\Glint\\extensions\\typescript",
            ),
            (
                glint_platform::Platform::Linux,
                "Installed in ~/.local/share/glint/extensions/typescript",
            ),
        ] {
            let rows = glint_rows_of(&glint_listed(), &disabled, platform, None);
            let mut p = ExtensionsPicker::new(None, &[], no_search()).with_glint(rows);
            select(&mut p, "TypeScript and JavaScript");
            assert_eq!(
                p.glint_detail(Locale::En).last().map(String::as_str),
                Some(folder),
                "{platform:?}"
            );
        }
    }

    /// What Glint uses of an extension for VS Code, and its keys: the hint line names none
    /// that cannot act, and only one Glint installed can be uninstalled here.
    #[test]
    fn other_editors_rows_say_and_do() {
        let mut p = content();
        p.set_text("@installed ");
        assert_eq!(
            p.row_labels(),
            [
                "# Installed",
                "Dracula Theme Official",
                "rust-analyzer",
                "Material Icon Theme",
            ]
        );
        p.set_text("@installed rust");
        assert_eq!(p.row_labels(), ["# Installed", "rust-analyzer"]);
        p.set_text("@installed ");
        let unused = |name: &str, has_code, source| ExtensionsOutcome::Unused {
            name: name.into(),
            has_code,
            source,
        };
        for (ix, name, uses, enter, secondary, keys) in [
            (
                0,
                "Dracula Theme Official",
                "2 color themes",
                ExtensionsOutcome::ChooseTheme("Dracula Theme Official".into()),
                ExtensionsOutcome::Uninstall {
                    id: "dracula-theme.theme-dracula".into(),
                    name: "Dracula Theme Official".into(),
                },
                &["enter use", "secondary-enter uninstall"][..],
            ),
            (
                1,
                "rust-analyzer",
                "runs code: not in Glint yet",
                unused("rust-analyzer", true, None),
                unused("rust-analyzer", false, Some("VS Code")),
                &[],
            ),
            (
                2,
                "Material Icon Theme",
                "1 file icon theme",
                ExtensionsOutcome::ChooseIconTheme("Material Icon Theme".into()),
                unused("Material Icon Theme", false, Some("Cursor")),
                &["enter use"],
            ),
        ] {
            select(&mut p, name);
            assert_eq!(p.installed[ix].uses(), uses, "{name}");
            assert_eq!(p.outcome(false), Some(enter), "↵ on {name}");
            assert_eq!(p.outcome(true), Some(secondary), "⌘↵ on {name}");
            assert_eq!(hints(&p), keys, "{name}");
        }
        // No row: no keys.
        p.set_text("@installed zzzz");
        assert_eq!(hints(&p), [] as [&str; 0]);
    }

    #[test]
    fn open_vsx_answers_become_rows_marked_when_installed() {
        let mut p = content();
        p.set_text("@openvsx ");
        assert_eq!(
            p.row_labels(),
            ["# Popular Themes on Open VSX", "~ Searching…"]
        );
        p.set_listings(
            "",
            Ok(vec![
                listing("PKief", "material-icon-theme", 6_979_847),
                listing("Catppuccin", "catppuccin-vsc", 605_056),
            ]),
        );
        // Open VSX alone is its answer, the installed one marked in it.
        assert!(!p.row_labels().contains(&"# Installed".to_string()));
        assert_eq!(
            under(&p, "Popular Themes on Open VSX"),
            ["material-icon-theme", "catppuccin-vsc"]
        );
        select(&mut p, "material-icon-theme");
        assert_eq!(p.selected_note().as_deref(), Some("installed"));
        assert_eq!(
            p.outcome(false),
            Some(ExtensionsOutcome::ChooseIconTheme(
                "Material Icon Theme".into()
            ))
        );
        select(&mut p, "catppuccin-vsc");
        assert_eq!(
            p.outcome(false),
            Some(ExtensionsOutcome::Install(p.listings[1].clone()))
        );
        p.set_text("@openvsx dracula");
        p.set_listings("dracula", Err(anyhow::anyhow!("timed out")));
        assert_eq!(
            p.row_labels(),
            ["# Open VSX", "~ Open VSX did not answer: timed out"]
        );
        assert_eq!(downloads(6_979_847), "7.0M");
        assert_eq!(downloads(605_056), "605K");
        assert_eq!(downloads(950), "950");
    }

    /// What the store or Open VSX say while a row is selected (a refresh in the background)
    /// moves the selection to no other extension: ⌘↵ would uninstall that one.
    #[test]
    fn news_keeps_the_selection_on_its_row() {
        let mut p = content().with_glint(glint(&glint_base::extensions::Disabled::default()));
        select(&mut p, "Night");
        p.set_store(StoreView::default());
        assert_eq!(p.selected_label().as_deref(), Some("Night"));

        p.set_text("@openvsx ");
        let found =
            |names: &[&str]| Ok(names.iter().map(|name| listing("acme", name, 1)).collect());
        p.set_listings("", found(&["a", "b", "c"]));
        assert_eq!(p.selected_label().as_deref(), Some("a"));
        select(&mut p, "c");
        p.set_listings("", found(&["a", "d", "b", "c"]));
        assert_eq!(p.selected_label().as_deref(), Some("c"));
        // Gone: the selection keeps its place, the last row now.
        p.set_listings("", found(&["a", "d", "b"]));
        assert_eq!(p.selected_label().as_deref(), Some("b"));

        // A refresh that failed, an empty list of the most downloaded themes, and an answer
        // to a question no longer asked change nothing.
        let rows = p.row_labels();
        p.set_listings("", Err(anyhow::anyhow!("timed out")));
        p.set_listings("", found(&[]));
        p.set_listings("other", found(&["c", "d"]));
        assert_eq!(p.row_labels(), rows);
        assert_eq!(p.selected_label().as_deref(), Some("b"));

        // The answer to another question starts on its first row.
        p.set_text("@openvsx theme");
        p.set_listings("theme", found(&["a", "b"]));
        assert_eq!(p.selected_label().as_deref(), Some("a"));
    }

    /// A tool's extension as the stand-in store publishes it.
    fn tool_extension(id: &str, name: &str, stands_in_for: &str) -> String {
        format!(
            r#"{{ "id": "{id}", "name": "{name}", "version": "1.0.0", "publisher": "glint",
                "description": "{name} for the tests.", "license": "MIT",
                "repository": "https://github.com/glinthq/extensions", "glint": ">=0.7.0",
                "standsInFor": ["{stands_in_for}"],
                "contributes": {{ "tools": [{{ "id": "{id}", "download": "{id}" }}] }},
                "downloads": {{ "{id}": {{ "npm": "{id}-{{npm-os}}-{{npm-cpu}}", "version": "1.0.0",
                    "program": "{id}", "integrity": {{ "macos-aarch64": "sha512-gowzar9MwS/aRWp6f3a4KUqzRjAZjOsmGNCM6LcTgXum+dBfgsBVMN+AgvOCCbguXyick6LJhpBszxMebJ8syA==" }} }} }} }}"#
        )
    }

    /// A store view of the three tool extensions and `more`.
    fn tools_store(more: &[&str]) -> StoreView {
        use glint_extensions::store::stand_in::StoreStandIn;
        let store = StoreStandIn::start().expect("store");
        let manifests = [
            tool_extension("prettier", "Prettier", "esbenp.prettier-vscode"),
            tool_extension("biome", "Biome", "biomejs.biome"),
            tool_extension("ruff", "Ruff", "charliermarsh.ruff"),
        ];
        for manifest in manifests
            .iter()
            .map(String::as_str)
            .chain(more.iter().copied())
        {
            store
                .publish(&[("glint-extension.json", manifest.as_bytes())])
                .expect("published");
        }
        StoreView {
            index: Some(Arc::new(store.fresh_index())),
            can_install: true,
            ..StoreView::default()
        }
    }

    /// An extension on Open VSX that one of Glint's stands in for says so, and ↵ shows that one in
    /// Glint's store instead of downloading what Glint could not run.
    #[test]
    fn open_vsx_points_to_glints_extension() {
        let typescript = r#"{ "id": "typescript", "name": "TypeScript and JavaScript", "version": "1.0.0",
            "publisher": "glint", "description": "TypeScript for the tests.", "license": "Apache-2.0",
            "repository": "https://github.com/glinthq/extensions", "glint": ">=0.5.0",
            "standsInFor": ["ms-vscode.vscode-typescript-next", "vtsls.vtsls"] }"#;
        let mut p = content().with_store(tools_store(&[typescript]));
        p.set_text("@openvsx format");
        p.set_listings(
            "format",
            Ok(vec![
                listing("ms-vscode", "vscode-typescript-next", 1_000_000),
                listing("vtsls", "vtsls", 50_000),
                listing("esbenp", "prettier-vscode", 50_000_000),
                listing("biomejs", "biome", 1_000_000),
                listing("charliermarsh", "ruff", 2_000_000),
                listing("acme", "formatter", 10),
            ]),
        );
        for (row, id, name) in [
            (
                "vscode-typescript-next",
                "typescript",
                "TypeScript and JavaScript",
            ),
            ("vtsls", "typescript", "TypeScript and JavaScript"),
            ("prettier-vscode", "prettier", "Prettier"),
            ("biome", "biome", "Biome"),
            ("ruff", "ruff", "Ruff"),
        ] {
            let ix = select(&mut p, row);
            assert_eq!(
                p.row_note(ix),
                Some(format!("Glint's {name} extension does this"))
            );
            assert_eq!(
                p.outcome(false),
                Some(ExtensionsOutcome::ShowStore(id.into()))
            );
        }
        // Nothing of Glint's does this one's work.
        let ix = select(&mut p, "formatter");
        assert_eq!(p.row_note(ix).as_deref(), Some("↓ 10"));
        assert!(matches!(
            p.outcome(false),
            Some(ExtensionsOutcome::Install(_))
        ));

        // Glint's store, on the extension.
        p.set_text("@store ");
        p.select_store("typescript");
        assert_eq!(
            p.outcome(false),
            Some(ExtensionsOutcome::Store(StoreAction::Install(
                "typescript".into()
            )))
        );
    }

    /// Without Node.js, the Prettier extension's ↵ is the install guide, and there is nothing to
    /// uninstall.
    #[test]
    fn a_row_that_needs_node_offers_the_guide() {
        // A Prettier whose program runs with Node.js, without it.
        use glint_extensions::store::stand_in::StoreStandIn;
        let store = StoreStandIn::start().expect("store");
        let prettier = tool_extension("prettier", "Prettier", "esbenp.prettier-vscode")
            .replace(
                "\"program\": \"prettier\",",
                "\"program\": \"prettier\", \"runsWith\": \"node\",",
            )
            .replace(
                "\"macos-aarch64\"",
                &format!("\"{}\"", this_system().name()),
            );
        store
            .publish(&[("glint-extension.json", prettier.as_bytes())])
            .expect("published");
        let view = StoreView {
            index: Some(Arc::new(store.fresh_index())),
            can_install: true,
            node: Some(false),
            ..StoreView::default()
        };
        let mut p = content().with_store(view);
        p.set_text("@store ");
        let ix = select(&mut p, "Prettier");
        assert_eq!(
            p.row_note(ix).as_deref(),
            Some("Needs Node.js · Install Guide")
        );
        assert_eq!(p.outcome(false), Some(ExtensionsOutcome::NodeGuide));
        assert_eq!(p.outcome(true), None, "nothing to uninstall");
        assert_eq!(hints(&p), ["enter install guide"]);
    }

    /// This system, as a download names it.
    fn this_system() -> glint_extensions::glint::System {
        glint_extensions::glint::System::native().expect("a system Glint has builds for")
    }

    /// On any machine: the store's detail is for the system the window draws (in the app, the one
    /// Glint runs on), so a download's sentence names that system's package. Only while an update
    /// waits are its new sentences marked, against what was accepted there.
    #[test]
    fn the_detail_marks_what_an_update_adds_on_each_system() {
        use glint_extensions::glint::System;
        use glint_extensions::glint::installed::{Listed, Origin, Record};
        use glint_extensions::store::stand_in::StoreStandIn;
        use glint_extensions::tools::Arch;
        use glint_platform::Platform;
        let pins = |package: &str| -> String {
            let sha = "sha512-gowzar9MwS/aRWp6f3a4KUqzRjAZjOsmGNCM6LcTgXum+dBfgsBVMN+AgvOCCbguXyick6LJhpBszxMebJ8syA==";
            let systems: Vec<String> = System::ALL
                .iter()
                .map(|system| format!(r#""{}": "{sha}""#, system.name()))
                .collect();
            format!(
                r#""{package}": {{ "npm": "{package}-{{npm-os}}-{{npm-cpu}}", "version": "1.0.0", "program": "bin/ls",
                    "integrity": {{ {} }} }}"#,
                systems.join(", ")
            )
        };
        let manifest = |version: &str, downloads: &str| {
            format!(
                r#"{{ "id": "notes", "name": "Notes", "version": "{version}", "publisher": "glint",
                    "description": "Notes.", "license": "MIT", "repository": "https://github.com/glinthq/extensions",
                    "glint": ">=0.5.0", "downloads": {{ {downloads} }} }}"#
            )
        };
        let store = StoreStandIn::start().expect("store");
        let both = format!("{}, {}", pins("notes-ls"), pins("notes-lint"));
        store
            .publish(&[("glint-extension.json", manifest("1.1.0", &both).as_bytes())])
            .expect("published");
        let index = Arc::new(store.fresh_index());
        let host = glint_base::extensions::host();
        // 1.0.0, installed and accepted, had notes-ls only.
        let before = glint_extensions::glint::Manifest::parse(
            std::path::Path::new(""),
            &manifest("1.0.0", &pins("notes-ls")),
            &host,
        )
        .expect("manifest");
        let arch = Arch::native().unwrap_or(Arch::X86_64);
        for platform in [Platform::Mac, Platform::Windows, Platform::Linux] {
            let system = System::new(platform, arch);
            let accepted: Vec<String> =
                glint_extensions::glint::permissions::sentences(&before, system, &host, &|_| None)
                    .into_iter()
                    .map(|sentence| sentence.identity)
                    .collect();
            let installed = Listed {
                record: Record {
                    id: "notes".into(),
                    version: "1.0.0".into(),
                    origin: Origin::Store,
                    accepted: accepted.clone(),
                    earlier: false,
                },
                extension: Err(glint_extensions::glint::ReadError::Unreadable(
                    "not read".into(),
                )),
            };
            let update = shop::Waiting {
                to: "1.1.0".into(),
                new: Vec::new(),
                accepted,
            };
            for waits in [true, false] {
                let waiting = waits.then(|| ("notes".to_string(), update.clone()));
                let mut p = content().with_store(StoreView {
                    index: Some(index.clone()),
                    can_install: true,
                    listed: Arc::new(vec![installed.clone()]),
                    waiting: waiting.into_iter().collect(),
                    platform: Some(platform),
                    ..StoreView::default()
                });
                p.set_text("@store ");
                p.select_store("notes");
                let said: Vec<(String, bool)> = p
                    .store_detail()
                    .expect("detail")
                    .permissions
                    .iter()
                    .map(|marked| (marked.sentence.text(Locale::En), marked.new))
                    .collect();
                for (package, new) in [("notes-ls", false), ("notes-lint", waits)] {
                    let package = format!("{package}-{}-{}", system.npm_os(), system.npm_cpu());
                    assert!(
                        said.iter()
                            .any(|(text, marked)| text.contains(&package) && *marked == new),
                        "{platform:?}, waits: {waits}: {package} in {said:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_tooltip_names_only_a_key_that_acts() {
        use glint_platform::Platform::{Mac, Windows};
        let tip = |key, kind, enter_acts, platform| {
            button_tooltip(DetailAction { key, kind }, "Do", enter_acts, platform)
        };
        // ↵ does the row's one thing in the window, and opens the page in the
        // panel.
        assert_eq!(
            tip(DetailKey::Enter, ActionKind::Install, true, Mac),
            "Do  ↵"
        );
        assert_eq!(tip(DetailKey::Enter, ActionKind::Install, false, Mac), "Do");
        // Choosing and inserting are not what ↵ does in either.
        for kind in [
            ActionKind::ChooseTheme,
            ActionKind::ChooseIcons,
            ActionKind::InsertSnippet,
        ] {
            assert_eq!(tip(DetailKey::Enter, kind, true, Mac), "Do", "{kind:?}");
        }
        assert_eq!(
            tip(DetailKey::Secondary, ActionKind::Uninstall, false, Mac),
            "Do  ⌘↵"
        );
        assert_eq!(
            tip(DetailKey::Secondary, ActionKind::Uninstall, false, Windows),
            "Do  Ctrl+Enter"
        );
    }
}
