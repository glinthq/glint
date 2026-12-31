//! The seam between the shell and whatever lives in a tab.
//!
//! Every tab — an editor, a tool instance, the welcome page — is a GPUI entity
//! implementing [`TabItem`]. The shell only talks to tabs through the object-safe
//! [`ItemHandle`] (implemented for every `Entity<T: TabItem>`), and tabs talk back
//! through [`ItemEvent`]s (open a file, title/dirty changed, close me…). The
//! editor and the glint-tools views plug in through thin adapters
//! (`glint_tabs::items::editor`, `glint_tabs::items::tools`).
//!
//! ```ignore
//! struct MyTool { focus: FocusHandle }
//! impl EventEmitter<ItemEvent> for MyTool {}
//! impl Focusable for MyTool { fn focus_handle(&self, _: &App) -> FocusHandle { self.focus.clone() } }
//! impl Render for MyTool { /* … */ }
//! impl TabItem for MyTool {
//!     fn tab_title(&self, _: &App) -> SharedString { "Mine".into() }
//!     fn tab_icon(&self, _: &App) -> TabIcon { TabIcon::Lucide(IconName::Wrench) }
//! }
//! let handle: Box<dyn ItemHandle> = Box::new(cx.new(|cx| MyTool { focus: cx.focus_handle() }));
//! ```

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use glint_agent::history::SessionSummary;
use glint_agent_ui::agent::AgentView;
use glint_ui::IconName;
use gpui_kit::{
    AnyView, App, AppContext as _, Context, Entity, EntityId, EventEmitter, FocusHandle, Focusable,
    Render, SharedString, Subscription, Task, Window,
};

use crate::notifications::Notification;
use crate::persistence::SerializedItem;
use crate::tool_id::ToolId;

/// What the tab pill shows before the title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TabIcon {
    /// A file-type glyph for this file name (`rs`, `{}`, …).
    File(SharedString),
    /// A Lucide icon.
    Lucide(IconName),
    /// A Lucide icon in the file-type color of this file name (the Markdown
    /// preview's book in Markdown's color).
    LucideAs(IconName, SharedString),
    /// No icon.
    None,
    /// A spinner: the item is at work (an agent chat's turn).
    Busy,
}

/// How a file should be opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenMode {
    /// A reusable italic preview tab (single click in Files, ⌘K preview).
    Preview,
    /// A permanent tab.
    Permanent,
}

/// Events a tab sends to the shell.
#[derive(Clone, Debug)]
pub enum ItemEvent {
    /// Title, icon or dirty state changed: redraw the tab strip.
    Changed,
    /// Cursor, selection or language changed: redraw the info bar.
    StatusChanged,
    /// Open a file (from Files, Search, Problems…).
    OpenPath {
        /// Absolute path.
        path: PathBuf,
        /// Preview or permanent tab.
        mode: OpenMode,
        /// 0-based line and byte column (within the line, like glint-text's
        /// `Point`) to reveal.
        position: Option<(u32, u32)>,
    },
    /// Turn this preview tab into a permanent one (edited, double-clicked).
    Pin,
    /// Close this tab.
    CloseRequested,
    /// Show a notification / toast.
    Notify(Notification),
    /// Leave the tool and focus the last editor (Esc in a panel).
    FocusEditor,
    /// Open a folder as the workspace (welcome screen, recent projects).
    OpenWorkspace(PathBuf),
    /// Run a command id (buttons in tools and empty states).
    RunCommand(SharedString),
    /// A right click in an editor: its context menu at this window position.
    ContextMenu(gpui_kit::Point<gpui_kit::Pixels>),
    /// A workspace-level request of a tool (diffs, hunks, renames, settings…).
    Request(Request),
    /// What an editor asks of its language server (completion, hover, a
    /// definition).
    Editor(glint_editor::EditorEvent),
}

