//! The workspace: one window's state and behavior.
//!
//! Layout (fleet-ux-spec §2): the title bar, then three panels (left, bottom,
//! right) around the editor area, then the info bar. Every island is a [`Pane`]
//! (tab strip + body). The editor area is a split tree ([`split::Member`]) of
//! panes with unlimited splits; panels are panes of tool instances. Tabs move
//! between any two panes by drag and drop or by command.
//!
//! The workspace routes everything: item events (open a file, close me, notify), pane events
//! (drops, focus, "+"), workspace actions (keymap, menus, the ⌘K Actions mode), panel toggles with
//! the focus rules of docs/DESIGN.md, maximize, small-window auto-collapse, persistence of the
//! layout per workspace and notifications.

mod agents;
mod chats;
mod closing;
mod crash_notice;
pub mod dev_tools;
pub(crate) mod editor_menu;
mod extension_code;
pub mod extension_commands;
pub(crate) mod extension_panels;
pub mod format;
pub(crate) mod front;
mod git_prompt;
mod github;
pub mod github_run;
pub mod github_sign_in;
pub(crate) mod integration;
pub(crate) use integration::not_available;
pub(crate) mod clone;
pub(crate) mod extensions_window;
mod file_views;
mod follow;

mod link_page;
pub(crate) mod links;
pub mod lint;
pub mod machines_page;
mod machines_setup;
/// The commands of the pairing pages.
pub use link_page::command_actions as link_page_commands;
mod locale;
pub mod lsp;
mod main_chat;
pub mod markdown_preview;
pub mod mcp;
mod notice_buttons;
pub mod pane;
mod perf;
mod preview;
pub mod profiles;
pub(crate) mod quick_fix;
mod render;
pub mod split;
mod state;
pub mod store_commands;
pub mod store_reviews;
mod title_menus;
mod trust;
pub mod windows;
mod work_window;
pub(crate) mod worktrees;

use self::extensions_window::ExtensionsWindow as _;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use glint_platform::num::saturate;
use glint_ui::picker::Picker;
use gpui_kit::{
    App, AppContext as _, Context, DismissEvent, Entity, EntityId, FocusHandle, Focusable,
    SharedString, Subscription, Task, WeakEntity, Window,
};

use glint_syntax::Symbol;

use glint_tools::onboarding::{Placement, Step};

use crate::layout::{self, PanelGeometry};
use glint_agent_ui::agent::AgentView;
use glint_base::config;
use glint_base::item::{ItemEvent, ItemHandle, OpenMode, OutlineEntry};
use glint_base::notifications::{Notification, Notifications};
use glint_base::persistence::{
    self, SerializedItem, SerializedMember, SerializedPane, SerializedPanel, WorkspaceLayout,
};
use glint_base::project::{self, ProjectState};
use glint_base::tools::{Dock, ToolContext, ToolId, ToolRegistry};
use glint_pickers::branches::{BranchOutcome, BranchPicker, BranchStart};
use glint_pickers::popup::{self, CommandPopup, PopupMode, PopupOutcome, PopupSources};
use glint_pickers::status_picker::{FileStatus, StatusChoice, StatusMenu, StatusPicker};
use glint_project_host::language_picker::{LanguageOutcome, LanguagePicker};
use glint_project_host::project_host::ProjectHost;
use glint_tabs::items::editor::EditorItem;
use glint_tabs::items::extension_page::{ExtensionPage, page_key};
use glint_tabs::items::extensions::{ExtensionsItem, ExtensionsList, Layout as ExtensionsLayout};
use glint_tabs::items::tools::{
    AgentItem, CommitItem, DiffItem, OnboardingItem, SettingsItem, WelcomeItem,
};
use glint_work::host::WorkHost;
use glint_work::host::work_asks::{WorkTasks as _, WorkYouTrack as _};
use pane::{DropTarget, Pane, PaneEvent, PaneKind};
use split::{Axis, Direction, Member, PaneId};

/// One panel.
pub struct DockState {
    /// Its pane.
    pub pane: Entity<Pane>,
    /// Shown (unless collapsed for lack of space).
    pub open: bool,
    /// Remembered size.
    pub size: f32,
    /// Tools to create the first time the panel opens.
    pending: Vec<ToolId>,
}

/// An island: an editor pane or a panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IslandRef {
    /// An editor-area pane.
    Editor(PaneId),
    /// A panel.
    Dock(Dock),
}

/// A closed tab ⇧⌘T brings back.
#[derive(Clone, Debug, PartialEq)]
enum Closed {
    /// A file's tab.
    File(PathBuf),
    /// An agent chat with a conversation: what it kept
    /// (`AgentView::saved_state`) and the island it was in.
    Chat {
        state: serde_json::Value,
        island: IslandRef,
    },
}

/// Closed tabs kept for ⇧⌘T.
const CLOSED_KEPT: usize = 50;

/// The tools whose panel tab shows only its icon while another tab is in front.
pub const PANEL_TABS_ICON_ONLY_KEY: &str = "glint.panelTabs.iconOnly";

/// Popovers anchored to the title bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overlay {
    /// The notification center.
    Notifications,
    /// The settings menu.
    SettingsMenu,
    /// Workspace name menu (open, recent).
    WorkspaceMenu,
    /// The application's menus, behind the title bar's ☰ (Windows and Linux, where
    /// the system has no menu bar).
    AppMenu,
}

/// Behavior switches (the real app enables everything; screenshots and tests
/// turn off disk access and animations).
#[derive(Clone, Copy, Debug)]
pub struct WorkspaceOptions {
    /// Watch the project for changes.
    pub watch: bool,
    /// Restore and save `layout.json`.
    pub persist: bool,
    /// Draw macOS traffic lights (headless screenshots have no native ones).
    pub fake_traffic_lights: bool,
    /// Draw this window chrome in the title bar instead of what the window has
    /// (headless screenshots of the Windows or Linux bar).
    pub chrome: Option<glint_ui::WindowChrome>,
    /// Animate popups.
    pub animate: bool,
    /// Glint runs for the first time: a window without a folder shows the setup
    /// page (theme, import) instead of the welcome page, a window with one the
    /// "Get Started" tab.
    pub first_run: bool,
}

impl Default for WorkspaceOptions {
    fn default() -> Self {
        Self {
            watch: true,
            persist: true,
            fake_traffic_lights: false,
            chrome: None,
            animate: true,
            first_run: false,
        }
    }
}

/// The setup shown on the welcome page, and its events.
struct SetupPage {
    item: Entity<OnboardingItem>,
    _subscription: Subscription,
}

struct PopupState {
    picker: Entity<Picker<CommandPopup>>,
    return_focus: Option<FocusHandle>,
    _subscription: Subscription,
}

struct LanguagePickerState {
    picker: Entity<Picker<LanguagePicker>>,
    return_focus: Option<FocusHandle>,
    _subscription: Subscription,
}

struct ThemePickerState {
    picker: Entity<Picker<glint_pickers::theme_picker::ThemePicker>>,
    return_focus: Option<FocusHandle>,
    _subscription: Subscription,
}

/// The palette's id of "Agent: <name>" for an added agent: this, then its id.
pub(crate) const USE_AGENT: &str = "glint.agent.use:";

struct ExtensionsPickerState {
    picker: Entity<ExtensionsList>,
    return_focus: Option<FocusHandle>,
    _subscription: Subscription,
}

struct SnippetPickerState {
    picker: Entity<Picker<glint_pickers::snippet_picker::SnippetPicker>>,
    return_focus: Option<FocusHandle>,
    _subscription: Subscription,
}

struct LocationsPickerState {
    picker: Entity<Picker<glint_pickers::locations_picker::LocationsPicker>>,
    return_focus: Option<FocusHandle>,
    _subscription: Subscription,
}

/// One of the info bar's menus (indentation, end of line, encoding), open.
struct StatusPickerState {
    picker: Entity<Picker<StatusPicker>>,
    return_focus: Option<FocusHandle>,
    /// The file the menu is about.
    document: gpui_kit::WeakEntity<glint_editor::Document>,
    _subscription: Subscription,
}

struct BranchPickerState {
    picker: Entity<Picker<BranchPicker>>,
    return_focus: Option<FocusHandle>,
    _subscription: Subscription,
    _load: Task<()>,
}

/// How the workspace shows a folder in the system's file manager.
pub type Reveal = std::rc::Rc<dyn Fn(&std::path::Path, &mut gpui_kit::App)>;

/// One window's workspace.
pub struct Workspace {
    project: Option<Entity<ProjectState>>,
    center: Member,
    panes: BTreeMap<PaneId, Entity<Pane>>,
    docks: [DockState; 3],
    active_pane: PaneId,
    last_island: IslandRef,
    /// The chats that follow their agent into this window.
    follow: follow::FollowState,
    /// The panel's Extensions view, kept when its tool is closed: it opens
    /// again as it was left.
    extensions_kept: Option<Entity<ExtensionsList>>,
    maximized: Option<IslandRef>,
    /// The window's own folder's tasks, for the Work tool and the task panel.
    work: WorkHost,
    /// The MCP Servers window and dialogs.
    mcp: mcp::McpState,
    profiles: profiles::ProfilesState,
    /// The Machines page and what is known of the machines.
    machines: machines_page::MachinesState,
    next_pane: PaneId,
    options: WorkspaceOptions,
    focus: FocusHandle,
    config_version: u64,
    pane_subscriptions: HashMap<PaneId, Vec<Subscription>>,
    /// Panels hidden by ⇧⌘Esc (restored by the next ⇧⌘Esc).
    hidden_panels: Option<[bool; 3]>,
    /// Shows a folder in the system's file manager (a stand-in in tests, whose platform
    /// has none).
    reveal: Reveal,
    empty_outline: std::sync::Arc<[Symbol]>,
    /// Popup open latencies (action → first painted frame), most recent last.
    pub popup_latencies: Vec<Duration>,
    /// The pickers, dialogs and menus over the window, and what each was opened for.
    popups: state::Popups,
    /// The project whose main chat the window has, by its main checkout.
    main_project: Option<PathBuf>,
    /// The main chat's `list_tasks`, answered once the tasks are read.
    main_chat_asks: Vec<glint_agent::children::server::Request>,
    /// What the window has of its folder, and of the folders of the guest tabs.
    folder: state::Folder,
    /// Language tooling: linters, formatters, language servers, links in code.
    tooling: state::Tooling,
    /// Git and GitHub.
    git: state::GitState,
    /// What was used last.
    recents: state::Recents,
    /// The page of a window with no folder open.
    start: state::StartPage,
    /// What Glint says in the window.
    notices: state::Notices,
    /// Saving the window's state, and closing the window.
    closing: state::Closing,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// What a choice of the info bar's menus did to a document.
pub(crate) struct StatusDone {
    /// What to say.
    pub say: Option<Notification>,
    /// The document is saved now ("Save with Encoding").
    pub save: bool,
    /// Something changed: the editors take their options again.
    pub changed: bool,
}

/// Does to `document` what one of the info bar's menus chose, in whichever window.
pub(crate) fn apply_status_to(
    choice: StatusChoice,
    document: &Entity<glint_editor::Document>,
    cx: &mut App,
) -> StatusDone {
    use glint_text::IndentStyle;
    let mut save = false;
    match choice {
        StatusChoice::IndentSpaces(size) => document.update(cx, |doc, cx| {
            doc.set_indentation(IndentStyle::Spaces(size), None, cx)
        }),
        StatusChoice::IndentTabs(size) => document.update(cx, |doc, cx| {
            doc.set_indentation(IndentStyle::Tabs, Some(size), cx)
        }),
        StatusChoice::TabSize(size) => document.update(cx, |doc, cx| doc.set_tab_size(size, cx)),
        StatusChoice::DetectIndentation => {
            document.update(cx, |doc, cx| {
                doc.detect_indentation(cx);
            });
        }
        StatusChoice::ConvertToSpaces => document.update(cx, |doc, cx| {
            let width = doc.tab_size();
            doc.convert_indentation(IndentStyle::Spaces(width), cx)
        }),
        StatusChoice::ConvertToTabs => {
            document.update(cx, |doc, cx| doc.convert_indentation(IndentStyle::Tabs, cx))
        }
        StatusChoice::TrimTrailingWhitespace => {
            document.update(cx, |doc, cx| doc.trim_trailing_whitespace(cx))
        }
        StatusChoice::LineEnding(ending) => {
            document.update(cx, |doc, cx| doc.set_line_ending(ending, cx))
        }
        StatusChoice::Reopen(encoding) => {
            // The bytes on disk are read again: what was typed and not
            // saved would go. VS Code asks for a save first, too.
            if document.read(cx).is_dirty() {
                return StatusDone {
                    say: Some(Notification::warning("Save the file first").message(
                        "Reopening with another encoding reads the file from disk again; \
                         the unsaved changes would be lost.",
                    )),
                    save: false,
                    changed: false,
                };
            }
            document.update(cx, |doc, cx| doc.reopen_with_encoding(encoding, cx));
        }
        StatusChoice::SaveWith(encoding) => {
            // What the encoding cannot write is asked about by the save.
            document.update(cx, |doc, cx| doc.set_encoding(encoding, cx));
            // "Save with Encoding" saves: the file is in it from now on.
            save = document.read(cx).path().is_some();
        }
    }
    StatusDone {
        say: None,
        save,
        changed: true,
    }
}

/// Language Mode's pick done to `document`: what to say, and whether the editors take their
/// options again (a new association). Configure … Language Based Settings is the window's.
pub(crate) fn apply_language_to(
    outcome: LanguageOutcome,
    document: &Entity<glint_editor::Document>,
    root: Option<&Path>,
    cx: &mut App,
) -> (Option<Notification>, bool) {
    let path = document.read(cx).path().map(Path::to_path_buf);
    match outcome {
        LanguageOutcome::Choose(language) => match &path {
            Some(path) => {
                glint_project_host::language::choose_id(path, Some(&language), cx);
                glint_project_host::language::apply_in(document, root, cx);
            }
            // An untitled document has no file to remember it for.
            None => {
                let grammar = glint_base::extensions::grammars(root, cx)
                    .into_iter()
                    .find(|g| g.language.id == language)
                    .map(|g| g.language.clone());
                document.update(cx, |doc, cx| {
                    doc.set_language_mode(glint_syntax::LanguageId::from_id(&language), grammar, cx)
                });
            }
        },
        LanguageOutcome::AutoDetect => {
            if let Some(path) = &path {
                glint_project_host::language::choose(path, None, cx);
                glint_project_host::language::apply_in(document, root, cx);
            }
        }
        LanguageOutcome::Associate { pattern, language } => {
            let mut associations = config::settings(cx).files.associations.clone();
            associations.insert(pattern, language);
            let value = serde_json::to_value(associations).unwrap_or_default();
            match config::write_user_setting("files.associations", value, cx) {
                Ok(()) => {
                    // The association decides now, not an earlier choice.
                    if let Some(path) = &path {
                        glint_project_host::language::choose(path, None, cx);
                    }
                    glint_project_host::language::apply_in(document, root, cx);
                    return (None, true);
                }
                Err(error) => {
                    let say = Notification::error("Cannot save the file association")
                        .message(format!("settings.json was left unchanged: {error}"));
                    return (Some(say), false);
                }
            }
        }
        LanguageOutcome::ConfigureSettings(_) => {}
    }
    (None, false)
}

/// What a picker calls with its result ([`Workspace::taking`]).
type Then<T> = std::rc::Rc<dyn Fn(T, &mut Window, &mut App)>;

impl Workspace {
    /// A function that hands what it is given to `then` on this workspace: what a picker calls
    /// with its result, so that it need not know the window it is in. It does nothing once the
    /// window is gone.
    pub(crate) fn taking<T: 'static>(
        then: impl Fn(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        cx: &Context<Self>,
    ) -> Then<T> {
        let workspace = cx.entity().downgrade();
        std::rc::Rc::new(move |result, window, cx| {
            workspace
                .update(cx, |workspace, cx| then(workspace, result, window, cx))
                .ok();
        })
    }

