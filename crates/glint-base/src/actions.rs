//! Workspace actions and their stable command ids.
//!
//! Every user-visible operation of the shell is a GPUI action here and a command id
//! in [`command_actions`] (VS Code ids where an equivalent exists, `glint.*`
//! otherwise). The keymap bridge (`glint_app::keymap_bridge`) turns `keymap.json`
//! bindings into GPUI key bindings for these actions; the ⌘K Actions popup and the
//! native menu bar run them the same way.

use gpui_kit::Action;

/// Key context set on the workspace root element.
pub const KEY_CONTEXT: &str = "Workspace";

/// Key context of tool panels (left / bottom / right islands).
pub const PANEL_CONTEXT: &str = "Panel";

/// Key context of editor-area panes.
pub const PANE_CONTEXT: &str = "Pane";

gpui_kit::actions!(
    workspace,
    [
        /// ⌘P: the popup's Go to mode, files.
        QuickOpen,
        /// Go to anything (files, symbols, lines).
        GoToAnything,
        /// ⇧⌘P: the popup's Actions mode.
        ShowCommands,
        /// ⌃G: go to line in the active editor.
        GoToLine,
        /// ⇧⌘O: symbols in the active file.
        GoToSymbolInFile,
        /// ⌘T: symbols of every open file.
        GoToSymbolInWorkspace,
        /// ⇧⌘F: the popup's Search mode.
        FindInFiles,
        /// The popup's Tools mode.
        ShowTools,
        /// ⌘O: open a folder (or file) with the system dialog.
        OpenFolder,
        /// ⌃R: recent workspaces.
        OpenRecent,
        /// ⇧⌘N: a new window.
        NewWindow,
        /// ⇧⌘W: close the window.
        CloseWindow,
        /// ⌘Q.
        Quit,
        /// ⌘N: a new untitled file.
        NewUntitledFile,
        /// ⌘S.
        Save,
        /// ⇧⌘S: save the active file under a new name.
        SaveAs,
        /// Discard unsaved changes of the active file and reload it from disk.
        RevertFile,
        /// Keep the editor's text when the file changed on disk (the next save wins).
        KeepLocalChanges,
        /// ⌥⌘S.
        SaveAll,
        /// ⌘W: close the active tab of the focused island.
        CloseActiveItem,
        /// Close every editor tab.
        CloseAllItems,
        /// ⇧⌘T.
        ReopenClosedItem,
        /// ⌥⌘→: next tab in the focused island.
        ActivateNextItem,
        /// ⌥⌘←: previous tab in the focused island.
        ActivatePreviousItem,
        /// ⌘B: toggle the left panel.
        ToggleLeftPanel,
        /// ⌘J: toggle the bottom panel.
        ToggleBottomPanel,
        /// ⌥⌘B: toggle the right panel.
        ToggleRightPanel,
        /// ⇧⌘E: focus (or open) Files.
        FocusFiles,
        /// ⌃⇧G: focus (or open) Git.
        FocusGit,
        /// ⇧⌘M: focus (or open) Problems.
        FocusProblems,
        /// ⌘L: open the agent chat (with the editor's selection as context).
        OpenAgentChat,
        /// "Lint: Fix All Auto-Fixable Problems": the active file's linters'
        /// safe fixes.
        LintFixAll,
        /// "Lint: Run Linters": look for the linters again, lint every open file.
        LintRun,
        /// "Restart Language Servers": stop every language server and start
        /// the ones the open files need.
        LspRestart,
        /// "Agent: Claude": a chat with Claude Code (the blank one in sight
        /// switches; else a new one).
        AgentClaude,
        /// "Agent: Codex".
        AgentCodex,
        /// "Agent: Cursor".
        AgentCursor,
        /// "Agent: Show Agents": the Agents picker.
        ShowAgents,
        /// "Agent: Add Agent…": the Agents picker's ACP Registry tab.
        AddAgent,
        /// "Agent: New Terminal Chat": a new chat with its Terminal list open.
        NewTerminalChat,
        /// Esc in a panel: focus the last editor.
        FocusEditor,
        /// ⌘\\: split the editor area to the right.
        SplitRight,
        /// ⇧⌘V: the file's Markdown preview in the editor's own island.
        ShowMarkdownPreview,
        /// ⌘K V: the file's Markdown preview in the island to the right.
        ShowMarkdownPreviewToSide,
        /// The same, also while a preview that follows shows the file.
        ShowLockedMarkdownPreviewToSide,
        /// The editor of the active Markdown preview's file.
        ShowMarkdownSource,
        /// The text editor in place of the tab in front, which shows its file otherwise.
        ReopenTextEditor,
        /// A file with a view of an extension: its text becomes the view, the view its text.
        ToggleEditorType,
        /// Try Again on a view whose extension was stopped.
        RetryFileView,
        /// Lets the active Markdown preview follow the Markdown editors, or locks it to its file.
        ToggleMarkdownPreviewLock,
        /// Split the editor area downwards.
        SplitDown,
        /// ⇧⌘': maximize the focused island (again to restore).
        ToggleMaximize,
        /// ⌃⌘F.
        ToggleFullScreen,
        /// ⌃`: show/hide the terminal.
        ToggleTerminal,
        /// Focus (or create) a terminal.
        FocusTerminal,
        /// ⌃⇧`: a new terminal tab.
        NewTerminal,
        /// A new terminal with a shell picked from the profiles.
        NewTerminalWithProfile,
        /// Pick the shell new terminals start with.
        SelectDefaultTerminalProfile,
        /// ⌘,: the settings editor.
        OpenSettings,
        /// The user settings.json file.
        OpenSettingsJson,
        /// Project `.glint/settings.json`.
        OpenProjectSettings,
        /// keymap.json.
        OpenKeymap,
        /// Toggle between the light and dark theme (writes `workbench.colorTheme`).
        ToggleLightDark,
        /// "Preferences: Color Theme": every theme, shown as it is picked.
        SelectColorTheme,
        /// The base color of the Nova themes (`glint.theme.baseColor`).
        SelectThemeBaseColor,
        /// The shadcn style of the interface (`glint.theme.style`).
        SelectThemeStyle,
        /// "Preferences: File Icon Theme": Seti or an extension's icons
        /// (`workbench.iconTheme`).
        SelectIconTheme,
        /// "Extensions: Show Installed Extensions": the extensions Glint sees.
        ShowInstalledExtensions,
        /// "Extensions: Show Enabled Extensions".
        ShowEnabledExtensions,
        /// "Extensions: Show Disabled Extensions".
        ShowDisabledExtensions,
        /// "Extensions: Show Extension Updates".
        ShowExtensionUpdates,
        /// "Extensions: Clear Extensions Search Results".
        ClearExtensionsSearch,
        /// "View: Show Extensions" (⇧⌘X): the Extensions view.
        ShowExtensions,
        /// "Extensions: Install from Open VSX…": search the registry.
        InstallExtensions,
        /// "Extensions: Install from VSIX…": a `.vsix` file.
        InstallVsix,
        /// "Snippets: Insert Snippet": the snippets of the file's language.
        InsertSnippet,
        /// "Snippets: Configure Snippets": the user snippet file of the
        /// file's language.
        ConfigureSnippets,
        /// The folder of shadcn theme files, in Finder.
        OpenThemesFolder,
        /// The notification center.
        ToggleNotifications,
        /// "Select Language Mode" for the active file
        /// (`workbench.action.editor.changeLanguageMode`).
        ChangeLanguageMode,
        /// The indentation menu of the active file (`changeEditorIndentation`).
        ChangeIndentation,
        /// "Select End of Line Sequence" (`workbench.action.editor.changeEOL`).
        ChangeEol,
        /// Reopen or save the active file with another encoding
        /// (`workbench.action.editor.changeEncoding`).
        ChangeEncoding,
        /// Ask for a width, then indent with spaces
        /// (`editor.action.indentUsingSpaces`).
        IndentUsingSpaces,
        /// Ask for a width, then indent with tabs (`editor.action.indentUsingTabs`).
        IndentUsingTabs,
        /// Ask for the width tabs show at (`editor.action.changeTabDisplaySize`).
        ChangeTabDisplaySize,
        /// Take the indentation from the content (`editor.action.detectIndentation`).
        DetectIndentation,
        /// Rewrite the indentation as spaces (`editor.action.indentationToSpaces`).
        IndentationToSpaces,
        /// Rewrite the indentation as tabs (`editor.action.indentationToTabs`).
        IndentationToTabs,
        /// The branch picker: checkout a branch or tag (`git.checkout`).
        ShowBranches,
        /// The branch picker at the new branch's name (`git.branch`).
        CreateBranch,
        /// The branch picker at the ref to branch from (`git.branchFrom`).
        CreateBranchFrom,
        /// The branch picker at the ref to check out detached (`git.checkoutDetached`).
        CheckoutDetached,
        /// The welcome tab.
        ShowWelcome,
        /// About Glint (the standard About panel with the app icon).
        About,
        /// Look for a new version now (`update.checkForUpdate`).
        CheckForUpdates,
        /// Restart into the installed update (`update.restartToUpdate`).
        RestartToUpdate,
        /// The page about the installed update (`update.showCurrentReleaseNotes`).
        ShowReleaseNotes,
        /// Set Glint up from the theme ("Get Started").
        ShowOnboarding,
        /// Set Glint up at the import from another editor ("Import Settings").
        ImportSettings,
        /// Move the active tab to the left panel.
        MoveItemToLeftPanel,
        /// Move the active tab to the bottom panel.
        MoveItemToBottomPanel,
        /// Move the active tab to the right panel.
        MoveItemToRightPanel,
        /// Move the active tab to the editor area.
        MoveItemToEditor,
        /// Minimize the window (⌘M).
        MinimizeWindow,
        /// Zoom the window.
        ZoomWindow,
        /// Reveal the active file in the Files tool.
        RevealInFiles,
        /// Close the popup, popovers and toasts (Esc on the workspace).
        DismissOverlays,
        /// Trust the open folder: its repository may run hooks and filters.
        TrustWorkspace,
        /// ⇧Esc: hide the panel that has focus (focus returns to the editor).
        HideFocusedPanel,
        /// ⇧⌘Esc: hide every panel, or restore the ones hidden this way.
        ToggleAllPanels,
        /// ⌘+ / ⌘=: larger code text in editors and terminals (`glint_app::zoom`).
        ZoomIn,
        /// ⌘−: smaller code text.
        ZoomOut,
        /// ⌘0: back to the configured `window.zoomLevel`.
        ZoomReset,
        /// ⌥Z: soft wrap on or off in every editor (`crate::word_wrap`).
        ToggleWordWrap,
        /// `glint.perf.record`: the performance log records for 60 s (`glint_app::perf_log`).
        RecordPerformance,
        /// `glint.crashReports.openFolder`: the crash reports' folder in the system's file manager
        /// (`glint_app::crash_notice`).
        OpenCrashReportsFolder,
        /// `git.blame.toggleEditorDecoration`: the blame note after the caret's line on or off.
        ToggleBlameEditorDecoration,
        /// `git.blame.toggleStatusBarItem`: the blame item of the info bar on or off.
        ToggleBlameStatusBarItem,
        /// `git.viewFileHistory`: the Git tool's History filtered to the file in front.
        ViewFileHistory,
        /// `errorLens.toggle`: a line's problem at its end on or off.
        ToggleErrorLens,
        /// ⇧⌘A and the title bar's robot: Chats in front, with the keyboard in the list; pressed
        /// there, the keyboard goes back to the editor island.
        ShowChats,
        /// ⌘N in Chats: a new chat in the folder in front.
        NewChat,
        /// ⌘] in Chats: the next chat of the list.
        NextChat,
        /// ⌘[ in Chats: the previous chat of the list.
        PreviousChat,
        /// ⌘F in Chats: the list's search.
        FindChats,
        /// `glint.agents.showMainChat`: the project's main chat in front, with the keyboard in its
        /// field.
        ShowMainChat,
        /// `glint.agents.startMainChatOver`: an empty conversation for it, asked first.
        StartMainChatOver,
        /// `glint.agents.openProjectMemory`: `.glint/memory.md` in the editor.
        OpenProjectMemory,
        /// `glint.machines.show`: the Machines page, or closes it.
        MachinesShow,
    ]
);

