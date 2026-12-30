//! The window's state by area ([`super::Workspace`] keeps the project, the panes, the docks and
//! the focus itself). Plain structs: the window is one GPUI entity, and drawing it reads them directly.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use glint_ui::picker::Picker;
use gpui_kit::{Entity, EntityId, FocusHandle, SharedString, Subscription, Task};

use super::{
    BranchPickerState, Closed, ExtensionsPickerState, LanguagePickerState, LocationsPickerState,
    Overlay, PopupState, SetupPage, SnippetPickerState, StatusPickerState, ThemePickerState,
    agents, clone, dev_tools, editor_menu, extension_code, format, front, git_prompt, github,
    link_page, links, lint, locale, lsp, popup, store_reviews, work, work_picker, work_youtrack,
};
use glint_base::notifications::Notifications;
use glint_project_host::project_host::ProjectHost;
use glint_tabs::items::editor::{Documents, EditorItem};
use glint_tabs::items::tools::WelcomeItem;

/// The pickers, dialogs and menus over the window, and what each was opened for.
#[derive(Default)]
pub(super) struct Popups {
    pub(super) popup: Option<PopupState>,
    pub(super) popup_opened_at: Option<Instant>,
    /// Actions entries for the popup, per configuration version.
    pub(super) command_cache: Option<(
        u64,
        glint_l10n::Locale,
        std::sync::Arc<Vec<popup::CommandEntry>>,
    )>,
    pub(super) branch_picker: Option<BranchPickerState>,
    pub(super) language_picker: Option<LanguagePickerState>,
    /// The document the language picker was opened for.
    pub(super) language_target: Option<gpui_kit::WeakEntity<glint_editor::Document>>,
    pub(super) theme_picker: Option<ThemePickerState>,
    pub(super) extensions_picker: Option<ExtensionsPickerState>,
    /// The Agents picker.
    pub(super) agents_picker: Option<agents::AgentsPickerState>,
    pub(super) snippet_picker: Option<SnippetPickerState>,
    pub(super) locations_picker: Option<LocationsPickerState>,
    /// Configure Display Language.
    pub(super) locale_picker: Option<locale::LocalePickerState>,
    pub(super) status_picker: Option<StatusPickerState>,
    /// The file a confirmed [`StatusChoice`] is for.
    pub(super) status_target: Option<gpui_kit::WeakEntity<glint_editor::Document>>,
    /// The open picker of Link Chat… or Link to Task….
    pub(super) work_picker: Option<work_picker::WorkPickerState>,
    /// Take from YouTrack… and the Connect form.
    pub(super) youtrack_picker: Option<work_youtrack::YouTrackPickerState>,
    pub(super) youtrack_form: Option<work_youtrack::YouTrackFormState>,
    /// The store's sign-in, or a review's dialog.
    pub(super) store_dialog: Option<store_reviews::StoreDialogState>,
    /// The pick of a dev server, with where the keyboard was.
    pub(super) preview_picker: Option<(
        Entity<Picker<glint_tabs::preview::PreviewPicker>>,
        Option<FocusHandle>,
        Subscription,
    )>,
    /// The open pairing page: the host, Connect by Code or Add Machine.
    pub(super) link_page: link_page::LinkPageState,
    /// What the status bar's usage popover shows while it is open.
    pub(super) usage_open: Option<glint_agent_ui::agent::usage::Shown>,
    pub(super) overlay: Option<Overlay>,
    /// The menu of `overlay`, once drawn; none for the bell's list.
    pub(super) title_menu: Option<(Overlay, glint_base::open_menu::OpenMenu)>,
    /// The editor's context menu, while it is open.
    pub(super) editor_menu: Option<editor_menu::EditorMenu>,
}

/// Work in the window, beside its own folder's (`Workspace::work`, which takes turns with those
/// set aside here).
#[derive(Default)]
pub(super) struct WorkWindow {
    /// Other folders' tasks, set aside: their reads and runners go on. Since nothing follows the
    /// tab in front, none is set aside any more; folding this away is left for later.
    pub(super) parked: Vec<work::WorkHost>,
    /// The project whose main chat the window has, by its main checkout.
    pub(super) main_project: Option<PathBuf>,
    /// A set-aside folder's work runs now (`with_work`): what it does is not drawn.
    pub(super) parked_turn: bool,
}