/// What a choice in the list asks of its window.
#[derive(Clone, Debug)]
pub enum ChatsRequest {
    /// New Chat, as ⌘N makes one.
    New,
    /// An open chat was chosen: its tab here comes to the front, or it opens as a new tab of
    /// the middle island in focus. With `find`, its find bar opens at the first place it says
    /// that (a chat found by its text).
    Show {
        /// The chat.
        chat: Entity<AgentView>,
        /// The query it was found for.
        find: Option<String>,
    },
    /// A past chat was chosen: a chat that continues it opens here as a tab; one open
    /// already, in any window, is shown instead.
    OpenPast {
        /// The chat's session.
        summary: SessionSummary,
        /// Its project.
        project: PathBuf,
        /// The query it was found for.
        find: Option<String>,
    },
    /// A project's main chat that was not opened in this run was chosen.
    ShowMain {
        /// The project's main checkout.
        project: PathBuf,
        /// The query it was found for.
        find: Option<String>,
    },
    /// Start Over…, of a project's main chat: asked first.
    StartMainOver {
        /// The project's main checkout.
        project: PathBuf,
    },
    /// Open Project Memory: the project's `.glint/memory.md`.
    OpenMemory {
        /// The project's main checkout.
        project: PathBuf,
    },
    /// Close the chat's tab here (its row's ×, Close Chat). `keep`: ⇧⌘T brings it back; a
    /// chat moved to the Trash keeps nothing.
    Close {
        /// The chat.
        chat: Entity<AgentView>,
        /// Kept for ⇧⌘T.
        keep: bool,
    },
    /// A past worktree chat of `project` goes to the Trash with its worktree, asked first: a
    /// new chat there asks it, opened here (`ChatsList::trash_in` once it is open).
    TrashInNewChat {
        /// The chat's session.
        summary: SessionSummary,
        /// Its project.
        project: PathBuf,
    },
}

/// Where a revision tab's text comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Revision {
    /// Full commit id.
    pub oid: String,
    /// Abbreviated id, for the title.
    pub short_oid: String,
    /// The file's path in the commit, relative to the work tree, with `/`.
    pub path: String,
}

impl Revision {
    /// The file's name.
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    /// "element.rs (a1b2c3d)".
    pub fn title(&self) -> SharedString {
        format!("{} ({})", self.name(), self.short_oid).into()
    }
}