    /// A workspace on `root` (the welcome page without one).
    pub fn new(
        root: Option<PathBuf>,
        options: WorkspaceOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let recent = persistence::load_recent();
        let welcome = cx.new(|cx| WelcomeItem::new(&recent, window, cx));
        let welcome_sub = cx.subscribe_in(
            &welcome,
            window,
            |this, _, event: &ItemEvent, window, cx| {
                this.on_item_event(None, event.clone(), window, cx)
            },
        );
        let config_sub = cx.observe_global_in::<config::AppConfig>(window, |this, window, cx| {
            this.on_config_changed(window, cx);
            if glint_base::panel::active(cx) {
                this.panel_settings_changed(window, cx);
            }
        });
        // Esc closes the menus this window draws over everything, wherever the
        // keyboard is (glint_ui::escape).
        glint_ui::escape::register(cx.weak_entity(), window, cx, |this, window, cx| {
            this.close_top_layer(window, cx)
        });
        // ⌘+ / ⌘− zoom the whole window (VS Code's window zoom).
        crate::zoom::apply(window, cx);
        let zoom_sub = cx.observe_global_in::<crate::zoom::Zoom>(window, |_, window, cx| {
            crate::zoom::apply(window, cx);
            cx.notify();
        });
        // ⌥Z re-wraps every editor of the window.
        let wrap_sub = cx.observe_global::<glint_base::word_wrap::WordWrapToggle>(|this, cx| {
            this.apply_text_options(cx);
        });
        // The agents' limits in the status bar follow the app's numbers.
        let usage_sub = cx.observe_global::<glint_agent_ui::agent::usage::UsageState>(|_, cx| {
            cx.notify();
        });
        // Files may have changed while another app had focus.
        let activation_sub = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.check_documents_on_disk(cx);
                // The project window used last: where the Agents window opens the app's own pages.
                glint_base::windows::note_used(window.window_handle(), cx);
            }
            // A chat in sight follows its pull request only while the window is active.
            cx.notify();
        });
        // The toasts on screen follow the notifications, whoever changes them.
        let toasts_sub = cx.observe(&cx.entity(), |this, _, cx| {
            this.notices.toasts.sync(&this.notices.notifications, cx);
            this.settle_extension_questions(cx);
        });
        // What had the keyboard is no longer drawn, so no key would find its command. Tab reaches
        // a toast and the bell's list: after them the editor has the keyboard again (while the
        // list is open, the list keeps it), and so it has after a panel that was hidden under a
        // popup, which gives the keyboard back to it. After anything else (a tab that closed under
        // a popup, one that another tab covers) the window itself has it: its keys work, and
        // nothing goes into a text unasked.
        let lost_sub = cx.on_focus_lost(window, |this, window, cx| {
            let of_a_hidden_panel = match this.last_island {
                IslandRef::Dock(dock) => !this.docks[dock.index()].open,
                IslandRef::Editor(_) => false,
            };
            let of_the_bells_list = window
                .focus_lost_restore_target(cx)
                .is_some_and(|target| this.notices.list_focus.contains(&target, window));
            if of_the_bells_list && this.popups.overlay == Some(Overlay::Notifications) {
                window.focus(&this.notices.in_list_focus, cx);
                return;
            }
            if of_a_hidden_panel
                || of_the_bells_list
                || this.notices.toasts.had_the_keyboard(window, cx)
            {
                this.focus_front(window, cx);
            } else {
                window.focus(&this.focus, cx);
            }
        });
        let mut next_pane = 1;
        let mut new_dock = |dock: Dock, cx: &mut Context<Self>| {
            let id = next_pane;
            next_pane += 1;
            DockState {
                pane: cx.new(|cx| Pane::new(id, PaneKind::Dock(dock), cx)),
                open: dock == Dock::Left,
                size: layout::limits(dock).default,
                pending: Vec::new(),
            }
        };
        let docks = [
            new_dock(Dock::Left, cx),
            new_dock(Dock::Bottom, cx),
            new_dock(Dock::Right, cx),
        ];
        let center_id = next_pane;
        next_pane += 1;
        let center_pane = cx.new(|cx| Pane::new(center_id, PaneKind::Editor, cx));
        let mut panes = BTreeMap::new();
        panes.insert(center_id, center_pane);
        let github = github::WorkspaceGitHub::new(None, window, cx);
        let host = ProjectHost::loose(options.persist, cx);
        let host_subscriptions = Self::hear_host(&host, window, cx);
        let mut lint = lint::LintWindow::default();
        lint.shared = host.read(cx).lint.shared.clone();
        let mut workspace = Self {
            popups: state::Popups::default(),
            main_project: None,
            main_chat_asks: Vec::new(),
            tooling: state::Tooling {
                lint,
                dev_tools: dev_tools::DevToolsState::default(),
                format: format::FormatState::default(),
                lsp: lsp::LspState::default(),
                readout: host.read(cx).lsp.readout.clone(),
                extension_questions: Default::default(),
                panel_extensions: HashSet::new(),
                file_views: Default::default(),
                links: links::LinksState::new(host.read(cx).links.places.clone()),
            },
            folder: state::Folder {
                host_subscriptions,
                documents: host.read(cx).documents().clone(),
                document_subscriptions: HashMap::new(),
                guests: HashMap::new(),
                front: Default::default(),
                project_subscription: None,
                revealed: None,
                host,
            },
            git: state::GitState {
                prompts: git_prompt::GitPrompts::default(),
                github,
                clone: clone::CloneState::new(options.persist),
                ops: Vec::new(),
                recent_branch: None,
            },
            recents: state::Recents {
                closed: Vec::new(),
                commands: Vec::new(),
                searches: Vec::new(),
                files: Vec::new(),
                editors: Vec::new(),
                markdown_editors: Vec::new(),
            },
            start: state::StartPage {
                welcome,
                setup: None,
                chats_asked: false,
            },
            notices: state::Notices {
                notifications: Notifications::default(),
                toasts: crate::notices::Toasts::new(cx),
                list_focus: cx.focus_handle(),
                in_list_focus: cx.focus_handle(),
            },
            closing: state::Closing {
                save_task: None,
                buffers_task: None,
                asking: false,
                task: None,
            },
            project: None,
            center: Member::Pane(center_id),
            panes,
            docks,
            active_pane: center_id,
            last_island: IslandRef::Editor(center_id),
            follow: follow::FollowState::default(),
            extensions_kept: None,
            maximized: None,
            work: WorkHost::new(window.window_handle()),
            mcp: mcp::McpState::default(),
            profiles: profiles::ProfilesState::default(),
            machines: machines_page::MachinesState::default(),
            next_pane,
            options,
            focus: cx.focus_handle(),
            config_version: 0,
            pane_subscriptions: HashMap::new(),
            hidden_panels: None,
            reveal: std::rc::Rc::new(|path, cx| cx.reveal_path(path)),
            empty_outline: std::sync::Arc::from(Vec::new()),
            popup_latencies: Vec::new(),
            _subscriptions: vec![
                welcome_sub,
                config_sub,
                zoom_sub,
                wrap_sub,
                usage_sub,
                extension_panels::watch(window, cx),
                activation_sub,
                toasts_sub,
                lost_sub,
            ],
        };
        for dock in Dock::ALL {
            let pane = workspace.docks[dock.index()].pane.clone();
            workspace.subscribe_pane(&pane, IslandRef::Dock(dock), window, cx);
        }
        let center = workspace.panes[&center_id].clone();
        workspace.subscribe_pane(&center, IslandRef::Editor(center_id), window, cx);
        workspace.pull_config_problems(cx);
        // An editor's save asks the workspace of its file to format it.
        // What extensions give (tools, formatters): a change in any window.
        workspace.follow_host_format(workspace.folder.host.clone().read(cx));
        workspace.watch_tools(cx);
        // Glint's own extensions: a change in any window.
        workspace.watch_glint_extensions(window, cx);
        match root {
            Some(root) => workspace.open_project(&root, window, cx),
            None if workspace.options.first_run => workspace.open_setup(window, cx),
            None => workspace.no_folder_layout(window, cx),
        }
        workspace
    }

    // ----- accessors -----

    /// The open project.
    pub fn project(&self) -> Option<&Entity<ProjectState>> {
        self.project.as_ref()
    }

    /// The host of the window's folder, or the window's own with no folder.
    pub fn host(&self) -> &Entity<ProjectHost> {
        &self.folder.host
    }

    /// Hears `host`: what it says is done here ([`Self::host_event`]), and the window draws
    /// again as it changes (what its servers are doing).
    pub(super) fn hear_host(
        host: &Entity<ProjectHost>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> [Subscription; 2] {
        [
            cx.subscribe_in(
                host,
                window,
                |this, host, event: &glint_project_host::project_host::HostEvent, window, cx| {
                    this.host_event(host, event, window, cx)
                },
            ),
            cx.observe(host, |_, _, cx| cx.notify()),
        ]
    }

    /// Before `path` opens here: when another folder's host has it open already (a worktree's file
    /// in the Agents window), this window takes that document, never a second one of the file.
    pub(super) fn join_holder(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if self.folder.documents.get(path).is_some() {
            return;
        }
        let Some(holder) =
            ProjectHost::holding_path(path, cx).filter(|host| *host != self.folder.host)
        else {
            return;
        };
        self.folder
            .documents
            .join(&holder.read(cx).documents().clone(), path);
        self.folder
            .guests
            .entry(holder.entity_id())
            .or_insert_with(|| Self::hear_host(&holder, window, cx));
    }

    /// The window in front, when it is another one than this: what a document or a folder's host
    /// asks is asked there when it shows them, where the person is.
    pub(crate) fn other_in_front(&self, cx: &Context<Self>) -> Option<Entity<Workspace>> {
        let this = cx.entity_id();
        let active = cx.active_window()?;
        windows::open_windows(cx)
            .into_iter()
            .find(|(handle, _)| *handle == active)
            .map(|(_, workspace)| workspace)
            .filter(|workspace| workspace.entity_id() != this)
    }

    /// The host that serves `document`: its folder's, the window's own when none does yet.
    pub(crate) fn host_of_document(
        &self,
        document: &Entity<glint_editor::Document>,
        cx: &App,
    ) -> Entity<ProjectHost> {
        ProjectHost::serving(document, cx).unwrap_or_else(|| self.folder.host.clone())
    }

    /// The host of the folder `path` is in: a guest's this window holds, else its own.
    pub(crate) fn host_of_path(&self, path: &Path, cx: &App) -> Entity<ProjectHost> {
        self.folder_of_path(path, cx)
            .and_then(|folder| self.guest_host(&folder))
            .unwrap_or_else(|| self.folder.host.clone())
    }

    /// Whether this window hears `host`: its own folder's, or one of another folder it
    /// shows something of.
    pub(crate) fn hears(&self, host: &Entity<ProjectHost>) -> bool {
        self.folder.host == *host
            || self.folder.guests.contains_key(&host.entity_id())
            || self.holds_guest(host)
    }

    /// The project root.
    pub fn root(&self, cx: &App) -> Option<PathBuf> {
        self.project
            .as_ref()
            .map(|p| p.read(cx).root().to_path_buf())
    }

    /// The editor split tree.
    pub fn center(&self) -> &Member {
        &self.center
    }

    /// An editor pane.
    pub fn pane(&self, id: PaneId) -> Option<&Entity<Pane>> {
        self.panes.get(&id)
    }

    /// The active (last focused) editor pane.
    pub fn active_pane(&self) -> &Entity<Pane> {
        match self.panes.get(&self.active_pane) {
            Some(pane) => pane,
            None => self.panes.values().next().unwrap_or(&self.docks[0].pane),
        }
    }

    /// A panel.
    pub fn dock(&self, dock: Dock) -> &DockState {
        &self.docks[dock.index()]
    }

    /// The maximized island.
    pub fn maximized(&self) -> Option<IslandRef> {
        self.maximized
    }

    /// Notifications.
    pub fn notifications(&self) -> &Notifications {
        &self.notices.notifications
    }

    /// The open popup.
    pub fn popup(&self) -> Option<&Entity<Picker<CommandPopup>>> {
        self.popups.popup.as_ref().map(|p| &p.picker)
    }

    /// Whether the first-run setup is still pending (finishing or skipping it,
    /// or closing its tab, ends it).
    pub fn is_first_run(&self) -> bool {
        self.options.first_run
    }

    /// The setup shown on the welcome page, if any.
    pub fn setup_page(&self) -> Option<&Entity<OnboardingItem>> {
        self.start.setup.as_ref().map(|setup| &setup.item)
    }

    /// The open title-bar popover.
    pub fn overlay(&self) -> Option<Overlay> {
        self.popups.overlay
    }

    /// The active editor item.
    pub fn active_item(&self, cx: &App) -> Option<Box<dyn ItemHandle>> {
        self.active_pane()
            .read(cx)
            .active_item()
            .map(|i| i.boxed_clone())
    }

    fn island_pane(&self, island: IslandRef) -> Option<Entity<Pane>> {
        match island {
            IslandRef::Editor(id) => self.panes.get(&id).cloned(),
            IslandRef::Dock(dock) => Some(self.docks[dock.index()].pane.clone()),
        }
    }

    fn pane_by_id(&self, id: PaneId, cx: &App) -> Option<(IslandRef, Entity<Pane>)> {
        if let Some(pane) = self.panes.get(&id) {
            return Some((IslandRef::Editor(id), pane.clone()));
        }
        Dock::ALL
            .into_iter()
            .find(|d| self.docks[d.index()].pane.read(cx).id() == id)
            .map(|d| (IslandRef::Dock(d), self.docks[d.index()].pane.clone()))
    }

    /// Whether the window shows its welcome page (or the first-run setup) in
    /// place of the islands: it has no folder and no tab open, and Chats was
    /// not asked for. A window without a folder still shows the tabs opened
    /// in it (an untitled file, Settings); the welcome page is back once they
    /// are closed.
    pub fn shows_welcome(&self, cx: &App) -> bool {
        self.project.is_none()
            && !self.start.chats_asked
            && self.center.panes().into_iter().all(|id| {
                self.panes
                    .get(&id)
                    .is_none_or(|pane| pane.read(cx).is_empty())
            })
    }

    /// Every pane with its island.
    pub fn all_panes(&self) -> Vec<(IslandRef, Entity<Pane>)> {
        let mut out: Vec<(IslandRef, Entity<Pane>)> = self
            .center
            .panes()
            .into_iter()
            .filter_map(|id| Some((IslandRef::Editor(id), self.panes.get(&id)?.clone())))
            .collect();
        for dock in Dock::ALL {
            out.push((IslandRef::Dock(dock), self.docks[dock.index()].pane.clone()));
        }
        out
    }

    // ----- project -----

    /// Opens `root` as this window's folder (replacing the current one). Unsaved
    /// tabs are asked about first, including untitled tabs of a window that has no
    /// folder yet (the new layout replaces every tab).
    pub fn open_project(&mut self, root: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if !self.dirty_items(cx).is_empty() {
            let ask = self.prepare_to_close(window, cx);
            let root = root.to_path_buf();
            cx.spawn_in(window, async move |this, cx| {
                if ask.await {
                    this.update_in(cx, |this, window, cx| {
                        this.open_project_now(&root, window, cx)
                    })
                    .ok();
                }
            })
            .detach();
            return;
        }
        self.open_project_now(root, window, cx);
    }

    fn open_project_now(&mut self, root: &Path, window: &mut Window, cx: &mut Context<Self>) {
        // The folder's host: the Agents window's, when it shows the folder already; else made now,
        // with the folder's project.
        let opened = ProjectHost::of_folder(root, self.options.watch, self.options.persist, cx)
            .and_then(|host| {
                let project = host.read(cx).project().cloned();
                project
                    .map(|project| (host, project))
                    .context("The folder has no project.")
            });
        match opened {
            Ok((host, project)) => self.set_project(host, project, window, cx),
            Err(error) => self.notify(
                Notification::error(format!("Cannot open {}", root.display()))
                    .message(error.to_string()),
                cx,
            ),
        }
    }

    fn set_project(
        &mut self,
        host: Entity<ProjectHost>,
        project: Entity<ProjectState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_now(cx);
        self.reset_islands(window, cx);
        let root = project.read(cx).root().to_path_buf();
        let sub = cx.subscribe_in(
            &project,
            window,
            |this, project, update: &project::ProjectUpdate, window, cx| match update {
                project::ProjectUpdate::Git => {
                    this.remember_branch(project.read(cx).git().head.clone(), cx);
                    this.refresh_git_views(cx);
                    // A branch may have moved: the tasks' branches and copies with it.
                    this.work_git_changed(cx);
                    cx.notify();
                }
                project::ProjectUpdate::Index(_) => cx.notify(),
                project::ProjectUpdate::Files(events) => {
                    this.check_panel_settings_files(events, window, cx);
                    this.on_files_changed(events, cx);
                }
                // Files git ignores: beyond the tree only an open one follows the disk, which
                // the folder's host does, and a worktree's task file the Work tool follows.
                project::ProjectUpdate::IgnoredFiles(events) => {
                    this.check_panel_settings_files(events, window, cx);
                    this.work_files_changed(events, cx);
                }
                project::ProjectUpdate::Repository => this.repository_replaced(cx),
                // The folder of agent worktrees may be another one, and a change in the
                // old watcher's last moments went with it.
                project::ProjectUpdate::Options => {
                    this.follow_worktree_files(cx);
                    this.check_documents_on_disk(cx);
                    cx.notify();
                }
            },
        );
        // The previous project's subscription goes with it, and its host, which ends unless
        // another window holds it.
        self.folder.project_subscription = Some(sub);
        self.project = Some(project);
        self.folder.documents = host.read(cx).documents().clone();
        self.tooling.readout = host.read(cx).lsp.readout.clone();
        self.tooling.links = links::LinksState::new(host.read(cx).links.places.clone());
        self.folder.host_subscriptions = Self::hear_host(&host, window, cx);
        self.tooling.lint.shared = host.read(cx).lint.shared.clone();
        self.follow_host_format(host.read(cx));
        self.folder.host = host;
        // What this window was asked to run unattended runs on the new host too.
        let (lint, format) = (self.tooling.lint.unattended, self.tooling.format.unattended);
        self.folder.host.update(cx, |host, cx| {
            if lint {
                host.lint_unattended(cx);
            }
            if format {
                host.format_unattended(cx);
            }
        });
        self.github_project_changed(cx);
        config::set_project_root(Some(&root), cx);
        self.tools_project_changed(cx);
        // What the last folder's main chat asked is not answered with this one's tasks.
        self.main_chat_asks.clear();
        self.work_project_changed(cx);
        if glint_base::panel::active(cx) {
            self.follow_worktree_files(cx);
        }
        self.refresh_panel_access(cx);
        // Another folder: its own linters and servers, its own trust. A host another window
        // already works with (the Agents window's) keeps its servers and findings.
        if !self.folder.host.read(cx).serves_documents() {
            self.folder.host.update(cx, |host, cx| host.lint_reset(cx));
            self.lsp_reset(cx);
        }
        let restored = self.options.persist && self.restore_layout(&root, window, cx);
        if !restored {
            self.default_layout(window, cx);
        }
        if let Some(setup) = self.start.setup.take() {
            // The setup begun on the welcome page goes on in a tab of the folder,
            // with every choice made so far.
            let item = setup.item;
            OnboardingItem::show_as(&item, Placement::Tab, Some(Step::Import), cx);
            self.add_onboarding_tab(Box::new(item), window, cx);
        } else if self.options.first_run {
            self.show_onboarding(window, cx);
        }
        let name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        window.set_window_title(&format!("{name} — glint"));
        if self.options.persist {
            self.git.recent_branch = None;
            // Keep the last known branch until git reports the current one.
            let absolute = std::path::absolute(&root).unwrap_or_else(|_| root.clone());
            let branch = persistence::load_recent()
                .into_iter()
                .find(|r| r.path == absolute)
                .and_then(|r| r.branch);
            match persistence::touch_recent(&root, branch) {
                Ok(recent) => self
                    .start
                    .welcome
                    .update(cx, |w, cx| w.set_recent(&recent, cx)),
                Err(error) => log::warn!("recent workspaces: {error}"),
            }
        }
        self.focus_editor(window, cx);
        self.offer_trust(cx);
        cx.notify();
    }

    fn reset_islands(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (_, pane) in self.all_panes() {
            let ids: Vec<EntityId> = pane
                .read(cx)
                .tabs()
                .iter()
                .map(|t| t.item.item_id())
                .collect();
            // Quietly: queued "emptied" events would close panes of the new layout.
            pane.update(cx, |pane, cx| {
                for id in ids {
                    pane.take_item_quiet(id);
                }
                cx.notify();
            });
        }
        let keep = self.active_pane;
        let extra: Vec<PaneId> = self
            .panes
            .keys()
            .copied()
            .filter(|id| *id != keep)
            .collect();
        for id in extra {
            self.panes.remove(&id);
            self.pane_subscriptions.remove(&id);
        }
        if !self.panes.contains_key(&keep) {
            let pane = self.new_editor_pane(window, cx);
            self.active_pane = pane;
        }
        self.center = Member::Pane(self.active_pane);
        self.clear_maximized(cx);
        for dock in &mut self.docks {
            dock.pending.clear();
        }
    }

    /// A window without a folder: Chats on the left, the one tool that needs no folder (every
    /// window has it). The welcome page hides it until a tab opens.
    fn no_folder_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = &mut self.docks[Dock::Left.index()];
        state.open = true;
        state.size = layout::limits(Dock::Left).default;
        state.pending = vec![ToolId::Chats];
        self.populate_dock(Dock::Left, window, cx);
    }

    fn default_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = config::settings(cx);
        let islands = settings.glint.island_layout();
        let lists = [&islands.left, &islands.bottom, &islands.right];
        for dock in Dock::ALL {
            let tools: Vec<ToolId> = lists[dock.index()]
                .iter()
                .filter_map(|t| ToolId::from_settings(*t))
                .collect();
            let state = &mut self.docks[dock.index()];
            state.open = dock == Dock::Left;
            state.size = layout::limits(dock).default;
            state.pending = tools;
        }
        self.populate_dock(Dock::Left, window, cx);
    }

    /// A tool's tab: the registry's, but Extensions, which shows what this
    /// window knows.
    fn build_tool(
        &mut self,
        tool: ToolId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Box<dyn ItemHandle>> {
        if tool == ToolId::Extensions {
            // One a window, as VS Code's view: a saved layout with two keeps one.
            return self
                .extensions_view(cx)
                .is_none()
                .then(|| self.new_extensions_tool(window, cx));
        }
        let ctx = self.tool_context(cx);
        let registry = cx.global::<ToolRegistry>().clone();
        registry.build(tool, &ctx, window, cx)
    }

    /// Creates the pending tools of a panel (the first time it is shown).
    fn populate_dock(&mut self, dock: Dock, window: &mut Window, cx: &mut Context<Self>) {
        let pending = std::mem::take(&mut self.docks[dock.index()].pending);
        if pending.is_empty() {
            return;
        }
        let pane = self.docks[dock.index()].pane.clone();
        for tool in pending {
            let Some(item) = self.build_tool(tool, window, cx) else {
                continue;
            };
            pane.update(cx, |pane, cx| {
                pane.add_item(item, false, None, false, window, cx);
            });
        }
        pane.update(cx, |pane, cx| pane.activate(0, cx));
        self.feed_tools(cx);
    }

    /// What tool constructors get.
    pub fn tool_context(&self, cx: &App) -> ToolContext {
        ToolContext {
            project: self.project.clone(),
            settings: config::settings(cx),
            github: Some(self.git.github.actions.clone()),
        }
    }

    // ----- panes -----

    fn new_editor_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) -> PaneId {
        let id = self.next_pane;
        self.next_pane += 1;
        let pane = cx.new(|cx| Pane::new(id, PaneKind::Editor, cx));
        self.subscribe_pane(&pane, IslandRef::Editor(id), window, cx);
        self.panes.insert(id, pane);
        id
    }

    fn subscribe_pane(
        &mut self,
        pane: &Entity<Pane>,
        island: IslandRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = pane.read(cx).id();
        // A tab's Open File History is dimmed for a file git does not track.
        let workspace = cx.entity().downgrade();
        pane.update(cx, |pane, _| {
            pane.set_in_git(std::rc::Rc::new(move |path, asking, cx| {
                workspace.upgrade().is_some_and(|workspace| {
                    workspace
                        .read(cx)
                        .tracks_in_git_beside(path, Some(asking), cx)
                })
            }))
        });
        // Above a new chat in a window with no folder: New Chat's project picker.
        if let IslandRef::Editor(_) = island {
            let workspace = cx.entity().downgrade();
            let picker = {
                let (weak, pane) = (workspace.clone(), pane.downgrade());
                // The chat in front of this island, not of the island in focus.
                let chat = std::rc::Rc::new(move |cx: &App| {
                    let item = pane.upgrade()?.read(cx).active_item()?;
                    let item = item.to_any_entity().downcast::<AgentItem>().ok()?;
                    Some(item.read(cx).tool().clone())
                });
                let pick: glint_tabs::chats::PickProject =
                    std::rc::Rc::new(move |chat, project, window, cx| {
                        weak.update(cx, |workspace, cx| {
                            workspace.pick_new_chat_project(chat, project, window, cx)
                        })
                        .ok();
                    });
                cx.new(|_| glint_tabs::chats::ProjectPicker::new(chat, pick))
            };
            pane.update(cx, |pane, _| {
                pane.set_above_body(std::rc::Rc::new(move |item, cx| {
                    let chat = item.to_any_entity().downcast::<AgentItem>().ok()?;
                    let chat = chat.read(cx).tool().clone();
                    let own = workspace.upgrade()?.read(cx).root(cx);
                    glint_tabs::chats::ProjectPicker::is_for(&chat, own.as_deref(), cx)
                        .then(|| picker.clone().into())
                }))
            });
        }
        let events = cx.subscribe_in(
            pane,
            window,
            move |this, _, event: &PaneEvent, window, cx| {
                this.on_pane_event(island, event.clone(), window, cx)
            },
        );
        let focus = pane.read(cx).focus_handle(cx);
        let focused = cx.on_focus_in(&focus, window, move |this, window, cx| {
            this.island_focused(island, window, cx)
        });
        self.pane_subscriptions.insert(id, vec![events, focused]);
    }

    fn island_focused(&mut self, island: IslandRef, window: &mut Window, cx: &mut Context<Self>) {
        // A menu or picker opened from a tab of another island takes the keyboard while it
        // is open; the island in focus stays.
        if glint_ui::escape::focus_is_in_popup(window) {
            return;
        }
        if let IslandRef::Editor(id) = island
            && self.panes.contains_key(&id)
        {
            let changed = self.active_pane != id;
            self.active_pane = id;
            if changed {
                self.note_active_editor(cx);
                self.sync_structure(cx);
                self.auto_reveal(cx);
                // A click into another island makes its Markdown editor the one
                // active last.
                self.markdown_follow(cx);
            }
        }
        self.last_island = island;
        // The task panel follows the tab in front of the focused island.
        self.sync_task(cx);
        // So does Chats' selection.
        self.sync_guests(window, cx);
        self.sync_chats_lists(cx);
        cx.notify();
    }

    fn on_pane_event(
        &mut self,
        island: IslandRef,
        event: PaneEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            PaneEvent::Item(id, event) => self.on_item_event(Some(id), event, window, cx),
            PaneEvent::Activated => {
                // Another tab picked where the followed files open stops following.
                if let IslandRef::Editor(id) = island
                    && self.follow_tab_picked(id, cx)
                {
                    self.stop_following(window, cx);
                }
                if matches!(island, IslandRef::Editor(id) if id == self.active_pane) {
                    self.note_active_editor(cx);
                    self.sync_structure(cx);
                    self.auto_reveal(cx);
                    self.markdown_follow(cx);
                }
                // A Problems tool opened since the linters last spoke.
                self.show_problems(cx);
                // A Work tool or a task panel opened, or another tab in front.
                self.feed_work(cx);
                self.sync_task(cx);
                // A guest folder no tab is of any more is let go, and Chats selects its chat.
                self.sync_guests(window, cx);
                self.sync_chats_lists(cx);
                self.schedule_save(cx);
                cx.notify();
            }
            // Every island's "+" opens the same window, the one ⌘P opens. A
            // terminal's shells are under the caret beside its "+".
            PaneEvent::AddClicked => self.toggle_popup(PopupMode::All, "", window, cx),
            // The shell picked beside "+": a terminal in the island it was
            // picked in.
            PaneEvent::NewTerminal(profile) => {
                let pane = self.island_pane(island);
                self.new_terminal_in(&profile, pane, window, cx)
            }
            PaneEvent::DefaultTerminal(profile) => self.set_default_terminal(&profile, cx),
            PaneEvent::Drop {
                item_id,
                from,
                target,
            } => self.move_item(item_id, from, island, target, window, cx),
            PaneEvent::Emptied => self.island_emptied(island, window, cx),
            PaneEvent::GivenKeyboard => {
                self.uncover(island, cx);
            }
            PaneEvent::ItemClosed {
                path,
                entity,
                in_front,
            } => {
                self.keep_keyboard(island, in_front, window, cx);
                if let Some(path) = path {
                    self.remember_closed(Closed::File(path));
                } else if let Ok(agent) = entity.clone().downcast::<AgentItem>() {
                    // A chat with a conversation comes back with it; a blank
                    // one has nothing to bring back.
                    let state = agent.read(cx).tool().read(cx).saved_state();
                    if AgentView::saved_session(&state).is_some() {
                        self.remember_closed(Closed::Chat { state, island });
                    }
                    self.end_there_if_closed(agent.read(cx).tool().clone(), cx);
                }
                if entity.downcast::<OnboardingItem>().is_ok() {
                    self.finish_onboarding();
                }
                self.prune_documents(cx);
                // Its linters and language server forget it (the host's).
                self.lsp_prune(cx);
                // Its folder's, when it was the last tab of a guest folder here.
                self.sync_guests(window, cx);
                self.schedule_save(cx);
            }
            PaneEvent::ToggleMaximize => {
                self.last_island = island;
                self.toggle_maximize(window, cx);
            }
            PaneEvent::TabAction(item_id, action) => {
                self.tab_action(island, item_id, action, window, cx)
            }
            PaneEvent::ConfirmClose(item_id, question) => {
                self.confirm_close(island, item_id, question, window, cx)
            }
            PaneEvent::RunCommand(id) => self.run_workspace_command(&id, window, cx),
            PaneEvent::OpenFiles(paths) => {
                // In the island they were dropped on; folders stay in the tree.
                if let IslandRef::Editor(id) = island {
                    self.active_pane = id;
                }
                for path in paths.iter().filter(|path| path.is_file()) {
                    self.open_path(
                        path,
                        glint_base::item::OpenMode::Permanent,
                        None,
                        window,
                        cx,
                    );
                }
            }
        }
    }

    fn island_emptied(&mut self, island: IslandRef, window: &mut Window, cx: &mut Context<Self>) {
        // It can have tabs again by now: a layout that comes back closes the window's own tabs and
        // opens its tabs in one go, and this comes after both.
        let pane = self.island_pane(island);
        if pane.is_some_and(|pane| !pane.read(cx).is_empty()) {
            return;
        }
        match island {
            IslandRef::Editor(id) => {
                if self.center.panes().len() > 1 && self.center.remove(id) {
                    self.panes.remove(&id);
                    self.pane_subscriptions.remove(&id);
                    if self.maximized == Some(island) {
                        self.clear_maximized(cx);
                    }
                    if self.active_pane == id {
                        self.active_pane = self.center.panes().first().copied().unwrap_or(id);
                        let pane = self.active_pane().clone();
                        pane::focus(&pane, window, cx);
                    }
                }
            }
            IslandRef::Dock(dock) => {
                // An empty panel closes itself.
                let had_focus = self.docks[dock.index()]
                    .pane
                    .read(cx)
                    .focus_handle(cx)
                    .contains_focused(window, cx);
                self.docks[dock.index()].open = false;
                if self.maximized == Some(island) {
                    self.clear_maximized(cx);
                }
                if had_focus {
                    self.focus_front(window, cx);
                }
            }
        }
        self.schedule_save(cx);
        cx.notify();
    }

    /// Asks before a terminal chat's tab closes while its program runs: End closes it, which ends
    /// the program. `false`: the tab is no such chat's.
    fn confirm_end_program(
        &mut self,
        island: IslandRef,
        item_id: EntityId,
        question: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(pane) = self.island_pane(island) else {
            return false;
        };
        let is_terminal_chat = pane
            .read(cx)
            .tabs()
            .iter()
            .find(|tab| tab.item.item_id() == item_id)
            .and_then(|tab| tab.item.to_any_entity().downcast::<AgentItem>().ok())
            .is_some_and(|item| item.read(cx).tool().read(cx).is_terminal());
        if !is_terminal_chat {
            return false;
        }
        let locale = glint_ui::locale(cx);
        let end = glint_l10n::tr!(locale, "End");
        let cancel = glint_l10n::tr!(locale, "Cancel");
        let detail = glint_l10n::tr!(locale, "The program ends with its chat.");
        let answer = window.prompt(
            gpui_kit::PromptLevel::Warning,
            question,
            Some(detail),
            &[end, cancel],
            cx,
        );
        cx.spawn_in(window, async move |_, cx| {
            if let Ok(0) = answer.await {
                cx.update(|_, cx| pane.update(cx, |pane, cx| pane.take_item(item_id, cx)))
                    .ok();
            }
        })
        .detach();
        true
    }

    fn confirm_close(
        &mut self,
        island: IslandRef,
        item_id: EntityId,
        question: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(finished) = self.finish_view_input(item_id, cx) {
            cx.spawn_in(window, async move |this, cx| {
                if finished.await.is_ok() {
                    this.update(cx, |this, cx| {
                        if let Some(pane) = this.island_pane(island) {
                            pane.update(cx, |pane, cx| pane.close_item(item_id, cx));
                        }
                    })
                    .ok();
                }
            })
            .detach();
            return;
        }
        // Another split still shows the same document: nothing is lost by closing
        // this one (VS Code asks only when the last editor of a dirty file closes).
        if self.another_view_shows_document(item_id, cx) {
            if let Some(pane) = self.island_pane(island) {
                pane.update(cx, |p, cx| p.take_item(item_id, cx));
            }
            return;
        }
        // A terminal chat's running program: End or Cancel.
        if self.confirm_end_program(island, item_id, &question, window, cx) {
            return;
        }
        let answer = window.prompt(
            gpui_kit::PromptLevel::Warning,
            &question,
            Some("Your changes will be lost if you don't save them."),
            &["Save", "Don't Save", "Cancel"],
            cx,
        );
        let Some(pane) = self.island_pane(island) else {
            return;
        };
        cx.spawn_in(window, async move |_, cx| {
            let Ok(choice) = answer.await else { return };
            cx.update(|window, cx| {
                let item = pane
                    .read(cx)
                    .tabs()
                    .iter()
                    .find(|t| t.item.item_id() == item_id)
                    .map(|t| t.item.boxed_clone());
                match choice {
                    0 => {
                        if let Some(item) = item {
                            let save = item.save(window, cx);
                            let pane = pane.clone();
                            window
                                .spawn(cx, async move |cx| {
                                    if save.await.is_ok() {
                                        cx.update(|_, cx| {
                                            pane.update(cx, |p, cx| p.take_item(item_id, cx))
                                        })
                                        .ok();
                                    }
                                })
                                .detach();
                        }
                    }
                    1 => {
                        pane.update(cx, |p, cx| p.take_item(item_id, cx));
                        closing::discard_edits(item.as_slice(), cx);
                    }
                    _ => {}
                }
            })
            .ok();
        })
        .detach();
    }

    /// Whether an editor tab other than `item_id` shows the document of `item_id`.
    fn another_view_shows_document(&self, item_id: EntityId, cx: &App) -> bool {
        // The file's document: an editor's, a view's, or a working-tree diff's.
        let item = self
            .island_of(item_id, cx)
            .map(|(_, pane, index)| pane.read(cx).tabs()[index].item.boxed_clone());
        let Some(document) =
            item.and_then(|item| glint_tabs::items::editor::document_of(item.as_ref(), cx))
        else {
            return false;
        };
        // Any other view of it, in this window or another (the Agents window's).
        pane::tabs_showing(&document, cx)
            .iter()
            .any(|id| *id != item_id)
    }

    fn tab_action(
        &mut self,
        island: IslandRef,
        item_id: EntityId,
        action: pane::TabAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use pane::TabAction;
        let Some(source) = self.island_pane(island) else {
            return;
        };
        let from = source.read(cx).id();
        let ids: Vec<EntityId> = source
            .read(cx)
            .tabs()
            .iter()
            .map(|t| t.item.item_id())
            .collect();
        match action {
            TabAction::Close => {
                source.update(cx, |pane, cx| pane.close_item(item_id, cx));
            }
            TabAction::CloseOthers | TabAction::CloseAll => {
                for id in ids {
                    if action == TabAction::CloseAll || id != item_id {
                        source.update(cx, |pane, cx| pane.close_item(id, cx));
                    }
                }
            }
            TabAction::CloseSaved => {
                let saved: Vec<EntityId> = source
                    .read(cx)
                    .tabs()
                    .iter()
                    .filter(|t| !t.item.is_dirty(cx))
                    .map(|t| t.item.item_id())
                    .collect();
                for id in saved {
                    source.update(cx, |pane, cx| pane.close_item(id, cx));
                }
            }
            TabAction::SplitRight | TabAction::SplitDown => {
                let direction = if action == TabAction::SplitRight {
                    Direction::Right
                } else {
                    Direction::Down
                };
                if let (IslandRef::Editor(id), Some(ix)) =
                    (island, source.read(cx).index_of(item_id))
                {
                    self.active_pane = id;
                    source.update(cx, |pane, cx| pane.activate(ix, cx));
                    self.split(direction, window, cx);
                } else {
                    let anchor = self.active_pane;
                    self.move_item(
                        item_id,
                        from,
                        IslandRef::Editor(anchor),
                        DropTarget::Split(direction),
                        window,
                        cx,
                    );
                }
            }
            TabAction::MoveTo(dock) => self.move_item(
                item_id,
                from,
                IslandRef::Dock(dock),
                DropTarget::Center,
                window,
                cx,
            ),
            TabAction::MoveToEditor => {
                let anchor = self.active_pane;
                self.move_item(
                    item_id,
                    from,
                    IslandRef::Editor(anchor),
                    DropTarget::Center,
                    window,
                    cx,
                )
            }
            TabAction::OpenFileHistory => {
                let path = source
                    .read(cx)
                    .tabs()
                    .iter()
                    .find(|t| t.item.item_id() == item_id)
                    .and_then(|t| t.item.project_path(cx));
                if let Some(path) = path
                    && self.tracks_in_git(&path, cx)
                {
                    self.open_file_history(&path, window, cx);
                }
            }
            TabAction::IconOnly(icon_only) => {
                let tool = source
                    .read(cx)
                    .tabs()
                    .iter()
                    .find(|t| t.item.item_id() == item_id)
                    .and_then(|t| t.item.tool_id(cx));
                if let Some(tool) = tool {
                    let all = glint_base::tools::ToolId::ALL.map(glint_base::tools::ToolId::as_str);
                    let ids = config::settings(cx).workbench.panel_tabs_icon_only_with(
                        tool.as_str(),
                        icon_only,
                        &all,
                    );
                    if let Err(err) = config::write_user_setting(
                        PANEL_TABS_ICON_ONLY_KEY,
                        serde_json::json!(ids),
                        cx,
                    ) {
                        log::warn!("cannot write {PANEL_TABS_ICON_ONLY_KEY}: {err:#}");
                    }
                    // Every pane draws its tabs again with the new setting.
                    cx.refresh_windows();
                }
            }
            TabAction::RevealInFiles => {
                let path = source
                    .read(cx)
                    .tabs()
                    .iter()
                    .find(|t| t.item.item_id() == item_id)
                    .and_then(|t| t.item.project_path(cx));
                if let Some(path) = path {
                    self.reveal_in_files(&path, window, cx);
                }
            }
        }
        cx.notify();
    }

    // ----- item events -----

    fn on_item_event(
        &mut self,
        item: Option<EntityId>,
        event: ItemEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Typing in an editor, or moving its caret by hand, stops following.
        if let (Some(item), ItemEvent::Changed | ItemEvent::StatusChanged) = (item, &event)
            && self.follow_moved_in_editor(item, window, cx)
        {
            self.stop_following(window, cx);
        }
        match event {
            ItemEvent::Changed | ItemEvent::StatusChanged => {
                let active_editor = self.active_editor(cx).map(|e| e.entity_id());
                if item.is_some() && item == active_editor {
                    self.sync_structure(cx);
                    // A file read since it opened may turn out to be Markdown.
                    self.markdown_follow(cx);
                }
                cx.notify()
            }
            ItemEvent::Request(request) => self.on_request(item, request, window, cx),
            ItemEvent::OpenPath {
                path,
                mode,
                position,
            } => {
                self.open_path(&path, mode, position, window, cx);
            }
            ItemEvent::Pin => self.schedule_save(cx),
            ItemEvent::CloseRequested => {
                if let Some(item) = item {
                    self.close_item(item, window, cx);
                }
            }
            ItemEvent::Notify(notification) => self.notify(notification, cx),
            ItemEvent::FocusEditor => self.focus_editor(window, cx),
            ItemEvent::OpenWorkspace(path) => self.open_workspace(path, window, cx),
            ItemEvent::RunCommand(id) => self.run_command(&id, window, cx),
            ItemEvent::ContextMenu(position) => {
                if let Some(item) = item {
                    self.open_editor_menu(item, position, window, cx);
                }
            }
            ItemEvent::Editor(event) => {
                // Links in code first: a path opens without a server.
                if let Some(item) = item
                    && !self.links_editor_event(item, &event, window, cx)
                {
                    self.lsp_editor_event(item, event, window, cx);
                }
            }
        }
    }

    /// Closes an item wherever it is, without the unsaved-changes question (the
    /// item asked to close itself). User closes go through [`Pane::close_item`].
    pub fn close_item(&mut self, item_id: EntityId, _window: &mut Window, cx: &mut Context<Self>) {
        for (_, pane) in self.all_panes() {
            if pane.read(cx).index_of(item_id).is_some() {
                // `take_item` emits `ItemClosed` (the keyboard, ⇧⌘T history, onboarding flag).
                pane.update(cx, |pane, cx| pane.take_item(item_id, cx));
                break;
            }
        }
        self.schedule_save(cx);
        cx.notify();
    }

    /// A tab of `island` closed. The tab in front now has the keyboard if the closed one had it: it
    /// would stay with a view that is no longer drawn, and no key would find its command. It has it
    /// too if the island itself did, which a press on a tab's × gives it to, or nothing at all.
    fn keep_keyboard(
        &self,
        island: IslandRef,
        was_in_front: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let had_it = self.island_pane(island).is_some_and(|pane| {
            let pane = pane.read(cx).focus_handle(cx);
            if was_in_front {
                pane.contains_focused(window, cx)
            } else {
                pane.is_focused(window)
            }
        });
        if had_it || window.focused(cx).is_none() {
            self.focus_island(island, window, cx);
        }
    }

    /// Gives the keyboard to the tab in front of `island`, or to the empty island: a panel then
    /// closes and passes it to the editor. A window with no folder does not draw an empty editor:
    /// the window itself has the keyboard there.
    fn focus_island(&self, island: IslandRef, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.island_pane(island) else {
            return;
        };
        let is_editor = matches!(island, IslandRef::Editor(_));
        if is_editor && self.project.is_none() && pane.read(cx).is_empty() {
            window.focus(&self.focus, cx);
        } else {
            pane::focus(&pane, window, cx);
        }
    }

    /// Keeps a closed tab for ⇧⌘T: once, the last one closed on top.
    fn remember_closed(&mut self, closed: Closed) {
        let same = |other: &Closed| match (other, &closed) {
            (Closed::File(a), Closed::File(b)) => a == b,
            (Closed::Chat { state: a, .. }, Closed::Chat { state: b, .. }) => {
                AgentView::saved_session(a) == AgentView::saved_session(b)
            }
            _ => false,
        };
        self.recents.closed.retain(|other| !same(other));
        self.recents.closed.push(closed);
        if self.recents.closed.len() > CLOSED_KEPT {
            self.recents.closed.remove(0);
        }
    }

    /// ⇧⌘T: brings back the tab closed last — a file's, or an agent chat with
    /// its conversation, where it was.
    pub fn reopen_closed_item(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.recents.closed.pop() {
            Some(Closed::File(path)) => self.open_path(
                &path,
                glint_base::item::OpenMode::Permanent,
                None,
                window,
                cx,
            ),
            Some(Closed::Chat { state, island }) => {
                self.reopen_agent_chat(&state, island, window, cx)
            }
            None => {}
        }
    }

    /// Shows the chat `state` describes: in the tab that has it already, else
    /// in a blank chat of the island it was in, else in a new tab there (the
    /// agent's panel when that island is gone).
    fn reopen_agent_chat(
        &mut self,
        state: &serde_json::Value,
        island: IslandRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let session = AgentView::saved_session(state);
        let agents = self.items_of::<AgentItem>(cx);
        if let Some(open) = agents
            .iter()
            .find(|agent| agent.read(cx).tool().read(cx).known_session() == session)
        {
            self.focus_item(open.entity_id(), window, cx);
            return;
        }
        // Running still in another window (its tab here was closed, there it was not): the same
        // chat comes back as the tab, not a second process.
        if let Some(chat) = live_chat_for(state, cx.entity_id(), cx) {
            self.show_chat(chat, window, cx);
            return;
        }
        let island = match island {
            IslandRef::Editor(id) if self.panes.contains_key(&id) => island,
            IslandRef::Dock(_) => island,
            IslandRef::Editor(_) => IslandRef::Dock(
                cx.global::<glint_base::tools::ToolRegistry>()
                    .get(ToolId::Agent)
                    .map_or(ToolId::Agent.default_dock(), |tool| tool.dock),
            ),
        };
        if let IslandRef::Dock(dock) = island {
            self.docks[dock.index()].open = true;
            self.populate_dock(dock, window, cx);
        }
        let Some(pane) = self.island_pane(island) else {
            return;
        };
        let blank = self.items_of::<AgentItem>(cx).into_iter().find(|agent| {
            pane.read(cx).index_of(agent.entity_id()).is_some()
                && agent.read(cx).tool().read(cx).takes_a_chat()
        });
        let item = match blank {
            Some(item) => item,
            None => {
                let ctx = self.tool_context(cx);
                let item = cx.new(|cx| AgentItem::new(&ctx, window, cx));
                let boxed = Box::new(item.clone()) as Box<dyn ItemHandle>;
                pane.update(cx, |pane, cx| {
                    pane.add_item(boxed, false, None, true, window, cx);
                });
                item
            }
        };
        let view = item.read(cx).tool().clone();
        view.update(cx, |view, cx| view.restore_state(state, cx));
        self.focus_item(item.entity_id(), window, cx);
        self.schedule_save(cx);
        cx.notify();
    }

    fn finish_onboarding(&mut self) {
        if self.options.persist
            && let Err(error) = persistence::update_flags(|flags| flags.onboarding_done = true)
        {
            log::warn!("state.json: {error}");
        }
        self.options.first_run = false;
    }

    /// Opens (or focuses) a file.
    pub fn open_path(
        &mut self,
        path: &Path,
        mode: OpenMode,
        position: Option<(u32, u32)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_path_in(path, mode, position, None, window, cx);
    }

    /// [`Self::open_path`] into the editor pane `target` (the active one when `None`). With a
    /// target, the keyboard stays where it is and the active pane does not change (following the
    /// agent). The pane and the tab the file is in.
    pub(crate) fn open_path_in(
        &mut self,
        path: &Path,
        mode: OpenMode,
        position: Option<(u32, u32)>,
        target: Option<PaneId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(PaneId, EntityId)> {
        let focus = target.is_none();
        let preview_enabled = config::settings(cx).workbench.enable_preview;
        let mode = if preview_enabled {
            mode
        } else {
            OpenMode::Permanent
        };
        // Already open in an editor pane? (Any spelling of the file: a symlink or `..`
        // path finds the tab of the same document.)
        let open_document = self.folder.documents.get(path).map(|(d, _)| d.entity_id());
        let found = |shows_place: bool, cx: &App| {
            self.center.panes().into_iter().find_map(|id| {
                let pane = self.panes.get(&id)?;
                let ix = pane.read(cx).tabs().iter().position(|t| {
                    let shown = t.item.project_path(cx).as_deref() == Some(path)
                        || open_document
                            .is_some_and(|doc| Self::is_file_tab_of(t.item.as_ref(), doc, cx));
                    shown && (!shows_place || !file_views::shows_no_text(t.item.as_ref()))
                })?;
                Some((id, pane.clone(), ix))
            })
        };
        // A place in the file is for its text, also when a picture of it stands before the text.
        let text = position.and_then(|_| found(true, cx));
        if let Some((id, pane, ix)) = text.or_else(|| found(false, cx)) {
            let item = pane.read(cx).tabs()[ix].item.boxed_clone();
            pane.update(cx, |pane, cx| {
                pane.activate(ix, cx);
                if mode == OpenMode::Permanent {
                    pane.pin(item.item_id(), cx);
                }
            });
            if focus {
                self.active_pane = id;
            }
            if let Some((line, column)) = position {
                item.navigate_to(line, column, window, cx);
            }
            self.after_open(path, &pane, mode, focus, window, cx);
            return Some((id, item.item_id()));
        }
        let item = self.new_file_item(path, window, cx);
        if let Some((line, column)) = position {
            item.navigate_to(line, column, window, cx);
        }
        let item_id = item.item_id();
        let pane_id = target
            .filter(|id| self.panes.contains_key(id))
            .unwrap_or(self.active_pane);
        let pane = match self.panes.get(&pane_id) {
            Some(pane) => pane.clone(),
            None => self.active_pane().clone(),
        };
        let preview = mode == OpenMode::Preview;
        let replace = preview
            .then(|| pane.read(cx).preview_index())
            .flatten()
            .map(|ix| (ix, pane.read(cx).tabs()[ix].item.item_id()));
        pane.update(cx, |pane, cx| {
            let index = match replace {
                Some((ix, old)) => {
                    // A replaced preview is not a close (no ⇧⌘T entry); the
                    // new item fills the slot right away.
                    pane.take_item_quiet(old);
                    Some(ix)
                }
                None => Some(pane.active_index() + 1),
            };
            pane.add_item(item, preview, index, true, window, cx);
        });
        self.after_open(path, &pane, mode, focus, window, cx);
        Some((pane_id, item_id))
    }

    fn after_open(
        &mut self,
        path: &Path,
        pane: &Entity<Pane>,
        mode: OpenMode,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(project) = &self.project {
            project.update(cx, |p, _| p.touch_recent(path));
            if let Some(rel) = project.read(cx).relative(path) {
                self.recents.files.retain(|r| *r != rel);
                self.recents.files.insert(0, rel);
                self.recents.files.truncate(50);
            }
        }
        if focus {
            self.uncover(IslandRef::Editor(self.active_pane), cx);
        }
        // A preview opened from a tool keeps focus in the tool; everything else
        // moves focus to the editor.
        let from_tool = matches!(self.last_island, IslandRef::Dock(_));
        if focus && (mode == OpenMode::Permanent || !from_tool) {
            pane::focus(&pane.clone(), window, cx);
        }
        self.schedule_save(cx);
        cx.notify();
    }

    /// Opens a folder: the window that already has it comes to the front (as in VS
    /// Code); otherwise it opens here when this window has none, or in a new window.
    // Canonicalizes one folder the user asked to open, to find a window that has it already.
    #[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
    pub fn open_workspace(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let own = self
            .root(cx)
            .and_then(|root| std::fs::canonicalize(root).ok())
            .zip(std::fs::canonicalize(&path).ok())
            .is_some_and(|(own, wanted)| own == wanted);
        if own {
            window.activate_window();
            return;
        }
        if self.project.is_some() {
            // After this update, when every window can be read: `open_window` brings
            // a window that has the folder to the front, or opens a new one.
            cx.defer(move |cx| {
                windows::open_window(Some(path), cx).detach();
            });
            return;
        }
        let here = window.window_handle();
        if let Some((handle, _)) = windows::window_with_root(&path, Some(here), cx) {
            cx.defer(move |cx| {
                handle
                    .update(cx, |_, window, _| window.activate_window())
                    .ok();
                cx.activate(true);
            });
            return;
        }
        self.open_project(&path, window, cx);
    }

    /// Records the branch in the recent-workspaces list (welcome page, ⌃R) when it
    /// changed.
    fn remember_branch(&mut self, branch: Option<String>, cx: &mut Context<Self>) {
        if !self.options.persist || branch.is_none() || branch == self.git.recent_branch {
            return;
        }
        let Some(root) = self.root(cx) else { return };
        self.git.recent_branch = branch.clone();
        match persistence::touch_recent(&root, branch) {
            Ok(recent) => self
                .start
                .welcome
                .update(cx, |w, cx| w.set_recent(&recent, cx)),
            Err(error) => log::warn!("recent workspaces: {error}"),
        }
    }

    // ----- tools -----

    /// Opens a new instance of `tool` in its panel (or `dock`), shows the panel and
    /// focuses the tool.
    pub fn new_tool(
        &mut self,
        tool: ToolId,
        dock: Option<Dock>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if tool == ToolId::Extensions
            && (self.extensions_view(cx).is_some()
                || self.docks.iter().any(|d| d.pending.contains(&tool)))
        {
            self.focus_tool(tool, window, cx);
            return;
        }
        let dock = dock
            .or_else(|| cx.global::<ToolRegistry>().get(tool).map(|t| t.dock))
            .unwrap_or_else(|| tool.default_dock());
        let Some(item) = self.build_tool(tool, window, cx) else {
            return;
        };
        let state = &mut self.docks[dock.index()];
        state.pending.retain(|t| *t != tool);
        state.open = true;
        let pane = state.pane.clone();
        self.populate_dock(dock, window, cx);
        pane.update(cx, |pane, cx| {
            pane.add_item(item, false, None, true, window, cx);
        });
        pane::focus(&pane.clone(), window, cx);
        self.feed_tools(cx);
        self.schedule_save(cx);
        cx.notify();
    }

    /// Opens a new terminal that runs the shell of the profile named `name`
    /// (one of [`glint_pickers::terminal_profiles::profiles`]), in the terminal's panel.
    pub fn new_terminal_with_profile(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.new_terminal_in(name, None, window, cx)
    }

    /// [`Workspace::new_terminal_with_profile`], in `pane` (`None`: the
    /// terminal's panel).
    fn new_terminal_in(
        &mut self,
        name: &str,
        pane: Option<gpui_kit::Entity<Pane>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ctx = self.tool_context(cx);
        let Some(profile) = glint_pickers::terminal_profiles::profiles(&ctx.settings)
            .into_iter()
            .find(|profile| profile.name == name)
        else {
            self.notify(
                Notification::error("Cannot open the terminal")
                    .message(format!("There is no terminal profile named \"{name}\".")),
                cx,
            );
            return;
        };
        let cwd = ctx
            .project
            .as_ref()
            .map(|p| p.read(cx).root().to_path_buf());
        let settings = ctx.settings;
        let item = cx.new(|cx| {
            glint_tabs::items::terminal::TerminalTool::spawn_profile(
                cwd, &settings, &profile, window, cx,
            )
        });
        let pane = match pane {
            Some(pane) => pane,
            None => {
                let tool = ToolId::Terminal;
                let dock = cx
                    .global::<ToolRegistry>()
                    .get(tool)
                    .map_or(tool.default_dock(), |t| t.dock);
                let state = &mut self.docks[dock.index()];
                // The panel's own terminal, if it was never shown: this one is it.
                state.pending.retain(|pending| *pending != tool);
                state.open = true;
                let pane = state.pane.clone();
                self.populate_dock(dock, window, cx);
                pane
            }
        };
        pane.update(cx, |pane, cx| {
            pane.add_item(Box::new(item), false, None, true, window, cx);
        });
        pane::focus(&pane.clone(), window, cx);
        self.feed_tools(cx);
        self.schedule_save(cx);
        cx.notify();
    }

    /// Runs `program` alone in a terminal tab of the bottom panel, in front,
    /// with the keyboard in it (an added agent's terminal sign-in); `ended`
    /// is told how it ended.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn open_program_terminal(
        &mut self,
        title: String,
        cwd: std::path::PathBuf,
        program: &std::path::Path,
        args: &[String],
        env: &[(String, String)],
        ended: glint_tabs::items::terminal::OnExit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings = self.tool_context(cx).settings;
        let item = cx.new(|cx| {
            glint_tabs::items::terminal::TerminalTool::spawn_program(
                Some(cwd),
                &settings,
                title,
                program,
                args,
                env,
                ended,
                window,
                cx,
            )
        });
        self.add_program_tab(item, true, window, cx);
    }

    /// Puts a terminal tab that runs one program in the bottom panel, which shows, in front: with
    /// the keyboard in it when `focus` (a sign-in waits for the person), else the keyboard stays
    /// where it is (a dev server started from a chat).
    pub(crate) fn add_program_tab(
        &mut self,
        item: Entity<glint_tabs::items::terminal::TerminalTool>,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tool = ToolId::Terminal;
        let dock = cx
            .global::<ToolRegistry>()
            .get(tool)
            .map_or(tool.default_dock(), |t| t.dock);
        let state = &mut self.docks[dock.index()];
        state.pending.retain(|pending| *pending != tool);
        state.open = true;
        let pane = state.pane.clone();
        self.populate_dock(dock, window, cx);
        pane.update(cx, |pane, cx| {
            // A sign-in's tab passes (the next passing tab takes its place); a dev server's
            // stays until it is closed.
            pane.add_item(Box::new(item), focus, None, true, window, cx);
        });
        if focus {
            pane::focus(&pane.clone(), window, cx);
        }
        self.feed_tools(cx);
        cx.notify();
    }

    /// Makes the profile named `name` the one a new terminal starts with: the
    /// user setting `terminal.integrated.defaultProfile.<system>` of the system
    /// Glint runs on, which is the one a new terminal reads.
    pub fn set_default_terminal(&mut self, name: &str, cx: &mut Context<Self>) {
        let said = set_default_terminal(name, cx);
        self.notify(said, cx);
    }

    /// Focuses an existing instance of `tool` (opening its panel), or creates one.
    pub fn focus_tool(&mut self, tool: ToolId, window: &mut Window, cx: &mut Context<Self>) {
        // Pending (not yet created) tools of a closed panel count as existing.
        for dock in Dock::ALL {
            if self.docks[dock.index()].pending.contains(&tool) {
                self.docks[dock.index()].open = true;
                self.populate_dock(dock, window, cx);
            }
        }
        for (island, pane) in self.all_panes() {
            let found = pane
                .read(cx)
                .tabs()
                .iter()
                .position(|t| t.item.tool_id(cx) == Some(tool));
            if let Some(ix) = found {
                if let IslandRef::Dock(dock) = island {
                    self.docks[dock.index()].open = true;
                }
                pane.update(cx, |pane, cx| pane.activate(ix, cx));
                pane::focus(&pane.clone(), window, cx);
                cx.notify();
                return;
            }
        }
        self.new_tool(tool, None, window, cx);
    }

    /// Brings tab `item_id` to the front of its pane, its panel shown, with the keyboard left where
    /// it is: a dev server started again in its tab, as a first start leaves it.
    pub(crate) fn reveal_item(&mut self, item_id: EntityId, cx: &mut Context<Self>) {
        for (island, pane) in self.all_panes() {
            if let Some(ix) = pane.read(cx).index_of(item_id) {
                if let IslandRef::Dock(dock) = island {
                    self.docks[dock.index()].open = true;
                }
                pane.update(cx, |pane, cx| pane.activate(ix, cx));
                cx.notify();
                return;
            }
        }
    }

    /// Focuses a tab by item id.
    pub fn focus_item(&mut self, item_id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        for (island, pane) in self.all_panes() {
            if let Some(ix) = pane.read(cx).index_of(item_id) {
                if let IslandRef::Dock(dock) = island {
                    self.docks[dock.index()].open = true;
                }
                pane.update(cx, |pane, cx| pane.activate(ix, cx));
                pane::focus(&pane.clone(), window, cx);
                cx.notify();
                return;
            }
        }
    }

    // ----- panels -----

    /// ⌘B / ⌥⌘B and the title-bar buttons: shows or hides a panel at once, as
    /// VS Code and Cursor do. Showing it leaves the keyboard where it is (the editor
    /// keeps its caret); hiding the panel that has focus hands focus to the editor.
    /// ⌘J ([`Workspace::toggle_bottom_panel`]), ⌃` (the terminal) and the Focus
    /// commands are the ways into a panel.
    /// Behind a maximized island a panel is not in sight: this shows it, with the other islands.
    pub fn toggle_dock(&mut self, dock: Dock, window: &mut Window, cx: &mut Context<Self>) {
        if self.uncover(IslandRef::Dock(dock), cx) && self.docks[dock.index()].open {
            return;
        }
        let state = &self.docks[dock.index()];
        let open = state.open;
        let pane = state.pane.clone();
        let focused = pane.read(cx).focus_handle(cx).contains_focused(window, cx);
        self.docks[dock.index()].open = !open;
        if !open {
            let previous = window.focused(cx);
            self.populate_dock(dock, window, cx);
            if pane.read(cx).is_empty() {
                let tool = match dock {
                    Dock::Left => ToolId::Files,
                    Dock::Bottom => ToolId::Terminal,
                    Dock::Right => ToolId::Structure,
                };
                self.new_tool(tool, Some(dock), window, cx);
            }
            // Creating the panel's first tool focuses it: give the keyboard back.
            if let Some(previous) = previous {
                window.focus(&previous, cx);
            }
        } else {
            if self.maximized == Some(IslandRef::Dock(dock)) {
                self.clear_maximized(cx);
            }
            if focused {
                self.focus_front(window, cx);
            }
        }
        self.schedule_save(cx);
        cx.notify();
    }

    /// ⌘J and the title bar's bottom-panel button: shows the bottom panel with
    /// the keyboard in it — the terminal is ready to type in at once, as in VS
    /// Code — or hides it (the editor gets the keyboard back when the panel had
    /// it).
    pub fn toggle_bottom_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let covered = self.is_covered(IslandRef::Dock(Dock::Bottom));
        let was_shown = self.docks[Dock::Bottom.index()].open && !covered;
        self.toggle_dock(Dock::Bottom, window, cx);
        if !was_shown {
            let pane = self.docks[Dock::Bottom.index()].pane.clone();
            pane::focus(&pane, window, cx);
        }
    }

    /// ⇧Esc: hides the panel that has focus; focus returns to the editor.
    pub fn hide_focused_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(dock) = self.focused_panel(window, cx) {
            self.toggle_dock(dock, window, cx);
        }
    }

    /// The open panel that has the keyboard.
    fn focused_panel(&self, window: &Window, cx: &App) -> Option<Dock> {
        Dock::ALL.into_iter().find(|dock| {
            let state = &self.docks[dock.index()];
            let focus = state.pane.read(cx).focus_handle(cx);
            state.open && focus.contains_focused(window, cx)
        })
    }

    /// ⇧⌘Esc: hides every panel (the editor alone, with the keyboard unless a popup or a menu has
    /// it); again restores them. A maximized editor hides them too.
    pub fn toggle_all_panels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let any_open = self.docks.iter().any(|d| d.open);
        let editor_alone = matches!(self.maximized, Some(IslandRef::Editor(_)));
        if editor_alone {
            self.clear_maximized(cx);
        }
        if any_open && editor_alone {
            // Out of sight behind it, they are now shown.
        } else if any_open {
            let free = self.focused_panel(window, cx).is_some() || self.focus.is_focused(window);
            self.hidden_panels = Some([0, 1, 2].map(|i| self.docks[i].open));
            for dock in &mut self.docks {
                dock.open = false;
            }
            self.clear_maximized(cx);
            if free {
                self.focus_front(window, cx);
            }
        } else if let Some(hidden) = self.hidden_panels.take() {
            for dock in Dock::ALL {
                if hidden[dock.index()] {
                    self.docks[dock.index()].open = true;
                    self.populate_dock(dock, window, cx);
                }
            }
        }
        self.schedule_save(cx);
        cx.notify();
    }

    /// ⌃`: shows the terminal (creating one) or hides the bottom panel when the
    /// terminal has focus.
    pub fn toggle_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused_terminal = self.all_panes().into_iter().find_map(|(island, pane)| {
            let pane = pane.read(cx);
            pane.active_item()
                .is_some_and(|i| {
                    i.tool_id(cx) == Some(ToolId::Terminal)
                        && i.focus_handle(cx).contains_focused(window, cx)
                })
                .then_some(island)
        });
        if let Some(island) = focused_terminal {
            // Hide the panel that holds it (a terminal may live in any panel; in
            // the editor area it just gives focus back).
            if let IslandRef::Dock(dock) = island {
                self.docks[dock.index()].open = false;
                if self.maximized == Some(island) {
                    self.clear_maximized(cx);
                }
            }
            self.focus_front(window, cx);
            self.schedule_save(cx);
            cx.notify();
        } else {
            self.focus_tool(ToolId::Terminal, window, cx);
        }
    }

    /// Esc, before any key binding: closes the topmost dialog or menu this window
    /// draws (GitHub, git and MCP dialogs, the editor's context menu, a tab's context
    /// menu, a title-bar menu), wherever the keyboard is. Returns whether one was
    /// open. Pickers, the New Task dialog and kit menus hold the keyboard and close
    /// on their own Esc binding.
    pub fn close_top_layer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // Topmost first, in the order the window draws them.
        if self.cancel_github_dialog(cx) || self.cancel_git_prompt(cx) {
            return true;
        }
        if self.close_store_dialog(window, cx) || self.close_youtrack_form(window, cx) {
            return true;
        }
        if let Some(dialog) = self.mcp_dialog().cloned() {
            dialog.update(cx, |dialog, cx| dialog.cancel(cx));
            return true;
        }
        if self.popups.editor_menu.is_some() {
            editor_menu::EditorMenus::close_editor_menu(self, window, cx);
            return true;
        }
        for (_, pane) in self.all_panes() {
            if pane.update(cx, |pane, cx| pane.close_context_menu(cx)) {
                return true;
            }
        }
        if self.popups.overlay.take().is_some() {
            cx.notify();
            return true;
        }
        false
    }

    /// Esc: focus the last editor (or close overlays first).
    pub fn focus_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.popups.overlay.take().is_some() {
            cx.notify();
            return;
        }
        self.focus_front(window, cx);
    }

    /// Gives the keyboard to the editor and leaves an open list or menu of the title bar as
    /// it is.
    fn focus_front(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.last_island = IslandRef::Editor(self.active_pane);
        self.focus_island(self.last_island, window, cx);
        cx.notify();
    }

    /// Resizes a panel to `size` (clamped later).
    pub fn set_dock_size(&mut self, dock: Dock, size: f32, cx: &mut Context<Self>) {
        let state = &mut self.docks[dock.index()];
        if (state.size - size).abs() > 0.5 {
            state.size = size;
            self.schedule_save(cx);
            cx.notify();
        }
    }

    /// Resets a panel to its default size (double-click on the gutter).
    pub fn reset_dock_size(&mut self, dock: Dock, cx: &mut Context<Self>) {
        self.set_dock_size(dock, layout::limits(dock).default, cx);
    }

    /// Panel geometry for layout.
    pub fn panel_geometry(&self) -> [PanelGeometry; 3] {
        Dock::ALL.map(|d| PanelGeometry {
            open: self.docks[d.index()].open,
            size: self.docks[d.index()].size,
        })
    }

    /// Whether another island is maximized over `island`.
    fn is_covered(&self, island: IslandRef) -> bool {
        self.maximized.is_some_and(|maximized| maximized != island)
    }

    /// Something for the person is in `island` now, the keyboard or what they opened: no other
    /// island stays maximized over it. Whether one was.
    fn uncover(&mut self, island: IslandRef, cx: &mut Context<Self>) -> bool {
        let covered = self.is_covered(island);
        if covered {
            self.clear_maximized(cx);
            cx.notify();
        }
        covered
    }

    /// Leaves the maximized state (the island went away or was hidden) and drops the
    /// restore button.
    fn clear_maximized(&mut self, cx: &mut Context<Self>) {
        if self.maximized.take().is_some() {
            for (_, pane) in self.all_panes() {
                pane.update(cx, |pane, cx| pane.set_maximized(false, cx));
            }
        }
    }

    /// ⇧⌘': maximizes the island that has focus (again to restore).
    pub fn toggle_maximize(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.last_island;
        self.maximized = if self.maximized.is_some() {
            None
        } else {
            Some(target)
        };
        for (island, pane) in self.all_panes() {
            let maximized = self.maximized == Some(island);
            pane.update(cx, |pane, cx| pane.set_maximized(maximized, cx));
        }
        if let Some(pane) = self.island_pane(target) {
            pane::focus(&pane, window, cx);
        }
        cx.notify();
    }

    // ----- splits and moves -----

    /// Splits the active editor pane, opening the active file again in the new one.
    pub fn split(&mut self, direction: Direction, window: &mut Window, cx: &mut Context<Self>) {
        self.split_pane(direction, true, window, cx);
    }

    fn split_pane(
        &mut self,
        direction: Direction,
        clone_active: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let source = self.active_pane;
        // The new split shows the same document (a second view: own caret, scroll).
        let clone = clone_active.then(|| self.active_editor(cx)).flatten();
        let view = clone_active.then(|| self.active_file_view(cx)).flatten();
        let new = self.new_editor_pane(window, cx);
        if !self.center.split(source, new, direction) {
            self.center = Member::Pane(new);
        }
        self.active_pane = new;
        let clone: Option<Box<dyn ItemHandle>> = match (clone, view) {
            (Some(editor), _) => Some(Box::new(self.clone_editor(&editor, window, cx))),
            (None, Some(view)) => self
                .clone_file_view(&view, window, cx)
                .map(|item| Box::new(item) as Box<dyn ItemHandle>),
            (None, None) => None,
        };
        if let Some(item) = clone
            && let Some(pane) = self.panes.get(&new).cloned()
        {
            pane.update(cx, |pane, cx| {
                pane.add_item(item, false, None, true, window, cx);
            });
        }
        if let Some(pane) = self.panes.get(&new) {
            pane::focus(&pane.clone(), window, cx);
        }
        self.schedule_save(cx);
        cx.notify();
    }

    /// Resizes an editor split (`fraction` of the pair for member `ix`).
    pub fn resize_split(
        &mut self,
        path: &[usize],
        ix: usize,
        fraction: f32,
        min_fraction: f32,
        cx: &mut Context<Self>,
    ) {
        if self.center.resize(path, ix, fraction, min_fraction) {
            self.schedule_save(cx);
            cx.notify();
        }
    }

    /// Resets editor splits to equal sizes.
    pub fn equalize_splits(&mut self, cx: &mut Context<Self>) {
        self.center.equalize();
        self.schedule_save(cx);
        cx.notify();
    }

    /// Moves a tab between panes (drag and drop, "Move Tab to …").
    pub fn move_item(
        &mut self,
        item_id: EntityId,
        from: PaneId,
        to: IslandRef,
        target: DropTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((from_island, source)) = self.pane_by_id(from, cx) else {
            return;
        };
        let Some(dest) = self.island_pane(to) else {
            return;
        };
        let same = from_island == to;
        if same {
            match target {
                DropTarget::Center => return,
                DropTarget::Tab(ix) => {
                    source.update(cx, |pane, cx| pane.move_tab(item_id, ix, cx));
                    self.schedule_save(cx);
                    return;
                }
                DropTarget::Split(_) if source.read(cx).len() <= 1 => return,
                DropTarget::Split(_) => {}
            }
        }
        // Resolve the destination pane first: a split creates a new editor pane.
        let (dest_island, dest) = match (to, target) {
            (IslandRef::Editor(anchor), DropTarget::Split(direction)) => {
                let new = self.new_editor_pane(window, cx);
                if !self.center.split(anchor, new, direction) {
                    return;
                }
                (IslandRef::Editor(new), self.panes[&new].clone())
            }
            _ => (to, dest),
        };
        // A panel that was never shown still has its default tools pending; create
        // them first so the moved tab joins them instead of hiding them.
        if let IslandRef::Dock(dock) = dest_island
            && !self.docks[dock.index()].pending.is_empty()
        {
            self.populate_dock(dock, window, cx);
        }
        let Some(tab) = source.update(cx, |pane, _| pane.take_item_quiet(item_id)) else {
            return;
        };
        let index = match target {
            DropTarget::Tab(ix) => Some(ix),
            _ => None,
        };
        dest.update(cx, |pane, cx| {
            pane.add_item(tab.item, tab.preview, index, true, window, cx);
        });
        if let IslandRef::Dock(dock) = dest_island {
            self.docks[dock.index()].open = true;
        }
        if let IslandRef::Editor(id) = dest_island {
            self.active_pane = id;
        }
        pane::focus(&dest.clone(), window, cx);
        if source.read(cx).is_empty() {
            self.island_emptied(from_island, window, cx);
        } else {
            source.update(cx, |_, cx| cx.notify());
        }
        self.schedule_save(cx);
        cx.notify();
    }

    /// ⌃1 … ⌃9 and ⌃0: the tab at `index` (from 0; `usize::MAX`: the last)
    /// of the focused island, shown and focused as a click on it would. An
    /// island with fewer tabs keeps the one it shows.
    pub fn activate_item_at(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.island_pane(self.last_island) else {
            return;
        };
        let count = pane.read(cx).len();
        if count == 0 {
            return;
        }
        let ix = if index == usize::MAX {
            count - 1
        } else {
            index
        };
        if ix >= count {
            return;
        }
        pane.update(cx, |pane, cx| pane.activate(ix, cx));
        pane::focus(&pane, window, cx);
        cx.notify();
    }

    /// Next Tab (`delta` 1) and Previous Tab (-1) of the focused island, shown and focused as a
    /// click on it would.
    pub fn activate_relative(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.island_pane(self.last_island) {
            pane.update(cx, |pane, cx| pane.activate_relative(delta, cx));
            self.focus_island(self.last_island, window, cx);
        }
    }

    /// Moves the active tab of the focused island to `to` (keyboard).
    pub fn move_active_item_to(
        &mut self,
        to: IslandRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pane) = self.island_pane(self.last_island) else {
            return;
        };
        let Some(item) = pane.read(cx).active_item().map(|i| i.item_id()) else {
            return;
        };
        let from = pane.read(cx).id();
        let to = match to {
            IslandRef::Editor(_) => IslandRef::Editor(self.active_pane),
            dock => dock,
        };
        if self
            .island_pane(to)
            .is_some_and(|p| p.read(cx).id() == from)
        {
            return;
        }
        self.move_item(item, from, to, DropTarget::Center, window, cx);
    }

    // ----- popup -----

    /// Opens the popup in `mode` with `query`, or switches/closes it when open.
    pub fn toggle_popup(
        &mut self,
        mode: PopupMode,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(state) = &self.popups.popup {
            let picker = state.picker.clone();
            let current = picker.read(cx).delegate.mode();
            if current == mode && query.is_empty() {
                self.close_popup(window, cx);
            } else {
                let index = PopupMode::ALL.iter().position(|m| *m == mode).unwrap_or(0);
                let query = query.to_string();
                picker.update(cx, |picker, cx| {
                    picker.set_mode(index, window, cx);
                    picker.set_query(query, window, cx);
                    picker.focus(window, cx);
                });
            }
            return;
        }
        self.clear_overlay(window, cx);
        self.popups.popup_opened_at = Some(Instant::now());
        let mut sources = self.popup_sources(cx);
        if matches!(mode, PopupMode::GoTo | PopupMode::All) && query.trim_start().starts_with('#') {
            // ⌘T: the symbols are needed for the first frame.
            sources.workspace_symbols = Some(self.workspace_symbols(cx));
        }
        let picker = popup::build(sources, mode, query, self.options.animate, window, cx);
        let return_focus = window.focused(cx);
        let subscription =
            cx.subscribe_in(&picker, window, |this, _, _: &DismissEvent, window, cx| {
                this.close_popup(window, cx);
            });
        picker.update(cx, |picker, cx| picker.focus(window, cx));
        self.popups.popup = Some(PopupState {
            picker,
            return_focus,
            _subscription: subscription,
        });
        cx.on_next_frame(window, |this, _, _| {
            if let Some(opened) = this.popups.popup_opened_at.take() {
                let latency = opened.elapsed();
                this.popup_latencies.push(latency);
                if crate::timing::enabled() {
                    eprintln!(
                        "[glint] popup open → first frame: {:.2} ms",
                        latency.as_secs_f64() * 1000.
                    );
                }
            }
        });
        cx.notify();
    }

    /// Opens the branch picker (VS Code's "Select a branch or tag to checkout") at
    /// `start`, or closes it when it is open. The branches load in the background.
    pub fn open_branch_picker(
        &mut self,
        start: BranchStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.popups.branch_picker.is_some() {
            self.close_branch_picker(window, cx);
            return;
        }
        let Some(repo) = self
            .project
            .clone()
            .and_then(|p| p.read(cx).project().repository().cloned())
        else {
            self.notify(
                Notification::info("No git repository")
                    .message("This folder is not under git version control."),
                cx,
            );
            return;
        };
        self.close_popup(window, cx);
        self.clear_overlay(window, cx);
        let mut delegate =
            BranchPicker::new(Some(Self::taking(Self::apply_branch_outcome, cx)), start);
        if start == BranchStart::History
            && let Some(git) = self
                .items_of::<glint_tabs::items::tools::GitItem>(cx)
                .first()
        {
            // What History shows now is marked in the list.
            let shown = git.read(cx).tool().read(cx).history_scope().clone();
            delegate = delegate.showing(shown);
        }
        let animate = self.options.animate;
        let picker = cx.new(|cx| {
            let picker = Picker::new(delegate, window, cx);
            if animate {
                picker
            } else {
                picker.without_animation()
            }
        });
        let return_focus = window.focused(cx);
        let subscription =
            cx.subscribe_in(&picker, window, |this, _, _: &DismissEvent, window, cx| {
                this.close_branch_picker(window, cx);
            });
        picker.update(cx, |picker, cx| picker.focus(window, cx));
        let refs = cx.background_spawn(async move { repo.refs() });
        let weak = picker.downgrade();
        let load = cx.spawn_in(window, async move |_, cx| {
            let refs = refs.await;
            if let Err(error) = &refs {
                log::warn!("branches: {error}");
            }
            weak.update_in(cx, |picker, window, cx| {
                picker.delegate.set_refs(refs.unwrap_or_default());
                picker.refresh(window, cx);
            })
            .ok();
        });
        self.popups.branch_picker = Some(BranchPickerState {
            picker,
            return_focus,
            _subscription: subscription,
            _load: load,
        });
        cx.notify();
    }

    /// Opens "Select Language Mode" for the active editor's file (a click on the
    /// language in the info bar, ⌘K M), or closes it when it is open.
    pub fn open_language_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.popups.language_picker.is_some() {
            self.close_language_picker(window, cx);
            return;
        }
        let Some(editor) = self.active_editor(cx) else {
            return;
        };
        let document = editor.read(cx).document(cx);
        let (path, current) = {
            let doc = document.read(cx);
            (doc.path().map(Path::to_path_buf), doc.language())
        };
        self.close_popup(window, cx);
        self.close_branch_picker(window, cx);
        self.close_status_picker(window, cx);
        self.clear_overlay(window, cx);
        self.popups.language_target = Some(document.downgrade());
        let delegate = LanguagePicker::new(
            Some(Self::taking(Self::apply_language_outcome, cx)),
            path,
            current,
        )
        .with_grammars(
            glint_base::extensions::grammars(
                self.host_of_document(&document, cx).read(cx).root(),
                cx,
            )
            .iter()
            .map(|g| (g.language.id.clone(), g.language.label.clone()))
            .collect(),
            document.read(cx).language_id(),
        );
        let animate = self.options.animate;
        let picker = cx.new(|cx| {
            let picker = Picker::new(delegate, window, cx);
            if animate {
                picker
            } else {
                picker.without_animation()
            }
        });
        let return_focus = window.focused(cx);
        let subscription =
            cx.subscribe_in(&picker, window, |this, _, _: &DismissEvent, window, cx| {
                this.close_language_picker(window, cx);
            });
        picker.update(cx, |picker, cx| picker.focus(window, cx));
        self.popups.language_picker = Some(LanguagePickerState {
            picker,
            return_focus,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// Opens one of the info bar's menus for the active editor's file — its
    /// indentation, its end of line or its encoding (a click on that item in
    /// the info bar; `changeEditorIndentation`, `workbench.action.editor.changeEOL`,
    /// `workbench.action.editor.changeEncoding`) — or closes it when it is open.
    pub fn open_status_picker(
        &mut self,
        menu: StatusMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.popups.status_picker.is_some() {
            self.close_status_picker(window, cx);
            return;
        }
        let Some(editor) = self.active_editor(cx) else {
            return;
        };
        let document = editor.read(cx).document(cx);
        let configured_tab_size = glint_tabs::items::editor::options_for(&document, cx).tab();
        let status = {
            let doc = document.read(cx);
            FileStatus {
                indent: doc.indent_style(),
                tab_size: doc.tab_size(),
                configured_tab_size,
                line_ending: doc.line_ending(),
                encoding: doc.encoding(),
                on_disk: doc.path().is_some(),
            }
        };
        self.close_popup(window, cx);
        self.close_branch_picker(window, cx);
        self.close_language_picker(window, cx);
        self.clear_overlay(window, cx);
        let delegate = StatusPicker::new(
            Some(Self::taking(Self::apply_status_choice, cx)),
            menu,
            status,
        );
        let animate = self.options.animate;
        let picker = cx.new(|cx| {
            let picker = Picker::new(delegate, window, cx);
            if animate {
                picker
            } else {
                picker.without_animation()
            }
        });
        let return_focus = window.focused(cx);
        let subscription =
            cx.subscribe_in(&picker, window, |this, _, _: &DismissEvent, window, cx| {
                this.close_status_picker(window, cx);
            });
        picker.update(cx, |picker, cx| picker.focus(window, cx));
        self.popups.status_picker = Some(StatusPickerState {
            picker,
            return_focus,
            document: document.downgrade(),
            _subscription: subscription,
        });
        cx.notify();
    }

    /// Closes the info bar's menu and restores focus.
    pub fn close_status_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = self.popups.status_picker.take() {
            // What it chose, if anything, is for this file.
            self.popups.status_target = Some(state.document);
            match state.return_focus {
                Some(handle) => window.focus(&handle, cx),
                None => self.focus_editor(window, cx),
            }
            cx.notify();
        }
    }

    /// The open info bar menu (tests).
    pub fn status_picker(&self) -> Option<&Entity<Picker<StatusPicker>>> {
        self.popups.status_picker.as_ref().map(|s| &s.picker)
    }

    /// Does `choice` to the active editor's file (the commands that need no
    /// menu: detect indentation, convert it).
    pub fn run_status_choice(
        &mut self,
        choice: StatusChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.active_editor(cx) else {
            return;
        };
        self.popups.status_target = Some(editor.read(cx).document(cx).downgrade());
        self.apply_status_choice(choice, window, cx);
    }

    /// Does to its file what one of the info bar's menus chose.
    pub fn apply_status_choice(
        &mut self,
        choice: StatusChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = self.popups.status_target.take().and_then(|d| d.upgrade()) else {
            return;
        };
        let done = apply_status_to(choice, &document, cx);
        if let Some(notification) = done.say {
            self.notify(notification, cx);
        }
        if !done.changed {
            return;
        }
        if done.save {
            // The tab's own save reports a conflict or a failure as any save does.
            let shown = self
                .active_editor(cx)
                .filter(|editor| editor.read(cx).document(cx).entity_id() == document.entity_id());
            if let Some(editor) = shown {
                editor
                    .update(cx, |editor, cx| {
                        glint_base::item::TabItem::save(editor, window, cx)
                    })
                    .detach();
            }
        }
        self.apply_text_options(cx);
        cx.notify();
    }

    /// Opens "Preferences: Color Theme" (⌘K ⌘T) at `list`, or closes it when
    /// it is open. Each theme is shown on the window as the selection moves
    /// onto it; ↵ keeps it, Esc puts the settings' theme back.
    pub fn open_theme_picker(
        &mut self,
        list: glint_pickers::theme_picker::ThemeList,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.popups.theme_picker.is_some() {
            self.close_theme_picker(window, cx);
            return;
        }
        self.close_extensions_picker(window, cx);
        self.close_popup(window, cx);
        self.close_branch_picker(window, cx);
        self.close_language_picker(window, cx);
        self.close_status_picker(window, cx);
        self.clear_overlay(window, cx);
        let previews = cx.entity().downgrade();
        let finish = Self::taking(Self::apply_theme_outcome, cx);
        let host = glint_pickers::theme_picker::ThemeHost::new(
            move |choice, cx| {
                previews
                    .update(cx, |workspace, cx| {
                        workspace.preview_theme_choice(choice, cx)
                    })
                    .ok();
            },
            move |outcome, window, cx| finish(outcome, window, cx),
        );
        let root = self.root(cx);
        let delegate = theme_picker_for(list, root.as_deref(), host, cx);
        let animate = self.options.animate;
        let picker = cx.new(|cx| {
            let picker = Picker::new(delegate, window, cx);
            if animate {
                picker
            } else {
                picker.without_animation()
            }
        });
        let return_focus = window.focused(cx);
        let subscription =
            cx.subscribe_in(&picker, window, |this, _, _: &DismissEvent, window, cx| {
                this.close_theme_picker(window, cx);
            });
        picker.update(cx, |picker, cx| picker.focus(window, cx));
        self.popups.theme_picker = Some(ThemePickerState {
            picker,
            return_focus,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// "Install from Open VSX…": the Extensions window with `text` in its
    /// field, or closes it when it is open.
    pub fn open_extensions_picker(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.popups.extensions_picker.is_some() {
            self.close_extensions_picker(window, cx);
            return;
        }
        self.close_theme_picker(window, cx);
        self.close_popup(window, cx);
        self.close_branch_picker(window, cx);
        self.close_language_picker(window, cx);
        self.close_status_picker(window, cx);
        self.clear_overlay(window, cx);
        let mut content = self.extensions_content(cx);
        content.set_text(text);
        self.load_kept_index(cx);
        let view = cx.new(|cx| ExtensionsList::new(content, ExtensionsLayout::Window, window, cx));
        let return_focus = window.focused(cx);
        let subscription =
            cx.subscribe_in(&view, window, |this, _, _: &DismissEvent, window, cx| {
                this.close_extensions_picker(window, cx);
            });
        // A window is in sight at once: it asks what it needs now.
        view.update(cx, |view, cx| {
            view.focus_search(window, cx);
            view.ask(window, cx);
        });
        self.popups.extensions_picker = Some(ExtensionsPickerState {
            picker: view,
            return_focus,
            _subscription: subscription,
        });
        cx.notify();
    }

    // ----- the Extensions view -----

    /// The Extensions view of this window's side panel, if the tool is in one.
    pub fn extensions_view(&self, cx: &App) -> Option<Entity<ExtensionsList>> {
        self.items_of::<ExtensionsItem>(cx)
            .into_iter()
            .next()
            .map(|item| item.read(cx).view().clone())
    }

    /// Every view of the list this window has: the panel's and the window's.
    fn extensions_lists(&self, cx: &App) -> Vec<Entity<ExtensionsList>> {
        self.extensions_view(cx)
            .into_iter()
            .chain(self.extensions_picker().cloned())
            .collect()
    }

    /// The Extensions tool, for a side panel.
    fn new_extensions_tool(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Box<dyn ItemHandle> {
        let view = match self.extensions_kept.clone() {
            Some(view) => {
                self.reopen_extensions_view(&view, cx);
                view
            }
            None => {
                let content = self.extensions_content(cx);
                self.load_kept_index(cx);
                let view =
                    cx.new(|cx| ExtensionsList::new(content, ExtensionsLayout::Panel, window, cx));
                self.extensions_kept = Some(view.clone());
                view
            }
        };
        Box::new(cx.new(|cx| ExtensionsItem::new(view, cx)))
    }

    /// A view whose tool was closed is brought up to date with what it was not
    /// told meanwhile, and asks again when drawn, as an opening does.
    fn reopen_extensions_view(&mut self, view: &Entity<ExtensionsList>, cx: &mut Context<Self>) {
        glint_base::extensions::rescan_if_stale(cx);
        let installed = glint_base::extensions::extensions(cx);
        let rows = glint_extensions_ui::extensions_picker::glint_rows(self.root(cx).as_deref(), cx);
        let pending = glint_base::extensions::glint_extensions_pending(cx);
        let store = glint_extensions_ui::extensions_picker::store_view(cx);
        let installing = extension_commands::openvsx_installs(cx);
        view.update(cx, |view, cx| {
            view.set_installed(&installed, cx);
            view.set_glint(rows, pending, cx);
            view.set_store(store, None, cx);
            view.set_installing(installing, cx);
            view.ask_again();
        });
    }

    /// "View: Show Extensions" (⇧⌘X) and the commands that show the view with
    /// a filter: the tool comes to the front with the keyboard in its search
    /// field, which takes `text` when given.
    pub fn show_extensions(
        &mut self,
        text: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_extensions_picker(window, cx);
        let was_there = self.extensions_view(cx).is_some();
        self.focus_tool(ToolId::Extensions, window, cx);
        let Some(view) = self.extensions_view(cx) else {
            return;
        };
        if was_there {
            // As opening the window does: what another editor installed
            // meanwhile is read.
            glint_base::extensions::rescan_if_stale(cx);
        }
        view.update(cx, |view, cx| {
            if let Some(text) = text {
                view.set_text(text, window, cx);
            }
            // Coming back by the key or a command opens it again; a click on the
            // tab does not.
            if was_there {
                view.came_back(window, cx);
            }
            view.focus_search(window, cx);
        });
    }

    /// The extension pages this window has open.
    pub fn extension_pages(&self, cx: &App) -> Vec<Entity<ExtensionPage>> {
        self.items_of::<ExtensionPage>(cx)
    }

    /// Opens `extension`'s page in the editor area: as a preview, which keeps
    /// the keyboard where it is, or to stay, with it. There is one for each
    /// extension: an open one comes to the front.
    pub fn open_extension_page(
        &mut self,
        extension: glint_extensions_ui::extensions_picker::ExtensionRef,
        preview: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = page_key(&extension);
        let found = self
            .extension_pages(cx)
            .into_iter()
            .find(|page| page_key(page.read(cx).extension()) == key);
        if let Some(page) = found {
            // Gone from where it was listed (uninstalled): it shows what can
            // install it now.
            if !page.read(cx).is_listed() {
                page.update(cx, |page, cx| page.retarget(extension.clone(), cx));
            }
            let id = page.entity_id();
            for (island, pane) in self.all_panes() {
                let Some(ix) = pane.read(cx).index_of(id) else {
                    continue;
                };
                if let IslandRef::Dock(dock) = island {
                    self.docks[dock.index()].open = true;
                }
                pane.update(cx, |pane, cx| {
                    pane.activate(ix, cx);
                    if !preview {
                        pane.pin(id, cx);
                    }
                });
                self.uncover(island, cx);
                if !preview {
                    pane::focus(&pane, window, cx);
                }
                self.schedule_save(cx);
                cx.notify();
            }
            return;
        }
        let item = self.new_extension_page(extension, window, cx);
        let handle: Box<dyn ItemHandle> = Box::new(item);
        let pane = self.active_pane().clone();
        let replace = preview
            .then(|| pane.read(cx).preview_index())
            .flatten()
            .map(|ix| (ix, pane.read(cx).tabs()[ix].item.item_id()));
        pane.update(cx, |pane, cx| {
            let index = match replace {
                Some((ix, old)) => {
                    // A replaced preview is not a close (no ⇧⌘T entry).
                    pane.take_item_quiet(old);
                    Some(ix)
                }
                None => Some(pane.active_index() + 1),
            };
            pane.add_item(handle, preview, index, true, window, cx);
        });
        self.uncover(IslandRef::Editor(self.active_pane), cx);
        if !preview {
            pane::focus(&pane, window, cx);
        }
        self.schedule_save(cx);
        cx.notify();
    }

    fn new_extension_page(
        &mut self,
        extension: glint_extensions_ui::extensions_picker::ExtensionRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ExtensionPage> {
        let content = self.extensions_content(cx);
        self.load_kept_index(cx);
        cx.new(|cx| ExtensionPage::new(extension, content, window, cx))
    }

    /// Opens "Insert Snippet" for the active editor's language, or closes it
    /// when it is open.
    pub fn open_snippet_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use glint_pickers::snippet_picker::SnippetPicker;
        if self.popups.snippet_picker.is_some() {
            self.close_snippet_picker(window, cx);
            return;
        }
        let Some(item) = self.active_editor(cx) else {
            self.notify(
                Notification::info("No editor").message("Snippets are inserted in an open file."),
                cx,
            );
            return;
        };
        let editor = item.read(cx).editor().clone();
        let language = editor.read(cx).snippet_language(cx).to_owned();
        let name = editor
            .read(cx)
            .document()
            .read(cx)
            .language_name()
            .to_string();
        let snippets = self.offered_snippets(&language, cx);
        self.close_extensions_picker(window, cx);
        self.close_theme_picker(window, cx);
        self.close_popup(window, cx);
        self.close_branch_picker(window, cx);
        self.close_language_picker(window, cx);
        self.close_status_picker(window, cx);
        self.clear_overlay(window, cx);
        let insert = Self::taking(
            |workspace, snippet: std::sync::Arc<glint_editor::Snippet>, window, cx| {
                workspace.insert_snippet(&snippet.body, window, cx)
            },
            cx,
        );
        let delegate = SnippetPicker::new(Some(insert), name, snippets);
        let animate = self.options.animate;
        let picker = cx.new(|cx| {
            let picker = Picker::new(delegate, window, cx);
            if animate {
                picker
            } else {
                picker.without_animation()
            }
        });
        let return_focus = window.focused(cx);
        let subscription =
            cx.subscribe_in(&picker, window, |this, _, _: &DismissEvent, window, cx| {
                this.close_snippet_picker(window, cx);
            });
        picker.update(cx, |picker, cx| picker.focus(window, cx));
        self.popups.snippet_picker = Some(SnippetPickerState {
            picker,
            return_focus,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// Shows `entries` (references, several definitions) in a list titled
    /// `title`; one entry is opened at once.
    pub fn open_locations_picker(
        &mut self,
        title: &str,
        symbol: &str,
        entries: Vec<glint_pickers::locations_picker::LocationEntry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use glint_pickers::locations_picker::LocationsPicker;
        if let [only] = entries.as_slice() {
            let only = only.clone();
            self.open_location(&only.path, only.row, only.columns, window, cx);
            return;
        }
        self.close_locations_picker(window, cx);
        self.close_snippet_picker(window, cx);
        self.close_extensions_picker(window, cx);
        self.close_theme_picker(window, cx);
        self.close_popup(window, cx);
        self.close_branch_picker(window, cx);
        self.close_language_picker(window, cx);
        self.close_status_picker(window, cx);
        self.clear_overlay(window, cx);
        let weak = cx.entity().downgrade();
        let open: glint_pickers::locations_picker::OpenLocation =
            std::rc::Rc::new(move |e, window, cx| {
                weak.update(cx, |workspace, cx| {
                    workspace.open_location(&e.path, e.row, e.columns.clone(), window, cx)
                })
                .ok();
            });
        let delegate = LocationsPicker::new(Some(open), title, symbol, entries);
        let animate = self.options.animate;
        let picker = cx.new(|cx| {
            let picker = Picker::new(delegate, window, cx);
            if animate {
                picker
            } else {
                picker.without_animation()
            }
        });
        let return_focus = window.focused(cx);
        let subscription =
            cx.subscribe_in(&picker, window, |this, _, _: &DismissEvent, window, cx| {
                this.close_locations_picker(window, cx);
            });
        picker.update(cx, |picker, cx| picker.focus(window, cx));
        self.popups.locations_picker = Some(LocationsPickerState {
            picker,
            return_focus,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// Closes the list of places.
    pub fn close_locations_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = self.popups.locations_picker.take() {
            match state.return_focus {
                Some(handle) => window.focus(&handle, cx),
                None => self.focus_editor(window, cx),
            }
            cx.notify();
        }
    }

    /// The open list of places (tests).
    pub fn locations_picker(
        &self,
    ) -> Option<&Entity<Picker<glint_pickers::locations_picker::LocationsPicker>>> {
        self.popups.locations_picker.as_ref().map(|s| &s.picker)
    }

    /// Opens `path` with `columns` of line `row` selected.
    pub fn open_location(
        &mut self,
        path: &Path,
        row: usize,
        columns: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.on_request(
            None,
            glint_base::item::Request::OpenRange {
                path: path.to_path_buf(),
                start: (saturate::<u32>(row), saturate::<u32>(columns.start)),
                end: (saturate::<u32>(row), saturate::<u32>(columns.end)),
                preview: false,
            },
            window,
            cx,
        );
    }

    /// Closes the snippet picker.
    pub fn close_snippet_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = self.popups.snippet_picker.take() {
            match state.return_focus {
                Some(handle) => window.focus(&handle, cx),
                None => self.focus_editor(window, cx),
            }
            cx.notify();
        }
    }

    /// The open snippet picker (tests).
    pub fn snippet_picker(
        &self,
    ) -> Option<&Entity<Picker<glint_pickers::snippet_picker::SnippetPicker>>> {
        self.popups.snippet_picker.as_ref().map(|s| &s.picker)
    }

    /// Remembers the active editor tab, for [`Self::insert_snippet_in_last_editor`].
    fn note_active_editor(&mut self, cx: &App) {
        if let Some(editor) = self.active_editor(cx) {
            let id = editor.entity_id();
            self.recents.editors.retain(|other| *other != id);
            self.recents.editors.push(id);
        }
    }

    /// ↵ on an extension's snippets in the Extensions tab: the editor active
    /// last comes to the front and Insert
    /// Snippet opens for it. With none open it says "No editor", as Insert
    /// Snippet does.
    pub fn insert_snippet_in_last_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The tabs of the editor area, which Insert Snippet acts on.
        let open: Vec<(PaneId, EntityId)> = self
            .center
            .panes()
            .into_iter()
            .filter_map(|id| Some((id, self.panes.get(&id)?)))
            .flat_map(|(id, pane)| {
                pane.read(cx)
                    .tabs()
                    .iter()
                    .filter(|tab| tab.item.to_any_entity().downcast::<EditorItem>().is_ok())
                    .map(|tab| (id, tab.item.item_id()))
                    .collect::<Vec<_>>()
            })
            .collect();
        // One restored with the window and not looked at since is still one.
        let last = self
            .recents
            .editors
            .iter()
            .rev()
            .find_map(|id| open.iter().find(|(_, item)| item == id))
            .or_else(|| open.first())
            .copied();
        if let Some((pane, item)) = last {
            self.focus_item(item, window, cx);
            // Its island is the active one at once, not at the next frame.
            self.island_focused(IslandRef::Editor(pane), window, cx);
        }
        self.open_snippet_picker(window, cx);
    }

    /// Inserts the snippet `body` in the active editor, at every caret.
    pub fn insert_snippet(&mut self, body: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.active_editor(cx) else {
            return;
        };
        let editor = item.read(cx).editor().clone();
        editor.update(cx, |editor, cx| editor.insert_snippet(body, cx));
        self.focus_editor(window, cx);
    }

    /// "Configure Snippets": opens the user snippet file of the active
    /// editor's language (`<config>/snippets/<language>.json`, created with
    /// an example), or the global one without an editor.
    pub fn configure_snippets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let language = self
            .active_editor(cx)
            .map(|item| item.read(cx).editor().clone())
            .map(|editor| editor.read(cx).snippet_language(cx).to_owned())
            .filter(|language| *language != "plaintext");
        let Some((path, template)) =
            glint_extensions_ui::snippets::user_file(language.as_deref(), cx)
        else {
            self.notify(
                Notification::info("No configuration folder")
                    .message("Glint runs without one, so it has no user snippets."),
                cx,
            );
            return;
        };
        match config::ensure_config_file(&path, &template) {
            Ok(path) => {
                self.open_path(
                    &path,
                    glint_base::item::OpenMode::Permanent,
                    None,
                    window,
                    cx,
                );
            }
            Err(error) => self.notify(
                Notification::error(format!("Cannot open {}", path.display()))
                    .message(error.to_string()),
                cx,
            ),
        }
    }

    /// Closes the extensions picker.
    pub fn close_extensions_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = self.popups.extensions_picker.take() {
            match state.return_focus {
                Some(handle) => window.focus(&handle, cx),
                None => self.focus_editor(window, cx),
            }
            cx.notify();
        }
    }

    /// The open extensions picker (tests).
    pub fn extensions_picker(&self) -> Option<&Entity<ExtensionsList>> {
        self.popups.extensions_picker.as_ref().map(|s| &s.picker)
    }

    /// Opens the theme picker at `list` with `query` typed (an extension's
    /// name: its themes).
    fn open_theme_picker_at(
        &mut self,
        list: glint_pickers::theme_picker::ThemeList,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_theme_picker(window, cx);
        self.open_theme_picker(list, window, cx);
        if let Some(picker) = self.theme_picker().cloned() {
            let query = query.to_string();
            picker.update(cx, |picker, cx| picker.set_query(query, window, cx));
        }
    }

    /// Closes the theme picker; a theme it only showed is taken back.
    pub fn close_theme_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = self.popups.theme_picker.take() {
            if state.picker.read(cx).delegate.previewed() {
                glint_extensions_ui::themes::apply_theme(cx);
            }
            match state.return_focus {
                Some(handle) => window.focus(&handle, cx),
                None => self.focus_editor(window, cx),
            }
            cx.notify();
        }
    }

    /// The open theme picker (tests).
    pub fn theme_picker(
        &self,
    ) -> Option<&Entity<Picker<glint_pickers::theme_picker::ThemePicker>>> {
        self.popups.theme_picker.as_ref().map(|s| &s.picker)
    }

    /// Shows `choice` on the window without keeping it: the theme it names,
    /// or the current theme on the base color it names.
    pub fn preview_theme_choice(
        &mut self,
        choice: &glint_pickers::theme_picker::ThemeChoice,
        cx: &mut Context<Self>,
    ) {
        preview_theme(choice, cx);
        cx.notify();
    }

    /// Keeps what the theme picker chose: `workbench.colorTheme` (and the
    /// preferred theme of its look, when the theme follows the OS), or
    /// `glint.theme.baseColor` or `glint.theme.style`; or shows the themes
    /// folder.
    pub fn apply_theme_outcome(
        &mut self,
        outcome: glint_pickers::theme_picker::ThemeOutcome,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use glint_pickers::theme_picker::ThemeOutcome;
        let choice = match outcome {
            ThemeOutcome::OpenFolder => {
                self.open_themes_folder(cx);
                return;
            }
            ThemeOutcome::Keep(choice) => choice,
        };
        if let Err(error) = keep_theme(choice, cx) {
            self.notify(
                Notification::error("Cannot keep the theme")
                    .message(format!("settings.json was left unchanged: {error}")),
                cx,
            );
        }
    }
}

/// Shows `choice` on every window without keeping it: the theme it names, or the current
/// theme on the base color it names (a theme picker's preview, in a project window or the
/// Agents window).
pub(crate) fn preview_theme(choice: &glint_pickers::theme_picker::ThemeChoice, cx: &mut App) {
    use glint_pickers::theme_picker::ThemeChoice;
    if let ThemeChoice::IconTheme(id) = choice {
        glint_base::extensions::show_icon_theme(id, cx);
        return;
    }
    let mut settings = (*config::settings(cx)).clone();
    let os_dark = matches!(
        cx.window_appearance(),
        gpui_kit::WindowAppearance::Dark | gpui_kit::WindowAppearance::VibrantDark
    );
    let current = glint_extensions_ui::themes::theme_name(&settings, os_dark).to_string();
    settings.workbench.auto_detect_color_scheme = false;
    settings.workbench.color_theme = current;
    match choice {
        ThemeChoice::Theme(name) => settings.workbench.color_theme = name.clone(),
        ThemeChoice::Base(base) => {
            use glint_settings::settings::ThemeBaseColor as B;
            settings.glint.theme_base_color = match base {
                glint_theme::BaseColor::Neutral => B::Neutral,
                glint_theme::BaseColor::Stone => B::Stone,
                glint_theme::BaseColor::Zinc => B::Zinc,
                glint_theme::BaseColor::Gray => B::Gray,
                glint_theme::BaseColor::Slate => B::Slate,
            };
        }
        ThemeChoice::Style(style) => {
            settings.glint.theme_style = glint_extensions_ui::themes::style_setting(*style)
        }
        ThemeChoice::IconTheme(_) => {}
    }
    let name = settings.workbench.color_theme.clone();
    let files = glint_extensions_ui::themes::themes_with(&[name.as_str()], cx);
    let mut theme =
        glint_extensions_ui::themes::build_theme(&settings, os_dark, cx.reduce_motion(), &files);
    if cx.global::<config::AppConfig>().force_static {
        theme.motion.animations = false;
    }
    glint_extensions_ui::themes::install_theme(theme, cx);
}

/// Keeps a theme picker's `choice`: `workbench.colorTheme` (and the preferred theme of its
/// look, when the theme follows the OS), `glint.theme.baseColor`, `glint.theme.style` or
/// `workbench.iconTheme`. The window shows the settings' theme after, kept or not; `Err`
/// says why it was not kept.
pub(crate) fn keep_theme(
    choice: glint_pickers::theme_picker::ThemeChoice,
    cx: &mut App,
) -> anyhow::Result<()> {
    use glint_pickers::theme_picker::ThemeChoice;
    let written = match choice {
        ThemeChoice::Theme(name) => {
            let settings = config::settings(cx);
            let light = glint_theme::theme(cx).appearance == glint_theme::Appearance::Light;
            let mut result = config::write_user_setting(
                "workbench.colorTheme",
                serde_json::Value::String(name.clone()),
                cx,
            );
            if result.is_ok() && settings.workbench.auto_detect_color_scheme {
                let key = if light {
                    "workbench.preferredLightColorTheme"
                } else {
                    "workbench.preferredDarkColorTheme"
                };
                result = config::write_user_setting(key, serde_json::Value::String(name), cx);
            }
            result
        }
        ThemeChoice::Base(base) => config::write_user_setting(
            "glint.theme.baseColor",
            serde_json::Value::String(base.name().to_ascii_lowercase()),
            cx,
        ),
        ThemeChoice::Style(style) => config::write_user_setting(
            "glint.theme.style",
            serde_json::Value::String(style.name().to_ascii_lowercase()),
            cx,
        ),
        ThemeChoice::IconTheme(id) => {
            config::write_user_setting("workbench.iconTheme", serde_json::Value::String(id), cx)
        }
    };
    // An in-memory configuration takes it at once; a file through its
    // watcher (also at once: write_user_setting applies it).
    glint_extensions_ui::themes::apply_theme(cx);
    written
}

/// A theme picker at `list` for `host`: the theme files, the extensions' themes (of the
/// project at `root` too) and the file icon themes, with what the settings have.
pub(crate) fn theme_picker_for(
    list: glint_pickers::theme_picker::ThemeList,
    root: Option<&Path>,
    host: glint_pickers::theme_picker::ThemeHost,
    cx: &mut App,
) -> glint_pickers::theme_picker::ThemePicker {
    use glint_pickers::theme_picker::{IconThemeEntry, ThemeEntry, ThemePicker};
    let settings = config::settings(cx);
    let files = glint_extensions_ui::themes::file_themes(
        glint_extensions_ui::themes::themes_dir(cx).as_deref(),
    );
    let mut entries = ThemeEntry::all(&files);
    // Extensions installed meanwhile (in VS Code, say) show up.
    glint_base::extensions::rescan_if_stale(cx);
    for theme in glint_base::extensions::color_themes_for(root, cx) {
        let taken = entries
            .iter()
            .any(|entry| entry.name.eq_ignore_ascii_case(&theme.label));
        // A theme that cannot be read is left out.
        if !taken && let Some(read) = glint_base::extensions::theme_named(&theme.label, cx) {
            entries.push(ThemeEntry::from_extension(&read, theme.extension));
        }
    }
    let icon_themes = glint_base::extensions::icon_themes_for(root, cx)
        .into_iter()
        .map(|entry| IconThemeEntry {
            id: entry.id,
            label: entry.label,
            extension: entry.extension,
        })
        .collect();
    // What is on the window, by name (auto-detection may have picked it).
    let current = glint_theme::theme(cx).name.to_string();
    ThemePicker::new(
        Some(host),
        list,
        entries,
        current,
        glint_extensions_ui::themes::base_color(&settings),
        glint_extensions_ui::themes::style(&settings),
    )
    .with_icon_themes(icon_themes, settings.workbench.icon_theme.clone())
}

impl Workspace {
    /// Shows the folder of shadcn theme files in Finder (creating it).
    // Makes the themes folder in Glint's own config folder on the user's click: one mkdir.
    #[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
    pub fn open_themes_folder(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = glint_extensions_ui::themes::themes_dir(cx) else {
            self.notify(
                Notification::info("No themes folder")
                    .message("Glint runs without a configuration folder."),
                cx,
            );
            return;
        };
        if let Err(error) = std::fs::create_dir_all(&dir) {
            self.notify(
                Notification::error("Cannot create the themes folder").message(error.to_string()),
                cx,
            );
            return;
        }
        cx.reveal_path(&dir);
    }

    /// Closes the language picker and restores focus.
    pub fn close_language_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = self.popups.language_picker.take() {
            match state.return_focus {
                Some(handle) => window.focus(&handle, cx),
                None => self.focus_editor(window, cx),
            }
            cx.notify();
        }
    }

    /// The open language picker (tests).
    pub fn language_picker(&self) -> Option<&Entity<Picker<LanguagePicker>>> {
        self.popups.language_picker.as_ref().map(|s| &s.picker)
    }

    /// Runs what the language picker chose for its file.
    pub fn apply_language_outcome(
        &mut self,
        outcome: LanguageOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = self.popups.language_target.take().and_then(|d| d.upgrade()) else {
            return;
        };
        match outcome {
            LanguageOutcome::ConfigureSettings(language) => {
                let key = format!("[{}]", language.as_str());
                let has_block = config::user_settings_text(cx)
                    .is_some_and(|text| text.contains(&format!("\"{key}\"")));
                if !has_block
                    && let Err(error) = config::write_user_setting(&key, serde_json::json!({}), cx)
                {
                    self.notify(
                        Notification::error("Cannot open the language settings")
                            .message(format!("settings.json was left unchanged: {error}")),
                        cx,
                    );
                    return;
                }
                self.open_settings_json(false, Some(&key), window, cx);
            }
            outcome => {
                let (say, reapply) = apply_language_to(
                    outcome,
                    &document,
                    self.host_of_document(&document, cx)
                        .read(cx)
                        .root()
                        .map(Path::to_path_buf)
                        .as_deref(),
                    cx,
                );
                if let Some(notification) = say {
                    self.notify(notification, cx);
                }
                if reapply {
                    self.apply_text_options(cx);
                }
            }
        }
        cx.notify();
    }

    /// Closes the branch picker and restores focus.
    pub fn close_branch_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = self.popups.branch_picker.take() {
            match state.return_focus {
                Some(handle) => window.focus(&handle, cx),
                None => self.focus_editor(window, cx),
            }
            cx.notify();
        }
    }

    /// The open branch picker (tests).
    pub fn branch_picker(&self) -> Option<&Entity<Picker<BranchPicker>>> {
        self.popups.branch_picker.as_ref().map(|s| &s.picker)
    }

    /// Runs what the branch picker chose (git in the background), then refreshes the
    /// branch, the Git tool and the gutters. Git's refusal (local changes in the way,
    /// a name that exists) becomes an error notification.
    pub fn apply_branch_outcome(
        &mut self,
        outcome: BranchOutcome,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let project = self.project.clone();
        let Some(repo) = project
            .as_ref()
            .and_then(|p| p.read(cx).project().repository().cloned())
        else {
            return;
        };
        // History's branches are the Git tool's own: nothing to check out.
        let outcome = match outcome {
            BranchOutcome::History(scope) => {
                for git in self.items_of::<glint_tabs::items::tools::GitItem>(cx) {
                    let tool = git.read(cx).tool().clone();
                    tool.update(cx, |tool, cx| tool.set_history_scope(scope.clone(), cx));
                }
                return;
            }
            outcome => outcome,
        };
        let Some(title) = glint_pickers::branches::failure_title(&outcome) else {
            return;
        };
        let task = cx
            .background_spawn(async move { glint_pickers::branches::run_outcome(&repo, &outcome) });
        self.git.ops.push(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.notify(Notification::error(title).message(git_failure(&error)), cx);
                }
                if let Some(project) = project {
                    project.update(cx, |p, cx| p.refresh_git(cx));
                }
                this.refresh_git_views(cx);
                cx.notify();
            })
            .ok();
        }));
        self.git.ops.retain(|t| !t.is_ready());
    }

    /// Closes the popup and restores focus.
    pub fn close_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = self.popups.popup.take() {
            match state.return_focus {
                Some(handle) => window.focus(&handle, cx),
                None => self.focus_editor(window, cx),
            }
            cx.notify();
        }
    }

    /// The Actions list with key labels, rebuilt only when the configuration (keymap)
    /// or the interface language changed since the last popup.
    fn command_entries(&mut self, cx: &App) -> std::sync::Arc<Vec<popup::CommandEntry>> {
        let version = cx.global::<config::AppConfig>().version;
        let locale = glint_ui::locale(cx);
        if let Some((cached, cached_locale, entries)) = &self.popups.command_cache
            && *cached == version
            && *cached_locale == locale
        {
            return entries.clone();
        }
        let entries = std::sync::Arc::new(palette_entries(cx));
        self.popups.command_cache = Some((version, locale, entries.clone()));
        entries
    }

    /// The ids of the commands this window's palette offers now (tests).
    pub fn palette_commands(&mut self, cx: &mut Context<Self>) -> Vec<String> {
        self.popup_sources(cx)
            .commands
            .iter()
            .map(|entry| entry.id.to_string())
            .collect()
    }

    /// The commands this window's palette offers now, each with its id, its label and the
    /// English one beside a translated label (tests).
    pub fn palette_labels(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Vec<(String, String, Option<String>)> {
        self.popup_sources(cx)
            .commands
            .iter()
            .map(|entry| {
                (
                    entry.id.to_string(),
                    entry.label.to_string(),
                    entry.alias.as_ref().map(|alias| alias.to_string()),
                )
            })
            .collect()
    }

    fn popup_sources(&mut self, cx: &mut Context<Self>) -> PopupSources {
        let mut commands = self.command_entries(cx).as_ref().clone();
        // The chat's worktree commands are listed only for a worktree chat in sight; New Chat in a
        // Worktree always is.
        if !self.worktree_chat_in_front(cx) {
            commands.retain(|entry| !worktrees::WORKTREE_COMMANDS.contains(&entry.id.as_ref()));
        }
        if !self.worktree_folder_in_front(cx) {
            let folder = worktrees::WORKTREE_FOLDER_COMMANDS;
            commands.retain(|entry| !folder.contains(&entry.id.as_ref()));
        }
        // What a chat does itself needs a chat in front that does it.
        if !self.chat_commands_offered(cx) {
            commands.retain(|entry| !worktrees::needs_a_chat(&entry.id, cx));
        }
        // Open as Text and Open as Drawing only for a file that has both.
        self.keep_view_commands(&mut commands, cx);
        self.keep_panel_commands(&mut commands, cx);
        // Run Worktree Setup only where it can run.
        if !self.worktree_setup_offered(cx) {
            commands.retain(|entry| entry.id.as_ref() != "glint.agent.runWorktreeSetup");
        }
        // Toggle Ultracode only where the chat in front can have it.
        if !self.ultracode_offered(cx) {
            commands.retain(|entry| entry.id.as_ref() != "glint.agent.toggleUltracode");
        }
        // Ask a Side Question only where the chat in front takes one.
        if !self.side_questions_offered(cx) {
            commands.retain(|entry| entry.id.as_ref() != "glint.agent.sideQuestion");
        }
        // The goal's commands where the chat in front has a use for them.
        commands.retain(|entry| {
            let id = entry.id.as_ref();
            !glint_agent_ui::agent::goal::COMMANDS.contains(&id)
                || self.goal_command_offered(id, cx)
        });
        // Stop Workflow only while one runs there.
        if !self.workflow_runs_in_front(cx) {
            commands.retain(|entry| entry.id.as_ref() != "glint.agent.stopWorkflow");
        }
        // Compare Runs only for a run of several. The main chat's in a window that has one.
        if self.main_project.is_none() {
            commands.retain(|entry| !main_chat::MAIN_CHAT_COMMANDS.contains(&entry.id.as_ref()));
        }
        if !self.runs_chat_in_sight(cx) {
            commands.retain(|entry| entry.id.as_ref() != "glint.agent.compareRuns");
        }
        let hub = cx.global::<glint_base::command_hub::CommandHub>();
        // An extension this window's project turned off shows none of its commands.
        if !hub.extension_commands().is_empty() {
            let off = glint_base::extensions::disabled_for(self.root(cx).as_deref(), cx);
            let hidden: HashSet<&str> = hub
                .extension_commands()
                .iter()
                .filter(|command| {
                    off.contains(&command.extension)
                        || (extension_panels::registered(&command.id, cx)
                            && !self.tooling.panel_extensions.contains(&command.extension))
                })
                .map(|command| command.id.as_str())
                .collect();
            commands.retain(|entry| !hidden.contains(entry.id.as_ref()));
        }
        let keymap = config::keymap(cx);
        // The window's own folder's files.
        let project = self.project.as_ref().map(|p| p.read(cx));
        let root = project.map(|p| p.root().to_path_buf());
        let rel = |path: &Path| project.and_then(|p| p.relative(path));
        let mut open_files = Vec::new();
        for id in self.center.panes() {
            let Some(pane) = self.panes.get(&id) else {
                continue;
            };
            for tab in pane.read(cx).tabs() {
                if let Some(path) = tab.item.project_path(cx) {
                    let file = rel(&path).unwrap_or_else(|| path.display().to_string());
                    if !open_files.contains(&file) {
                        open_files.push(file);
                    }
                }
            }
        }
        let active = self.active_item(cx);
        let active_outline: Vec<OutlineEntry> =
            active.as_ref().map(|i| i.outline(cx)).unwrap_or_default();
        let active_line_count = self
            .active_editor(cx)
            .map(|e| saturate::<u32>(e.read(cx).document(cx).read(cx).line_count()));
        let prefix_keys = [
            "workbench.action.showCommands",
            "workbench.action.showAllSymbols",
            "workbench.action.gotoSymbol",
            "workbench.action.gotoLine",
        ]
        .into_iter()
        .filter_map(|id| {
            let key = keymap.primary_keys(id)?.to_gpui();
            Some((SharedString::from(id), SharedString::from(key)))
        })
        .collect();
        let active_title = active
            .as_ref()
            .filter(|i| i.project_path(cx).is_some())
            .map(|i| i.title(cx));
        let registry = cx.global::<ToolRegistry>();
        let locale = glint_ui::locale(cx);
        let tools = registry
            .iter()
            .map(|t| (t.id, t.id.name(locale).into(), t.icon, t.dock))
            .collect();
        let mut tool_instances = Vec::new();
        for (island, pane) in self.all_panes() {
            if let IslandRef::Dock(dock) = island {
                // Default tools of a panel that was never shown count as active.
                for tool in &self.docks[dock.index()].pending {
                    tool_instances.push(popup::ToolInstance {
                        tool: *tool,
                        item: None,
                        title: tool.name(locale).into(),
                        location: dock.name().into(),
                    });
                }
            }
            for tab in pane.read(cx).tabs() {
                if let Some(tool) = tab.item.tool_id(cx) {
                    tool_instances.push(popup::ToolInstance {
                        tool,
                        item: Some(tab.item.item_id()),
                        title: tab.item.title(cx),
                        location: match island {
                            IslandRef::Editor(_) => "editor".into(),
                            IslandRef::Dock(dock) => dock.name().into(),
                        },
                    });
                }
            }
        }
        let weak = cx.entity().downgrade();
        let host: popup::OutcomeHandler = {
            let weak = weak.clone();
            std::rc::Rc::new(move |outcome, query, window, cx| {
                weak.update(cx, |workspace, cx| {
                    if let Some(query) = query {
                        workspace.remember_search(query);
                    }
                    workspace.apply_popup_outcome(outcome, window, cx)
                })
                .ok();
            })
        };
        let find_symbols: popup::FindSymbols = std::rc::Rc::new(move |cx| {
            weak.upgrade()
                .map(|workspace| workspace.read(cx).workspace_symbols(cx))
                .unwrap_or_default()
        });
        PopupSources {
            platform: Some(glint_theme::platform(cx)),
            locale,
            host: Some(host),
            find_symbols: Some(find_symbols),
            root,
            index: project.map(|p| p.index().clone()),
            options: project.map(|p| p.project().options().clone()),
            recent: project.map(|p| p.recent.clone()),
            recent_files: self.recents.files.clone(),
            open_files,
            active_outline,
            active_line_count,
            prefix_keys,
            active_title,
            // Built when a `#` query asks for them (see `Workspace::workspace_symbols`).
            workspace_symbols: None,
            commands,
            recent_commands: self.recents.commands.clone(),
            tools,
            tool_instances,
            terminal_profiles: {
                let settings = config::settings(cx);
                let profiles = glint_pickers::terminal_profiles::profiles(&settings);
                let default = glint_pickers::terminal_profiles::default_name(&settings, &profiles);
                let mut rows: Vec<(SharedString, SharedString, bool)> = profiles
                    .into_iter()
                    .map(|profile| {
                        let is_default = default.as_deref() == Some(profile.name.as_str());
                        (profile.name.into(), profile.program.into(), is_default)
                    })
                    .collect();
                // The default first: ↵ right after "+" opens what a plain new
                // terminal would.
                rows.sort_by_key(|(_, _, is_default)| !is_default);
                rows
            },
            recent_searches: self.recents.searches.clone(),
            recent_workspaces: if self.project.is_none() {
                persistence::load_recent()
                    .into_iter()
                    .map(|r| (r.name.into(), r.path))
                    .collect()
            } else {
                Vec::new()
            },
            only: None,
        }
    }

    /// Symbols of every open file (⌘T / `#`), from the editors' cached outlines.
    pub fn workspace_symbols(&self, cx: &App) -> Vec<popup::FileSymbol> {
        let project = self.project.as_ref().map(|p| p.read(cx));
        let mut seen: Vec<PathBuf> = Vec::new();
        let mut out = Vec::new();
        for id in self.center.panes() {
            let Some(pane) = self.panes.get(&id) else {
                continue;
            };
            for tab in pane.read(cx).tabs() {
                let Some(path) = tab.item.project_path(cx) else {
                    continue;
                };
                if seen.contains(&path) {
                    continue;
                }
                seen.push(path.clone());
                let file = project
                    .and_then(|p| p.relative(&path))
                    .unwrap_or_else(|| path.display().to_string());
                for entry in tab.item.outline(cx) {
                    out.push(popup::FileSymbol {
                        entry,
                        file: file.clone().into(),
                        path: path.clone(),
                    });
                }
            }
        }
        out
    }

    /// Applies a confirmed popup row.
    pub fn apply_popup_outcome(
        &mut self,
        outcome: PopupOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            PopupOutcome::OpenFile {
                path,
                position,
                split,
            } => {
                if split {
                    self.split_pane(Direction::Right, false, window, cx);
                }
                self.open_path(&path, OpenMode::Permanent, position, window, cx);
            }
            PopupOutcome::GoToLine(line, column) => {
                if let Some(item) = self.active_item(cx) {
                    item.navigate_to(line, column, window, cx);
                    item.focus_handle(cx);
                    pane::focus(&self.active_pane().clone(), window, cx);
                }
            }
            PopupOutcome::RunCommand(id) => self.run_command(&id, window, cx),
            PopupOutcome::NewTool(tool) => self.new_tool(tool, None, window, cx),
            PopupOutcome::NewTerminal(profile) => {
                self.new_terminal_with_profile(&profile, window, cx)
            }
            PopupOutcome::DefaultTerminal(profile) => self.set_default_terminal(&profile, cx),
            PopupOutcome::FocusItem(item) => self.focus_item(item, window, cx),
            PopupOutcome::FocusTool(tool) => self.focus_tool(tool, window, cx),
            PopupOutcome::OpenWorkspace(path) => self.open_workspace(path, window, cx),
        }
    }

    /// Remembers a search query for the Search mode's empty state.
    pub fn remember_search(&mut self, query: String) {
        self.recents.searches.retain(|q| *q != query);
        self.recents.searches.insert(0, query);
        self.recents.searches.truncate(10);
    }

    /// Runs a command id through its registered action.
    pub fn run_command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        // The palette's "Agent: <name>" of an added agent.
        if let Some(agent) = id.strip_prefix(USE_AGENT) {
            self.use_agent(agent, window, cx);
            return;
        }
        let action = cx
            .global::<glint_base::command_hub::CommandHub>()
            .action(id);
        self.recents.commands.retain(|c| c.as_ref() != id);
        self.recents.commands.insert(0, id.to_string().into());
        self.recents.commands.truncate(20);
        // What a chat does is seen in the chat in front.
        if worktrees::is_a_chats(id, cx)
            && let Some(chat) = self.chat_in_front(false, window, cx)
        {
            self.uncover_item(chat.entity_id(), cx);
        }
        // The worktree commands act on the chat in front, wherever the keyboard is.
        if self.run_worktree_command(id, window, cx) {
            return;
        }
        // So do Find Issues and Fix All Issues, or a Changes tab's or a diff's.
        if self.run_findings_command(id, window, cx) {
            return;
        }
        // So do a chat's dev servers', else they act on the project.
        if glint_tabs::preview::COMMANDS.contains(&id) {
            self.run_preview_command(id, window, cx);
            return;
        }
        match action {
            Some(action) => {
                // What a chat does itself starts in the chat in front. The keyboard stays where
                // it is, unless the command takes it (to the chat's field, to its find bar).
                if let Some(chat) = self.chat_to_run_in(id, window, cx) {
                    window.defer(cx, move |window, cx| {
                        window.draw(cx).clear(cx);
                        chat.dispatch_action(action.as_ref(), window, cx)
                    });
                    return;
                }
                let inside = self.focus.contains_focused(window, cx);
                // Tool and editor commands only reach their view when it has focus, and only
                // once it is drawn: till now its panel may have been closed, or another island
                // maximized over it.
                if self.focus_owner(id, window, cx) {
                    window.defer(cx, move |window, cx| {
                        window.draw(cx).clear(cx);
                        window.dispatch_action(action, cx)
                    });
                } else if inside {
                    window.dispatch_action(action, cx)
                } else {
                    // Nothing of this window has the keyboard (a click on the
                    // welcome page moves no focus): dispatched from the window,
                    // the action would start above the workspace's handlers.
                    let focus = self.focus.clone();
                    window.defer(cx, move |window, cx| {
                        focus.dispatch_action(action.as_ref(), window, cx)
                    });
                }
            }
            None => self.notify(not_available(id, cx), cx),
        }
    }

    /// Runs a workspace command (one bound in the `Workspace` context) as its key
    /// would, for buttons such as the empty editor's rows. The action goes to the
    /// workspace root's own node: `window.dispatch_action` starts at the focused
    /// element, and with nothing focused at the window root, above the root's
    /// handlers. Starting here reaches them whatever has focus.
    pub fn run_workspace_command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let action = cx
            .global::<glint_base::command_hub::CommandHub>()
            .action_in(id, glint_base::actions::KEY_CONTEXT);
        let Some(action) = action else {
            log::warn!("{id} is not a workspace command");
            return;
        };
        let focus = self.focus.clone();
        // Deferred: the handlers update this workspace, which is borrowed here.
        window.defer(cx, move |window, cx| {
            focus.dispatch_action(action.as_ref(), window, cx)
        });
    }

    // ----- notifications -----

    /// Shows a notification (toast + center).
    pub fn notify(&mut self, notification: Notification, cx: &mut Context<Self>) {
        self.notices.notifications.push(notification);
        cx.notify();
    }

    /// Mutable notifications (dismissing a toast).
    pub fn notifications_mut(&mut self) -> &mut Notifications {
        &mut self.notices.notifications
    }

    fn pull_config_problems(&mut self, cx: &mut Context<Self>) {
        if !cx.has_global::<config::AppConfig>() {
            return;
        }
        let problems = cx.global_mut::<config::AppConfig>().take_problems();
        for problem in problems {
            let notification = if problem.error {
                Notification::error(format!("{} has errors", problem.file))
            } else {
                Notification::warning(format!("{} has warnings", problem.file))
            };
            self.notify(notification.message(problem.message), cx);
        }
    }

    /// Pushes the editor options to every editor and editable diff of this window: the settings'
    /// (with per-language blocks), and the snippets of the Glint extensions this window's project
    /// turns off, read once.
    pub(super) fn apply_editor_options(&mut self, cx: &mut Context<Self>) {
        let root = self.root(cx);
        let hidden = glint_base::extensions::hidden_in(root.as_deref(), cx);
        let options_of = |document: &Entity<glint_editor::Document>, cx: &mut App| {
            // Both file associations and installed grammars can change while a tab stays open.
            ProjectHost::apply_language(document, root.as_deref(), cx);
            let mut options = glint_tabs::items::editor::options_for(document, cx);
            options.hidden_snippet_extensions = hidden.clone();
            options
        };
        for editor in self.items_of::<EditorItem>(cx) {
            let options = options_of(&editor.read(cx).document(cx), cx);
            editor.update(cx, |e, cx| e.set_options(options, cx));
        }
        // Editable diffs use the same editor options.
        for diff in self.items_of::<DiffItem>(cx) {
            let Some(document) = diff.read(cx).document().cloned() else {
                continue;
            };
            let options = options_of(&document, cx);
            diff.update(cx, |d, cx| d.set_editor_options(options, cx));
        }
    }

    /// Pushes the current settings to every terminal and editor: font, size,
    /// cursor (`terminal.*`), and `editor.*` / `files.*` with per-language blocks.
    fn apply_text_options(&mut self, cx: &mut Context<Self>) {
        let settings = config::settings(cx);
        for terminal in self.items_of::<glint_tabs::items::terminal::TerminalTool>(cx) {
            terminal.update(cx, |t, cx| t.apply_settings(&settings, cx));
        }
        self.apply_editor_options(cx);
        self.links_settings_changed(cx);
        let commit_options = Self::commit_diff_options(cx);
        for commit in self.items_of::<CommitItem>(cx) {
            commit.update(cx, |c, cx| c.set_editor_options(commit_options.clone(), cx));
        }
    }

    fn on_config_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let version = cx.global::<config::AppConfig>().version;
        if version == self.config_version {
            return;
        }
        self.config_version = version;
        // An open ⇧⌘P follows a new interface language.
        self.locale_changed(window, cx);
        self.pull_config_problems(cx);
        self.folder
            .host
            .update(cx, |host, cx| host.lint_settings_changed(cx));
        self.format_settings_changed();
        self.lsp_settings_changed(cx);
        // The Work tool's settings: loose chats at once, the folder on the next read.
        self.work_settings_changed(cx);
        // The plan's limits beside the chats' model menus.
        glint_agent_ui::agent::usage::set_codex_program(
            config::settings(cx)
                .glint
                .agent_codex_path
                .clone()
                .unwrap_or_default(),
            cx,
        );
        glint_agent_ui::agent::usage::set_mode(config::settings(cx).glint.agent_usage_limits, cx);
        // As the servers do: a project the settings do not follow reads its
        // own list of turned-off extensions again.
        self.follow_given(cx);
        self.worktree_options_changed(cx);
        self.project_options_changed(cx);
        let settings = config::settings(cx);
        self.apply_text_options(cx);
        // `window.zoomLevel` may have changed.
        crate::zoom::apply(window, cx);
        let side_by_side = settings.workbench.diff_side_by_side;
        for diff in self.items_of::<DiffItem>(cx) {
            diff.update(cx, |d, cx| d.set_side_by_side(side_by_side, cx));
        }
        for commit in self.items_of::<CommitItem>(cx) {
            commit.update(cx, |c, cx| c.set_side_by_side(side_by_side, cx));
        }
        let sections =
            glint_project_host::extension_host::settings_sections(self.root(cx).as_deref(), cx);
        for view in self.items_of::<SettingsItem>(cx) {
            view.update(cx, |v, cx| {
                v.set_extensions(sections.clone(), window, cx);
                v.reload(window, cx);
            });
        }
        cx.notify();
    }

    /// The folder's filters follow the settings (`explorer.excludeGitIgnore`,
    /// `files.exclude`) without it being opened again, as in VS Code: Files hides or lists
    /// what they name at once.
    fn project_options_changed(&mut self, cx: &mut Context<Self>) {
        let Some(project) = self.project.clone() else {
            return;
        };
        let root = project.read(cx).root().to_path_buf();
        let options = project::project_options(&config::settings_for_project(&root, cx));
        if let Err(error) = project.update(cx, |project, cx| project.set_options(options, cx)) {
            self.notify(
                Notification::error("Cannot apply files.exclude")
                    .message(format!("{error}. Files keeps the filters it had.")),
                cx,
            );
        }
    }

    // ----- overlays -----

    /// Opens or closes a title-bar popover, and leaves the keyboard where it is. A menu's
    /// button gives the menu the keyboard: [`Workspace::toggle_title_menu`].
    pub fn toggle_overlay(&mut self, overlay: Overlay, cx: &mut Context<Self>) {
        self.popups.overlay = if self.popups.overlay == Some(overlay) {
            None
        } else {
            Some(overlay)
        };
        if self.popups.overlay == Some(Overlay::Notifications) {
            self.notices.notifications.mark_all_read();
        }
        cx.notify();
    }

    /// Acts on one of the title bar's window buttons (Linux; Windows acts on its
    /// own). Closing asks about unsaved changes first, like the Close Window
    /// command.
    pub fn window_control(
        &mut self,
        control: glint_ui::WindowControl,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match control {
            glint_ui::WindowControl::Minimize => window.minimize_window(),
            glint_ui::WindowControl::ToggleMaximize => window.zoom_window(),
            glint_ui::WindowControl::Close => self.close_window(window, cx),
            glint_ui::WindowControl::Menu(position) => window.show_window_menu(position),
        }
    }

    /// Checks out a branch from the branch popover.
    pub fn checkout(&mut self, branch: String, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_overlay(window, cx);
        let Some(project) = self.project.clone() else {
            return;
        };
        let task = project.update(cx, |p, cx| p.checkout(branch.clone(), cx));
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| match result {
                Ok(()) => this.notify(Notification::success(format!("Switched to {branch}")), cx),
                Err(error) => this.notify(
                    Notification::error(format!("Cannot check out {branch}"))
                        .message(error.to_string()),
                    cx,
                ),
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    // ----- onboarding / welcome -----

    /// Sets Glint up from the first step (theme): the "Get Started" tab, or the
    /// setup page when no folder is open.
    pub fn show_onboarding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_onboarding_at(Step::Theme, window, cx);
    }

    /// "Import Settings": the setup at the import, as [`Self::show_onboarding`].
    pub fn show_import_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_onboarding_at(Step::Import, window, cx);
    }

    fn show_onboarding_at(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        // A window without a folder draws only its welcome page: a tab would
        // never be seen, so the setup takes the welcome page's place.
        if self.project.is_none() {
            self.open_setup(window, cx);
            return;
        }
        let existing = self.all_panes().into_iter().find_map(|(_, pane)| {
            pane.read(cx).tabs().iter().find_map(|t| {
                t.item
                    .to_any_entity()
                    .downcast::<OnboardingItem>()
                    .ok()
                    .map(|item| (t.item.item_id(), item))
            })
        });
        if let Some((id, item)) = existing {
            OnboardingItem::show_as(&item, Placement::Tab, Some(step), cx);
            self.focus_item(id, window, cx);
            return;
        }
        let item = self.new_onboarding(window, cx);
        OnboardingItem::show_as(&item, Placement::Tab, Some(step), cx);
        self.add_onboarding_tab(Box::new(item), window, cx);
    }

    fn new_onboarding(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<OnboardingItem> {
        let config_dir = glint_settings::ConfigPaths::user()
            .map(|p| p.dir().to_path_buf())
            .unwrap_or_else(std::env::temp_dir);
        // Detecting other editors reads their config folders (read-only); tests and
        // screenshots (no persistence) skip it.
        let detect = self.options.persist;
        cx.new(|cx| OnboardingItem::new(config_dir, detect, window, cx))
    }

    fn add_onboarding_tab(
        &mut self,
        item: Box<dyn ItemHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self.active_pane().clone();
        pane.update(cx, |pane, cx| {
            pane.add_item(item, false, Some(0), true, window, cx);
        });
        cx.notify();
    }

    /// Shows the setup on the welcome page (a window without a folder) and
    /// gives it the keyboard.
    fn open_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let item = match &self.start.setup {
            Some(setup) => setup.item.clone(),
            None => {
                let item = self.new_onboarding(window, cx);
                OnboardingItem::show_as(&item, Placement::Page, None, cx);
                let subscription =
                    cx.subscribe_in(&item, window, |this, _, event: &ItemEvent, window, cx| {
                        match event {
                            ItemEvent::CloseRequested => this.close_setup(window, cx),
                            event => this.on_item_event(None, event.clone(), window, cx),
                        }
                    });
                self.start.setup = Some(SetupPage {
                    item: item.clone(),
                    _subscription: subscription,
                });
                item
            }
        };
        window.focus(&Focusable::focus_handle(item.read(cx), cx), cx);
        cx.notify();
    }

    /// The setup page is done or skipped: the window shows the welcome page.
    fn close_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.start.setup.take().is_some() {
            self.finish_onboarding();
            window.focus(
                &Focusable::focus_handle(self.start.welcome.read(cx), cx),
                cx,
            );
            cx.notify();
        }
    }

    fn welcome_is_open(&self, cx: &App) -> bool {
        let id = self.start.welcome.entity_id();
        self.all_panes()
            .iter()
            .any(|(_, pane)| pane.read(cx).index_of(id).is_some())
    }

    /// Opens the welcome page as a tab.
    pub fn show_welcome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.project.is_none() {
            return;
        }
        // One entity can only live in one tab: focus the existing welcome tab.
        let id = self.start.welcome.entity_id();
        if self.welcome_is_open(cx) {
            self.focus_item(id, window, cx);
            return;
        }
        let item: Box<dyn ItemHandle> = Box::new(self.start.welcome.clone());
        let pane = self.active_pane().clone();
        pane.update(cx, |pane, cx| {
            pane.add_item(item, false, None, true, window, cx);
        });
        self.uncover(IslandRef::Editor(self.active_pane), cx);
    }

    // ----- persistence -----

    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        if !self.options.persist {
            return;
        }
        self.closing.save_task = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(600))
                .await;
            this.update(cx, |this, cx| this.save_now(cx)).ok();
        }));
    }

    /// Writes `layout.json` now.
    pub fn save_now(&mut self, cx: &mut Context<Self>) {
        self.closing.save_task = None;
        if !self.options.persist {
            return;
        }
        let layout = self.serialize_layout(cx);
        let Some(root) = self.root(cx) else {
            // A window with no folder of its own comes back with its tabs, as the Agents window
            // did; one that holds none does not.
            if layout_holds_tabs(&layout) {
                if let Err(error) = persistence::save_no_folder_layout(&layout) {
                    log::warn!("no-folder-window.json: {error}");
                }
            } else {
                persistence::forget_no_folder_layout();
            }
            return;
        };
        if let Err(error) = persistence::save_layout(&root, &layout) {
            log::warn!("layout.json: {error}");
        }
    }

    /// The layout as saved to `layout.json`.
    pub fn serialize_layout(&self, cx: &App) -> WorkspaceLayout {
        let pane_of = |pane: &Entity<Pane>| {
            let pane = pane.read(cx);
            let mut tabs = Vec::new();
            let mut active = 0;
            for (ix, tab) in pane.tabs().iter().enumerate() {
                if let Some(mut item) = tab.item.serialize(cx) {
                    // Only a pinned extension page is saved.
                    if tab.preview && matches!(item, SerializedItem::ExtensionPage { .. }) {
                        // The tab before it is saved as in front: a preview
                        // opens after the one that was.
                        if ix == pane.active_index() {
                            active = tabs.len().saturating_sub(1);
                        }
                        continue;
                    }
                    if let SerializedItem::File { preview, .. } = &mut item {
                        *preview = tab.preview;
                    }
                    if ix == pane.active_index() {
                        active = tabs.len();
                    }
                    tabs.push(item);
                }
            }
            SerializedPane { tabs, active }
        };
        fn member(
            m: &Member,
            panes: &BTreeMap<PaneId, Entity<Pane>>,
            pane_of: &dyn Fn(&Entity<Pane>) -> SerializedPane,
        ) -> SerializedMember {
            match m {
                Member::Pane(id) => {
                    SerializedMember::Pane(panes.get(id).map(pane_of).unwrap_or_default())
                }
                Member::Split {
                    axis,
                    members,
                    flexes,
                } => SerializedMember::Split {
                    axis: axis.name().into(),
                    flexes: flexes.clone(),
                    members: members.iter().map(|m| member(m, panes, pane_of)).collect(),
                },
            }
        }
        let panel = |dock: Dock| {
            let state = &self.docks[dock.index()];
            let mut pane = pane_of(&state.pane);
            for tool in &state.pending {
                pane.tabs.push(SerializedItem::Tool {
                    tool: tool.as_str().into(),
                    state: None,
                });
            }
            SerializedPanel {
                open: state.open,
                size: state.size,
                pane,
            }
        };
        WorkspaceLayout {
            version: persistence::LAYOUT_VERSION,
            left: panel(Dock::Left),
            bottom: panel(Dock::Bottom),
            right: panel(Dock::Right),
            center: member(&self.center, &self.panes, &pane_of),
            active_pane: self
                .center
                .panes()
                .iter()
                .position(|p| *p == self.active_pane)
                .unwrap_or(0),
            recent_files: self.recents.files.clone(),
            // Every layout this Glint writes has been offered both tools: new
            // layouts start with them, saved ones got them in `apply_layout`.
            offered: persistence::OFFERED_TOOLS
                .iter()
                .map(|(tool, _)| (*tool).to_string())
                .collect(),
            board: self.saved_board(),
        }
    }

    fn restore_layout(&mut self, root: &Path, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(layout) = persistence::load_layout(root) else {
            return false;
        };
        self.apply_layout(&layout, root, window, cx);
        true
    }

    /// A window with no folder of its own takes `layout` in place of its panels' tabs: the Agents
    /// window's islands, brought back once. Its paths are absolute.
    pub fn take_layout(
        &mut self,
        layout: &WorkspaceLayout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for dock in Dock::ALL {
            let pane = self.docks[dock.index()].pane.clone();
            let ids: Vec<_> = pane
                .read(cx)
                .tabs()
                .iter()
                .map(|tab| tab.item.item_id())
                .collect();
            pane.update(cx, |pane, cx| {
                for id in ids {
                    pane.close_item(id, cx);
                }
            });
        }
        self.apply_layout(layout, Path::new(""), window, cx);
    }

    /// Rebuilds panels and splits from a saved layout.
    pub fn apply_layout(
        &mut self,
        layout: &WorkspaceLayout,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let layout = &with_offered_tools(layout);
        self.recents.files = layout.recent_files.clone();
        // Before the tabs: a board restored below opens with the project's view and filter.
        self.restore_saved_board(layout.board.clone());
        for dock in Dock::ALL {
            let saved = match dock {
                Dock::Left => &layout.left,
                Dock::Bottom => &layout.bottom,
                Dock::Right => &layout.right,
            };
            let only_tools = saved
                .pane
                .tabs
                .iter()
                // Tools with something to restore are made at once.
                .all(|t| matches!(t, SerializedItem::Tool { state: None, .. }));
            let state = &mut self.docks[dock.index()];
            state.open = saved.open;
            state.size = if saved.size.is_finite() && saved.size > 0. {
                saved.size
            } else {
                layout::limits(dock).default
            };
            state.pending.clear();
            if !state.open && only_tools {
                // Created lazily the first time the panel is shown.
                state.pending = saved
                    .pane
                    .tabs
                    .iter()
                    .filter_map(|t| match t {
                        SerializedItem::Tool { tool, .. } => ToolId::from_id(tool),
                        _ => None,
                    })
                    .collect();
            } else {
                // Open panels (and panels holding files) are restored right away,
                // in their saved order.
                let pane = self.docks[dock.index()].pane.clone();
                self.restore_pane(&pane, &saved.pane, root, window, cx);
                if pane.read(cx).is_empty() {
                    self.docks[dock.index()].open = false;
                }
            }
        }
        let first = self.active_pane;
        let mut panes_in_order = Vec::new();
        let center =
            self.restore_member(&layout.center, first, root, &mut panes_in_order, window, cx);
        self.center = center;
        if let Some(active) = panes_in_order.get(layout.active_pane).copied() {
            self.active_pane = active;
        }
        // The previews stay as they were kept: the editor in front is no other one than before.
        if let Some(editor) = self.active_markdown_editor(cx) {
            self.note_markdown_editor(&editor);
        }
        // Restore recency for the finder.
        if let Some(project) = &self.project {
            let files = layout.recent_files.clone();
            project.update(cx, |p, _| {
                for rel in files.iter().rev() {
                    p.recent.touch(rel);
                }
            });
        }
        self.feed_tools(cx);
    }

    fn restore_member(
        &mut self,
        saved: &SerializedMember,
        reuse: PaneId,
        root: &Path,
        order: &mut Vec<PaneId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Member {
        match saved {
            SerializedMember::Pane(pane) => {
                let id = if order.is_empty() && self.panes.contains_key(&reuse) {
                    reuse
                } else {
                    self.new_editor_pane(window, cx)
                };
                order.push(id);
                if let Some(entity) = self.panes.get(&id).cloned() {
                    self.restore_pane(&entity, pane, root, window, cx);
                }
                Member::Pane(id)
            }
            SerializedMember::Split {
                axis,
                flexes,
                members,
            } => {
                let axis = Axis::from_name(axis).unwrap_or(Axis::Horizontal);
                let members: Vec<Member> = members
                    .iter()
                    .map(|m| self.restore_member(m, reuse, root, order, window, cx))
                    .collect();
                match members.len() {
                    0 => Member::Pane(reuse),
                    1 => members.into_iter().next().unwrap_or(Member::Pane(reuse)),
                    n => {
                        let flexes = if flexes.len() == n && flexes.iter().all(|f| *f > 0.) {
                            flexes.clone()
                        } else {
                            vec![1.; n]
                        };
                        Member::Split {
                            axis,
                            members,
                            flexes,
                        }
                    }
                }
            }
        }
    }

    // One stat of the file a restored tab shows, when a window opens: it decides whether the tab
    // comes back.
    #[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
    fn restore_pane(
        &mut self,
        pane: &Entity<Pane>,
        saved: &SerializedPane,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The saved active index counts saved tabs; skipped ones shift it.
        let mut active = 0;
        for (saved_ix, item) in saved.tabs.iter().enumerate() {
            let (handle, preview): (Box<dyn ItemHandle>, bool) = match item {
                SerializedItem::File {
                    path,
                    preview,
                    line,
                    column,
                } => {
                    let path = if Path::new(path).is_absolute() {
                        PathBuf::from(path)
                    } else {
                        root.join(path)
                    };
                    if !path.is_file() {
                        continue;
                    }
                    let handle = self.new_file_item(&path, window, cx);
                    handle.navigate_to(*line, *column, window, cx);
                    (handle, *preview)
                }
                SerializedItem::Tool { tool, state } => {
                    let Some(tool) = ToolId::from_id(tool) else {
                        continue;
                    };
                    // A chat another window shows already is that chat here too (one chat in two
                    // windows is one session, one process).
                    let held = match (tool, state) {
                        // The project's main chat is one, wherever it is shown; with main chats
                        // switched off its tab stays away.
                        (ToolId::Agent, Some(state)) if state["mainChat"].is_string() => {
                            let project = state["project"]
                                .as_str()
                                .map_or_else(|| root.to_path_buf(), PathBuf::from);
                            let Some(chat) = self.main_chat_of_tab(&project, state, window, cx)
                            else {
                                continue;
                            };
                            Some(chat)
                        }
                        (ToolId::Agent, Some(state)) => live_chat_for(state, cx.entity_id(), cx),
                        _ => None,
                    };
                    if let Some(chat) = held {
                        let item = cx.new(|cx| AgentItem::with_chat(chat, window, cx));
                        (Box::new(item) as Box<dyn ItemHandle>, false)
                    } else {
                        // A chat of another folder comes back in its folder.
                        let project = match (tool, state) {
                            (ToolId::Agent, Some(state)) => state
                                .get("project")
                                .and_then(serde_json::Value::as_str)
                                .map(PathBuf::from)
                                .filter(|project| {
                                    Some(project.as_path()) != self.root(cx).as_deref()
                                }),
                            _ => None,
                        };
                        let built = match project {
                            Some(project) => {
                                let ctx = self.tool_context_for(Some(&project), cx);
                                let registry = cx.global::<ToolRegistry>().clone();
                                registry.build(tool, &ctx, window, cx)
                            }
                            None => self.build_tool(tool, window, cx),
                        };
                        let Some(handle) = built else {
                            continue;
                        };
                        if let Some(state) = state {
                            handle.restore_state(state, window, cx);
                        }
                        (handle, false)
                    }
                }
                SerializedItem::Welcome if !self.welcome_is_open(cx) => {
                    (Box::new(self.start.welcome.clone()), false)
                }
                SerializedItem::Welcome => continue,
                SerializedItem::Onboarding => continue,
                SerializedItem::Settings => match self.new_settings_item(window, cx) {
                    Some(item) => (Box::new(item) as Box<dyn ItemHandle>, false),
                    None => continue,
                },
                // The former Extensions tab is gone: a layout that has it loads without it.
                SerializedItem::Extensions { .. } => continue,
                SerializedItem::ExtensionPage { from, id, listing } => {
                    let Some(extension) = saved_extension(from, id, listing.as_ref()) else {
                        continue;
                    };
                    let item = self.new_extension_page(extension, window, cx);
                    (Box::new(item) as Box<dyn ItemHandle>, false)
                }
                SerializedItem::WorkBoard => {
                    // One a window, as "Work: Open Board" keeps it.
                    if !self
                        .items_of::<glint_tabs::items::work::BoardItem>(cx)
                        .is_empty()
                    {
                        continue;
                    }
                    let item = self.new_board_item(window, cx);
                    (Box::new(item) as Box<dyn ItemHandle>, false)
                }
                SerializedItem::MarkdownPreview { path, follows } => {
                    let path = if Path::new(path).is_absolute() {
                        PathBuf::from(path)
                    } else {
                        root.join(path)
                    };
                    match self.restore_markdown_preview(&path, *follows, window, cx) {
                        Some(item) => (item, false),
                        None => continue,
                    }
                }
            };
            let ix = pane.update(cx, |pane, cx| {
                pane.add_item(handle, preview, None, false, window, cx)
            });
            if saved_ix <= saved.active {
                active = ix;
            }
        }
        pane.update(cx, |pane, cx| pane.activate(active, cx));
    }

    /// Called when the window is about to close.
    pub fn on_close(&mut self, cx: &mut Context<Self>) {
        // A window with no folder that the person closes does not come back; one open at quit does.
        if self.options.persist && self.root(cx).is_none() && !glint_base::windows::is_quitting(cx)
        {
            self.closing.save_task = None;
            persistence::forget_no_folder_layout();
            return;
        }
        self.save_now(cx);
    }
}