gpui_kit::actions!(
    github,
    [
        /// GitHub: Show Actions — the GitHub Actions tool.
        ShowGitHubActions,
        /// GitHub: Sign In… — the sign-in dialog.
        GitHubSignIn,
        /// GitHub: Sign Out — forgets the sign-in.
        GitHubSignOut,
        /// GitHub: Refresh Actions — asks GitHub for the runs again.
        RefreshGitHubActions,
        /// GitHub: Open Actions on GitHub — the repository's Actions page in the browser.
        OpenGitHubActionsInBrowser,
        /// GitHub: Run Workflow… — a workflow started by hand.
        RunGitHubWorkflow,
        /// Retry of a run's action GitHub did not answer (a notification's button).
        RetryGitHubAction,
        /// Token Settings: where a fine-grained token's permissions change (a button).
        OpenGitHubTokenSettings,
        /// Open on GitHub of "Requested a run" (a button).
        OpenStartedGitHubRun,
    ]
);

gpui_kit::actions!(
    preview,
    [
        /// Preview: Start Dev Server… — a configuration of `.claude/launch.json` for the chat in
        /// front, else the project.
        StartDevServer,
        /// Preview: Stop Dev Server….
        StopDevServer,
        /// Preview: Restart Dev Server….
        RestartDevServer,
        /// Preview: Open in Browser.
        OpenDevServerInBrowser,
        /// Preview: Set Up with the Agent.
        SetUpPreview,
    ]
);