/// What a tool asks the workspace to do (glint-tools events, translated by the tool
/// adapters in `glint_tabs::items::tools`).
#[derive(Clone, Debug)]
pub enum Request {
    /// What the person asked for in the Work tool or the task panel.
    Work(Box<glint_work_ui::WorkEvent>),
    /// What was chosen in Chats.
    Chats(Box<ChatsRequest>),
    /// A link of the main chat's to a task: its panel.
    ShowTask {
        /// The task's number.
        number: u32,
    },
    /// Open a file on another machine read-only: a remote chat named it.
    OpenRemoteFile {
        /// How `ssh` reaches the machine.
        machine: glint_platform::remote::Machine,
        /// The machine's name ("Home PC").
        name: String,
        /// The file there, as that machine writes it.
        path: String,
        /// The same file under the chat's folder here (its tab's path).
        shown: PathBuf,
        /// The 1-based line the chat named.
        line: Option<u32>,
    },
    /// Open `path` and select `start..end` (0-based lines, byte columns).
    OpenRange {
        /// Absolute path.
        path: PathBuf,
        /// Selection start.
        start: (u32, u32),
        /// Selection end.
        end: (u32, u32),
        /// Preview tab (single click).
        preview: bool,
    },
    /// Files renamed a file or folder: re-point open tabs.
    Renamed {
        /// Old path.
        from: PathBuf,
        /// New path.
        to: PathBuf,
    },
    /// Files deleted a file or folder: close clean tabs under it.
    Deleted {
        /// The removed path.
        path: PathBuf,
    },
    /// Open (or refresh) a diff tab of `path`.
    OpenDiff {
        /// Absolute path.
        path: PathBuf,
        /// HEAD ↔ index (`true`) or index ↔ working tree.
        staged: bool,
        /// Take the replaceable preview tab (a click) instead of a kept one.
        preview: bool,
    },
    /// Replace a media viewer with the text editor on its file, opened anyway (the
    /// viewer's "Open as Binary").
    OpenAsText {
        /// The file.
        path: PathBuf,
    },
    /// Run a shell command from the agent chat in the terminal.
    RunInTerminal {
        /// The command.
        command: String,
    },
    /// Run an added agent's terminal sign-in in a terminal tab of its own and
    /// tell `chat` how it ended.
    SignInInTerminal {
        /// The tab's title.
        title: String,
        /// The program.
        program: std::path::PathBuf,
        /// Its arguments, each passed on its own.
        args: Vec<String>,
        /// The variables it gets.
        env: Vec<(String, String)>,
        /// The project's folder.
        cwd: std::path::PathBuf,
        /// The chat that asked.
        chat: gpui_kit::WeakEntity<glint_agent_ui::agent::AgentView>,
    },
    /// A chat that follows its agent: open the file its new step is about.
    FollowAgent {
        /// The chat.
        chat: gpui_kit::WeakEntity<glint_agent_ui::agent::AgentView>,
        /// The file, absolute.
        path: std::path::PathBuf,
        /// The first line the step is about (1-based).
        line: Option<u32>,
    },
    /// A chat began or stopped following its agent: its state is kept.
    FollowChanged,
    /// The person turned on asking Anthropic for the plan's usage between turns: keep it in the
    /// user settings (`glint.agent.usageLimits` = `ask`).
    AgentUsageLimitsAsk,
    /// The agent chat's dictation language was picked: keep it in the user
    /// settings (`glint.agent.dictationLanguage`).
    DictationLanguageChanged {
        /// The locale, "ru-RU".
        language: String,
    },
    /// The Git tool's History asks which branches to show: open the picker
    /// (`BranchStart::History`).
    PickHistoryRefs,
    /// A model or an effort was picked in an agent chat's model menu: keep
    /// both in the user settings, where the next chat finds them
    /// (`glint.agent.claudeModel`, `glint.agent.claudeEffort` and Codex's).
    AgentModelPicked {
        /// The agent they are for.
        agent: glint_agent::Agent,
        /// The model and the effort the chat runs with now.
        choice: glint_agent_ui::agent::ModelChoice,
    },
    /// Ultracode was turned on or off in an agent chat: keep it in the user settings, where the
    /// next chat finds it (`glint.agent.claudeUltracode`).
    AgentUltracodePicked {
        /// What the chat asks for now.
        on: bool,
    },
    /// A mode was picked in an agent chat's mode menu: keep it in the user settings,
    /// where the next chat finds it (`glint.agent.claudeMode` and Codex's and Cursor's).
    AgentModePicked {
        /// The agent it is for.
        agent: glint_agent::Agent,
        /// The mode the chat runs in now.
        mode: glint_agent::PermissionMode,
    },
    /// The command palette, its query typed in ("Agent: " to pick an agent).
    FindAction {
        /// What the palette starts with.
        query: String,
    },
    /// Add a file to the agent chat's message as a reference (`@src/a.rs `),
    /// as ⌘L adds a selection.
    AddToChat {
        /// The file (absolute).
        path: PathBuf,
    },
    /// An agent chat asks for a new chat beside it, in a tab of its own (see
    /// `AgentEvent::OpenChat`).
    OpenAgentChat {
        /// The agent of a new chat, when it is not the asking chat's.
        agent: Option<glint_agent::Agent>,
        /// That agent's profile, by id (`None`: its default).
        profile: Option<String>,
        /// Where a new chat works, when not as kept (a Worktree chat's New Chat).
        place: Option<glint_agent_ui::agent::Place>,
    },
    /// An agent chat made a fork of itself: it opens as a new chat right after the asking chat, in
    /// front (`AgentView::take_fork`, `AgentView::adopt_fork`).
    OpenForkedChat,
    /// The chat went on in another agent: the workspace opens the new chat beside it.
    OpenContinuedChat,
    /// A fork's "Forked from" link: the chat it came from to the front, as it is now; a chat that
    /// ended opens again from its session.
    ShowAgentChat {
        /// The chat (its entity), while it is live and known.
        chat: Option<gpui_kit::EntityId>,
        /// Its session as Past Chats lists it, for a chat that ended.
        session: Option<glint_agent::history::SessionSummary>,
    },
    /// The person picked Local or Worktree in a blank chat: kept in `glint.agent.worktree`.
    AgentPlacePicked {
        /// Worktree was picked.
        worktree: bool,
    },
    /// The person picked another machine in a blank chat: kept in `glint.agent.machine`.
    AgentMachinePicked {
        /// The machine's id.
        id: String,
    },
    /// The runs line of a Several Agents chat changed: kept in `glint.agent.runs`.
    AgentRunsPicked {
        /// Every run, the chat's own first.
        runs: Vec<glint_agent_ui::agent::RunPick>,
    },
    /// A Several Agents chat sent its first message: a chat for each other run opens right after
    /// it.
    StartAgentRuns {
        /// The group, its runs and the message.
        request: glint_agent_ui::agent::RunsRequest,
    },
    /// Bring the chat that asks to the front (a run's chip, the Compare tab).
    BringToFront,
    /// Open the Compare tab of a group of runs.
    CompareAgentRuns {
        /// The group's id.
        group: String,
    },
    /// Use a Token… for the MCP server of this name: its dialog.
    McpUseToken {
        /// The server's name in Glint's list.
        server: String,
    },
    /// A pull request was created with Draft ticked or not: kept in `glint.agent.pullRequestDraft`.
    AgentPullRequestDraft {
        /// Draft was ticked.
        draft: bool,
    },
    /// Auto-Fix CI was turned on or off in a chat: kept in `glint.agent.pullRequestAutoFix`.
    AgentPullRequestAutoFix {
        /// It is on.
        on: bool,
    },
    /// The merge card used a method: kept in `glint.agent.pullRequestMergeMethod`.
    AgentPullRequestMergeMethod {
        /// The method, as the setting writes it (`squash`).
        method: String,
    },
    /// A worktree's Changes tab's Pull Request place: its chat comes to the front and does what its
    /// own place does.
    PullRequestFromChanges {
        /// The worktree's folder.
        path: PathBuf,
    },
    /// Give a folder's comments on changed lines to an agent's chat as one message: Send in a
    /// diff's bar, ⌘↵ in a diff.
    SendReviewComments {
        /// The comments' folder (a repository's work tree).
        folder: PathBuf,
        /// The files in the order a Changes tab lists them (`None`: by path).
        order: Option<Vec<PathBuf>>,
        /// The worktree a Review tab is bound to: its chat takes them.
        worktree: Option<PathBuf>,
    },
    /// Find Issues in a Changes tab or a diff: the chat that reviews `folder` is asked to find
    /// issues in its changes.
    FindIssues {
        /// The folder whose changes are reviewed (a repository's work tree).
        folder: PathBuf,
        /// The worktree a Review tab is bound to: its chat is asked.
        worktree: Option<PathBuf>,
    },
    /// Fix of a finding's card in a diff: the findings go to a chat as one message, the chat that
    /// found them first.
    FixFindings {
        /// The findings' folder.
        folder: PathBuf,
        /// The findings.
        ids: Vec<u64>,
        /// The worktree a Review tab is bound to: its chat takes them.
        worktree: Option<PathBuf>,
    },
    /// Show in Changes of a chat's Issues card: the chat's Changes, at the first open finding.
    ShowFindings {
        /// The chat's worktree, when it works in one: its Review tab.
        worktree: Option<glint_agent_ui::agent::WorktreeInfo>,
    },
    /// Something about a chat folder's dev servers: start one in a terminal tab of this window,
    /// stop, restart, open or show one.
    Preview(glint_agent_ui::agent::preview::PreviewRequest),
    /// Open a Changes tab bound to an agent chat's worktree.
    ReviewWorktree {
        /// The worktree.
        worktree: glint_agent_ui::agent::WorktreeInfo,
    },
    /// Open a Changes tab with what an agent chat did on another machine.
    ReviewThere {
        /// Its work, as it was read last.
        work: glint_agent_ui::agent::WorkThere,
    },
    /// Open a folder as a project of its own, in a new window.
    OpenFolderInNewWindow {
        /// The folder.
        path: PathBuf,
    },
    /// Show the Git tool.
    OpenGit,
    /// Show a folder in the system's file manager.
    RevealPath {
        /// The folder.
        path: PathBuf,
    },
    /// A worktree's Changes tab asked to merge it: its chat, with the merge card.
    MergeWorktreeFromChanges {
        /// The worktree's folder.
        path: PathBuf,
    },
    /// Show the Git tool's History filtered to one file.
    OpenFileHistory {
        /// The file, absolute.
        path: PathBuf,
    },
    /// What one commit did to one file, as a diff tab ("element.rs (a1b2c3d)").
    OpenCommitFileDiff {
        /// The commit and the file's path in it.
        revision: Revision,
        /// The file's path in the commit's first parent.
        previous_path: String,
        /// Take the replaceable preview tab (a click) instead of a kept one.
        preview: bool,
    },
    /// The file as one commit left it, read-only.
    OpenFileAtCommit {
        /// The commit and the file's path in it.
        revision: Revision,
    },
    /// Open the details tab of a commit.
    ShowCommit {
        /// Full commit id.
        oid: String,
        /// Take the replaceable preview tab (a click) instead of a kept one.
        preview: bool,
    },
    /// Apply a one-hunk patch with `git apply` (stage, unstage, revert).
    ApplyPatch {
        /// The unified diff.
        patch: Arc<str>,
        /// `--cached`.
        cached: bool,
        /// `--reverse`.
        reverse: bool,
        /// The file the patch touches.
        path: PathBuf,
    },
    /// Revert one hunk of an index ↔ working-tree diff. When the file is open the
    /// diff's new side is the editor buffer, so the hunk is reverted there (one undo
    /// step, nothing on disk changes); otherwise `git apply --reverse` on the file.
    RevertHunk {
        /// The file.
        path: PathBuf,
        /// The one-hunk patch (for the file on disk).
        patch: Arc<str>,
        /// The buffer edit that reverts it: byte range of the new side and the old text.
        edit: Option<(Range<usize>, String)>,
        /// The new side the edit was computed against (a stale diff is refreshed
        /// instead of applied).
        based_on: Arc<str>,
    },
    /// The diff tab switched between inline and side by side.
    DiffModeChanged {
        /// Side by side.
        side_by_side: bool,
    },
    /// Git state changed (commit, stage, stash, sync): refresh the title bar,
    /// gutters and diffs.
    GitChanged,
    /// Turn the folder into a git repository.
    InitRepository,
    /// A Markdown preview's link to another Markdown file: show it in the preview
    /// or in an editor, as `markdown.preview.openMarkdownLinks` says.
    OpenMarkdownLink {
        /// The file.
        path: PathBuf,
        /// The heading's anchor to scroll to.
        anchor: Option<String>,
    },
    /// A Markdown preview asks for its source (Show Source, a double-click): the
    /// file's editor, with the caret at 0-based `line` when given.
    ShowSource {
        /// 0-based line.
        line: Option<u32>,
    },
    /// Scroll to `range` and select `name_range` in the active editor (Structure).
    RevealInEditor {
        /// The declaration.
        range: Range<usize>,
        /// Its name.
        name_range: Range<usize>,
    },
    /// Search replaced text in these files on disk: reload their buffers.
    FilesReplaced {
        /// The rewritten files.
        paths: Vec<PathBuf>,
        /// Replaced matches.
        replacements: usize,
    },
    /// The first-run look: a Nova theme, previewed until it is written.
    SelectTheme {
        /// Dark.
        dark: bool,
        /// Its accent.
        accent: glint_theme::AccentColor,
        /// Its grays.
        base: glint_theme::BaseColor,
        /// Its shape.
        style: glint_theme::Style,
    },
    /// Onboarding wrote configuration files: reload them.
    ConfigWritten,
    /// Open a settings file, ideally at `key`.
    OpenSettingsJson {
        /// The workspace `.glint/settings.json` instead of the user file.
        workspace: bool,
        /// The key to reveal.
        key: Option<String>,
    },
    /// The settings editor wrote a value.
    SettingWritten {
        /// The workspace file instead of the user file.
        workspace: bool,
    },
}