/// Whether `layout` holds a tab in its editor area or a panel.
fn layout_holds_tabs(layout: &WorkspaceLayout) -> bool {
    fn holds(member: &persistence::SerializedMember) -> bool {
        match member {
            persistence::SerializedMember::Pane(pane) => !pane.tabs.is_empty(),
            persistence::SerializedMember::Split { members, .. } => members.iter().any(holds),
        }
    }
    holds(&layout.center)
        || [&layout.left, &layout.right, &layout.bottom]
            .into_iter()
            .any(|panel| {
                panel
                    .pane
                    .tabs
                    .iter()
                    .any(|tab| !matches!(tab, SerializedItem::Tool { .. }))
            })
}

/// What git said, on one line: its stderr without the `error:` / `fatal:` prefixes
/// (for example, which local changes a checkout would overwrite).
pub(crate) fn git_failure(error: &glint_project::git::GitError) -> String {
    let text = match error {
        glint_project::git::GitError::Command { stderr, .. } if !stderr.trim().is_empty() => stderr
            .lines()
            .map(|line| {
                line.trim()
                    .trim_start_matches("error: ")
                    .trim_start_matches("fatal: ")
            })
            .filter(|line| !line.is_empty() && *line != "Aborting")
            .collect::<Vec<_>>()
            .join(" "),
        other => other.to_string(),
    };
    let mut text: String = text.chars().take(400).collect();
    if text.len() < 2 {
        text = "git failed".into();
    }
    text
}