gpui_kit::actions!(
    work,
    [
        /// Work: Focus Work — the Work tool in front.
        FocusWork,
        /// Work: Show Task — the task panel in front, on the task of the tab in front.
        ShowTask,
        /// Work: Make Task from Chat — the chat in front becomes an inbox task.
        MakeTaskFromChat,
        /// Work: Link Chat to Task… — the chat in front, to a task picked.
        LinkChatToTask,
        /// Work: Unlink Chat from Task.
        UnlinkChatFromTask,
        /// Work: Open task.md — of the task of the tab in front.
        OpenTaskFile,
        /// Work: Open Board — the board tab of the window.
        OpenBoard,
        /// Work: New Task… — the New Task dialog.
        NewWorkTask,
        /// Work: Move to Next Stage — the board's selected card.
        MoveToNextStage,
        /// Work: Move to Previous Stage — the board's selected card.
        MoveToPreviousStage,
        /// Work: Move Card Up — in its column.
        MoveCardUp,
        /// Work: Move Card Down — in its column.
        MoveCardDown,
        /// Work: Show Only Waiting for You — the board's "Waiting for you" filter, on or off.
        FilterWaiting,
        /// Work: Group List by Whose Turn or Stage — the board's List grouping.
        GroupListBy,
        /// Work: Approve Plan — the plan gate of the task in front.
        ApproveTaskPlan,
        /// Work: Back to Research… — the plan in front is not approved: a note to its agent, `ready` cleared.
        BackToResearch,
        /// Work: Merge — the task in front, at Review.
        MergeTask,
        /// Work: Send Back… — the task in front, from Review back to its agent.
        SendTaskBack,
        /// Work: Start — the task in front, its agent allowed to start again.
        StartWorkTask,
        /// Work: Stop — the task in front, its agent stopped.
        StopWorkTask,
        /// Work: Fix Failed Step — a fixer chat for the task in front's failed step.
        FixWorkTaskStep,
        /// Work: Retry Failed Step — the task in front's failed step, run again.
        RetryWorkTaskStep,
        /// Work: Open Fixer Chat — the task in front's fixer chat, brought forward.
        OpenWorkTaskFixer,
        /// Work: Work Until a Check Passes… — the task in front's loop, set up or continued.
        StartWorkLoop,
        /// Work: Run Loop Check Now — the check of the task in front's loop.
        CheckWorkLoop,
        /// Work: Turn Loop Off — the loop of the task in front ends, and the task goes on as an
        /// ordinary one.
        TurnWorkLoopOff,
        /// Work: Keep All Lessons — every lesson the task in front's branch adds, kept.
        KeepAllLessons,
        /// Work: Run Task On… — where the task in front runs.
        ChooseMachine,
        /// Work: Move Task to… — the task in front, to another machine.
        MoveTask,
        /// Work: Move Finding to a QA Task — the finding only the owner can close, moved.
        MoveFindingToTask,
        /// Work: Restore missing tasks from backup.
        RestoreTasks,
        /// Work: Move Tasks to the New Format.
        ConvertTasks,
        /// Work: Move Tasks to .glint/tasks — the old default folder's tasks.
        MoveTasksIntoGlint,
        /// Work: Keep Tasks in tasks/ — remembered in the project's settings.
        KeepTasksFolder,
        /// Work: Remove Done Worktrees — of every task that is done.
        RemoveDoneWorktrees,
        /// Work: Pick a task stage.
        SetTaskStage,
        /// Work: Connect YouTrack… — the server's address and a token.
        ConnectYouTrack,
        /// Work: Disconnect YouTrack.
        DisconnectYouTrack,
        /// Work: Take from YouTrack… — make tasks of issues.
        TakeFromYouTrack,
        /// Work: Update from YouTrack — replace the copy of the task's issue.
        UpdateFromYouTrack,
        /// Work: Import Specs — one task for each spec in docs/specs that has none.
        ImportSpecs,
        /// Work: Open Lessons — the project's lessons file.
        OpenLessons,
        /// Work: Run Scheduled Task Now — a run of the template shown.
        RunScheduledNow,
        /// Work: Pause Schedule — the template shown stops making runs.
        PauseSchedule,
        /// Work: Resume Schedule — the template shown makes runs again.
        ResumeSchedule,
        /// Work: Make Recurring… — the task shown gets a Repeat field.
        MakeRecurring,
    ]
);