/// A symbol of the item's outline (⌘K `@`, `#`, info-bar breadcrumbs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineEntry {
    /// Display name.
    pub name: SharedString,
    /// Kind (`glint_ui::SymbolKind` name: `"function"`, `"struct"`…).
    pub kind: glint_ui::SymbolKind,
    /// 0-based line of the symbol's name.
    pub line: u32,
    /// 0-based column (bytes) of the symbol's name.
    pub column: u32,
    /// Nesting depth.
    pub depth: u16,
}

/// What the info bar shows for the active item.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ItemStatus {
    /// Symbols enclosing the cursor, outermost first (breadcrumbs after `›`).
    pub symbols: Vec<SharedString>,
    /// 1-based `line:column`.
    pub cursor: Option<(u32, u32)>,
    /// Characters selected.
    pub selection: Option<usize>,
    /// `"4 spaces"`, `"Tab Size: 2"`, `"Tabs"`.
    pub indent: Option<SharedString>,
    /// `"UTF-8"`.
    pub encoding: Option<SharedString>,
    /// `"LF"` / `"CRLF"`.
    pub line_ending: Option<SharedString>,
    /// Language display name (`"Rust"`).
    pub language: Option<SharedString>,
}

/// An icon button an item shows at the right of its island's header while it is
/// the island's active tab (VS Code's editor title actions): a Markdown editor's
/// "Open Preview to the Side", a preview's "Show Source".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeaderAction {
    /// The command a click runs (a workspace command).
    pub command: &'static str,
    /// Its icon.
    pub icon: IconName,
    /// The tooltip, before the command's key.
    pub label: SharedString,
}