/// The extension a saved page was of.
fn saved_extension(
    from: &str,
    id: &str,
    listing: Option<&glint_base::persistence::SavedListing>,
) -> Option<glint_extensions_ui::extensions_picker::ExtensionRef> {
    use glint_extensions::Source;
    use glint_extensions_ui::extensions_picker::ExtensionRef;
    Some(match from {
        "glint" => ExtensionRef::Glint(id.to_string()),
        "openVsx" => ExtensionRef::OpenVsx(listing?.clone().into()),
        editor => ExtensionRef::Installed {
            source: [
                Source::Glint,
                Source::VsCode,
                Source::VsCodeInsiders,
                Source::Cursor,
                Source::VsCodium,
                Source::Windsurf,
            ]
            .into_iter()
            .find(|source| source.label() == editor)?,
            id: id.to_string(),
        },
    })
}

/// The palette's commands (⇧⌘P), in the interface's language with their keys: every palette
/// command, and "Agent: <name>" for each added agent. A project window keeps them until the
/// configuration changes; the Agents window lists them too.
pub(crate) fn palette_entries(cx: &App) -> Vec<popup::CommandEntry> {
    let locale = glint_ui::locale(cx);
    let hub = cx.global::<glint_base::command_hub::CommandHub>();
    let keymap = config::keymap(cx);
    let platform = keymap.platform();
    let mut entries: Vec<popup::CommandEntry> = hub
        .registry()
        .palette_commands()
        .map(|info| {
            let (label, alias) = crate::locale::command_labels(info, platform, locale);
            (info, label, alias)
        })
        .map(|(info, label, alias)| popup::CommandEntry {
            id: info.id.to_string().into(),
            label,
            alias,
            key: keymap.primary_keys(&info.id).map(|k| k.to_gpui().into()),
            available: hub.is_available(&info.id),
        })
        .collect();
    // "Agent: <name>" for each added agent, after Glint's own three, in
    // the list's order: each runs `glint.agent.use` with its id.
    let after = entries
        .iter()
        .position(|entry| entry.id.as_ref() == "glint.agent.cursor")
        .map_or(entries.len(), |at| at + 1);
    let added: Vec<popup::CommandEntry> = glint_tools::agents::list(cx)
        .into_iter()
        .filter(|info| !info.agent.is_built_in())
        .map(|info| {
            let english = format!("Agent: {}", info.agent.label());
            let label = format!(
                "{}: {}",
                glint_l10n::category_name(locale, "Agent"),
                info.agent.label()
            );
            popup::CommandEntry {
                id: format!("{USE_AGENT}{}", info.agent.as_str()).into(),
                alias: (label != english).then(|| english.into()),
                label: label.into(),
                key: None,
                available: true,
            }
        })
        .collect();
    entries.splice(after..after, added);
    // The extensions' commands, with the names their manifests give.
    entries.extend(hub.extension_commands().iter().map(|command| {
        let (label, alias) = match (&command.label_ru, locale) {
            (Some(ru), glint_l10n::Locale::Ru) => (ru, Some(&command.label)),
            _ => (&command.label, None),
        };
        popup::CommandEntry {
            id: command.id.clone().into(),
            label: label.clone().into(),
            alias: alias
                .filter(|alias| *alias != label)
                .map(|alias| alias.clone().into()),
            key: keymap
                .primary_keys(&command.id)
                .map(|keys| keys.to_gpui().into()),
            available: true,
        }
    }));
    entries
}