/// What the window has of its folder, and of the folders of the guest tabs.
pub(super) struct Folder {
    /// The host of the window's folder: its project and its documents, shared with the Agents
    /// window; a window with no folder has one of its own.
    pub(super) host: Entity<ProjectHost>,
    /// What hears the host: its events, and its changes (the window draws again).
    pub(super) host_subscriptions: [Subscription; 2],
    /// The host's documents: one per file, shared with every window that shows the folder.
    pub(super) documents: Documents,
    pub(super) document_subscriptions: HashMap<EntityId, Subscription>,
    /// Other folders' hosts whose documents this window shows too (a worktree's file open
    /// in the Agents window first): what they say of them is heard here.
    pub(super) guests: HashMap<EntityId, [Subscription; 2]>,
    /// The hosts of the guest folders of the tabs here.
    pub(super) front: front::Front,
    pub(super) project_subscription: Option<Subscription>,
    /// The file the Files tree last followed (`explorer.autoReveal`).
    pub(super) revealed: Option<PathBuf>,
}

/// Language tooling: linters, formatters, language servers, links in code.
pub(super) struct Tooling {
    /// Linters: what runs, and what they found (`lint.rs`).
    pub(super) lint: lint::LintWindow,
    /// The tools extensions give: what waits for one.
    pub(super) dev_tools: dev_tools::DevToolsState,
    /// Formatters: what is known of each file's, the formats under way.
    pub(super) format: format::FormatState,
    /// Language servers: which run, and what they said (`lsp.rs`).
    pub(super) lsp: lsp::LspState,
    /// What the host's language servers say that this window reads at any time.
    pub(super) readout:
        std::rc::Rc<std::cell::RefCell<glint_project_host::project_host::lsp::LspReadout>>,
    /// What extensions' code asked here.
    pub(super) extension_questions: extension_code::ExtensionQuestions,
    /// Links in code.
    pub(super) links: links::LinksState,
}

/// Git and GitHub.
pub(super) struct GitState {
    /// Git's and ssh's questions: a passphrase, a password (`askpass`).
    pub(super) prompts: git_prompt::GitPrompts,
    /// GitHub: the window's runs and the sign-in dialog.
    pub(super) github: github::WorkspaceGitHub,
    /// Git: Clone: its picker, the folder chosen last, the clones running.
    pub(super) clone: clone::CloneState,
    pub(super) ops: Vec<Task<()>>,
    pub(super) recent_branch: Option<String>,
}

/// What was used last.
pub(super) struct Recents {
    /// Closed tabs, the last one closed last (⇧⌘T).
    pub(super) closed: Vec<Closed>,
    pub(super) commands: Vec<SharedString>,
    pub(super) searches: Vec<String>,
    pub(super) files: Vec<String>,
    /// The editor-area file tabs in the order they were last active, the latest last (Insert
    /// Snippet from the Extensions tab).
    pub(super) editors: Vec<EntityId>,
    /// Markdown editors, the one active last first: a preview scrolls with the
    /// first one of its file.
    pub(super) markdown_editors: Vec<gpui_kit::WeakEntity<EditorItem>>,
}

/// The page of a window with no folder open.
pub(super) struct StartPage {
    pub(super) welcome: Entity<WelcomeItem>,
    /// Setting Glint up on the welcome page (no folder open): drawn instead of
    /// the welcome until it is done or skipped.
    pub(super) setup: Option<SetupPage>,
    /// Chats was asked for (⇧⌘A, Search Chats) in a window without a folder: the welcome page gives
    /// way to the islands, so the list can be seen.
    pub(super) chats_asked: bool,
}

/// What Glint says in the window.
pub(super) struct Notices {
    pub(super) notifications: Notifications,
    /// The kit's toasts of `notifications` on screen.
    pub(super) toasts: crate::notices::Toasts,
}

/// Saving the window's state, and closing the window.
pub(super) struct Closing {
    pub(super) save_task: Option<Task<()>>,
    pub(super) buffers_task: Option<Task<()>>,
    /// An unsaved-changes question is showing (close, quit, replacing the project).
    pub(super) asking: bool,
    pub(super) task: Option<Task<()>>,
}