/// Callback receiving an item's events (see [`ItemHandle::subscribe`]).
pub type ItemEventHandler = Rc<dyn Fn(EntityId, &ItemEvent, &mut Window, &mut App)>;

/// A tab's content. See the module docs.
pub trait TabItem: Render + Focusable + EventEmitter<ItemEvent> + Sized {
    /// Tab title (file name, tool name, terminal title).
    fn tab_title(&self, cx: &App) -> SharedString;

    /// Tab icon.
    fn tab_icon(&self, cx: &App) -> TabIcon;

    /// Tooltip (full path).
    fn tab_tooltip(&self, _cx: &App) -> Option<SharedString> {
        None
    }

    /// A count on the tab (the Git tab's changes).
    fn tab_badge(&self, _cx: &App) -> Option<SharedString> {
        None
    }

    /// The badge's color.
    fn tab_badge_tone(&self, _cx: &App) -> glint_ui::Tone {
        glint_ui::Tone::Accent
    }

    /// The tool this item is an instance of (tools live in any island).
    fn tool_id(&self) -> Option<ToolId> {
        None
    }

    /// The file shown, if any (dedupes tabs, breadcrumbs, recent files).
    fn project_path(&self, _cx: &App) -> Option<PathBuf> {
        None
    }

    /// The file the info bar's breadcrumbs show for an item that is not that
    /// file's tab (a Markdown preview); [`TabItem::project_path`] otherwise.
    fn status_path(&self, cx: &App) -> Option<PathBuf> {
        self.project_path(cx)
    }

