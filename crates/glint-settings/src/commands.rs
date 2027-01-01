//! Command registry: stable command ids, titles, categories and default keybindings.
//!
//! Ids reuse VS Code command ids wherever Glint has an equivalent, so a VS Code
//! `keybindings.json` imports without translation. Glint-only commands use `glint.`.
//! [`DEFAULT_KEYBINDINGS`] is VS Code's default keymap for these commands on macOS,
//! Windows and Linux: each entry is written with its macOS key and says where the other
//! two systems differ from "Ctrl for ⌘" ([`DefaultBinding`]).

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;
use std::sync::OnceLock;

use glint_platform::Platform;

use crate::keymap::KeySequence;

/// Context keys Glint sets for `when` clauses (VS Code names).
pub mod context_keys {
    /// The text editor has keyboard focus.
    pub const EDITOR_TEXT_FOCUS: &str = "editorTextFocus";
    /// The editor or one of its widgets (find bar) has focus.
    pub const EDITOR_FOCUS: &str = "editorFocus";
    /// Any text input (editor, find bar, ⌘K input) has focus.
    pub const TEXT_INPUT_FOCUS: &str = "textInputFocus";
    /// A non-editor text input has focus.
    pub const INPUT_FOCUS: &str = "inputFocus";
    /// The active editor is read-only.
    pub const EDITOR_READONLY: &str = "editorReadonly";
    /// The editor has a non-empty selection.
    pub const EDITOR_HAS_SELECTION: &str = "editorHasSelection";
    /// The editor has more than one cursor.
    pub const EDITOR_HAS_MULTIPLE_SELECTIONS: &str = "editorHasMultipleSelections";
    /// Language id of the active editor (`"rust"`).
    pub const EDITOR_LANG_ID: &str = "editorLangId";
    /// An editor is open in the editor island.
    pub const EDITOR_IS_OPEN: &str = "editorIsOpen";
    /// The find bar is visible.
    pub const FIND_WIDGET_VISIBLE: &str = "findWidgetVisible";
    /// The terminal has focus.
    pub const TERMINAL_FOCUS: &str = "terminalFocus";
    /// The file tree has focus.
    pub const FILES_EXPLORER_FOCUS: &str = "filesExplorerFocus";
    /// The ⌘K popup is open.
    pub const IN_QUICK_OPEN: &str = "inQuickOpen";
    /// The completion list is visible.
    pub const SUGGEST_WIDGET_VISIBLE: &str = "suggestWidgetVisible";
    /// Folding is enabled in the active editor.
    pub const FOLDING_ENABLED: &str = "foldingEnabled";
    /// Tab visits the tabstops of an inserted snippet.
    pub const IN_SNIPPET_MODE: &str = "inSnippetMode";
    /// The snippet has a tabstop after the current one.
    pub const HAS_NEXT_TABSTOP: &str = "hasNextTabstop";
    /// The snippet has a tabstop before the current one.
    pub const HAS_PREV_TABSTOP: &str = "hasPrevTabstop";
    /// The names of a tag pair are edited together (Escape ends it).
    pub const LINKED_EDITING_INPUT_VISIBLE: &str = "LinkedEditingInputVisible";
    /// `true` on macOS.
    pub const IS_MAC: &str = "isMac";
    /// `true` on Windows.
    pub const IS_WINDOWS: &str = "isWindows";
    /// `true` on Linux.
    pub const IS_LINUX: &str = "isLinux";
    /// The terminal has text selected (Windows: Ctrl+C copies then).
    pub const TERMINAL_TEXT_SELECTED: &str = "terminalTextSelected";
}

/// Command palette grouping.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    /// Open, save, close.
    File,
    /// Clipboard, undo, find, line editing.
    Edit,
    /// Multi-cursor and selection.
    Selection,
    /// Cursor movement and deletion (hidden from the palette).
    Cursor,
    /// Panels, zoom, layout.
    View,
    /// Navigation.
    Go,
    /// Project search.
    Search,
    /// Terminal.
    Terminal,
    /// Settings, keymap, themes, import.
    Preferences,
    /// The Files tool (VS Code's explorer commands).
    Files,
    /// The Git tool, diffs and branches.
    Git,
    /// The Structure (outline) tool.
    Structure,
    /// The Problems tool.
    Problems,
    /// Diff tabs.
    Diff,
    /// Comments on changed lines, given to an agent's chat ("Review: Send Comments").
    Review,
    /// List navigation inside tools (hidden from the palette).
    List,
    /// Welcome and first-run pages.
    Help,
    /// A chat and picking its agent ("Agent: Claude", "Agent: Stop").
    Agent,
    /// The Agents window ("Agents: New Chat").
    Agents,
    /// Linters ("Lint: Fix All Auto-Fixable Problems").
    Lint,
    /// VS Code extensions: their themes, Open VSX.
    Extensions,
    /// Snippets ("Snippets: Insert Snippet").
    Snippets,
    /// The Markdown preview ("Markdown: Open Preview").
    Markdown,
    /// GitHub: signing in, GitHub Actions ("GitHub: Show Actions").
    GitHub,
    /// The tools Glint drives, installed as extensions when asked: Prettier, Biome, Ruff ("Tools:
    /// Install Tool").
    Tools,
    /// MCP servers the agents get ("MCP: Show Servers").
    Mcp,
    /// A chat's dev servers ("Preview: Start Dev Server…").
    Preview,
    /// The project's tasks: the Work tool and the task panel ("Work: Show Task"). Not "Tasks",
    /// which VS Code's `tasks.json` commands use.
    Work,
    /// A line's problem at its end, under the Error Lens extension's ids.
    ErrorLens,
    /// Other machines task chats run on over SSH ("Machines: Check").
    Machines,
    /// This computer as a host for another Glint's agents ("Host: Pair a Mac").
    Host,
}

impl Category {
    /// English display name.
    pub fn name(self) -> &'static str {
        match self {
            Category::File => "File",
            Category::Edit => "Edit",
            Category::Selection => "Selection",
            Category::Cursor => "Cursor",
            Category::View => "View",
            Category::Go => "Go",
            Category::Search => "Search",
            Category::Terminal => "Terminal",
            Category::Preferences => "Preferences",
            Category::Files => "Files",
            Category::Git => "Git",
            Category::Structure => "Structure",
            Category::Problems => "Problems",
            Category::Diff => "Diff",
            Category::Review => "Review",
            Category::List => "List",
            Category::Help => "Help",
            Category::Agent => "Agent",
            Category::Agents => "Agents",
            Category::Lint => "Lint",
            Category::Extensions => "Extensions",
            Category::Snippets => "Snippets",
            Category::Markdown => "Markdown",
            Category::GitHub => "GitHub",
            Category::Tools => "Tools",
            Category::Mcp => "MCP",
            Category::Preview => "Preview",
            Category::Work => "Work",
            Category::ErrorLens => "Error Lens",
            Category::Machines => "Machines",
            Category::Host => "Host",
        }
    }
}

impl fmt::Display for Category {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// What `platform` calls the command `id`, where that differs from the registry's
/// title (written for macOS).
pub fn platform_title(id: &str, platform: Platform) -> Option<&'static str> {
    if platform.is_mac() {
        return None;
    }
    match id {
        "revealFileInOS" => Some(platform.reveal_label()),
        "moveFileToTrash" => Some(platform.move_to_trash_label()),
        "workbench.action.quit" => Some(platform.quit_label()),
        "glint.agent.revealWorktree" => Some(platform.pick3(
            "Reveal the Chat's Worktree in Finder",
            "Reveal the Chat's Worktree in File Explorer",
            "Open the Containing Folder of the Chat's Worktree",
        )),
        _ => None,
    }
}

/// Metadata of one command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandInfo {
    /// Stable id (`"workbench.action.quickOpen"`).
    pub id: Cow<'static, str>,
    /// English title (`"Go to File..."`).
    pub title: Cow<'static, str>,
    /// Palette category.
    pub category: Category,
    /// Whether the command is listed in the ⌘K Actions palette.
    pub palette: bool,
}

impl CommandInfo {
    /// The title in `platform`'s words. The few commands that name a part of the
    /// system are called after it: "Reveal in Finder" is "Reveal in File Explorer"
    /// on Windows, "Quit" is "Exit" there.
    pub fn title_on(&self, platform: Platform) -> Cow<'_, str> {
        match platform_title(&self.id, platform) {
            Some(title) => Cow::Borrowed(title),
            None => Cow::Borrowed(self.title.as_ref()),
        }
    }

    /// `"File: Save"`, as ⇧⌘P shows it, in `platform`'s words.
    pub fn palette_label_on(&self, platform: Platform) -> String {
        format!("{}: {}", self.category, self.title_on(platform))
    }
}

/// A binding's key on Windows or on Linux, relative to its macOS key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PcKey {
    /// The macOS key with ⌘ replaced by Ctrl (`cmd+s` → `ctrl+s`): what most of VS
    /// Code's keymap does.
    Derived,
    /// The macOS key as it is written: a Ctrl key VS Code binds alike everywhere
    /// (`ctrl+g`, ``ctrl+` ``). Said explicitly, so a Ctrl key is never carried over
    /// by accident.
    Same,
    /// This key.
    Key(&'static str),
    /// Not bound on this system.
    Unbound,
}

/// A built-in default keybinding: its key per platform (VS Code spelling), the command
/// id and the `when` clause.
///
/// The table is written from VS Code's macOS keymap. A plain entry gets its Windows
/// and Linux key by replacing ⌘ with Ctrl; the entries where VS Code differs say so:
///
/// ```
/// use glint_settings::Platform;
/// use glint_settings::commands::DEFAULT_KEYBINDINGS;
/// let key = |command: &str, platform| {
///     DEFAULT_KEYBINDINGS
///         .iter()
///         .filter(|b| b.command == command)
///         .find_map(|b| b.key_on(platform))
///         .map(|key| key.into_owned())
/// };
/// assert_eq!(key("workbench.action.files.save", Platform::Mac).as_deref(), Some("cmd+s"));
/// assert_eq!(key("workbench.action.files.save", Platform::Linux).as_deref(), Some("ctrl+s"));
/// assert_eq!(key("workbench.action.toggleFullScreen", Platform::Windows).as_deref(), Some("f11"));
/// assert_eq!(key("workbench.action.navigateBack", Platform::Windows).as_deref(), Some("alt+left"));
/// assert_eq!(key("workbench.action.navigateBack", Platform::Linux).as_deref(), Some("ctrl+alt+-"));
/// assert_eq!(key("workbench.action.minimizeWindow", Platform::Linux), None);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DefaultBinding {
    /// The macOS key; `None` for a binding only Windows or Linux has.
    pub mac: Option<&'static str>,
    /// The key on Windows.
    pub windows: PcKey,
    /// The key on Linux.
    pub linux: PcKey,
    /// Command id.
    pub command: &'static str,
    /// `when` clause.
    pub when: Option<&'static str>,
}

impl DefaultBinding {
    /// On Windows and Linux: `key`.
    pub const fn pc(mut self, key: &'static str) -> Self {
        self.windows = PcKey::Key(key);
        self.linux = PcKey::Key(key);
        self
    }

    /// On Windows: `key`.
    pub const fn win(mut self, key: &'static str) -> Self {
        self.windows = PcKey::Key(key);
        self
    }

    /// On Linux: `key`.
    pub const fn linux(mut self, key: &'static str) -> Self {
        self.linux = PcKey::Key(key);
        self
    }

    /// On Windows and Linux: the macOS key as written (see [`PcKey::Same`]).
    pub const fn same(mut self) -> Self {
        self.windows = PcKey::Same;
        self.linux = PcKey::Same;
        self
    }

    /// Bound on macOS only.
    pub const fn mac_only(mut self) -> Self {
        self.windows = PcKey::Unbound;
        self.linux = PcKey::Unbound;
        self
    }

    /// Not bound on Windows.
    pub const fn no_win(mut self) -> Self {
        self.windows = PcKey::Unbound;
        self
    }

    /// Not bound on Linux.
    pub const fn no_linux(mut self) -> Self {
        self.linux = PcKey::Unbound;
        self
    }

    /// The key on `platform` (VS Code spelling), `None` where the binding does not
    /// exist.
    pub fn key_on(&self, platform: Platform) -> Option<Cow<'static, str>> {
        let pc = match platform {
            Platform::Mac => return self.mac.map(Cow::Borrowed),
            Platform::Windows => self.windows,
            Platform::Linux => self.linux,
        };
        match pc {
            PcKey::Key(key) => Some(Cow::Borrowed(key)),
            PcKey::Unbound => None,
            PcKey::Same => self.mac.map(Cow::Borrowed),
            PcKey::Derived => {
                let mac = self.mac?;
                if !mac.contains("cmd") {
                    return Some(Cow::Borrowed(mac));
                }
                let keys = KeySequence::parse(mac).ok()?;
                Some(Cow::Owned(keys.cmd_as_ctrl().to_vscode()))
            }
        }
    }

    /// The key on `platform`, parsed.
    pub fn keys_on(&self, platform: Platform) -> Option<KeySequence> {
        self.key_on(platform)
            .and_then(|key| KeySequence::parse(&key).ok())
    }
}

/// Where Chats' own keys work: with the keyboard in Chats, the tool of every window that lists
/// every project's chats.
const CHATS_KEYS: &str = "chatsFocus";

/// A binding written by its macOS key (the other systems derive theirs).
const fn b(key: &'static str, command: &'static str) -> DefaultBinding {
    DefaultBinding {
        mac: Some(key),
        windows: PcKey::Derived,
        linux: PcKey::Derived,
        command,
        when: None,
    }
}

/// [`b`] with a `when` clause.
const fn bw(key: &'static str, command: &'static str, when: &'static str) -> DefaultBinding {
    DefaultBinding {
        mac: Some(key),
        windows: PcKey::Derived,
        linux: PcKey::Derived,
        command,
        when: Some(when),
    }
}

/// A binding Windows and Linux have and macOS does not.
const fn pc_only(key: &'static str, command: &'static str) -> DefaultBinding {
    DefaultBinding {
        mac: None,
        windows: PcKey::Key(key),
        linux: PcKey::Key(key),
        command,
        when: None,
    }
}

/// [`pc_only`] with a `when` clause.
const fn pc_only_when(
    key: &'static str,
    command: &'static str,
    when: &'static str,
) -> DefaultBinding {
    DefaultBinding {
        mac: None,
        windows: PcKey::Key(key),
        linux: PcKey::Key(key),
        command,
        when: Some(when),
    }
}

/// The first default key of `command` on `platform` (VS Code spelling): the one shown
/// next to it.
pub fn default_key(command: &str, platform: Platform) -> Option<Cow<'static, str>> {
    DEFAULT_KEYBINDINGS
        .iter()
        .filter(|binding| binding.command == command)
        .find_map(|binding| binding.key_on(platform))
}

use Category as C;