/// Makes the profile named `name` the one new terminals start with, in the user's
/// settings under this machine's key, and says how that went (the shells menu beside a
/// terminal's "+", in a project window and in the Agents window).
pub(crate) fn set_default_terminal(name: &str, cx: &mut App) -> Notification {
    let key =
        glint_pickers::terminal_profiles::default_profile_key(glint_platform::Platform::native());
    match config::write_user_setting(&key, serde_json::Value::String(name.to_string()), cx) {
        Ok(()) => Notification::success(format!("New terminals start with {name}")),
        Err(error) => Notification::error("Cannot set the default terminal")
            .message(format!("settings.json was left unchanged: {error}")),
    }
}

/// `layout` with each tool of [`persistence::OFFERED_TOOLS`] it was never offered added at the end
/// of its panel, unless the person already put it somewhere. The panel's front tab stays the same.
fn with_offered_tools(layout: &WorkspaceLayout) -> WorkspaceLayout {
    let mut layout = layout.clone();
    for (tool, dock) in persistence::OFFERED_TOOLS {
        if layout.offered.iter().any(|t| t == tool) {
            continue;
        }
        let present = [&layout.left, &layout.bottom, &layout.right]
            .iter()
            .any(|panel| {
                panel
                    .pane
                    .tabs
                    .iter()
                    .any(|t| matches!(t, SerializedItem::Tool { tool: id, .. } if id == tool))
            });
        if !present {
            let panel = if dock == "left" {
                &mut layout.left
            } else {
                &mut layout.right
            };
            panel.pane.tabs.push(SerializedItem::Tool {
                tool: tool.to_string(),
                state: None,
            });
        }
        layout.offered.push(tool.to_string());
    }
    layout
}

/// The live chat a saved chat tab names by its agent and session, if another window shows it now
/// (`this`, the window restoring, is being updated and is not read), or it works on in no tab,
/// started by an agent.
fn live_chat_for(
    state: &serde_json::Value,
    this: gpui_kit::EntityId,
    cx: &mut App,
) -> Option<Entity<glint_agent_ui::agent::AgentView>> {
    let agent = glint_agent::Agent::from_name(state.get("agent")?.as_str()?)?;
    let session = AgentView::saved_session(state)?;
    let chat = glint_agent_ui::agent::chats_list::chats(cx)
        .read(cx)
        .with_session(agent, session)?;
    // A project's main chat goes on with no tab too.
    if glint_agent_ui::agent::children::is_held(&chat, cx) || chat.read(cx).is_main_chat() {
        return Some(chat);
    }
    windows::open_workspaces(cx)
        .iter()
        .filter(|workspace| workspace.entity_id() != this)
        .any(|workspace| workspace.read(cx).shows_chat(&chat, cx))
        .then_some(chat)
}