    /// Faint text after the title that always shows (a worktree file's branch); `None`: the folders
    /// that tell namesakes apart, when there are any.
    fn tab_detail(&self, _cx: &App) -> Option<SharedString> {
        None
    }

    /// The folder the breadcrumbs start below (a worktree file's start at the worktree);
    /// `None`: the project's.
    fn breadcrumb_root(&self, _cx: &App) -> Option<PathBuf> {
        None
    }

    /// Unsaved changes (dirty dot).
    fn is_dirty(&self, _cx: &App) -> bool {
        false
    }

    /// Whether the item may be opened as an italic preview tab.
    fn allows_preview(&self) -> bool {
        false
    }

    /// Saves the item (no-op for read-only items).
    fn save(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> Task<anyhow::Result<()>> {
        Task::ready(Ok(()))
    }

    /// The question to ask before closing (`None`: close right away).
    fn close_confirmation(&self, cx: &App) -> Option<SharedString> {
        self.is_dirty(cx)
            .then(|| format!("Save changes to {}?", self.tab_title(cx)).into())
    }

    /// Info-bar data.
    fn status(&self, _cx: &App) -> ItemStatus {
        ItemStatus::default()
    }

    /// Outline symbols (⌘K `@` / `#`).
    fn outline(&self, _cx: &App) -> Vec<OutlineEntry> {
        Vec::new()
    }

    /// Reveals a 0-based line and byte column (⌘K `:`, search results, symbols;
    /// out-of-range values are clamped by the item). Columns are bytes within the
    /// line everywhere in the shell, matching glint-text / glint-syntax points.
    fn navigate_to(
        &mut self,
        _line: u32,
        _column: u32,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    /// Selects from `start` to `end` (0-based lines, byte columns; clamped), e.g. a
    /// search hit. Items without selections just reveal `start`.
    fn select_range(
        &mut self,
        start: (u32, u32),
        _end: (u32, u32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate_to(start.0, start.1, window, cx);
    }

    /// Persistence of the tab across restarts (`None`: not restored).
    fn serialize(&self, _cx: &App) -> Option<SerializedItem> {
        None
    }

    /// Icon buttons at the right of the island's header while this is the active tab.
    fn header_actions(&self, _cx: &App) -> Vec<HeaderAction> {
        Vec::new()
    }

    /// Takes back the `state` a tool's [`TabItem::serialize`] kept.
    fn restore_state(
        &mut self,
        _state: &serde_json::Value,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }
}

/// Object-safe access to any [`TabItem`] entity.
pub trait ItemHandle: 'static {
    /// The entity id (stable while the tab lives, across moves).
    fn item_id(&self) -> EntityId;
    /// Tab title.
    fn title(&self, cx: &App) -> SharedString;
    /// Tab icon.
    fn icon(&self, cx: &App) -> TabIcon;
    /// Tooltip.
    fn tooltip(&self, cx: &App) -> Option<SharedString>;
    /// The count on the tab.
    fn badge(&self, cx: &App) -> Option<SharedString>;
    /// The count's color.
    fn badge_tone(&self, cx: &App) -> glint_ui::Tone;
    /// Tool id, for tool instances.
    fn tool_id(&self, cx: &App) -> Option<ToolId>;
    /// File path, for file items.
    fn project_path(&self, cx: &App) -> Option<PathBuf>;
    /// The file of the info bar's breadcrumbs.
    fn status_path(&self, cx: &App) -> Option<PathBuf>;
    /// Faint text after the title that always shows.
    fn detail(&self, cx: &App) -> Option<SharedString>;
    /// The folder the breadcrumbs start below.
    fn breadcrumb_root(&self, cx: &App) -> Option<PathBuf>;
    /// Dirty.
    fn is_dirty(&self, cx: &App) -> bool;
    /// May be a preview tab.
    fn allows_preview(&self, cx: &App) -> bool;
    /// Focus handle.
    fn focus_handle(&self, cx: &App) -> FocusHandle;
    /// The view to render in the island body.
    fn to_any_view(&self) -> AnyView;
    /// The view's type, which the performance log names it by.
    fn view_name(&self) -> &'static str;
    /// Saves.
    fn save(&self, window: &mut Window, cx: &mut App) -> Task<anyhow::Result<()>>;
    /// Close confirmation question.
    fn close_confirmation(&self, cx: &App) -> Option<SharedString>;
    /// Info-bar data.
    fn status(&self, cx: &App) -> ItemStatus;
    /// Outline.
    fn outline(&self, cx: &App) -> Vec<OutlineEntry>;
    /// Reveals a position.
    fn navigate_to(&self, line: u32, column: u32, window: &mut Window, cx: &mut App);
    /// Selects a range.
    fn select_range(&self, start: (u32, u32), end: (u32, u32), window: &mut Window, cx: &mut App);
    /// Persistence.
    fn serialize(&self, cx: &App) -> Option<SerializedItem>;
    /// Icon buttons for the island's header.
    fn header_actions(&self, cx: &App) -> Vec<HeaderAction>;
    /// Takes back a tool's saved state.
    fn restore_state(&self, state: &serde_json::Value, window: &mut Window, cx: &mut App);
    /// Subscribes to the item's events.
    fn subscribe(
        &self,
        window: &mut Window,
        cx: &mut App,
        handler: ItemEventHandler,
    ) -> Subscription;
    /// Another handle to the same item.
    fn boxed_clone(&self) -> Box<dyn ItemHandle>;
    /// The concrete entity, for downcasting (`handle.to_any().downcast::<T>()`).
    fn to_any_entity(&self) -> gpui_kit::AnyEntity;
}

impl<T: TabItem> ItemHandle for Entity<T> {
    fn item_id(&self) -> EntityId {
        self.entity_id()
    }

    fn title(&self, cx: &App) -> SharedString {
        self.read(cx).tab_title(cx)
    }

    fn icon(&self, cx: &App) -> TabIcon {
        self.read(cx).tab_icon(cx)
    }

    fn tooltip(&self, cx: &App) -> Option<SharedString> {
        self.read(cx).tab_tooltip(cx)
    }

    fn badge(&self, cx: &App) -> Option<SharedString> {
        self.read(cx).tab_badge(cx)
    }

    fn badge_tone(&self, cx: &App) -> glint_ui::Tone {
        self.read(cx).tab_badge_tone(cx)
    }

    fn tool_id(&self, cx: &App) -> Option<ToolId> {
        self.read(cx).tool_id()
    }

    fn project_path(&self, cx: &App) -> Option<PathBuf> {
        self.read(cx).project_path(cx)
    }

    fn status_path(&self, cx: &App) -> Option<PathBuf> {
        self.read(cx).status_path(cx)
    }

    fn detail(&self, cx: &App) -> Option<SharedString> {
        self.read(cx).tab_detail(cx)
    }

    fn breadcrumb_root(&self, cx: &App) -> Option<PathBuf> {
        self.read(cx).breadcrumb_root(cx)
    }

    fn is_dirty(&self, cx: &App) -> bool {
        self.read(cx).is_dirty(cx)
    }

    fn allows_preview(&self, cx: &App) -> bool {
        self.read(cx).allows_preview()
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.read(cx).focus_handle(cx)
    }

    fn to_any_view(&self) -> AnyView {
        self.clone().into()
    }

    fn view_name(&self) -> &'static str {
        std::any::type_name::<T>()
    }

    fn save(&self, window: &mut Window, cx: &mut App) -> Task<anyhow::Result<()>> {
        self.update(cx, |item, cx| item.save(window, cx))
    }

    fn close_confirmation(&self, cx: &App) -> Option<SharedString> {
        self.read(cx).close_confirmation(cx)
    }

    fn status(&self, cx: &App) -> ItemStatus {
        self.read(cx).status(cx)
    }

    fn outline(&self, cx: &App) -> Vec<OutlineEntry> {
        self.read(cx).outline(cx)
    }

    fn navigate_to(&self, line: u32, column: u32, window: &mut Window, cx: &mut App) {
        self.update(cx, |item, cx| item.navigate_to(line, column, window, cx));
    }

    fn select_range(&self, start: (u32, u32), end: (u32, u32), window: &mut Window, cx: &mut App) {
        self.update(cx, |item, cx| item.select_range(start, end, window, cx));
    }

    fn serialize(&self, cx: &App) -> Option<SerializedItem> {
        self.read(cx).serialize(cx)
    }

    fn header_actions(&self, cx: &App) -> Vec<HeaderAction> {
        self.read(cx).header_actions(cx)
    }

    fn restore_state(&self, state: &serde_json::Value, window: &mut Window, cx: &mut App) {
        self.update(cx, |item, cx| item.restore_state(state, window, cx));
    }

    fn subscribe(
        &self,
        window: &mut Window,
        cx: &mut App,
        handler: ItemEventHandler,
    ) -> Subscription {
        window.subscribe(self, cx, move |entity, event: &ItemEvent, window, cx| {
            handler(entity.entity_id(), event, window, cx)
        })
    }

    fn boxed_clone(&self) -> Box<dyn ItemHandle> {
        Box::new(self.clone())
    }

    fn to_any_entity(&self) -> gpui_kit::AnyEntity {
        self.clone().into_any()
    }
}

impl Clone for Box<dyn ItemHandle> {
    fn clone(&self) -> Self {
        self.boxed_clone()
    }
}

/// The path relative to `root` with `/` separators, or the full path outside it
/// (its folders from the top: `etc/hosts`, on Windows `C:/Users/me/notes.txt`).
pub fn display_path(path: &Path, root: Option<&Path>) -> String {
    let rel = root
        .and_then(|root| path.strip_prefix(root).ok())
        .unwrap_or(path);
    rel.components()
        .filter_map(|component| match component {
            // The root itself is not a folder to show (`/`, or `\` after a drive).
            std::path::Component::RootDir | std::path::Component::CurDir => None,
            other => Some(other.as_os_str().to_string_lossy()),
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// `path` for display, with the home folder as `~` (`~/code/glint`).
pub fn tilde_path(path: &Path) -> String {
    match dirs::home_dir().and_then(|home| path.strip_prefix(&home).ok().map(Path::to_path_buf)) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Some(rest) => format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display()),
        None => path.display().to_string(),
    }
}

/// Creates a boxed handle for a new item entity.
pub fn new_item<T: TabItem>(
    cx: &mut App,
    build: impl FnOnce(&mut Context<T>) -> T,
) -> Box<dyn ItemHandle> {
    Box::new(cx.new(build))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_paths_are_root_relative() {
        let root = Path::new("/w/proj");
        assert_eq!(
            display_path(Path::new("/w/proj/src/lib.rs"), Some(root)),
            "src/lib.rs"
        );
        assert_eq!(
            display_path(Path::new("/etc/hosts"), Some(root)),
            "etc/hosts"
        );
        assert_eq!(display_path(Path::new("/etc/hosts"), None), "etc/hosts");
    }
}