/// `(id, title, category, palette)` of every built-in command.
pub const BUILTIN_COMMANDS: &[(&str, &str, Category, bool)] = &[
    // File
    ("workbench.action.quickOpen", "Go to File...", C::File, true),
    (
        "workbench.action.files.newUntitledFile",
        "New Untitled Text File",
        C::File,
        true,
    ),
    (
        "workbench.action.files.openFileFolder",
        "Open...",
        C::File,
        true,
    ),
    (
        "workbench.action.openRecent",
        "Open Recent...",
        C::File,
        true,
    ),
    ("workbench.action.files.save", "Save", C::File, true),
    ("workbench.action.files.saveAs", "Save As...", C::File, true),
    ("workbench.action.files.saveAll", "Save All", C::File, true),
    (
        "workbench.action.files.revert",
        "Revert File",
        C::File,
        true,
    ),
    (
        "glint.keepLocalChanges",
        "Keep Local Changes",
        C::File,
        false,
    ),
    (
        "workbench.action.closeActiveEditor",
        "Close Editor",
        C::File,
        true,
    ),
    (
        "workbench.action.closeAllEditors",
        "Close All Editors",
        C::File,
        true,
    ),
    (
        "workbench.action.reopenClosedEditor",
        "Reopen Closed Editor",
        C::File,
        true,
    ),
    ("workbench.action.newWindow", "New Window", C::File, true),
    ("workbench.action.quit", "Quit", C::File, true),
    // Edit
    ("undo", "Undo", C::Edit, true),
    ("redo", "Redo", C::Edit, true),
    ("editor.action.clipboardCutAction", "Cut", C::Edit, true),
    ("editor.action.clipboardCopyAction", "Copy", C::Edit, true),
    ("editor.action.clipboardPasteAction", "Paste", C::Edit, true),
    ("actions.find", "Find", C::Edit, true),
    (
        "editor.action.startFindReplaceAction",
        "Replace",
        C::Edit,
        true,
    ),
    (
        "editor.action.nextMatchFindAction",
        "Find Next",
        C::Edit,
        true,
    ),
    (
        "editor.action.previousMatchFindAction",
        "Find Previous",
        C::Edit,
        true,
    ),
    ("closeFindWidget", "Close Find", C::Edit, false),
    (
        "editor.action.commentLine",
        "Toggle Line Comment",
        C::Edit,
        true,
    ),
    (
        "editor.action.blockComment",
        "Toggle Block Comment",
        C::Edit,
        true,
    ),
    ("editor.action.indentLines", "Indent Line", C::Edit, true),
    ("editor.action.outdentLines", "Outdent Line", C::Edit, true),
    ("tab", "Indent or Insert Tab", C::Edit, false),
    (
        "jumpToNextSnippetPlaceholder",
        "Go to Next Snippet Tabstop",
        C::Edit,
        false,
    ),
    (
        "jumpToPrevSnippetPlaceholder",
        "Go to Previous Snippet Tabstop",
        C::Edit,
        false,
    ),
    ("leaveSnippet", "Leave Snippet", C::Edit, false),
    // VS Code's id of Emmet's "Go to Matching Pair", so its keybindings import.
    (
        "editor.emmet.action.matchTag",
        "Go to Matching Tag",
        C::Edit,
        true,
    ),
    (
        "editor.action.linkedEditing",
        "Start Linked Editing",
        C::Edit,
        true,
    ),
    (
        "cancelLinkedEditingInput",
        "Cancel Linked Editing",
        C::Edit,
        false,
    ),
    (
        "editor.action.insertSnippet",
        "Insert Snippet",
        C::Snippets,
        true,
    ),
    (
        "workbench.action.openSnippets",
        "Configure Snippets",
        C::Snippets,
        true,
    ),
    ("outdent", "Outdent", C::Edit, false),
    (
        "editor.action.moveLinesUpAction",
        "Move Line Up",
        C::Edit,
        true,
    ),
    (
        "editor.action.moveLinesDownAction",
        "Move Line Down",
        C::Edit,
        true,
    ),
    (
        "editor.action.copyLinesUpAction",
        "Copy Line Up",
        C::Edit,
        true,
    ),
    (
        "editor.action.copyLinesDownAction",
        "Copy Line Down",
        C::Edit,
        true,
    ),
    ("editor.action.deleteLines", "Delete Line", C::Edit, true),
    (
        "editor.action.insertLineAfter",
        "Insert Line Below",
        C::Edit,
        true,
    ),
    (
        "editor.action.insertLineBefore",
        "Insert Line Above",
        C::Edit,
        true,
    ),
    ("editor.action.joinLines", "Join Lines", C::Edit, true),
    (
        "editor.action.formatDocument",
        "Format Document",
        C::Edit,
        true,
    ),
    (
        "editor.action.formatSelection",
        "Format Selection",
        C::Edit,
        true,
    ),
    (
        "editor.action.formatDocument.multiple",
        "Format Document With…",
        C::Edit,
        true,
    ),
    ("editor.action.rename", "Rename Symbol", C::Edit, true),
    (
        "editor.action.triggerSuggest",
        "Trigger Suggest",
        C::Edit,
        true,
    ),
    ("editor.action.quickFix", "Quick Fix...", C::Edit, true),
    ("editor.action.showHover", "Show Hover", C::Edit, true),
    ("editor.fold", "Fold", C::Edit, true),
    ("editor.unfold", "Unfold", C::Edit, true),
    // Selection
    ("editor.action.selectAll", "Select All", C::Selection, true),
    (
        "expandLineSelection",
        "Expand Line Selection",
        C::Selection,
        true,
    ),
    (
        "editor.action.insertCursorAbove",
        "Add Cursor Above",
        C::Selection,
        true,
    ),
    (
        "editor.action.insertCursorBelow",
        "Add Cursor Below",
        C::Selection,
        true,
    ),
    (
        "editor.action.addSelectionToNextFindMatch",
        "Add Selection to Next Find Match",
        C::Selection,
        true,
    ),
    (
        "editor.action.selectHighlights",
        "Select All Occurrences of Find Match",
        C::Selection,
        true,
    ),
    (
        "editor.action.changeAll",
        "Change All Occurrences",
        C::Selection,
        true,
    ),
    (
        "editor.action.smartSelect.expand",
        "Expand Selection",
        C::Selection,
        true,
    ),
    (
        "editor.action.smartSelect.shrink",
        "Shrink Selection",
        C::Selection,
        true,
    ),
    ("cursorUndo", "Cursor Undo", C::Selection, true),
    (
        "removeSecondaryCursors",
        "Remove Secondary Cursors",
        C::Selection,
        false,
    ),
    // Cursor movement and deletion (editor primitives, hidden from the palette)
    ("cursorUp", "Cursor Up", C::Cursor, false),
    ("cursorDown", "Cursor Down", C::Cursor, false),
    ("cursorLeft", "Cursor Left", C::Cursor, false),
    ("cursorRight", "Cursor Right", C::Cursor, false),
    ("cursorUpSelect", "Cursor Up Select", C::Cursor, false),
    ("cursorDownSelect", "Cursor Down Select", C::Cursor, false),
    ("cursorLeftSelect", "Cursor Left Select", C::Cursor, false),
    ("cursorRightSelect", "Cursor Right Select", C::Cursor, false),
    ("cursorWordLeft", "Cursor Word Left", C::Cursor, false),
    (
        "cursorWordEndRight",
        "Cursor Word End Right",
        C::Cursor,
        false,
    ),
    (
        "cursorWordLeftSelect",
        "Cursor Word Left Select",
        C::Cursor,
        false,
    ),
    (
        "cursorWordEndRightSelect",
        "Cursor Word End Right Select",
        C::Cursor,
        false,
    ),
    ("cursorHome", "Cursor Home", C::Cursor, false),
    ("cursorEnd", "Cursor End", C::Cursor, false),
    ("cursorHomeSelect", "Cursor Home Select", C::Cursor, false),
    ("cursorEndSelect", "Cursor End Select", C::Cursor, false),
    ("cursorTop", "Cursor Top", C::Cursor, false),
    ("cursorBottom", "Cursor Bottom", C::Cursor, false),
    ("cursorTopSelect", "Cursor Top Select", C::Cursor, false),
    (
        "cursorBottomSelect",
        "Cursor Bottom Select",
        C::Cursor,
        false,
    ),
    ("cursorPageUp", "Cursor Page Up", C::Cursor, false),
    ("cursorPageDown", "Cursor Page Down", C::Cursor, false),
    (
        "cursorPageUpSelect",
        "Cursor Page Up Select",
        C::Cursor,
        false,
    ),
    (
        "cursorPageDownSelect",
        "Cursor Page Down Select",
        C::Cursor,
        false,
    ),
    ("deleteLeft", "Delete Left", C::Cursor, false),
    ("deleteRight", "Delete Right", C::Cursor, false),
    ("deleteWordLeft", "Delete Word Left", C::Cursor, false),
    ("deleteWordRight", "Delete Word Right", C::Cursor, false),
    ("deleteAllLeft", "Delete All Left", C::Cursor, false),
    ("deleteAllRight", "Delete All Right", C::Cursor, false),
    ("cursorLineStart", "Cursor Line Start", C::Cursor, false),
    ("cursorLineEnd", "Cursor Line End", C::Cursor, false),
    (
        "cursorWordPartLeft",
        "Cursor Word Part Left",
        C::Cursor,
        false,
    ),
    (
        "cursorWordPartRight",
        "Cursor Word Part Right",
        C::Cursor,
        false,
    ),
    (
        "cursorWordPartLeftSelect",
        "Cursor Word Part Left Select",
        C::Cursor,
        false,
    ),
    (
        "cursorWordPartRightSelect",
        "Cursor Word Part Right Select",
        C::Cursor,
        false,
    ),
    (
        "cursorColumnSelectUp",
        "Column Select Up",
        C::Selection,
        false,
    ),
    (
        "cursorColumnSelectDown",
        "Column Select Down",
        C::Selection,
        false,
    ),
    (
        "cursorColumnSelectLeft",
        "Column Select Left",
        C::Selection,
        false,
    ),
    (
        "cursorColumnSelectRight",
        "Column Select Right",
        C::Selection,
        false,
    ),
    (
        "editor.action.transposeLetters",
        "Transpose Letters",
        C::Edit,
        true,
    ),
    (
        "editor.action.addCommentLine",
        "Add Line Comment",
        C::Edit,
        true,
    ),
    (
        "editor.action.removeCommentLine",
        "Remove Line Comment",
        C::Edit,
        true,
    ),
    (
        "editor.action.trimTrailingWhitespace",
        "Trim Trailing Whitespace",
        C::Edit,
        true,
    ),
    (
        "editor.action.insertCursorAtEndOfEachLineSelected",
        "Add Cursors to Line Ends",
        C::Selection,
        true,
    ),
    (
        "editor.action.moveSelectionToNextFindMatch",
        "Move Last Selection to Next Find Match",
        C::Selection,
        true,
    ),
    // Go
    ("glint.goTo", "Go to Anything...", C::Go, true),
    (
        "workbench.action.showCommands",
        "Show All Commands",
        C::Go,
        true,
    ),
    (
        "workbench.action.gotoLine",
        "Go to Line/Column...",
        C::Go,
        true,
    ),
    (
        "workbench.action.gotoSymbol",
        "Go to Symbol in Editor...",
        C::Go,
        true,
    ),
    (
        "workbench.action.showAllSymbols",
        "Go to Symbol in Workspace...",
        C::Go,
        true,
    ),
    (
        "editor.action.revealDefinition",
        "Go to Definition",
        C::Go,
        true,
    ),
    // VS Code's id: opens the link at the caret.
    ("editor.action.openLink", "Open Link", C::Go, true),
    (
        "editor.action.goToReferences",
        "Go to References",
        C::Go,
        true,
    ),
    ("editor.action.jumpToBracket", "Go to Bracket", C::Go, true),
    (
        "editor.action.marker.nextInFiles",
        "Go to Next Problem in Files",
        C::Go,
        true,
    ),
    (
        "editor.action.marker.prevInFiles",
        "Go to Previous Problem in Files",
        C::Go,
        true,
    ),
    ("workbench.action.navigateBack", "Go Back", C::Go, true),
    (
        "workbench.action.navigateForward",
        "Go Forward",
        C::Go,
        true,
    ),
    (
        "workbench.action.nextEditor",
        "Open Next Editor",
        C::Go,
        true,
    ),
    (
        "workbench.action.previousEditor",
        "Open Previous Editor",
        C::Go,
        true,
    ),
    // ⌃1 … ⌃9 and ⌃0: a tab of the focused island by its place.
    (
        "workbench.action.openEditorAtIndex1",
        "Open Tab 1",
        C::Go,
        false,
    ),
    (
        "workbench.action.openEditorAtIndex2",
        "Open Tab 2",
        C::Go,
        false,
    ),
    (
        "workbench.action.openEditorAtIndex3",
        "Open Tab 3",
        C::Go,
        false,
    ),
    (
        "workbench.action.openEditorAtIndex4",
        "Open Tab 4",
        C::Go,
        false,
    ),
    (
        "workbench.action.openEditorAtIndex5",
        "Open Tab 5",
        C::Go,
        false,
    ),
    (
        "workbench.action.openEditorAtIndex6",
        "Open Tab 6",
        C::Go,
        false,
    ),
    (
        "workbench.action.openEditorAtIndex7",
        "Open Tab 7",
        C::Go,
        false,
    ),
    (
        "workbench.action.openEditorAtIndex8",
        "Open Tab 8",
        C::Go,
        false,
    ),
    (
        "workbench.action.openEditorAtIndex9",
        "Open Tab 9",
        C::Go,
        false,
    ),
    (
        "workbench.action.lastEditorInGroup",
        "Open Last Tab",
        C::Go,
        true,
    ),
    // View
    (
        "workbench.action.toggleSidebarVisibility",
        "Toggle Left Island",
        C::View,
        true,
    ),
    (
        "workbench.action.togglePanel",
        "Toggle Bottom Island",
        C::View,
        true,
    ),
    (
        "workbench.action.toggleAuxiliaryBar",
        "Toggle Right Island",
        C::View,
        true,
    ),
    ("workbench.view.explorer", "Focus Files", C::View, true),
    (
        "workbench.action.chat.open",
        "Open Agent Chat",
        C::View,
        true,
    ),
    ("workbench.view.scm", "Focus Git", C::View, true),
    // The Extensions tab, VS Code's id and key.
    (
        "workbench.view.extensions",
        "Show Extensions",
        C::View,
        true,
    ),
    (
        "workbench.actions.view.problems",
        "Focus Problems",
        C::View,
        true,
    ),
    (
        "workbench.action.focusActiveEditorGroup",
        "Focus Editor",
        C::View,
        true,
    ),
    (
        "workbench.action.splitEditor",
        "Split Editor",
        C::View,
        true,
    ),
    // Another tab for the same file: its text, or what an extension shows it as (VS Code's ids).
    // ⇧⌘P names the second one by the view: "Open as Drawing".
    (
        "workbench.action.reopenTextEditor",
        "Open as Text",
        C::View,
        true,
    ),
    (
        "workbench.action.toggleEditorType",
        "Toggle Editor Type",
        C::View,
        true,
    ),
    ("workbench.action.zoomIn", "Zoom In", C::View, true),
    ("workbench.action.zoomOut", "Zoom Out", C::View, true),
    ("workbench.action.zoomReset", "Reset Zoom", C::View, true),
    (
        "workbench.action.editor.changeLanguageMode",
        "Change Language Mode",
        C::View,
        true,
    ),
    (
        "changeEditorIndentation",
        "Change Indentation",
        C::View,
        true,
    ),
    (
        "workbench.action.editor.changeEOL",
        "Change End of Line Sequence",
        C::View,
        true,
    ),
    (
        "workbench.action.editor.changeEncoding",
        "Change File Encoding",
        C::View,
        true,
    ),
    (
        "editor.action.indentUsingSpaces",
        "Indent Using Spaces",
        C::Edit,
        true,
    ),
    (
        "editor.action.indentUsingTabs",
        "Indent Using Tabs",
        C::Edit,
        true,
    ),
    (
        "editor.action.changeTabDisplaySize",
        "Change Tab Display Size",
        C::Edit,
        true,
    ),
    (
        "editor.action.detectIndentation",
        "Detect Indentation from Content",
        C::Edit,
        true,
    ),
    (
        "editor.action.indentationToSpaces",
        "Convert Indentation to Spaces",
        C::Edit,
        true,
    ),
    (
        "editor.action.indentationToTabs",
        "Convert Indentation to Tabs",
        C::Edit,
        true,
    ),
    (
        "editor.action.toggleWordWrap",
        "Toggle Word Wrap",
        C::View,
        true,
    ),
    (
        "workbench.action.toggleFullScreen",
        "Toggle Full Screen",
        C::View,
        true,
    ),
    ("glint.toggleSmartMode", "Toggle Smart Mode", C::View, true),
    ("glint.showTools", "Tools...", C::View, true),
    // Search
    (
        "workbench.action.findInFiles",
        "Find in Files",
        C::Search,
        true,
    ),
    (
        "workbench.action.replaceInFiles",
        "Replace in Files",
        C::Search,
        true,
    ),
    // Terminal
    (
        "workbench.action.terminal.toggleTerminal",
        "Toggle Terminal",
        C::Terminal,
        true,
    ),
    (
        "workbench.action.terminal.focus",
        "Focus Terminal",
        C::Terminal,
        true,
    ),
    (
        "workbench.action.terminal.new",
        "New Terminal",
        C::Terminal,
        true,
    ),
    (
        "workbench.action.terminal.newWithProfile",
        "Create New Terminal (With Profile)...",
        C::Terminal,
        true,
    ),
    (
        "workbench.action.terminal.selectDefaultShell",
        "Select Default Profile",
        C::Terminal,
        true,
    ),
    // Preferences
    (
        "workbench.action.openSettings",
        "Open Settings",
        C::Preferences,
        true,
    ),
    (
        "workbench.action.openSettingsJson",
        "Open User Settings (JSON)",
        C::Preferences,
        true,
    ),
    (
        "workbench.action.openWorkspaceSettingsFile",
        "Open Project Settings (JSON)",
        C::Preferences,
        true,
    ),
    (
        "workbench.action.openGlobalKeybindings",
        "Open Keyboard Shortcuts",
        C::Preferences,
        true,
    ),
    (
        "workbench.action.openGlobalKeybindingsFile",
        "Open Keyboard Shortcuts (JSON)",
        C::Preferences,
        true,
    ),
    (
        "workbench.action.selectTheme",
        "Color Theme...",
        C::Preferences,
        true,
    ),
    (
        "glint.theme.selectBaseColor",
        "Theme Base Color...",
        C::Preferences,
        true,
    ),
    (
        "glint.theme.selectStyle",
        "Theme Style...",
        C::Preferences,
        true,
    ),
    (
        "workbench.action.selectIconTheme",
        "File Icon Theme...",
        C::Preferences,
        true,
    ),
    (
        "workbench.extensions.action.showInstalledExtensions",
        "Show Installed Extensions",
        C::Extensions,
        true,
    ),
    // The Extensions view's filters, VS Code's ids.
    (
        "workbench.extensions.action.showEnabledExtensions",
        "Show Enabled Extensions",
        C::Extensions,
        true,
    ),
    (
        "workbench.extensions.action.showDisabledExtensions",
        "Show Disabled Extensions",
        C::Extensions,
        true,
    ),
    (
        "workbench.extensions.action.extensionUpdates",
        "Show Extension Updates",
        C::Extensions,
        true,
    ),
    (
        "workbench.extensions.action.clearExtensionsSearchResults",
        "Clear Extensions Search Results",
        C::Extensions,
        true,
    ),
    (
        "workbench.extensions.action.installExtensions",
        "Install from Open VSX...",
        C::Extensions,
        true,
    ),
    (
        "workbench.extensions.action.installVSIX",
        "Install from VSIX...",
        C::Extensions,
        true,
    ),
    // The tools (Prettier, Biome, Ruff), which come as extensions. Show Tools opens the Glint tab;
    // the three install, update and uninstall the extension of the tool their argument names (a key
    // binding's `args`, a notification's button), and from the palette without one, they open the
    // Glint tab.
    (
        "glint.extensions.showTools",
        "Show Tools",
        C::Extensions,
        true,
    ),
    ("glint.tools.install", "Install Tool", C::Tools, true),
    ("glint.tools.update", "Update Tool", C::Tools, true),
    ("glint.tools.uninstall", "Uninstall Tool", C::Tools, true),
    // Glint's own extensions. Uninstall, Disable and Enable take an extension's id
    // (`{"id": "typescript"}`, Disable also `"scope"`: `"user"` or `"project"`); from the palette
    // without one, they open the Installed tab. The last two are the buttons of a server's
    // notification: hidden from the palette, bindable.
    (
        "workbench.extensions.action.installExtensionFromLocation",
        "Install Extension from Location...",
        C::Extensions,
        true,
    ),
    (
        "workbench.extensions.uninstallExtension",
        "Uninstall Extension",
        C::Extensions,
        true,
    ),
    (
        "glint.extensions.disable",
        "Disable Extension",
        C::Extensions,
        true,
    ),
    (
        "glint.extensions.enable",
        "Enable Extension",
        C::Extensions,
        true,
    ),
    (
        "glint.extensions.retryDownload",
        "Try Again to Download",
        C::Extensions,
        false,
    ),
    (
        "glint.extensions.retryView",
        "Try Again to Show the File",
        C::Extensions,
        false,
    ),
    (
        "glint.extensions.refreshPanel",
        "Refresh Extension Panel",
        C::Extensions,
        true,
    ),
    (
        "glint.extensions.undoPanelReply",
        "Undo Panel Reply",
        C::Extensions,
        true,
    ),
    (
        "glint.extensions.openPanelSource",
        "Open Panel Source",
        C::Extensions,
        true,
    ),
    (
        "glint.extensions.nodeInstallGuide",
        "Node.js Install Guide",
        C::Extensions,
        false,
    ),
    // Glint's extension store. Show Extension Store, Install and Update take an extension's id
    // (`{"id": "typescript"}`); from the palette without one, they open the Glint tab. The last
    // three are the buttons of the store's rows and notifications: hidden from the palette,
    // bindable.
    (
        "glint.extensions.showStore",
        "Show Extension Store",
        C::Extensions,
        true,
    ),
    (
        "workbench.extensions.installExtension",
        "Install Extension",
        C::Extensions,
        true,
    ),
    (
        "glint.extensions.update",
        "Update Extension",
        C::Extensions,
        true,
    ),
    (
        "workbench.extensions.action.checkForUpdates",
        "Check for Extension Updates",
        C::Extensions,
        true,
    ),
    (
        "workbench.extensions.action.updateAllExtensions",
        "Update All Extensions",
        C::Extensions,
        true,
    ),
    (
        "glint.extensions.stopInstall",
        "Stop Installing an Extension",
        C::Extensions,
        false,
    ),
    (
        "glint.extensions.retryStore",
        "Try Again to Reach the Extension Store",
        C::Extensions,
        false,
    ),
    (
        "glint.extensions.ignoreRecommendation",
        "Don't Show an Extension's Offer Again",
        C::Extensions,
        false,
    ),
    // The store's sign-in and reviews. Write a Review, Show Reviews and Delete Your Review take an
    // extension's id, and without one act on the page in front or the extension selected; Report
    // takes `{"review": "<id>"}`.
    (
        "glint.extensions.signIn",
        "Sign In to Extension Store",
        C::Extensions,
        true,
    ),
    (
        "glint.extensions.signOut",
        "Sign Out of Extension Store",
        C::Extensions,
        true,
    ),
    (
        "glint.extensions.writeReview",
        "Write a Review",
        C::Extensions,
        true,
    ),
    (
        "glint.extensions.showReviews",
        "Show Reviews",
        C::Extensions,
        true,
    ),
    (
        "glint.extensions.deleteReview",
        "Delete Your Review",
        C::Extensions,
        true,
    ),
    (
        "glint.extensions.reportReview",
        "Report a Review",
        C::Extensions,
        false,
    ),
    (
        "glint.extensions.retryReview",
        "Try Again to Read or Post Reviews",
        C::Extensions,
        false,
    ),
    (
        "glint.extensions.moreReviews",
        "Show More Reviews",
        C::Extensions,
        false,
    ),
    (
        "glint.theme.openFolder",
        "Open Themes Folder",
        C::Preferences,
        true,
    ),
    (
        "workbench.action.toggleLightDarkThemes",
        "Toggle between Light/Dark Themes",
        C::Preferences,
        true,
    ),
    (
        "glint.selectKeymapPreset",
        "Select Keymap Preset...",
        C::Preferences,
        true,
    ),
    (
        "glint.importSettings",
        "Import Settings from Another Editor...",
        C::Preferences,
        true,
    ),
    // The interface language: VS Code's id.
    (
        "workbench.action.configureLocale",
        "Configure Display Language",
        C::Preferences,
        true,
    ),
    // Editor commands beyond the basics above (find widget, problems, folding).
    ("cancelSelection", "Cancel Selection", C::Selection, false),
    // The completion list's keys (bound inside the list by the editor).
    (
        "selectNextSuggestion",
        "Select Next Suggestion",
        C::Edit,
        false,
    ),
    (
        "selectPrevSuggestion",
        "Select Previous Suggestion",
        C::Edit,
        false,
    ),
    (
        "selectNextPageSuggestion",
        "Select Next Page of Suggestions",
        C::Edit,
        false,
    ),
    (
        "selectPrevPageSuggestion",
        "Select Previous Page of Suggestions",
        C::Edit,
        false,
    ),
    (
        "acceptSelectedSuggestion",
        "Accept Selected Suggestion",
        C::Edit,
        false,
    ),
    ("hideSuggestWidget", "Hide Suggestions", C::Edit, false),
    (
        "selectNextCodeAction",
        "Select Next Code Action",
        C::Edit,
        false,
    ),
    (
        "selectPrevCodeAction",
        "Select Previous Code Action",
        C::Edit,
        false,
    ),
    (
        "acceptSelectedCodeAction",
        "Accept Selected Code Action",
        C::Edit,
        false,
    ),
    ("hideCodeActionWidget", "Hide Code Actions", C::Edit, false),
    (
        "editor.action.marker.next",
        "Go to Next Problem",
        C::Go,
        true,
    ),
    (
        "editor.action.marker.prev",
        "Go to Previous Problem",
        C::Go,
        true,
    ),
    (
        "editor.action.selectAllMatches",
        "Select All Find Matches",
        C::Selection,
        true,
    ),
    ("editor.action.replaceOne", "Replace One", C::Edit, false),
    ("editor.action.replaceAll", "Replace All", C::Edit, false),
    (
        "toggleFindCaseSensitive",
        "Toggle Find Match Case",
        C::Edit,
        false,
    ),
    (
        "toggleFindWholeWord",
        "Toggle Find Whole Word",
        C::Edit,
        false,
    ),
    (
        "toggleFindRegex",
        "Toggle Find Regular Expression",
        C::Edit,
        false,
    ),
    ("editor.foldAll", "Fold All", C::Edit, true),
    ("editor.unfoldAll", "Unfold All", C::Edit, true),
    ("editor.toggleFold", "Toggle Fold", C::Edit, true),
    // Terminal
    (
        "workbench.action.terminal.copySelection",
        "Copy Selection",
        C::Terminal,
        true,
    ),
    (
        "workbench.action.terminal.paste",
        "Paste into Active Terminal",
        C::Terminal,
        true,
    ),
    (
        "workbench.action.terminal.clear",
        "Clear",
        C::Terminal,
        true,
    ),
    (
        "workbench.action.terminal.selectAll",
        "Select All",
        C::Terminal,
        true,
    ),
    (
        "workbench.action.terminal.scrollUp",
        "Scroll Up (Line)",
        C::Terminal,
        false,
    ),
    (
        "workbench.action.terminal.scrollDown",
        "Scroll Down (Line)",
        C::Terminal,
        false,
    ),
    (
        "workbench.action.terminal.scrollUpPage",
        "Scroll Up (Page)",
        C::Terminal,
        false,
    ),
    (
        "workbench.action.terminal.scrollDownPage",
        "Scroll Down (Page)",
        C::Terminal,
        false,
    ),
    (
        "workbench.action.terminal.scrollToTop",
        "Scroll to Top",
        C::Terminal,
        true,
    ),
    (
        "workbench.action.terminal.scrollToBottom",
        "Scroll to Bottom",
        C::Terminal,
        true,
    ),
    // Window and islands (the shell)
    (
        "workbench.action.closeWindow",
        "Close Window",
        C::File,
        true,
    ),
    (
        "workbench.action.minimizeWindow",
        "Minimize Window",
        C::View,
        true,
    ),
    ("glint.maximizeIsland", "Maximize Island", C::View, true),
    ("glint.focusEditor", "Focus Last Editor", C::View, true),
    ("glint.splitDown", "Split Editor Down", C::View, true),
    (
        "glint.showNotifications",
        "Show Notifications",
        C::View,
        true,
    ),
    ("glint.showBranches", "Branches...", C::Git, true),
    ("glint.showWelcome", "Welcome", C::Help, true),
    ("workbench.action.showAboutDialog", "About", C::Help, true),
    (
        "update.checkForUpdate",
        "Check for Updates...",
        C::Help,
        true,
    ),
    ("update.restartToUpdate", "Restart to Update", C::Help, true),
    (
        "update.showCurrentReleaseNotes",
        "Show Release Notes",
        C::Help,
        true,
    ),
    ("glint.showOnboarding", "Get Started", C::Help, true),
    ("glint.perf.record", "Record Performance", C::Help, true),
    (
        "glint.crashReports.openFolder",
        "Open Crash Reports Folder",
        C::Help,
        true,
    ),
    // Markdown preview (VS Code's ids and titles)
    ("markdown.showPreview", "Open Preview", C::Markdown, true),
    (
        "markdown.showPreviewToSide",
        "Open Preview to the Side",
        C::Markdown,
        true,
    ),
    (
        "markdown.showLockedPreviewToSide",
        "Open Locked Preview to the Side",
        C::Markdown,
        true,
    ),
    ("markdown.showSource", "Show Source", C::Markdown, true),
    (
        "markdown.preview.toggleLock",
        "Toggle Preview Locking",
        C::Markdown,
        true,
    ),
    // GitHub Actions
    ("glint.github.showActions", "Show Actions", C::GitHub, true),
    ("glint.github.signIn", "Sign In…", C::GitHub, true),
    ("glint.github.signOut", "Sign Out", C::GitHub, true),
    (
        "glint.github.refreshActions",
        "Refresh Actions",
        C::GitHub,
        true,
    ),
    (
        "glint.github.openInBrowser",
        "Open Actions on GitHub",
        C::GitHub,
        true,
    ),
    // The selected row's page (GitHub Actions' context menu): not in the palette.
    (
        "glint.github.openSelectedOnGitHub",
        "Open Selected on GitHub",
        C::GitHub,
        false,
    ),
    // GitHub Actions: starting, re-running and cancelling runs.
    ("glint.github.runWorkflow", "Run Workflow…", C::GitHub, true),
    // The selected row's actions (GitHub Actions' context menu): not in the palette, as
    // in VS Code's extension, and bindable in keymap.json.
    (
        "glint.github.rerunSelectedRun",
        "Re-run the Selected Run",
        C::GitHub,
        false,
    ),
    (
        "glint.github.rerunSelectedFailedJobs",
        "Re-run the Selected Run's Failed Jobs",
        C::GitHub,
        false,
    ),
    (
        "glint.github.cancelSelectedRun",
        "Cancel the Selected Run",
        C::GitHub,
        false,
    ),
    (
        "glint.github.runSelectedWorkflow",
        "Run the Selected Workflow…",
        C::GitHub,
        false,
    ),
    // The buttons of GitHub Actions' notifications: not in the palette.
    (
        "glint.github.retryLastAction",
        "Retry the Last Action on a Run",
        C::GitHub,
        false,
    ),
    (
        "glint.github.openTokenSettings",
        "Open Token Settings on GitHub",
        C::GitHub,
        false,
    ),
    (
        "glint.github.openStartedRun",
        "Open the Started Run on GitHub",
        C::GitHub,
        false,
    ),
    (
        "glint.hideFocusedPanel",
        "Hide the Focused Panel",
        C::View,
        true,
    ),
    (
        "glint.toggleAllPanels",
        "Hide or Restore All Panels",
        C::View,
        true,
    ),
    (
        "glint.trustWorkspace",
        "Trust This Folder (run its git hooks and filters)",
        C::Preferences,
        true,
    ),
    (
        "glint.moveTabToLeftPanel",
        "Move Tab to Left Panel",
        C::View,
        true,
    ),
    (
        "glint.moveTabToBottomPanel",
        "Move Tab to Bottom Panel",
        C::View,
        true,
    ),
    (
        "glint.moveTabToRightPanel",
        "Move Tab to Right Panel",
        C::View,
        true,
    ),
    (
        "glint.moveTabToEditor",
        "Move Tab to Editor Area",
        C::View,
        true,
    ),
    (
        "glint.revealInFiles",
        "Reveal Active File in Files",
        C::Files,
        true,
    ),
    // Files tool
    ("explorer.newFile", "New File...", C::Files, true),
    ("explorer.newFolder", "New Folder...", C::Files, true),
    ("renameFile", "Rename...", C::Files, true),
    ("moveFileToTrash", "Move to Trash", C::Files, true),
    ("deleteFile", "Delete Permanently", C::Files, true),
    ("revealFileInOS", "Reveal in Finder", C::Files, true),
    ("copyFilePath", "Copy Path", C::Files, true),
    ("copyRelativeFilePath", "Copy Relative Path", C::Files, true),
    // Cut, copy and paste of files; VS Code keeps them out of the palette.
    ("filesExplorer.cut", "Cut", C::Files, false),
    ("filesExplorer.copy", "Copy", C::Files, false),
    ("filesExplorer.paste", "Paste", C::Files, false),
    ("filesExplorer.cancelCut", "Cancel Cut", C::Files, false),
    (
        "workbench.files.action.collapseExplorerFolders",
        "Collapse Folders",
        C::Files,
        true,
    ),
    (
        "workbench.files.action.refreshFilesExplorer",
        "Refresh",
        C::Files,
        true,
    ),
    // Git tool
    ("git.commit", "Commit", C::Git, true),
    (
        "glint.git.generateCommitMessage",
        "Write Commit Message",
        C::Git,
        true,
    ),
    ("git.stage", "Stage Changes", C::Git, true),
    ("git.unstage", "Unstage Changes", C::Git, true),
    ("git.stageAll", "Stage All Changes", C::Git, true),
    ("git.unstageAll", "Unstage All Changes", C::Git, true),
    ("git.clean", "Discard Changes...", C::Git, true),
    ("git.sync", "Sync", C::Git, true),
    ("git.push", "Push", C::Git, true),
    ("git.pull", "Pull", C::Git, true),
    ("git.fetch", "Fetch", C::Git, true),
    ("git.clone", "Clone", C::Git, true),
    ("git.viewFileHistory", "Open File History", C::Git, true),
    (
        "git.blame.toggleEditorDecoration",
        "Toggle Git Blame Editor Decoration",
        C::Git,
        true,
    ),
    (
        "git.blame.toggleStatusBarItem",
        "Toggle Git Blame Status Bar Item",
        C::Git,
        true,
    ),
    ("errorLens.toggle", "Toggle", C::ErrorLens, true),
    (
        "workbench.scm.action.graph.pickHistoryItemRefs",
        "Select Branches to Show in History...",
        C::Git,
        true,
    ),
    (
        "workbench.scm.action.graph.revealCurrentHistoryItem",
        "Go to Current Commit in History",
        C::Git,
        true,
    ),
    ("git.checkout", "Checkout to...", C::Git, true),
    ("git.branch", "Create Branch...", C::Git, true),
    ("git.branchFrom", "Create Branch From...", C::Git, true),
    (
        "git.checkoutDetached",
        "Checkout to (Detached)...",
        C::Git,
        true,
    ),
    ("git.stash", "Stash", C::Git, true),
    ("git.stashPop", "Pop Latest Stash", C::Git, true),
    ("git.refresh", "Refresh", C::Git, true),
    ("git.commitAmendToggle", "Toggle Amend", C::Git, true),
    ("git.commitAll", "Commit All", C::Git, true),
    ("git.undoCommit", "Undo Last Commit", C::Git, true),
    ("git.cleanAll", "Discard All Changes...", C::Git, true),
    ("git.stashApplyLatest", "Apply Latest Stash", C::Git, true),
    (
        "git.stageSelectedRanges",
        "Stage Selected Ranges",
        C::Git,
        true,
    ),
    (
        "git.revertSelectedRanges",
        "Revert Selected Ranges",
        C::Git,
        true,
    ),
    // Search tool
    (
        "toggleSearchCaseSensitive",
        "Toggle Match Case",
        C::Search,
        true,
    ),
    (
        "toggleSearchWholeWord",
        "Toggle Match Whole Word",
        C::Search,
        true,
    ),
    (
        "toggleSearchRegex",
        "Toggle Use Regular Expression",
        C::Search,
        true,
    ),
    ("search.action.replaceAll", "Replace All", C::Search, true),
    ("search.action.cancel", "Cancel Search", C::Search, true),
    (
        "search.action.clearSearchResults",
        "Clear Search Results",
        C::Search,
        true,
    ),
    (
        "search.action.collapseSearchResults",
        "Collapse All",
        C::Search,
        true,
    ),
    (
        "search.action.expandSearchResults",
        "Expand All",
        C::Search,
        true,
    ),
    // Structure tool
    (
        "outline.followCursor",
        "Toggle Follow Cursor",
        C::Structure,
        true,
    ),
    ("outline.collapse", "Collapse All", C::Structure, true),
    ("outline.expand", "Expand All", C::Structure, true),
    ("outline.focusFilter", "Filter Symbols", C::Structure, true),
    // Agent chat. The agents come first: "Agent:" in ⇧⌘P lists them before the chat's commands.
    ("glint.agent.claude", "Claude", C::Agent, true),
    ("glint.agent.codex", "Codex", C::Agent, true),
    ("glint.agent.cursor", "Cursor", C::Agent, true),
    // The Agents picker, adding an agent from the ACP registry, and the two that take an agent's id
    // (a key binding's `args`, the picker).
    ("glint.agent.showAgents", "Show Agents", C::Agent, true),
    ("glint.agent.addAgent", "Add Agent…", C::Agent, true),
    ("glint.agent.use", "Use", C::Agent, false),
    ("glint.agent.removeAgent", "Remove Agent", C::Agent, false),
    ("glint.agent.newChat", "New Chat", C::Agent, true),
    // Any agent's own CLI, or a shell, as a chat.
    (
        "glint.agent.newTerminalChat",
        "New Terminal Chat",
        C::Agent,
        true,
    ),
    // MCP servers. The four in ⇧⌘P, then the ones the window's and the cards' buttons run with a
    // server's name (a key binding's `args`).
    ("glint.mcp.showServers", "Show Servers", C::Mcp, true),
    ("glint.mcp.addServer", "Add Server…", C::Mcp, true),
    ("glint.mcp.importServers", "Import Servers…", C::Mcp, true),
    (
        "glint.mcp.resetProjectChoices",
        "Reset Project Server Choices",
        C::Mcp,
        true,
    ),
    ("glint.mcp.signIn", "Sign In", C::Mcp, false),
    ("glint.mcp.useToken", "Use a Token…", C::Mcp, false),
    ("glint.mcp.signOut", "Sign Out", C::Mcp, false),
    (
        "glint.mcp.allowProjectServer",
        "Allow Project Server",
        C::Mcp,
        false,
    ),
    (
        "glint.mcp.denyProjectServer",
        "Don't Allow Project Server",
        C::Mcp,
        false,
    ),
    (
        "glint.mcp.toggleForChat",
        "Switch Server for Chat",
        C::Mcp,
        false,
    ),
    ("glint.mcp.removeServer", "Remove Server", C::Mcp, false),
    (
        "glint.mcp.editServer",
        "Edit Server in settings.json",
        C::Mcp,
        false,
    ),
    // Connectors, MCP servers from Glint's store, in the Extensions view under `@mcp`; a
    // connector's Install runs the second (bindable, not in the palette).
    ("glint.mcp.showStore", "Browse Connectors", C::Mcp, true),
    (
        "glint.mcp.installConnector",
        "Install Connector",
        C::Mcp,
        false,
    ),
    // Servers from the MCP Registry, in the Extensions view under `@registry`; the review's Install
    // and the group's Try Again run the other two (bindable, not in the palette).
    (
        "glint.mcp.showRegistry",
        "Browse the MCP Registry",
        C::Mcp,
        true,
    ),
    (
        "glint.mcp.installFromRegistry",
        "Install from the MCP Registry",
        C::Mcp,
        false,
    ),
    (
        "glint.mcp.retryRegistry",
        "Try the MCP Registry Again",
        C::Mcp,
        false,
    ),
    ("glint.agent.stop", "Stop", C::Agent, true),
    // The plan's limits, as the meter beside the model menu opens them.
    ("glint.agent.showUsage", "Show Usage Limits", C::Agent, true),
    // Chats, every project's chats, a tool of every window. ⇧⌘A brings it to the front, as ⇧⌘E does
    // Files.
    ("glint.agents.showChats", "Show Chats", C::Agents, true),
    // The former Agents window's id, kept so that keymaps that name it go on working: it shows
    // Chats now. Not listed in the palette, which lists Show Chats.
    (
        "glint.agents.openWindow",
        "Open Agents Window",
        C::Agents,
        false,
    ),
    ("glint.agents.newChat", "New Chat", C::Agents, true),
    // The project's main chat.
    (
        "glint.agents.showMainChat",
        "Show Main Chat",
        C::Agents,
        true,
    ),
    (
        "glint.agents.startMainChatOver",
        "Start Main Chat Over…",
        C::Agents,
        true,
    ),
    (
        "glint.agents.openProjectMemory",
        "Open Project Memory",
        C::Agents,
        true,
    ),
    ("glint.agents.nextChat", "Next Chat", C::Agents, true),
    (
        "glint.agents.previousChat",
        "Previous Chat",
        C::Agents,
        true,
    ),
    ("glint.agents.findChats", "Search Chats", C::Agents, true),
    // Accounts of Claude Code and Codex side by side.
    ("glint.agent.profiles.open", "Profiles", C::Agents, true),
    ("glint.agent.profiles.add", "Add Profile", C::Agents, true),
    // A chat in a worktree of its own. All but the first act on the chat in front, when it works in
    // a worktree.
    (
        "glint.agent.newWorktreeChat",
        "New Chat in a Worktree",
        C::Agent,
        true,
    ),
    (
        "glint.agent.reviewWorktree",
        "Review the Chat's Changes",
        C::Agent,
        true,
    ),
    // A chat on a machine of `glint.machines`, on a branch of its own there.
    (
        "glint.agent.newMachineChat",
        "New Chat on Another Machine",
        C::Agent,
        true,
    ),
    // One request to several agents, each in its own worktree, compared.
    (
        "glint.agent.newRuns",
        "New Chat with Several Agents",
        C::Agent,
        true,
    ),
    ("glint.agent.compareRuns", "Compare Runs", C::Agent, true),
    // The project's setup commands again, in the chat's worktree.
    (
        "glint.agent.runWorktreeSetup",
        "Run Worktree Setup",
        C::Agent,
        true,
    ),
    (
        "glint.agent.mergeWorktree",
        "Merge the Chat's Worktree…",
        C::Agent,
        true,
    ),
    (
        "glint.agent.removeWorktree",
        "Remove the Chat's Worktree…",
        C::Agent,
        true,
    ),
    (
        "glint.agent.openWorktreeInNewWindow",
        "Open the Chat's Worktree in a New Window",
        C::Agent,
        true,
    ),
    (
        "glint.agent.revealWorktree",
        "Reveal the Chat's Worktree in Finder",
        C::Agent,
        true,
    ),
    // A pull request from the chat's worktree.
    (
        "glint.agent.openPullRequest",
        "Open Pull Request…",
        C::Agent,
        true,
    ),
    (
        "glint.agent.pushToPullRequest",
        "Push to Pull Request",
        C::Agent,
        true,
    ),
    (
        "glint.agent.viewPullRequest",
        "View Pull Request on GitHub",
        C::Agent,
        true,
    ),
    // Find in a chat, as the editor finds in a file. Close is the bar's Escape.
    ("glint.agent.find", "Find in Chat", C::Agent, true),
    ("glint.agent.findNext", "Find Next in Chat", C::Agent, true),
    (
        "glint.agent.findPrevious",
        "Find Previous in Chat",
        C::Agent,
        true,
    ),
    (
        "glint.agent.closeFind",
        "Close Find in Chat",
        C::Agent,
        false,
    ),
    // Claude Code's ultracode, in ⇧⌘P while the chat in front can have it.
    (
        "glint.agent.toggleUltracode",
        "Toggle Ultracode",
        C::Agent,
        true,
    ),
    // Its workflows, while one runs there.
    ("glint.agent.stopWorkflow", "Stop Workflow", C::Agent, true),
    // The pull request's checks.
    ("glint.agent.fixChecks", "Fix CI", C::Agent, true),
    (
        "glint.agent.toggleAutoFix",
        "Toggle Auto-Fix CI",
        C::Agent,
        true,
    ),
    (
        "glint.agent.mergePullRequest",
        "Merge Pull Request When Ready…",
        C::Agent,
        true,
    ),
    (
        "glint.agent.cancelAutoMerge",
        "Cancel Auto-Merge",
        C::Agent,
        true,
    ),
    // Going back in a chat: the message under the keyboard, else the last one.
    ("glint.agent.editMessage", "Edit Message", C::Agent, true),
    ("glint.agent.rewind", "Rewind to Message", C::Agent, true),
    ("glint.agent.fork", "Fork Chat from Here", C::Agent, true),
    // Continuing a chat in another agent.
    (
        "glint.agent.continueIn",
        "Continue in Another Agent…",
        C::Agent,
        true,
    ),
    // Chats an agent starts.
    (
        "glint.agent.openParentChat",
        "Go to the Chat That Started This One",
        C::Agent,
        true,
    ),
    // Questions beside a chat.
    (
        "glint.agent.sideQuestion",
        "Ask a Side Question",
        C::Agent,
        true,
    ),
    (
        "glint.agent.closeSideQuestion",
        "Close Side Question",
        C::Agent,
        false,
    ),
    // The chat's goal.
    ("glint.agent.clearGoal", "Clear Goal", C::Agent, true),
    ("glint.agent.foldGoal", "Fold Goal", C::Agent, false),
    ("glint.agent.keepGoal", "Undo Clear Goal", C::Agent, true),
    ("glint.agent.resumeGoal", "Resume Goal", C::Agent, true),
    (
        "glint.agent.toggleGoal",
        "Show or Fold Goal",
        C::Agent,
        true,
    ),
    // Messages sent while a turn runs.
    (
        "glint.agent.sendOther",
        "Send the Other Way (Queue or Steer)",
        C::Agent,
        true,
    ),
    (
        "glint.agent.sendQueuedNow",
        "Send Queued Message Now",
        C::Agent,
        true,
    ),
    (
        "glint.agent.editQueued",
        "Edit Last Queued Message",
        C::Agent,
        true,
    ),
    // Following the agent through its files: no default key.
    (
        "glint.agent.toggleFollow",
        "Follow the Agent",
        C::Agent,
        true,
    ),
    // Linters
    (
        "glint.lint.fixAll",
        "Fix All Auto-Fixable Problems",
        C::Lint,
        true,
    ),
    ("glint.lint.run", "Run Linters", C::Lint, true),
    (
        "glint.lsp.restart",
        "Restart Language Servers",
        C::View,
        true,
    ),
    (
        "glint.agent.focusInput",
        "Focus Message Field",
        C::Agent,
        true,
    ),
    (
        "glint.agent.attachFiles",
        "Add Files or Photos",
        C::Agent,
        true,
    ),
    ("glint.agent.attachFolder", "Add Folder", C::Agent, true),
    ("glint.agent.dictate", "Dictate", C::Agent, true),
    // Problems tool
    (
        "problems.action.collapseAll",
        "Collapse All",
        C::Problems,
        true,
    ),
    ("problems.action.expandAll", "Expand All", C::Problems, true),
    (
        "problems.action.focusFilter",
        "Focus Filter",
        C::Problems,
        true,
    ),
    (
        "problems.action.copyMessage",
        "Copy Message",
        C::Problems,
        true,
    ),
    // Diff tabs
    (
        "workbench.action.compareEditor.nextChange",
        "Next Change",
        C::Diff,
        true,
    ),
    (
        "workbench.action.compareEditor.previousChange",
        "Previous Change",
        C::Diff,
        true,
    ),
    (
        "toggle.diff.renderSideBySide",
        "Toggle Inline / Side by Side",
        C::Diff,
        true,
    ),
    (
        "diffEditor.showAllUnchanged",
        "Show All Unchanged Regions",
        C::Diff,
        true,
    ),
    // Comments on changed lines
    (
        "glint.review.addComment",
        "Comment on Line",
        C::Review,
        true,
    ),
    (
        "glint.review.sendComments",
        "Send Comments",
        C::Review,
        true,
    ),
    (
        "glint.review.discardComments",
        "Discard Comments",
        C::Review,
        true,
    ),
    // Find Issues: the agent's findings at their lines
    ("glint.review.findIssues", "Find Issues", C::Review, true),
    (
        "glint.review.fixAllFindings",
        "Fix All Issues",
        C::Review,
        true,
    ),
    (
        "glint.review.nextFinding",
        "Go to Next Issue",
        C::Review,
        true,
    ),
    (
        "glint.review.previousFinding",
        "Go to Previous Issue",
        C::Review,
        true,
    ),
    // A chat's dev servers: for the chat in front, else the project.
    ("glint.preview.start", "Start Dev Server…", C::Preview, true),
    ("glint.preview.stop", "Stop Dev Server…", C::Preview, true),
    (
        "glint.preview.restart",
        "Restart Dev Server…",
        C::Preview,
        true,
    ),
    (
        "glint.preview.openInBrowser",
        "Open in Browser",
        C::Preview,
        true,
    ),
    (
        "glint.preview.setUp",
        "Set Up with the Agent",
        C::Preview,
        true,
    ),
    // The project's tasks: the Work tool and the task panel. No default keys.
    ("glint.work.focus", "Focus Work", C::Work, true),
    // Other machines task chats run on.
    ("glint.machines.show", "Show Machines", C::Machines, true),
    ("glint.machines.add", "Add Machine", C::Machines, true),
    (
        "glint.machines.connect",
        "Connect by Code",
        C::Machines,
        true,
    ),
    ("glint.host.toggle", "Let Agents Use This PC", C::Host, true),
    ("glint.host.pair", "Pair a Mac", C::Host, true),
    ("glint.machines.check", "Check", C::Machines, true),
    ("glint.work.showTask", "Show Task", C::Work, true),
    (
        "glint.work.makeTaskFromChat",
        "Make Task from Chat",
        C::Work,
        true,
    ),
    ("glint.work.linkChat", "Link Chat to Task…", C::Work, true),
    (
        "glint.work.unlinkChat",
        "Unlink Chat from Task",
        C::Work,
        true,
    ),
    ("glint.work.openTaskFile", "Open task.md", C::Work, true),
    // The board and New Task. New Task has no default key (⇧⌘T is taken).
    ("glint.work.openBoard", "Open Board", C::Work, true),
    ("glint.work.newTask", "New Task…", C::Work, true),
    (
        "glint.work.moveToNextStage",
        "Move to Next Stage",
        C::Work,
        true,
    ),
    (
        "glint.work.moveToPreviousStage",
        "Move to Previous Stage",
        C::Work,
        true,
    ),
    ("glint.work.moveUp", "Move Card Up", C::Work, true),
    ("glint.work.moveDown", "Move Card Down", C::Work, true),
    // The board's whose-turn filter and the List's grouping.
    (
        "glint.work.filterWaiting",
        "Show Only Waiting for You",
        C::Work,
        true,
    ),
    (
        "glint.work.groupBy",
        "Group List by Whose Turn or Stage",
        C::Work,
        true,
    ),
    // The queue, autostart and the two gates. No default keys.
    ("glint.work.approvePlan", "Approve Plan", C::Work, true),
    (
        "glint.work.backToResearch",
        "Back to Research",
        C::Work,
        true,
    ),
    ("glint.work.mergeTask", "Merge Task", C::Work, true),
    (
        "glint.work.sendBack",
        "Send Back to the Agent",
        C::Work,
        true,
    ),
    ("glint.work.startTask", "Start Task", C::Work, true),
    ("glint.work.stopTask", "Stop Task", C::Work, true),
    // A failed step's fixer.
    ("glint.work.fixTask", "Fix Failed Step", C::Work, true),
    ("glint.work.retryStep", "Retry Failed Step", C::Work, true),
    ("glint.work.openFixer", "Open Fixer Chat", C::Work, true),
    // A task that works in rounds until its check passes.
    (
        "glint.work.startLoop",
        "Work Until a Check Passes…",
        C::Work,
        true,
    ),
    ("glint.work.checkNow", "Run Loop Check Now", C::Work, true),
    ("glint.work.turnLoopOff", "Turn Loop Off", C::Work, true),
    // The open task's review.
    (
        "glint.work.keepAllLessons",
        "Keep All Lessons",
        C::Work,
        true,
    ),
    (
        "glint.work.moveFindingToTask",
        "Move Finding to a QA Task",
        C::Work,
        true,
    ),
    // Where a task runs.
    ("glint.work.chooseMachine", "Run Task On…", C::Work, true),
    ("glint.work.moveTask", "Move Task to…", C::Work, true),
    ("glint.work.restoreTasks", "Restore Tasks", C::Work, true),
    (
        "glint.work.convertTasks",
        "Move Tasks to the New Format",
        C::Work,
        true,
    ),
    // The worktrees of tasks that were done before.
    (
        "glint.work.removeDoneWorktrees",
        "Remove Done Worktrees",
        C::Work,
        true,
    ),
    // Tasks in the old default folder.
    (
        "glint.work.moveTasksIntoGlint",
        "Move Tasks to .glint/tasks",
        C::Work,
        true,
    ),
    (
        "glint.work.keepTasksFolder",
        "Keep Tasks in tasks/",
        C::Work,
        true,
    ),
    ("glint.work.setStage", "Set Stage…", C::Work, true),
    // Issues taken from YouTrack, read only.
    (
        "glint.work.connectYouTrack",
        "Connect YouTrack…",
        C::Work,
        true,
    ),
    (
        "glint.work.disconnectYouTrack",
        "Disconnect YouTrack",
        C::Work,
        true,
    ),
    (
        "glint.work.takeFromYouTrack",
        "Take from YouTrack…",
        C::Work,
        true,
    ),
    (
        "glint.work.updateFromYouTrack",
        "Update from YouTrack",
        C::Work,
        true,
    ),
    ("glint.work.importSpecs", "Import Specs", C::Work, true),
    // The project's lessons file.
    ("glint.work.openLessons", "Open Lessons", C::Work, true),
    // Templates that repeat on a schedule.
    ("glint.work.runNow", "Run Scheduled Task Now", C::Work, true),
    ("glint.work.pauseSchedule", "Pause Schedule", C::Work, true),
    (
        "glint.work.resumeSchedule",
        "Resume Schedule",
        C::Work,
        true,
    ),
    ("glint.work.makeRecurring", "Make Recurring…", C::Work, true),
    // First run and the settings editor (only meaningful inside their pages)
    ("glint.onboarding.skip", "Skip Onboarding", C::Help, false),
    ("glint.onboarding.next", "Next Step", C::Help, false),
    (
        "settings.action.search",
        "Search Settings",
        C::Preferences,
        false,
    ),
    (
        "settings.switchScope",
        "Switch User / Workspace Settings",
        C::Preferences,
        false,
    ),
    (
        "settings.action.clearSearchResults",
        "Clear Settings Search",
        C::Preferences,
        false,
    ),
    // List navigation of the tools (VS Code's list widget commands)
    ("list.focusDown", "Focus Down", C::List, false),
    ("list.focusUp", "Focus Up", C::List, false),
    ("list.focusFirst", "Focus First", C::List, false),
    ("list.focusLast", "Focus Last", C::List, false),
    ("list.focusPageDown", "Focus Page Down", C::List, false),
    ("list.focusPageUp", "Focus Page Up", C::List, false),
    ("list.expand", "Expand", C::List, false),
    ("list.collapse", "Collapse", C::List, false),
    ("list.select", "Open", C::List, false),
    ("list.toggleExpand", "Toggle or Preview", C::List, false),
    ("list.clear", "Cancel", C::List, false),
    (
        "list.expandSelectionDown",
        "Expand Selection Down",
        C::List,
        false,
    ),
    (
        "list.expandSelectionUp",
        "Expand Selection Up",
        C::List,
        false,
    ),
    ("list.selectAll", "Select All", C::List, false),
];