/// ⌃1 … ⌃9: the tab at `index` (from 0) of the focused island; ⌃0 its last
/// tab (`usize::MAX`). VS Code's `openEditorAtIndex1` … `9` and
/// `lastEditorInGroup`, for every island.
#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = workspace, no_json)]
pub struct ActivateItemAt {
    /// The tab, from 0; `usize::MAX`: the last one.
    pub index: usize,
}

/// `glint.agent.use`: a chat with the agent `agent` (its id), as "Agent:
/// Cursor" does for Cursor (a key binding's `args`, the palette's "Agent:
/// <name>").
#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = workspace, no_json)]
pub struct UseAgent {
    /// The agent's id.
    pub agent: gpui_kit::SharedString,
}

/// A command of an extension: its code runs it.
#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = workspace, no_json)]
pub struct RunExtensionCommand {
    /// The command's id (`lua-tools.sortRequires`).
    pub command: gpui_kit::SharedString,
    /// The `args` of the key binding that runs it; null from ⇧⌘P.
    pub args: serde_json::Value,
}

/// `glint.agent.removeAgent`: removes the added agent `agent` (its id).
#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = workspace, no_json)]
pub struct RemoveAgent {
    /// The agent's id.
    pub agent: gpui_kit::SharedString,
}

/// A chord that completes no binding where it is pressed (`⌘K ⌘X`, the editor's, in the
/// file list): VS Code says "(⌘K, ⌘X) is not a command" and does nothing. Bound by the keymap
/// bridge for every continuation of a chord prefix, under the bindings that complete it, so
/// GPUI does not replay the second key as its own single-key command.
#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = workspace, no_json)]
pub struct ChordNotBound {
    /// The chord in GPUI syntax (`"cmd-k cmd-x"`).
    pub keys: gpui_kit::SharedString,
    /// Whether it is a command in another view.
    pub elsewhere: bool,
}