/// `when` of tool commands that must not fire while one of the tool's text fields has
/// focus (VS Code's `!inputFocus`).
const FILES_WHEN: &str = "filesExplorerFocus && !inputFocus";
const SCM_WHEN: &str = "scmFocus && !inputFocus";
const LIST_WHEN: &str = "listFocus && !inputFocus";
/// The keys that zoom the window zoom the drawing in an editable view.
const ZOOM_WHEN: &str = "Workspace && !EditableView";
/// An editable view with an action on Ctrl+G has the key for itself.
pub(crate) const GO_TO_LINE_WHEN: &str = "Workspace && !ViewTakesCtrlG";
const FIND_WHEN: &str = "editorFocus && findWidgetVisible";
const FOLD_WHEN: &str = "editorTextFocus && foldingEnabled";
const TERMINAL_WHEN: &str = "terminalFocus";
const MARKDOWN_WHEN: &str = "editorLangId == markdown";
/// The board's columns and list have the keyboard; its filter field is outside.
const BOARD_WHEN: &str = "workBoardFocus";

const EDIT_WHEN: &str = "editorTextFocus && !editorReadonly";

/// VS Code's default keybindings for the built-in commands, written by their macOS keys
/// with the Windows and Linux differences beside them ([`DefaultBinding`]). Later
/// entries win over earlier ones (VS Code semantics).
pub const DEFAULT_KEYBINDINGS: &[DefaultBinding] = &[
    // The board moves cards with Alt and the arrows on every system, as Linear and Jira move issues
    // with a modifier and the arrows. Only in the board.
    bw("alt+right", "glint.work.moveToNextStage", BOARD_WHEN),
    bw("alt+left", "glint.work.moveToPreviousStage", BOARD_WHEN),
    bw("alt+up", "glint.work.moveUp", BOARD_WHEN),
    bw("alt+down", "glint.work.moveDown", BOARD_WHEN),
    // In an extension's panel, outside its text fields: the latest reply is taken back. With none to
    // take back the key does what it does elsewhere.
    bw(
        "cmd+z",
        "glint.extensions.undoPanelReply",
        "extensionPanelFocus && !inputFocus",
    ),
    // File / workbench
    b("cmd+p", "workbench.action.quickOpen"),
    b("shift+cmd+p", "workbench.action.showCommands"),
    b("f1", "workbench.action.showCommands"),
    b("cmd+n", "workbench.action.files.newUntitledFile"),
    b("cmd+o", "workbench.action.files.openFileFolder"),
    b("ctrl+r", "workbench.action.openRecent").same(),
    b("cmd+s", "workbench.action.files.save"),
    b("shift+cmd+s", "workbench.action.files.saveAs"),
    b("alt+cmd+s", "workbench.action.files.saveAll").pc("ctrl+k s"),
    b("cmd+w", "workbench.action.closeActiveEditor"),
    pc_only("ctrl+f4", "workbench.action.closeActiveEditor").no_linux(),
    b("cmd+k cmd+w", "workbench.action.closeAllEditors"),
    b("shift+cmd+t", "workbench.action.reopenClosedEditor"),
    b("shift+cmd+n", "workbench.action.newWindow"),
    b("cmd+q", "workbench.action.quit").no_win().linux("ctrl+q"),
    b("alt+cmd+right", "workbench.action.nextEditor").pc("ctrl+pagedown"),
    b("shift+cmd+]", "workbench.action.nextEditor").mac_only(),
    b("alt+cmd+left", "workbench.action.previousEditor").pc("ctrl+pageup"),
    b("shift+cmd+[", "workbench.action.previousEditor").mac_only(),
    // VS Code's: ⌃1 … ⌃9 the tab at that place in the focused island, ⌃0 its last.
    b("ctrl+1", "workbench.action.openEditorAtIndex1").pc("alt+1"),
    b("ctrl+2", "workbench.action.openEditorAtIndex2").pc("alt+2"),
    b("ctrl+3", "workbench.action.openEditorAtIndex3").pc("alt+3"),
    b("ctrl+4", "workbench.action.openEditorAtIndex4").pc("alt+4"),
    b("ctrl+5", "workbench.action.openEditorAtIndex5").pc("alt+5"),
    b("ctrl+6", "workbench.action.openEditorAtIndex6").pc("alt+6"),
    b("ctrl+7", "workbench.action.openEditorAtIndex7").pc("alt+7"),
    b("ctrl+8", "workbench.action.openEditorAtIndex8").pc("alt+8"),
    b("ctrl+9", "workbench.action.openEditorAtIndex9").pc("alt+9"),
    b("ctrl+0", "workbench.action.lastEditorInGroup").pc("alt+0"),
    b("cmd+\\", "workbench.action.splitEditor"),
    // VS Code's Markdown preview keys, in a Markdown editor only (Ctrl+Shift+V stays
    // the terminal's paste on Windows and Linux).
    bw("shift+cmd+v", "markdown.showPreview", MARKDOWN_WHEN),
    bw("cmd+k v", "markdown.showPreviewToSide", MARKDOWN_WHEN),
    // VS Code's Ctrl+1 on Windows and Linux: back to the editor (also from the terminal).
    pc_only("ctrl+1", "workbench.action.focusActiveEditorGroup"),
    // Islands: stock VS Code keys. ⌘1 / ⌘2 / ⌘3 stay free for VS Code's editor groups.
    b("cmd+b", "workbench.action.toggleSidebarVisibility"),
    // fleet-ux-spec §2.5 / §4: ⇧Esc hides the focused panel, ⇧⌘Esc all of them.
    b("shift+escape", "glint.hideFocusedPanel"),
    b("shift+cmd+escape", "glint.toggleAllPanels").pc("ctrl+shift+f12"),
    b("cmd+j", "workbench.action.togglePanel"),
    b("alt+cmd+b", "workbench.action.toggleAuxiliaryBar"),
    b("shift+cmd+e", "workbench.view.explorer"),
    // Cursor's key for the chat (VS Code's own ⌘L, expandLineSelection, gives way).
    b("cmd+l", "workbench.action.chat.open"),
    bw(
        "ctrl+shift+g",
        "workbench.view.scm",
        "Workspace && !ViewTakesCtrlShiftG",
    )
    .same(),
    b("shift+cmd+x", "workbench.view.extensions"),
    b("shift+cmd+m", "workbench.actions.view.problems"),
    b("ctrl+`", "workbench.action.terminal.toggleTerminal").same(),
    b("ctrl+shift+`", "workbench.action.terminal.new").same(),
    bw("cmd+=", "workbench.action.zoomIn", ZOOM_WHEN),
    bw("shift+cmd+=", "workbench.action.zoomIn", ZOOM_WHEN),
    bw("cmd+-", "workbench.action.zoomOut", ZOOM_WHEN),
    bw("shift+cmd+-", "workbench.action.zoomOut", ZOOM_WHEN).no_linux(),
    bw("cmd+numpad0", "workbench.action.zoomReset", ZOOM_WHEN),
    // Laptops have no numpad: ⌘0 as in JetBrains IDEs and Zed (free in VS Code's
    // macOS keymap too).
    bw("cmd+0", "workbench.action.zoomReset", ZOOM_WHEN),
    b("alt+z", "editor.action.toggleWordWrap"),
    b("ctrl+cmd+f", "workbench.action.toggleFullScreen").pc("f11"),
    b("cmd+,", "workbench.action.openSettings"),
    b("cmd+k cmd+s", "workbench.action.openGlobalKeybindings"),
    b("cmd+k cmd+t", "workbench.action.selectTheme"),
    b("cmd+k m", "workbench.action.editor.changeLanguageMode"),
    b("shift+cmd+f", "workbench.action.findInFiles"),
    b("shift+cmd+h", "workbench.action.replaceInFiles"),
    // Go
    bw("ctrl+g", "workbench.action.gotoLine", GO_TO_LINE_WHEN).same(),
    b("shift+cmd+o", "workbench.action.gotoSymbol"),
    b("cmd+t", "workbench.action.showAllSymbols"),
    bw("f12", "editor.action.revealDefinition", "editorTextFocus"),
    bw(
        "shift+f12",
        "editor.action.goToReferences",
        "editorTextFocus",
    ),
    bw(
        "shift+cmd+\\",
        "editor.action.jumpToBracket",
        "editorTextFocus",
    ),
    bw("f8", "editor.action.marker.nextInFiles", "editorFocus"),
    bw(
        "shift+f8",
        "editor.action.marker.prevInFiles",
        "editorFocus",
    ),
    b("ctrl+-", "workbench.action.navigateBack")
        .win("alt+left")
        .linux("ctrl+alt+-"),
    b("ctrl+shift+-", "workbench.action.navigateForward")
        .win("alt+right")
        .linux("ctrl+shift+-"),
    // Edit
    b("cmd+z", "undo"),
    b("shift+cmd+z", "redo").pc("ctrl+y"),
    pc_only("ctrl+shift+z", "redo"),
    b("cmd+x", "editor.action.clipboardCutAction"),
    b("cmd+c", "editor.action.clipboardCopyAction"),
    b("cmd+v", "editor.action.clipboardPasteAction"),
    b("cmd+a", "editor.action.selectAll"),
    bw("cmd+f", "actions.find", "editorFocus || editorIsOpen"),
    bw(
        "alt+cmd+f",
        "editor.action.startFindReplaceAction",
        "editorFocus || editorIsOpen",
    )
    .pc("ctrl+h"),
    bw("cmd+g", "editor.action.nextMatchFindAction", "editorFocus").pc("f3"),
    bw(
        "shift+cmd+g",
        "editor.action.previousMatchFindAction",
        "editorFocus",
    )
    .pc("shift+f3"),
    bw(
        "escape",
        "closeFindWidget",
        "editorFocus && findWidgetVisible",
    ),
    bw("cmd+/", "editor.action.commentLine", EDIT_WHEN),
    bw("cmd+k cmd+c", "editor.action.addCommentLine", EDIT_WHEN),
    bw("cmd+k cmd+u", "editor.action.removeCommentLine", EDIT_WHEN),
    bw(
        "cmd+k cmd+x",
        "editor.action.trimTrailingWhitespace",
        EDIT_WHEN,
    ),
    bw(
        "cmd+k cmd+d",
        "editor.action.moveSelectionToNextFindMatch",
        "editorFocus",
    ),
    bw(
        "shift+alt+i",
        "editor.action.insertCursorAtEndOfEachLineSelected",
        "editorTextFocus",
    ),
    bw("shift+alt+a", "editor.action.blockComment", EDIT_WHEN).linux("ctrl+shift+a"),
    bw("cmd+]", "editor.action.indentLines", EDIT_WHEN),
    bw("cmd+[", "editor.action.outdentLines", EDIT_WHEN),
    bw(
        "tab",
        "tab",
        "editorTextFocus && !editorReadonly && !suggestWidgetVisible",
    ),
    bw("shift+tab", "outdent", EDIT_WHEN),
    // In a snippet, Tab and Shift+Tab visit its tabstops and Escape leaves it
    // (after the plain Tab bindings, so these win while their clause holds).
    bw(
        "tab",
        "jumpToNextSnippetPlaceholder",
        "editorTextFocus && hasNextTabstop && inSnippetMode",
    ),
    bw(
        "shift+tab",
        "jumpToPrevSnippetPlaceholder",
        "editorTextFocus && hasPrevTabstop && inSnippetMode",
    ),
    bw("alt+up", "editor.action.moveLinesUpAction", EDIT_WHEN),
    bw("alt+down", "editor.action.moveLinesDownAction", EDIT_WHEN),
    bw("shift+alt+up", "editor.action.copyLinesUpAction", EDIT_WHEN).linux("ctrl+shift+alt+up"),
    bw(
        "shift+alt+down",
        "editor.action.copyLinesDownAction",
        EDIT_WHEN,
    )
    .linux("ctrl+shift+alt+down"),
    bw(
        "shift+cmd+k",
        "editor.action.deleteLines",
        "textInputFocus && !editorReadonly",
    ),
    bw("cmd+enter", "editor.action.insertLineAfter", EDIT_WHEN),
    bw(
        "shift+cmd+enter",
        "editor.action.insertLineBefore",
        EDIT_WHEN,
    ),
    bw("ctrl+j", "editor.action.joinLines", EDIT_WHEN).mac_only(),
    bw("shift+alt+f", "editor.action.formatDocument", EDIT_WHEN).linux("ctrl+shift+i"),
    bw("cmd+k cmd+f", "editor.action.formatSelection", EDIT_WHEN),
    bw("f2", "editor.action.rename", EDIT_WHEN),
    bw("shift+cmd+f2", "editor.action.linkedEditing", EDIT_WHEN),
    bw("ctrl+space", "editor.action.triggerSuggest", EDIT_WHEN).same(),
    bw("cmd+.", "editor.action.quickFix", EDIT_WHEN),
    bw("cmd+k cmd+i", "editor.action.showHover", "editorTextFocus"),
    bw(
        "alt+cmd+[",
        "editor.fold",
        "editorTextFocus && foldingEnabled",
    )
    .pc("ctrl+shift+["),
    bw(
        "alt+cmd+]",
        "editor.unfold",
        "editorTextFocus && foldingEnabled",
    )
    .pc("ctrl+shift+]"),
    // Selection
    bw(
        "alt+cmd+up",
        "editor.action.insertCursorAbove",
        "editorTextFocus",
    )
    .linux("shift+alt+up"),
    bw(
        "alt+cmd+down",
        "editor.action.insertCursorBelow",
        "editorTextFocus",
    )
    .linux("shift+alt+down"),
    bw(
        "cmd+d",
        "editor.action.addSelectionToNextFindMatch",
        "editorFocus",
    ),
    bw(
        "shift+cmd+l",
        "editor.action.selectHighlights",
        "editorFocus",
    ),
    bw("cmd+f2", "editor.action.changeAll", EDIT_WHEN),
    bw(
        "ctrl+shift+cmd+right",
        "editor.action.smartSelect.expand",
        "editorTextFocus",
    )
    .pc("shift+alt+right"),
    bw(
        "ctrl+shift+cmd+left",
        "editor.action.smartSelect.shrink",
        "editorTextFocus",
    )
    .pc("shift+alt+left"),
    bw("cmd+u", "cursorUndo", "textInputFocus"),
    bw(
        "escape",
        "removeSecondaryCursors",
        "editorHasMultipleSelections && textInputFocus",
    ),
    // Cursor movement and deletion
    bw("up", "cursorUp", "textInputFocus"),
    bw("down", "cursorDown", "textInputFocus"),
    bw("left", "cursorLeft", "textInputFocus"),
    bw("right", "cursorRight", "textInputFocus"),
    bw("shift+up", "cursorUpSelect", "textInputFocus"),
    bw("shift+down", "cursorDownSelect", "textInputFocus"),
    bw("shift+left", "cursorLeftSelect", "textInputFocus"),
    bw("shift+right", "cursorRightSelect", "textInputFocus"),
    bw("alt+left", "cursorWordLeft", "textInputFocus").pc("ctrl+left"),
    bw("alt+right", "cursorWordEndRight", "textInputFocus").pc("ctrl+right"),
    bw("shift+alt+left", "cursorWordLeftSelect", "textInputFocus").pc("ctrl+shift+left"),
    bw(
        "shift+alt+right",
        "cursorWordEndRightSelect",
        "textInputFocus",
    )
    .pc("ctrl+shift+right"),
    bw("cmd+left", "cursorHome", "textInputFocus").mac_only(),
    bw("home", "cursorHome", "textInputFocus"),
    bw("cmd+right", "cursorEnd", "textInputFocus").mac_only(),
    bw("end", "cursorEnd", "textInputFocus"),
    bw("shift+cmd+left", "cursorHomeSelect", "textInputFocus").mac_only(),
    bw("shift+home", "cursorHomeSelect", "textInputFocus"),
    bw("shift+cmd+right", "cursorEndSelect", "textInputFocus").mac_only(),
    bw("shift+end", "cursorEndSelect", "textInputFocus"),
    bw("cmd+up", "cursorTop", "textInputFocus").pc("ctrl+home"),
    bw("cmd+down", "cursorBottom", "textInputFocus").pc("ctrl+end"),
    bw("shift+cmd+up", "cursorTopSelect", "textInputFocus").pc("ctrl+shift+home"),
    bw("shift+cmd+down", "cursorBottomSelect", "textInputFocus").pc("ctrl+shift+end"),
    bw("pageup", "cursorPageUp", "textInputFocus"),
    bw("pagedown", "cursorPageDown", "textInputFocus"),
    bw("shift+pageup", "cursorPageUpSelect", "textInputFocus"),
    bw("shift+pagedown", "cursorPageDownSelect", "textInputFocus"),
    bw("backspace", "deleteLeft", "textInputFocus"),
    bw("delete", "deleteRight", "textInputFocus"),
    bw(
        "alt+backspace",
        "deleteWordLeft",
        "textInputFocus && !editorReadonly",
    )
    .pc("ctrl+backspace"),
    bw(
        "alt+delete",
        "deleteWordRight",
        "textInputFocus && !editorReadonly",
    )
    .pc("ctrl+delete"),
    bw(
        "cmd+backspace",
        "deleteAllLeft",
        "textInputFocus && !editorReadonly",
    )
    .mac_only(),
    bw(
        "ctrl+k",
        "deleteAllRight",
        "textInputFocus && !editorReadonly",
    )
    .mac_only(),
    // The Cocoa / Emacs text keys VS Code's macOS keymap binds in text inputs.
    bw("ctrl+a", "cursorLineStart", "textInputFocus").mac_only(),
    bw("ctrl+e", "cursorLineEnd", "textInputFocus").mac_only(),
    bw("ctrl+f", "cursorRight", "textInputFocus").mac_only(),
    bw("ctrl+b", "cursorLeft", "textInputFocus").mac_only(),
    bw("ctrl+n", "cursorDown", "textInputFocus").mac_only(),
    bw("ctrl+p", "cursorUp", "textInputFocus").mac_only(),
    bw("ctrl+d", "deleteRight", "textInputFocus").mac_only(),
    bw("ctrl+h", "deleteLeft", "textInputFocus").mac_only(),
    bw(
        "ctrl+t",
        "editor.action.transposeLetters",
        "textInputFocus && !editorReadonly",
    )
    .mac_only(),
    bw("ctrl+alt+left", "cursorWordPartLeft", "textInputFocus").mac_only(),
    bw("ctrl+alt+right", "cursorWordPartRight", "textInputFocus").mac_only(),
    bw(
        "ctrl+shift+alt+left",
        "cursorWordPartLeftSelect",
        "textInputFocus",
    )
    .mac_only(),
    bw(
        "ctrl+shift+alt+right",
        "cursorWordPartRightSelect",
        "textInputFocus",
    )
    .mac_only(),
    bw("shift+alt+cmd+up", "cursorColumnSelectUp", "textInputFocus").no_linux(),
    bw(
        "shift+alt+cmd+down",
        "cursorColumnSelectDown",
        "textInputFocus",
    )
    .no_linux(),
    bw(
        "shift+alt+cmd+left",
        "cursorColumnSelectLeft",
        "textInputFocus",
    )
    .no_linux(),
    bw(
        "shift+alt+cmd+right",
        "cursorColumnSelectRight",
        "textInputFocus",
    )
    .no_linux(),
    // Find widget, problems, folding
    bw(
        "escape",
        "cancelSelection",
        "editorHasSelection && textInputFocus",
    ),
    // After cancelSelection: Escape on a selected placeholder leaves the
    // snippet first, as in VS Code.
    bw("escape", "leaveSnippet", "editorTextFocus && inSnippetMode"),
    // Also after cancelSelection: Escape ends linked editing of a tag pair.
    bw(
        "escape",
        "cancelLinkedEditingInput",
        "editorTextFocus && LinkedEditingInputVisible",
    ),
    bw("alt+f8", "editor.action.marker.next", "editorFocus"),
    bw("shift+alt+f8", "editor.action.marker.prev", "editorFocus"),
    bw("alt+enter", "editor.action.selectAllMatches", FIND_WHEN),
    bw("shift+cmd+1", "editor.action.replaceOne", FIND_WHEN),
    bw("alt+cmd+enter", "editor.action.replaceAll", FIND_WHEN),
    bw("alt+cmd+c", "toggleFindCaseSensitive", "editorFocus").pc("alt+c"),
    bw("alt+cmd+w", "toggleFindWholeWord", "editorFocus").pc("alt+w"),
    bw("alt+cmd+r", "toggleFindRegex", "editorFocus").pc("alt+r"),
    bw("cmd+k cmd+0", "editor.foldAll", FOLD_WHEN),
    bw("cmd+k cmd+j", "editor.unfoldAll", FOLD_WHEN),
    bw("cmd+k cmd+l", "editor.toggleFold", FOLD_WHEN),
    // Terminal
    bw(
        "cmd+c",
        "workbench.action.terminal.copySelection",
        TERMINAL_WHEN,
    )
    .pc("ctrl+shift+c"),
    bw("cmd+v", "workbench.action.terminal.paste", TERMINAL_WHEN).pc("ctrl+shift+v"),
    bw("cmd+k", "workbench.action.terminal.clear", TERMINAL_WHEN).mac_only(),
    bw(
        "cmd+a",
        "workbench.action.terminal.selectAll",
        TERMINAL_WHEN,
    )
    .mac_only(),
    bw(
        "alt+cmd+pageup",
        "workbench.action.terminal.scrollUp",
        TERMINAL_WHEN,
    )
    .linux("ctrl+shift+up"),
    bw(
        "alt+cmd+pagedown",
        "workbench.action.terminal.scrollDown",
        TERMINAL_WHEN,
    )
    .linux("ctrl+shift+down"),
    bw(
        "shift+pageup",
        "workbench.action.terminal.scrollUpPage",
        TERMINAL_WHEN,
    ),
    bw(
        "shift+pagedown",
        "workbench.action.terminal.scrollDownPage",
        TERMINAL_WHEN,
    ),
    bw(
        "cmd+home",
        "workbench.action.terminal.scrollToTop",
        TERMINAL_WHEN,
    )
    .linux("shift+home"),
    bw(
        "cmd+end",
        "workbench.action.terminal.scrollToBottom",
        TERMINAL_WHEN,
    )
    .linux("shift+end"),
    // Windows: Ctrl+C copies while text is selected (Ctrl+C alone interrupts), Ctrl+V
    // pastes; Ctrl+Shift+C / V work on Linux and Windows.
    pc_only_when(
        "ctrl+c",
        "workbench.action.terminal.copySelection",
        "terminalFocus && terminalTextSelected",
    )
    .no_linux(),
    pc_only_when("ctrl+v", "workbench.action.terminal.paste", TERMINAL_WHEN).no_linux(),
    // Window and islands
    b("shift+cmd+w", "workbench.action.closeWindow"),
    pc_only("alt+f4", "workbench.action.closeWindow").no_linux(),
    b("cmd+m", "workbench.action.minimizeWindow").mac_only(),
    b("shift+cmd+'", "glint.maximizeIsland"),
    // Files tool
    bw("f2", "renameFile", FILES_WHEN),
    bw("cmd+backspace", "moveFileToTrash", FILES_WHEN).pc("delete"),
    bw("alt+cmd+backspace", "deleteFile", FILES_WHEN).pc("shift+delete"),
    bw("alt+cmd+r", "revealFileInOS", FILES_WHEN).win("shift+alt+r"),
    bw("alt+cmd+c", "copyFilePath", FILES_WHEN).win("shift+alt+c"),
    bw("alt+shift+cmd+c", "copyRelativeFilePath", FILES_WHEN).win("ctrl+k ctrl+shift+c"),
    bw("cmd+x", "filesExplorer.cut", FILES_WHEN),
    bw("cmd+c", "filesExplorer.copy", FILES_WHEN),
    bw("cmd+v", "filesExplorer.paste", FILES_WHEN),
    // Git tool and diffs
    bw("cmd+enter", "git.commit", "scmFocus"),
    // The agent writes the message from the diff.
    bw("alt+cmd+g", "glint.git.generateCommitMessage", "scmFocus"),
    bw("cmd+backspace", "git.clean", SCM_WHEN).pc("delete"),
    bw("cmd+r", "git.refresh", SCM_WHEN),
    bw(
        "cmd+k alt+cmd+s",
        "git.stageSelectedRanges",
        "textCompareEditorFocus",
    ),
    bw(
        "cmd+k cmd+r",
        "git.revertSelectedRanges",
        "textCompareEditorFocus",
    ),
    bw(
        "alt+f5",
        "workbench.action.compareEditor.nextChange",
        "textCompareEditorFocus",
    ),
    bw(
        "f7",
        "workbench.action.compareEditor.nextChange",
        "textCompareEditorFocus",
    ),
    bw(
        "shift+alt+f5",
        "workbench.action.compareEditor.previousChange",
        "textCompareEditorFocus",
    ),
    bw(
        "shift+f7",
        "workbench.action.compareEditor.previousChange",
        "textCompareEditorFocus",
    ),
    // Comments on changed lines go to the agent's chat.
    bw(
        "cmd+enter",
        "glint.review.sendComments",
        "textCompareEditorFocus",
    ),
    // A diff's findings, round, as VS Code's ⌥F8 goes to the next problem.
    bw(
        "alt+f8",
        "glint.review.nextFinding",
        "textCompareEditorFocus",
    ),
    bw(
        "shift+alt+f8",
        "glint.review.previousFinding",
        "textCompareEditorFocus",
    ),
    // Search tool
    bw(
        "alt+cmd+c",
        "toggleSearchCaseSensitive",
        "searchViewletFocus",
    )
    .pc("alt+c"),
    bw("alt+cmd+w", "toggleSearchWholeWord", "searchViewletFocus").pc("alt+w"),
    bw("alt+cmd+r", "toggleSearchRegex", "searchViewletFocus").pc("alt+r"),
    bw(
        "alt+cmd+enter",
        "search.action.replaceAll",
        "searchViewletFocus",
    ),
    bw("cmd+.", "search.action.cancel", "searchViewletFocus"),
    // Structure and Problems tools
    bw("cmd+f", "outline.focusFilter", "outlineFocused"),
    bw("cmd+f", "problems.action.focusFilter", "problemsViewFocus"),
    bw(
        "cmd+c",
        "problems.action.copyMessage",
        "problemsViewFocus && !inputFocus",
    ),
    // First run and the settings editor ⇧⌘A shows Chats in every window. Not on Linux, where
    // Ctrl+Shift+A is the editor's block comment. In Chats, its own keys as the Agents window had
    // them: ⌘N a new chat, ⌘] and ⌘[ the next and the previous chat, ⌘F its search.
    b("shift+cmd+a", "glint.agents.showChats").no_linux(),
    bw("cmd+n", "glint.agents.newChat", CHATS_KEYS),
    bw("cmd+]", "glint.agents.nextChat", CHATS_KEYS),
    bw("cmd+[", "glint.agents.previousChat", CHATS_KEYS),
    bw("cmd+f", "glint.agents.findChats", CHATS_KEYS),
    // Agent chat
    bw("cmd+n", "glint.agent.newChat", "agentChatFocus"),
    bw("escape", "glint.agent.stop", "agentChatFocus"),
    bw("cmd+u", "glint.agent.attachFiles", "agentChatFocus"),
    // While a turn runs: ⌘Enter sends the other way than Enter (the field's own ⌘Enter passes the
    // key on); ⌃Enter sends the oldest queued message now, Ctrl+Shift+Enter on Windows and Linux,
    // where Ctrl+Enter is the other way; ⌥↑ in an empty field takes the last queued message back
    // into it.
    bw("cmd+enter", "glint.agent.sendOther", "agentChatFocus"),
    bw("ctrl+enter", "glint.agent.sendQueuedNow", "agentChatFocus").pc("ctrl+shift+enter"),
    bw("alt+up", "glint.agent.editQueued", "agentChatFocus"),
    // Find in a chat: the editor's keys. With the keyboard in a chat of the Agents window, ⌘F finds
    // in the chat, which is deeper than the window's own ⌘F.
    bw("cmd+f", "glint.agent.find", "agentChatFocus"),
    bw("cmd+g", "glint.agent.findNext", "agentChatFocus").pc("f3"),
    bw("shift+cmd+g", "glint.agent.findPrevious", "agentChatFocus").pc("shift+f3"),
    bw("escape", "glint.agent.closeFind", "agentFindFocus"),
    // Esc folds the goal opened in full, then stops the turn.
    bw(
        "escape",
        "glint.agent.foldGoal",
        "agentChatFocus && goalTextVisible",
    ),
    // A question beside the chat, with Claude's desktop app's key. Esc closes the panel first, then
    // stops the turn: this line is after Stop's.
    bw("cmd+;", "glint.agent.sideQuestion", "agentChatFocus"),
    bw(
        "escape",
        "glint.agent.closeSideQuestion",
        "agentChatFocus && sideQuestionVisible",
    ),
    bw("escape", "glint.onboarding.skip", "onboardingFocus"),
    bw("cmd+enter", "glint.onboarding.next", "onboardingFocus"),
    bw("cmd+f", "settings.action.search", "inSettingsEditor"),
    bw(
        "escape",
        "settings.action.clearSearchResults",
        "inSettingsEditor",
    ),
    // List navigation of the tools
    bw("down", "list.focusDown", LIST_WHEN),
    bw("ctrl+n", "list.focusDown", LIST_WHEN).mac_only(),
    bw("up", "list.focusUp", LIST_WHEN),
    bw("ctrl+p", "list.focusUp", LIST_WHEN).mac_only(),
    bw("home", "list.focusFirst", LIST_WHEN),
    bw("end", "list.focusLast", LIST_WHEN),
    bw("pagedown", "list.focusPageDown", LIST_WHEN),
    bw("pageup", "list.focusPageUp", LIST_WHEN),
    bw("right", "list.expand", LIST_WHEN),
    bw("left", "list.collapse", LIST_WHEN),
    bw("enter", "list.select", LIST_WHEN),
    bw("space", "list.toggleExpand", LIST_WHEN),
    bw("escape", "list.clear", LIST_WHEN),
    bw("shift+down", "list.expandSelectionDown", LIST_WHEN),
    bw("shift+up", "list.expandSelectionUp", LIST_WHEN),
    bw("cmd+a", "list.selectAll", LIST_WHEN),
];

/// The commands Glint has, by id: [`CommandRegistry::global`].
#[derive(Clone, Debug)]
pub struct CommandRegistry {
    commands: Vec<CommandInfo>,
    index: HashMap<&'static str, usize>,
}

impl CommandRegistry {
    /// Every command of Glint's own.
    pub fn global() -> &'static CommandRegistry {
        static REGISTRY: OnceLock<CommandRegistry> = OnceLock::new();
        REGISTRY.get_or_init(|| {
            let commands = BUILTIN_COMMANDS
                .iter()
                .map(|&(id, title, category, palette)| CommandInfo {
                    id: Cow::Borrowed(id),
                    title: Cow::Borrowed(title),
                    category,
                    palette,
                });
            let index = BUILTIN_COMMANDS.iter().enumerate();
            CommandRegistry {
                commands: commands.collect(),
                index: index.map(|(at, command)| (command.0, at)).collect(),
            }
        })
    }

    /// Looks up a command.
    pub fn get(&self, id: &str) -> Option<&CommandInfo> {
        self.index.get(id).map(|&i| &self.commands[i])
    }

    /// `true` when `id` is registered.
    pub fn contains(&self, id: &str) -> bool {
        self.index.contains_key(id)
    }

    /// All commands in registration order.
    pub fn iter(&self) -> impl Iterator<Item = &CommandInfo> {
        self.commands.iter()
    }

    /// Commands shown in the ⌘K Actions palette.
    pub fn palette_commands(&self) -> impl Iterator<Item = &CommandInfo> {
        self.commands.iter().filter(|c| c.palette)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// The keys that differ between the systems, that a spec names or that every editor has: the
    /// command, its key on macOS, on Windows and on Linux. VS Code's own, where it has the command.
    const KEYS: &str = r"
workbench.action.quickOpen                 cmd+p                 ctrl+p             ctrl+p
workbench.action.showCommands              shift+cmd+p           ctrl+shift+p       ctrl+shift+p
workbench.action.showCommands              f1                    f1                 f1
workbench.action.openRecent                ctrl+r                ctrl+r             ctrl+r
workbench.action.files.save                cmd+s                 ctrl+s             ctrl+s
workbench.action.files.saveAll             alt+cmd+s             ctrl+k s           ctrl+k s
workbench.action.closeActiveEditor         cmd+w                 ctrl+w             ctrl+w
workbench.action.closeActiveEditor         -                     ctrl+f4            -
workbench.action.quit                      cmd+q                 -                  ctrl+q
workbench.action.nextEditor                alt+cmd+right         ctrl+pagedown      ctrl+pagedown
workbench.action.nextEditor                shift+cmd+]           -                  -
workbench.action.previousEditor            alt+cmd+left          ctrl+pageup        ctrl+pageup
workbench.action.previousEditor            shift+cmd+[           -                  -
workbench.action.openEditorAtIndex1        ctrl+1                alt+1              alt+1
workbench.action.lastEditorInGroup         ctrl+0                alt+0              alt+0
workbench.action.splitEditor               cmd+\                 ctrl+\             ctrl+\
workbench.action.focusActiveEditorGroup    -                     ctrl+1             ctrl+1
workbench.action.toggleSidebarVisibility   cmd+b                 ctrl+b             ctrl+b
workbench.action.togglePanel               cmd+j                 ctrl+j             ctrl+j
workbench.action.toggleAuxiliaryBar        alt+cmd+b             ctrl+alt+b         ctrl+alt+b
workbench.view.explorer                    shift+cmd+e           ctrl+shift+e       ctrl+shift+e
workbench.view.extensions                  shift+cmd+x           ctrl+shift+x       ctrl+shift+x
workbench.action.terminal.toggleTerminal   ctrl+`                ctrl+`             ctrl+`
workbench.action.terminal.new              ctrl+shift+`          ctrl+shift+`       ctrl+shift+`
workbench.action.toggleFullScreen          ctrl+cmd+f            f11                f11
workbench.action.openSettings              cmd+,                 ctrl+,             ctrl+,
workbench.action.openGlobalKeybindings     cmd+k cmd+s           ctrl+k ctrl+s      ctrl+k ctrl+s
workbench.action.findInFiles               shift+cmd+f           ctrl+shift+f       ctrl+shift+f
workbench.action.gotoSymbol                shift+cmd+o           ctrl+shift+o       ctrl+shift+o
workbench.action.navigateBack              ctrl+-                alt+left           ctrl+alt+-
workbench.action.navigateForward           ctrl+shift+-          alt+right          ctrl+shift+-
undo                                       cmd+z                 ctrl+z             ctrl+z
redo                                       shift+cmd+z           ctrl+y             ctrl+y
redo                                       -                     ctrl+shift+z       ctrl+shift+z
editor.action.clipboardCutAction           cmd+x                 ctrl+x             ctrl+x
editor.action.clipboardCopyAction          cmd+c                 ctrl+c             ctrl+c
editor.action.clipboardPasteAction         cmd+v                 ctrl+v             ctrl+v
editor.action.selectAll                    cmd+a                 ctrl+a             ctrl+a
workbench.action.closeWindow               shift+cmd+w           ctrl+shift+w       ctrl+shift+w
workbench.action.closeWindow               -                     alt+f4             -
workbench.action.minimizeWindow            cmd+m                 -                  -
glint.agents.showChats                     shift+cmd+a           ctrl+shift+a       -
when Workspace && !EditableView
workbench.action.zoomIn                    cmd+=                 ctrl+=             ctrl+=
workbench.action.zoomIn                    shift+cmd+=           ctrl+shift+=       ctrl+shift+=
workbench.action.zoomOut                   cmd+-                 ctrl+-             ctrl+-
workbench.action.zoomOut                   shift+cmd+-           ctrl+shift+-       -
when Workspace && !ViewTakesCtrlG
workbench.action.gotoLine                  ctrl+g                ctrl+g             ctrl+g
when workBoardFocus
glint.work.moveToNextStage                 alt+right             alt+right          alt+right
glint.work.moveToPreviousStage             alt+left              alt+left           alt+left
glint.work.moveUp                          alt+up                alt+up             alt+up
glint.work.moveDown                        alt+down              alt+down           alt+down
when extensionPanelFocus && !inputFocus
glint.extensions.undoPanelReply            cmd+z                 ctrl+z             ctrl+z
when editorLangId == markdown
markdown.showPreview                       shift+cmd+v           ctrl+shift+v       ctrl+shift+v
markdown.showPreviewToSide                 cmd+k v               ctrl+k v           ctrl+k v
when editorTextFocus
editor.action.revealDefinition             f12                   f12                f12
editor.action.insertCursorAbove            alt+cmd+up            ctrl+alt+up        shift+alt+up
editor.action.insertCursorBelow            alt+cmd+down          ctrl+alt+down      shift+alt+down
editor.action.smartSelect.expand           ctrl+shift+cmd+right  shift+alt+right    shift+alt+right
editor.action.smartSelect.shrink           ctrl+shift+cmd+left   shift+alt+left     shift+alt+left
when editorFocus || editorIsOpen
actions.find                               cmd+f                 ctrl+f             ctrl+f
editor.action.startFindReplaceAction       alt+cmd+f             ctrl+h             ctrl+h
when editorFocus
editor.action.nextMatchFindAction          cmd+g                 f3                 f3
editor.action.previousMatchFindAction      shift+cmd+g           shift+f3           shift+f3
editor.action.addSelectionToNextFindMatch  cmd+d                 ctrl+d             ctrl+d
editor.action.selectHighlights             shift+cmd+l           ctrl+shift+l       ctrl+shift+l
toggleFindCaseSensitive                    alt+cmd+c             alt+c              alt+c
when editorTextFocus && !editorReadonly
editor.action.commentLine                  cmd+/                 ctrl+/             ctrl+/
editor.action.blockComment                 shift+alt+a           shift+alt+a        ctrl+shift+a
editor.action.indentLines                  cmd+]                 ctrl+]             ctrl+]
editor.action.outdentLines                 cmd+[                 ctrl+[             ctrl+[
editor.action.moveLinesUpAction            alt+up                alt+up             alt+up
editor.action.moveLinesDownAction          alt+down              alt+down           alt+down
editor.action.copyLinesUpAction            shift+alt+up          shift+alt+up       ctrl+shift+alt+up
editor.action.copyLinesDownAction          shift+alt+down        shift+alt+down     ctrl+shift+alt+down
editor.action.joinLines                    ctrl+j                -                  -
editor.action.formatDocument               shift+alt+f           shift+alt+f        ctrl+shift+i
editor.action.formatSelection              cmd+k cmd+f           ctrl+k ctrl+f      ctrl+k ctrl+f
editor.action.linkedEditing                shift+cmd+f2          ctrl+shift+f2      ctrl+shift+f2
when textInputFocus && !editorReadonly
editor.action.deleteLines                  shift+cmd+k           ctrl+shift+k       ctrl+shift+k
deleteWordLeft                             alt+backspace         ctrl+backspace     ctrl+backspace
deleteAllRight                             ctrl+k                -                  -
editor.action.transposeLetters             ctrl+t                -                  -
when editorTextFocus && foldingEnabled
editor.fold                                alt+cmd+[             ctrl+shift+[       ctrl+shift+[
when textInputFocus
cursorWordLeft                             alt+left              ctrl+left          ctrl+left
cursorWordEndRightSelect                   shift+alt+right       ctrl+shift+right   ctrl+shift+right
cursorHome                                 cmd+left              -                  -
cursorHome                                 home                  home               home
cursorTop                                  cmd+up                ctrl+home          ctrl+home
cursorBottomSelect                         shift+cmd+down        ctrl+shift+end     ctrl+shift+end
cursorLineStart                            ctrl+a                -                  -
cursorWordPartLeft                         ctrl+alt+left         -                  -
cursorColumnSelectUp                       shift+alt+cmd+up      ctrl+shift+alt+up  -
when editorHasSelection && textInputFocus
cancelSelection                            escape                escape             escape
when editorTextFocus && LinkedEditingInputVisible
cancelLinkedEditingInput                   escape                escape             escape
when terminalFocus
workbench.action.terminal.copySelection    cmd+c                 ctrl+shift+c       ctrl+shift+c
workbench.action.terminal.paste            cmd+v                 ctrl+shift+v       ctrl+shift+v
workbench.action.terminal.clear            cmd+k                 -                  -
workbench.action.terminal.scrollToTop      cmd+home              ctrl+home          shift+home
workbench.action.terminal.paste            -                     ctrl+v             -
when terminalFocus && terminalTextSelected
workbench.action.terminal.copySelection    -                     ctrl+c             -
when filesExplorerFocus && !inputFocus
moveFileToTrash                            cmd+backspace         delete             delete
deleteFile                                 alt+cmd+backspace     shift+delete       shift+delete
revealFileInOS                             alt+cmd+r             shift+alt+r        ctrl+alt+r
copyFilePath                               alt+cmd+c             shift+alt+c        ctrl+alt+c
when scmFocus
git.commit                                 cmd+enter             ctrl+enter         ctrl+enter
when textCompareEditorFocus
glint.review.sendComments                  cmd+enter             ctrl+enter         ctrl+enter
glint.review.nextFinding                   alt+f8                alt+f8             alt+f8
glint.review.previousFinding               shift+alt+f8          shift+alt+f8       shift+alt+f8
when chatsFocus
glint.agents.newChat                       cmd+n                 ctrl+n             ctrl+n
glint.agents.nextChat                      cmd+]                 ctrl+]             ctrl+]
glint.agents.previousChat                  cmd+[                 ctrl+[             ctrl+[
glint.agents.findChats                     cmd+f                 ctrl+f             ctrl+f
when agentChatFocus
glint.agent.find                           cmd+f                 ctrl+f             ctrl+f
glint.agent.findNext                       cmd+g                 f3                 f3
glint.agent.findPrevious                   shift+cmd+g           shift+f3           shift+f3
glint.agent.sideQuestion                   cmd+;                 ctrl+;             ctrl+;
when agentFindFocus
glint.agent.closeFind                      escape                escape             escape
when listFocus && !inputFocus
list.focusDown                             down                  down               down
list.focusDown                             ctrl+n                -                  -
";

    #[test]
    fn default_keys_on_each_system() {
        let mut when = None;
        let mut rows = Vec::new();
        for line in KEYS.trim().lines() {
            match line.strip_prefix("when ") {
                Some(condition) => when = Some(condition),
                None => {
                    let cells = line
                        .split("  ")
                        .map(str::trim)
                        .filter(|cell| !cell.is_empty());
                    rows.push((when, cells.map(str::to_owned).collect::<Vec<_>>()));
                }
            }
        }
        for (_, row) in &rows {
            let bindings = DEFAULT_KEYBINDINGS.iter().filter(|b| b.command == row[0]);
            let bound = bindings.map(|b| {
                let keys = Platform::ALL.map(|on| b.key_on(on).map_or("-".into(), Cow::into_owned));
                (b.when, [vec![row[0].clone()], keys.to_vec()].concat())
            });
            let expected: Vec<_> = rows
                .iter()
                .filter(|(_, other)| other[0] == row[0])
                .collect();
            assert_eq!(
                bound.collect::<Vec<_>>().iter().collect::<Vec<_>>(),
                expected
            );
            // What a button's tooltip says: the first key there is.
            for (column, on) in (1..).zip(Platform::ALL) {
                let mut keys = expected.iter().map(|(_, cells)| cells[column].as_str());
                let first = keys.find(|key| *key != "-");
                assert_eq!(
                    default_key(&row[0], on).as_deref(),
                    first,
                    "{row:?} on {on}"
                );
            }
        }
        for command in [
            "editor.action.openLink",
            "editor.action.formatDocument.multiple",
            "glint.work.newTask",
            "glint.work.openBoard",
            "glint.review.addComment",
            "glint.review.discardComments",
            "glint.review.findIssues",
            "glint.review.fixAllFindings",
        ] {
            let keys = Platform::ALL.map(|on| default_key(command, on));
            assert_eq!(keys, [None, None, None], "{command}");
        }
    }

    /// The commands ⇧⌘P leaves out because they mean something only where their key works: in a
    /// field, a snippet, a chat's search. The moves of a cursor and of a list are left out as well.
    #[rustfmt::skip]
    const RUN_BY_A_KEY: [&str; 41] = [
        "cancelLinkedEditingInput", "cancelSelection", "closeFindWidget", "cursorColumnSelectDown",
        "cursorColumnSelectLeft", "cursorColumnSelectRight", "cursorColumnSelectUp", "editor.action.replaceAll",
        "editor.action.replaceOne", "filesExplorer.copy", "filesExplorer.cut", "filesExplorer.paste",
        "glint.agent.closeFind", "glint.agent.closeSideQuestion", "glint.agent.foldGoal", "glint.onboarding.next",
        "glint.onboarding.skip", "jumpToNextSnippetPlaceholder", "jumpToPrevSnippetPlaceholder", "leaveSnippet",
        "outdent", "removeSecondaryCursors", "settings.action.clearSearchResults", "settings.action.search", "tab",
        "toggleFindCaseSensitive", "toggleFindRegex", "toggleFindWholeWord", "workbench.action.openEditorAtIndex1",
        "workbench.action.openEditorAtIndex2", "workbench.action.openEditorAtIndex3",
        "workbench.action.openEditorAtIndex4", "workbench.action.openEditorAtIndex5",
        "workbench.action.openEditorAtIndex6", "workbench.action.openEditorAtIndex7",
        "workbench.action.openEditorAtIndex8", "workbench.action.openEditorAtIndex9",
        "workbench.action.terminal.scrollDown", "workbench.action.terminal.scrollDownPage",
        "workbench.action.terminal.scrollUp", "workbench.action.terminal.scrollUpPage",
    ];

    /// And what a button, a menu of a row or an open list runs. A keymap can still name each.
    #[rustfmt::skip]
    const RUN_BY_A_BUTTON: [&str; 44] = [
        "acceptSelectedCodeAction", "acceptSelectedSuggestion", "filesExplorer.cancelCut",
        "glint.agent.removeAgent", "glint.agent.use", "glint.agents.openWindow",
        "glint.extensions.ignoreRecommendation", "glint.extensions.moreReviews",
        "glint.extensions.nodeInstallGuide", "glint.extensions.reportReview", "glint.extensions.retryDownload",
        "glint.extensions.retryReview", "glint.extensions.retryStore", "glint.extensions.retryView", "glint.extensions.stopInstall",
        "glint.github.cancelSelectedRun", "glint.github.openSelectedOnGitHub", "glint.github.openStartedRun",
        "glint.github.openTokenSettings", "glint.github.rerunSelectedFailedJobs", "glint.github.rerunSelectedRun",
        "glint.github.retryLastAction", "glint.github.runSelectedWorkflow", "glint.keepLocalChanges",
        "glint.mcp.allowProjectServer", "glint.mcp.denyProjectServer", "glint.mcp.editServer",
        "glint.mcp.installConnector", "glint.mcp.installFromRegistry", "glint.mcp.removeServer",
        "glint.mcp.retryRegistry", "glint.mcp.signIn", "glint.mcp.signOut", "glint.mcp.toggleForChat",
        "glint.mcp.useToken", "hideCodeActionWidget", "hideSuggestWidget", "selectNextCodeAction",
        "selectNextPageSuggestion", "selectNextSuggestion", "selectPrevCodeAction", "selectPrevPageSuggestion",
        "selectPrevSuggestion", "settings.switchScope",
    ];

    /// A command left out of ⇧⌘P by mistake cannot be found, and one listed there by mistake does
    /// nothing when it is picked.
    #[test]
    fn every_command_has_one_title_and_a_way_to_it() {
        let (mut by_key, mut by_button) = (Vec::new(), Vec::new());
        for command in CommandRegistry::global().iter() {
            let (id, title) = (&*command.id, &*command.title);
            // ⇧⌘P puts the category in front: "Terminal: Clear".
            let own_category = title
                .split_once(": ")
                .is_some_and(|(head, _)| head.chars().all(|c| c.is_alphabetic() || c == ' '));
            assert!(!title.is_empty() && !own_category, "{id}: {title:?}");
            let has_key = DEFAULT_KEYBINDINGS.iter().any(|b| b.command == id);
            if matches!(command.category, Category::Cursor | Category::List) {
                assert!(has_key && !command.palette, "{id}");
            } else if !command.palette {
                let hidden = if has_key { &mut by_key } else { &mut by_button };
                hidden.push(id);
            }
        }
        by_key.sort_unstable();
        assert_eq!(by_key, RUN_BY_A_KEY);
        by_button.sort_unstable();
        assert_eq!(by_button, RUN_BY_A_BUTTON);
        let ids: HashSet<_> = BUILTIN_COMMANDS.iter().map(|command| command.0).collect();
        assert_eq!(ids.len(), BUILTIN_COMMANDS.len(), "an id is there twice");
    }

    #[test]
    fn titles_name_each_systems_own_things() {
        let registry = CommandRegistry::global();
        for (id, titles) in [
            (
                "revealFileInOS",
                [
                    "Files: Reveal in Finder",
                    "Files: Reveal in File Explorer",
                    "Files: Open Containing Folder",
                ],
            ),
            (
                "moveFileToTrash",
                [
                    "Files: Move to Trash",
                    "Files: Move to Recycle Bin",
                    "Files: Move to Trash",
                ],
            ),
            (
                "workbench.action.quit",
                ["File: Quit", "File: Exit", "File: Quit"],
            ),
            (
                "glint.agent.revealWorktree",
                [
                    "Agent: Reveal the Chat's Worktree in Finder",
                    "Agent: Reveal the Chat's Worktree in File Explorer",
                    "Agent: Open the Containing Folder of the Chat's Worktree",
                ],
            ),
        ] {
            let command = registry.get(id).expect(id);
            let shown = Platform::ALL.map(|platform| command.palette_label_on(platform));
            assert_eq!(shown, titles, "{id}");
        }
        // No other title names a part of macOS.
        for command in registry.iter() {
            let named = ["Finder", "Trash", "macOS", "Mac "].iter();
            let of_the_mac = named.copied().any(|word| command.title.contains(word));
            let said_otherwise = platform_title(&command.id, Platform::Windows).is_some();
            assert!(
                !of_the_mac || said_otherwise,
                "{}: {}",
                command.id,
                command.title
            );
        }
    }
}