gpui_kit::actions!(
    edit,
    [
        /// Undo (menu bar; handled by the focused editor or input).
        Undo,
        /// Redo.
        Redo,
        /// Cut.
        Cut,
        /// Copy.
        Copy,
        /// Paste.
        Paste,
        /// Select all.
        SelectAll,
    ]
);

/// `(command id, action)` for every workspace command. The keymap bridge binds these
/// in the [`KEY_CONTEXT`] context.
pub fn command_actions() -> Vec<(&'static str, Box<dyn Action>)> {
    vec![
        ("workbench.action.quickOpen", Box::new(QuickOpen)),
        ("glint.goTo", Box::new(GoToAnything)),
        ("workbench.action.showCommands", Box::new(ShowCommands)),
        ("workbench.action.gotoLine", Box::new(GoToLine)),
        ("workbench.action.gotoSymbol", Box::new(GoToSymbolInFile)),
        (
            "workbench.action.showAllSymbols",
            Box::new(GoToSymbolInWorkspace),
        ),
        ("workbench.action.findInFiles", Box::new(FindInFiles)),
        ("workbench.action.replaceInFiles", Box::new(FindInFiles)),
        ("glint.showTools", Box::new(ShowTools)),
        (
            "workbench.action.files.openFileFolder",
            Box::new(OpenFolder),
        ),
        ("workbench.action.openRecent", Box::new(OpenRecent)),
        ("workbench.action.newWindow", Box::new(NewWindow)),
        ("glint.agents.showChats", Box::new(ShowChats)),
        // The former Agents window's id, in keymaps that name it: Chats, as ⇧⌘A.
        ("glint.agents.openWindow", Box::new(ShowChats)),
        ("glint.agents.newChat", Box::new(NewChat)),
        ("glint.agents.nextChat", Box::new(NextChat)),
        ("glint.agents.previousChat", Box::new(PreviousChat)),
        ("glint.agents.findChats", Box::new(FindChats)),
        ("glint.agents.showMainChat", Box::new(ShowMainChat)),
        (
            "glint.agents.startMainChatOver",
            Box::new(StartMainChatOver),
        ),
        (
            "glint.agents.openProjectMemory",
            Box::new(OpenProjectMemory),
        ),
        ("workbench.action.closeWindow", Box::new(CloseWindow)),
        ("workbench.action.quit", Box::new(Quit)),
        (
            "workbench.action.files.newUntitledFile",
            Box::new(NewUntitledFile),
        ),
        ("workbench.action.files.save", Box::new(Save)),
        ("workbench.action.files.saveAs", Box::new(SaveAs)),
        ("workbench.action.files.revert", Box::new(RevertFile)),
        ("glint.keepLocalChanges", Box::new(KeepLocalChanges)),
        ("workbench.action.files.saveAll", Box::new(SaveAll)),
        (
            "workbench.action.closeActiveEditor",
            Box::new(CloseActiveItem),
        ),
        ("workbench.action.closeAllEditors", Box::new(CloseAllItems)),
        (
            "workbench.action.reopenClosedEditor",
            Box::new(ReopenClosedItem),
        ),
        ("workbench.action.nextEditor", Box::new(ActivateNextItem)),
        (
            "workbench.action.previousEditor",
            Box::new(ActivatePreviousItem),
        ),
        (
            "workbench.action.openEditorAtIndex1",
            Box::new(ActivateItemAt { index: 0 }),
        ),
        (
            "workbench.action.openEditorAtIndex2",
            Box::new(ActivateItemAt { index: 1 }),
        ),
        (
            "workbench.action.openEditorAtIndex3",
            Box::new(ActivateItemAt { index: 2 }),
        ),
        (
            "workbench.action.openEditorAtIndex4",
            Box::new(ActivateItemAt { index: 3 }),
        ),
        (
            "workbench.action.openEditorAtIndex5",
            Box::new(ActivateItemAt { index: 4 }),
        ),
        (
            "workbench.action.openEditorAtIndex6",
            Box::new(ActivateItemAt { index: 5 }),
        ),
        (
            "workbench.action.openEditorAtIndex7",
            Box::new(ActivateItemAt { index: 6 }),
        ),
        (
            "workbench.action.openEditorAtIndex8",
            Box::new(ActivateItemAt { index: 7 }),
        ),
        (
            "workbench.action.openEditorAtIndex9",
            Box::new(ActivateItemAt { index: 8 }),
        ),
        (
            "workbench.action.lastEditorInGroup",
            Box::new(ActivateItemAt { index: usize::MAX }),
        ),
        (
            "workbench.action.toggleSidebarVisibility",
            Box::new(ToggleLeftPanel),
        ),
        ("workbench.action.togglePanel", Box::new(ToggleBottomPanel)),
        (
            "workbench.action.toggleAuxiliaryBar",
            Box::new(ToggleRightPanel),
        ),
        ("workbench.view.explorer", Box::new(FocusFiles)),
        ("workbench.view.scm", Box::new(FocusGit)),
        ("glint.github.showActions", Box::new(ShowGitHubActions)),
        ("glint.github.signIn", Box::new(GitHubSignIn)),
        ("glint.github.signOut", Box::new(GitHubSignOut)),
        (
            "glint.github.refreshActions",
            Box::new(RefreshGitHubActions),
        ),
        (
            "glint.github.openInBrowser",
            Box::new(OpenGitHubActionsInBrowser),
        ),
        ("glint.github.runWorkflow", Box::new(RunGitHubWorkflow)),
        ("glint.preview.start", Box::new(StartDevServer)),
        ("glint.preview.stop", Box::new(StopDevServer)),
        ("glint.preview.restart", Box::new(RestartDevServer)),
        (
            "glint.preview.openInBrowser",
            Box::new(OpenDevServerInBrowser),
        ),
        ("glint.preview.setUp", Box::new(SetUpPreview)),
        ("glint.work.focus", Box::new(FocusWork)),
        ("glint.work.showTask", Box::new(ShowTask)),
        ("glint.work.makeTaskFromChat", Box::new(MakeTaskFromChat)),
        ("glint.work.linkChat", Box::new(LinkChatToTask)),
        ("glint.work.unlinkChat", Box::new(UnlinkChatFromTask)),
        ("glint.work.openTaskFile", Box::new(OpenTaskFile)),
        ("glint.work.openBoard", Box::new(OpenBoard)),
        ("glint.work.newTask", Box::new(NewWorkTask)),
        ("glint.work.moveToNextStage", Box::new(MoveToNextStage)),
        (
            "glint.work.moveToPreviousStage",
            Box::new(MoveToPreviousStage),
        ),
        ("glint.work.moveUp", Box::new(MoveCardUp)),
        ("glint.work.filterWaiting", Box::new(FilterWaiting)),
        ("glint.work.groupBy", Box::new(GroupListBy)),
        ("glint.work.moveDown", Box::new(MoveCardDown)),
        ("glint.work.approvePlan", Box::new(ApproveTaskPlan)),
        ("glint.work.backToResearch", Box::new(BackToResearch)),
        ("glint.work.mergeTask", Box::new(MergeTask)),
        ("glint.work.sendBack", Box::new(SendTaskBack)),
        ("glint.work.startLoop", Box::new(StartWorkLoop)),
        ("glint.work.checkNow", Box::new(CheckWorkLoop)),
        ("glint.work.turnLoopOff", Box::new(TurnWorkLoopOff)),
        ("glint.work.startTask", Box::new(StartWorkTask)),
        ("glint.work.stopTask", Box::new(StopWorkTask)),
        ("glint.work.fixTask", Box::new(FixWorkTaskStep)),
        ("glint.work.retryStep", Box::new(RetryWorkTaskStep)),
        ("glint.work.openFixer", Box::new(OpenWorkTaskFixer)),
        ("glint.work.keepAllLessons", Box::new(KeepAllLessons)),
        ("glint.work.chooseMachine", Box::new(ChooseMachine)),
        ("glint.work.moveTask", Box::new(MoveTask)),
        ("glint.work.moveFindingToTask", Box::new(MoveFindingToTask)),
        ("glint.work.restoreTasks", Box::new(RestoreTasks)),
        ("glint.work.convertTasks", Box::new(ConvertTasks)),
        (
            "glint.work.moveTasksIntoGlint",
            Box::new(MoveTasksIntoGlint),
        ),
        ("glint.work.keepTasksFolder", Box::new(KeepTasksFolder)),
        (
            "glint.work.removeDoneWorktrees",
            Box::new(RemoveDoneWorktrees),
        ),
        ("glint.work.setStage", Box::new(SetTaskStage)),
        ("glint.work.connectYouTrack", Box::new(ConnectYouTrack)),
        (
            "glint.work.disconnectYouTrack",
            Box::new(DisconnectYouTrack),
        ),
        ("glint.work.takeFromYouTrack", Box::new(TakeFromYouTrack)),
        (
            "glint.work.updateFromYouTrack",
            Box::new(UpdateFromYouTrack),
        ),
        ("glint.work.importSpecs", Box::new(ImportSpecs)),
        ("glint.work.openLessons", Box::new(OpenLessons)),
        ("glint.work.runNow", Box::new(RunScheduledNow)),
        ("glint.work.pauseSchedule", Box::new(PauseSchedule)),
        ("glint.work.resumeSchedule", Box::new(ResumeSchedule)),
        ("glint.work.makeRecurring", Box::new(MakeRecurring)),
        ("glint.github.retryLastAction", Box::new(RetryGitHubAction)),
        (
            "glint.github.openTokenSettings",
            Box::new(OpenGitHubTokenSettings),
        ),
        (
            "glint.github.openStartedRun",
            Box::new(OpenStartedGitHubRun),
        ),
        ("workbench.actions.view.problems", Box::new(FocusProblems)),
        ("workbench.action.chat.open", Box::new(OpenAgentChat)),
        ("glint.lint.fixAll", Box::new(LintFixAll)),
        ("glint.lint.run", Box::new(LintRun)),
        ("glint.lsp.restart", Box::new(LspRestart)),
        ("glint.agent.claude", Box::new(AgentClaude)),
        ("glint.agent.codex", Box::new(AgentCodex)),
        ("glint.agent.cursor", Box::new(AgentCursor)),
        ("glint.agent.showAgents", Box::new(ShowAgents)),
        ("glint.agent.addAgent", Box::new(AddAgent)),
        ("glint.agent.newTerminalChat", Box::new(NewTerminalChat)),
        // The agent comes with the binding's `args` (see `keymap_bridge`).
        (
            "glint.agent.use",
            Box::new(UseAgent {
                agent: gpui_kit::SharedString::default(),
            }),
        ),
        (
            "glint.agent.removeAgent",
            Box::new(RemoveAgent {
                agent: gpui_kit::SharedString::default(),
            }),
        ),
        (
            "workbench.action.focusActiveEditorGroup",
            Box::new(FocusEditor),
        ),
        ("glint.focusEditor", Box::new(FocusEditor)),
        ("workbench.action.splitEditor", Box::new(SplitRight)),
        ("markdown.showPreview", Box::new(ShowMarkdownPreview)),
        (
            "markdown.showPreviewToSide",
            Box::new(ShowMarkdownPreviewToSide),
        ),
        (
            "markdown.showLockedPreviewToSide",
            Box::new(ShowLockedMarkdownPreviewToSide),
        ),
        ("markdown.showSource", Box::new(ShowMarkdownSource)),
        (
            "workbench.action.reopenTextEditor",
            Box::new(ReopenTextEditor),
        ),
        (
            "workbench.action.toggleEditorType",
            Box::new(ToggleEditorType),
        ),
        ("glint.extensions.retryView", Box::new(RetryFileView)),
        (
            "markdown.preview.toggleLock",
            Box::new(ToggleMarkdownPreviewLock),
        ),
        ("glint.splitDown", Box::new(SplitDown)),
        ("glint.maximizeIsland", Box::new(ToggleMaximize)),
        (
            "workbench.action.toggleFullScreen",
            Box::new(ToggleFullScreen),
        ),
        (
            "workbench.action.terminal.toggleTerminal",
            Box::new(ToggleTerminal),
        ),
        ("workbench.action.terminal.focus", Box::new(FocusTerminal)),
        ("workbench.action.terminal.new", Box::new(NewTerminal)),
        (
            "workbench.action.terminal.newWithProfile",
            Box::new(NewTerminalWithProfile),
        ),
        (
            "workbench.action.terminal.selectDefaultShell",
            Box::new(SelectDefaultTerminalProfile),
        ),
        ("workbench.action.openSettings", Box::new(OpenSettings)),
        (
            "workbench.action.openSettingsJson",
            Box::new(OpenSettingsJson),
        ),
        (
            "workbench.action.openWorkspaceSettingsFile",
            Box::new(OpenProjectSettings),
        ),
        (
            "workbench.action.openGlobalKeybindings",
            Box::new(OpenKeymap),
        ),
        (
            "workbench.action.openGlobalKeybindingsFile",
            Box::new(OpenKeymap),
        ),
        (
            "workbench.action.toggleLightDarkThemes",
            Box::new(ToggleLightDark),
        ),
        ("workbench.action.selectTheme", Box::new(SelectColorTheme)),
        (
            "glint.theme.selectBaseColor",
            Box::new(SelectThemeBaseColor),
        ),
        ("glint.theme.selectStyle", Box::new(SelectThemeStyle)),
        (
            "workbench.action.selectIconTheme",
            Box::new(SelectIconTheme),
        ),
        (
            "workbench.extensions.action.showInstalledExtensions",
            Box::new(ShowInstalledExtensions),
        ),
        (
            "workbench.extensions.action.showEnabledExtensions",
            Box::new(ShowEnabledExtensions),
        ),
        (
            "workbench.extensions.action.showDisabledExtensions",
            Box::new(ShowDisabledExtensions),
        ),
        (
            "workbench.extensions.action.extensionUpdates",
            Box::new(ShowExtensionUpdates),
        ),
        (
            "workbench.extensions.action.clearExtensionsSearchResults",
            Box::new(ClearExtensionsSearch),
        ),
        (
            "workbench.extensions.action.installExtensions",
            Box::new(InstallExtensions),
        ),
        ("workbench.view.extensions", Box::new(ShowExtensions)),
        (
            "workbench.extensions.action.installVSIX",
            Box::new(InstallVsix),
        ),
        ("editor.action.insertSnippet", Box::new(InsertSnippet)),
        ("workbench.action.openSnippets", Box::new(ConfigureSnippets)),
        ("glint.theme.openFolder", Box::new(OpenThemesFolder)),
        ("glint.showNotifications", Box::new(ToggleNotifications)),
        (
            "workbench.action.editor.changeLanguageMode",
            Box::new(ChangeLanguageMode),
        ),
        ("changeEditorIndentation", Box::new(ChangeIndentation)),
        ("workbench.action.editor.changeEOL", Box::new(ChangeEol)),
        (
            "workbench.action.editor.changeEncoding",
            Box::new(ChangeEncoding),
        ),
        (
            "editor.action.indentUsingSpaces",
            Box::new(IndentUsingSpaces),
        ),
        ("editor.action.indentUsingTabs", Box::new(IndentUsingTabs)),
        (
            "editor.action.changeTabDisplaySize",
            Box::new(ChangeTabDisplaySize),
        ),
        (
            "editor.action.detectIndentation",
            Box::new(DetectIndentation),
        ),
        (
            "editor.action.indentationToSpaces",
            Box::new(IndentationToSpaces),
        ),
        (
            "editor.action.indentationToTabs",
            Box::new(IndentationToTabs),
        ),
        ("glint.showBranches", Box::new(ShowBranches)),
        ("git.checkout", Box::new(ShowBranches)),
        ("git.branch", Box::new(CreateBranch)),
        ("git.branchFrom", Box::new(CreateBranchFrom)),
        ("git.checkoutDetached", Box::new(CheckoutDetached)),
        ("glint.showWelcome", Box::new(ShowWelcome)),
        ("workbench.action.showAboutDialog", Box::new(About)),
        (crate::updater::CHECK_COMMAND, Box::new(CheckForUpdates)),
        (crate::updater::RESTART_COMMAND, Box::new(RestartToUpdate)),
        (crate::updater::NOTES_COMMAND, Box::new(ShowReleaseNotes)),
        ("glint.showOnboarding", Box::new(ShowOnboarding)),
        ("glint.importSettings", Box::new(ImportSettings)),
        ("glint.selectKeymapPreset", Box::new(ImportSettings)),
        ("glint.moveTabToLeftPanel", Box::new(MoveItemToLeftPanel)),
        (
            "glint.moveTabToBottomPanel",
            Box::new(MoveItemToBottomPanel),
        ),
        ("glint.moveTabToRightPanel", Box::new(MoveItemToRightPanel)),
        ("glint.moveTabToEditor", Box::new(MoveItemToEditor)),
        ("workbench.action.minimizeWindow", Box::new(MinimizeWindow)),
        ("glint.revealInFiles", Box::new(RevealInFiles)),
        ("glint.trustWorkspace", Box::new(TrustWorkspace)),
        ("glint.hideFocusedPanel", Box::new(HideFocusedPanel)),
        ("glint.toggleAllPanels", Box::new(ToggleAllPanels)),
        ("workbench.action.zoomIn", Box::new(ZoomIn)),
        ("workbench.action.zoomOut", Box::new(ZoomOut)),
        ("workbench.action.zoomReset", Box::new(ZoomReset)),
        ("editor.action.toggleWordWrap", Box::new(ToggleWordWrap)),
        ("glint.perf.record", Box::new(RecordPerformance)),
        (
            "glint.crashReports.openFolder",
            Box::new(OpenCrashReportsFolder),
        ),
        ("git.viewFileHistory", Box::new(ViewFileHistory)),
        (
            "git.blame.toggleEditorDecoration",
            Box::new(ToggleBlameEditorDecoration),
        ),
        (
            "git.blame.toggleStatusBarItem",
            Box::new(ToggleBlameStatusBarItem),
        ),
        ("errorLens.toggle", Box::new(ToggleErrorLens)),
    ]
}
