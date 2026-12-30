//! Editor actions, their command ids and the editor-internal key bindings.
//!
//! Every action is dispatched in the [`KEY_CONTEXT`] (`"Editor"`) key context. The app maps
//! `keymap.json` bindings to them through [`command_actions`] (command id → action). Keys
//! that VS Code handles without a command id (Enter, Escape) are bound by
//! [`bind_builtin_keys`].

use gpui_kit::{Action, App, KeyBinding};

/// Key context of the editor's text area (and its find bar). Maps to the
/// `editorTextFocus` / `editorFocus` when-clause keys.
pub const KEY_CONTEXT: &str = "Editor";

/// Key context of the text area while the completion list is open (deeper
/// than [`KEY_CONTEXT`], so its keys win over the editor's).
pub const SUGGEST_CONTEXT: &str = "SuggestWidget";

/// The key context of the text while the code action list is open: its keys
/// (↑ ↓ Enter Escape) are bound in it.
pub const CODE_ACTION_CONTEXT: &str = "CodeActionWidget";

gpui_kit::actions!(
    editor,
    [
        // ---- cursor movement -----------------------------------------------------------
        /// `cursorUp`.
        MoveUp,
        /// `cursorDown`.
        MoveDown,
        /// `cursorLeft`.
        MoveLeft,
        /// `cursorRight`.
        MoveRight,
        /// `cursorUpSelect`.
        SelectUp,
        /// `cursorDownSelect`.
        SelectDown,
        /// `cursorLeftSelect`.
        SelectLeft,
        /// `cursorRightSelect`.
        SelectRight,
        /// `cursorWordLeft`.
        MoveWordLeft,
        /// `cursorWordEndRight`.
        MoveWordRight,
        /// `cursorWordLeftSelect`.
        SelectWordLeft,
        /// `cursorWordEndRightSelect`.
        SelectWordRight,
        /// `cursorHome` (smart Home).
        MoveLineStart,
        /// `cursorEnd`.
        MoveLineEnd,
        /// `cursorHomeSelect`.
        SelectLineStart,
        /// `cursorEndSelect`.
        SelectLineEnd,
        /// `cursorTop`.
        MoveDocumentStart,
        /// `cursorBottom`.
        MoveDocumentEnd,
        /// `cursorTopSelect`.
        SelectDocumentStart,
        /// `cursorBottomSelect`.
        SelectDocumentEnd,
        /// `cursorLineStart` (⌃A): column 0, not the smart Home.
        MoveLineStartAbsolute,
        /// `cursorWordPartLeft` (⌃⌥←): camelCase / snake_case parts.
        MoveWordPartLeft,
        /// `cursorWordPartRight` (⌃⌥→).
        MoveWordPartRight,
        /// `cursorWordPartLeftSelect`.
        SelectWordPartLeft,
        /// `cursorWordPartRightSelect`.
        SelectWordPartRight,
        /// `cursorColumnSelectUp` (⇧⌥⌘↑): box selection.
        ColumnSelectUp,
        /// `cursorColumnSelectDown` (⇧⌥⌘↓).
        ColumnSelectDown,
        /// `cursorColumnSelectLeft` (⇧⌥⌘←).
        ColumnSelectLeft,
        /// `cursorColumnSelectRight` (⇧⌥⌘→).
        ColumnSelectRight,
        /// `cursorPageUp`.
        PageUp,
        /// `cursorPageDown`.
        PageDown,
        /// `cursorPageUpSelect`.
        SelectPageUp,
        /// `cursorPageDownSelect`.
        SelectPageDown,
        // ---- deletion ------------------------------------------------------------------
        /// `deleteLeft` (Backspace).
        DeleteLeft,
        /// `deleteRight` (Delete).
        DeleteRight,
        /// `deleteWordLeft`.
        DeleteWordLeft,
        /// `deleteWordRight`.
        DeleteWordRight,
        /// `deleteAllLeft`.
        DeleteAllLeft,
        /// `deleteAllRight`.
        DeleteAllRight,
        // ---- editing -------------------------------------------------------------------
        /// Enter: newline with auto-indent (no VS Code command id; see
        /// [`bind_builtin_keys`]).
        Newline,
        /// `undo`.
        Undo,
        /// `redo`.
        Redo,
        /// `editor.action.clipboardCutAction`.
        Cut,
        /// `editor.action.clipboardCopyAction`.
        Copy,
        /// `editor.action.clipboardPasteAction`.
        Paste,
        /// `editor.action.commentLine`.
        ToggleLineComment,
        /// `editor.action.blockComment`.
        ToggleBlockComment,
        /// `editor.action.indentLines`.
        IndentLines,
        /// `editor.action.outdentLines`.
        OutdentLines,
        /// `tab`: indent or insert a tab.
        Tab,
        /// `outdent` (Shift+Tab).
        Outdent,
        /// `jumpToNextSnippetPlaceholder` (Tab in a snippet).
        NextTabstop,
        /// `jumpToPrevSnippetPlaceholder` (Shift+Tab in a snippet).
        PrevTabstop,
        /// `leaveSnippet` (Escape in a snippet).
        LeaveSnippet,
        /// `editor.action.moveLinesUpAction`.
        MoveLinesUp,
        /// `editor.action.moveLinesDownAction`.
        MoveLinesDown,
        /// `editor.action.copyLinesUpAction`.
        CopyLinesUp,
        /// `editor.action.copyLinesDownAction`.
        CopyLinesDown,
        /// `editor.action.deleteLines`.
        DeleteLines,
        /// `editor.action.insertLineAfter`.
        InsertLineAfter,
        /// `editor.action.insertLineBefore`.
        InsertLineBefore,
        /// `editor.action.joinLines`.
        JoinLines,
        // ---- selection -----------------------------------------------------------------
        /// `editor.action.selectAll`.
        SelectAll,
        /// `expandLineSelection`.
        ExpandLineSelection,
        /// `editor.action.insertCursorAbove`.
        AddCursorAbove,
        /// `editor.action.insertCursorBelow`.
        AddCursorBelow,
        /// `editor.action.addSelectionToNextFindMatch`.
        SelectNextOccurrence,
        /// `editor.action.selectHighlights`.
        SelectAllOccurrences,
        /// `editor.action.changeAll`.
        ChangeAll,
        /// `editor.action.smartSelect.expand`.
        ExpandSelection,
        /// `editor.action.smartSelect.shrink`.
        ShrinkSelection,
        /// `cursorUndo`: back to the previous selections.
        CursorUndo,
        /// `removeSecondaryCursors`.
        RemoveSecondaryCursors,
        /// `cancelSelection` / Escape: closes the find bar, then drops extra carets, then
        /// collapses the selection.
        Cancel,
        // ---- navigation ----------------------------------------------------------------
        /// `editor.action.jumpToBracket`.
        GoToBracket,
        /// `editor.emmet.action.matchTag`: the caret to the same place in the paired
        /// tag's name.
        GoToMatchingTag,
        /// `editor.action.linkedEditing` (⇧⌘F2): edit the tag pair's names together, even
        /// with `editor.linkedEditing` off.
        StartLinkedEditing,
        /// `cancelLinkedEditingInput` (Escape while linked): the next edit goes to one
        /// tag only.
        CancelLinkedEditing,
        /// `editor.action.marker.next`: the next diagnostic in this file (wraps).
        NextProblem,
        /// `editor.action.marker.prev`.
        PreviousProblem,
        // ---- find / replace ------------------------------------------------------------
        /// `actions.find` (⌘F).
        Find,
        /// `editor.action.startFindReplaceAction` (⌥⌘F).
        StartFindReplace,
        /// `editor.action.nextMatchFindAction` (⌘G, Enter in the find bar).
        FindNext,
        /// `editor.action.previousMatchFindAction` (⇧⌘G, Shift+Enter in the find bar).
        FindPrevious,
        /// `closeFindWidget`.
        CloseFind,
        /// `editor.action.selectAllMatches` (⌥Enter in the find bar).
        SelectAllMatches,
        /// `editor.action.replaceOne`.
        ReplaceOne,
        /// `editor.action.replaceAll`.
        ReplaceAll,
        /// `toggleFindCaseSensitive`.
        ToggleCaseSensitive,
        /// `toggleFindWholeWord`.
        ToggleWholeWord,
        /// `toggleFindRegex`.
        ToggleRegex,
        /// `editor.action.transposeLetters` (⌃T).
        TransposeLetters,
        /// `editor.action.addCommentLine` (⌘K ⌘C).
        AddLineComment,
        /// `editor.action.removeCommentLine` (⌘K ⌘U).
        RemoveLineComment,
        /// `editor.action.trimTrailingWhitespace` (⌘K ⌘X).
        TrimTrailingWhitespace,
        /// `editor.action.insertCursorAtEndOfEachLineSelected` (⇧⌥I).
        InsertCursorsAtLineEnds,
        /// `editor.action.moveSelectionToNextFindMatch` (⌘K ⌘D).
        MoveSelectionToNextFindMatch,
        // ---- folding -------------------------------------------------------------------
        /// `editor.fold`.
        Fold,
        /// `editor.unfold`.
        Unfold,
        /// `editor.foldAll`.
        FoldAll,
        /// `editor.unfoldAll`.
        UnfoldAll,
        /// `editor.toggleFold`.
        ToggleFold,
        // ---- completion, hover, definition ----------------------------------------------
        /// `selectNextSuggestion` (↓ in the completion list).
        SelectNextSuggestion,
        /// `selectPrevSuggestion` (↑).
        SelectPrevSuggestion,
        /// `selectNextPageSuggestion` (PageDown).
        SelectNextPageSuggestion,
        /// `selectPrevPageSuggestion` (PageUp).
        SelectPrevPageSuggestion,
        /// `acceptSelectedSuggestion` (Tab).
        AcceptSelectedSuggestion,
        /// Enter in the completion list: accepts, unless
        /// `editor.acceptSuggestionOnEnter` is off.
        AcceptSuggestionOnEnter,
        /// `hideSuggestWidget` (Escape).
        HideSuggestWidget,
        /// `editor.action.triggerSuggest` (⌃Space): asks the host.
        TriggerSuggest,
        /// `editor.action.showHover` (⌘K ⌘I).
        ShowHover,
        /// `editor.action.revealDefinition` (F12): asks the host.
        RevealDefinition,
        /// `editor.action.openLink`: follows the link at the caret.
        OpenLink,
        /// `editor.action.goToReferences` (⇧F12): asks the host.
        GoToReferences,
        /// `editor.action.rename` (F2): asks the host what to rename.
        RenameSymbol,
        /// `editor.action.quickFix` (⌘.): asks the host for code actions.
        QuickFix,
        /// `selectNextCodeAction` (↓ in the code action list).
        SelectNextCodeAction,
        /// `selectPrevCodeAction` (↑ in the code action list).
        SelectPrevCodeAction,
        /// `acceptSelectedCodeAction` (Enter in the code action list).
        AcceptSelectedCodeAction,
        /// `hideCodeActionWidget` (Escape in the code action list).
        HideCodeActionWidget,
    ]
);

/// `(command id, action)` for every editor command. Ids are VS Code's, as
/// `glint_settings::commands::BUILTIN_COMMANDS` lists them.
pub fn command_actions() -> Vec<(&'static str, Box<dyn Action>)> {
    fn b(a: impl Action) -> Box<dyn Action> {
        Box::new(a)
    }
    vec![
        ("cursorUp", b(MoveUp)),
        ("cursorDown", b(MoveDown)),
        ("cursorLeft", b(MoveLeft)),
        ("cursorRight", b(MoveRight)),
        ("cursorUpSelect", b(SelectUp)),
        ("cursorDownSelect", b(SelectDown)),
        ("cursorLeftSelect", b(SelectLeft)),
        ("cursorRightSelect", b(SelectRight)),
        ("cursorWordLeft", b(MoveWordLeft)),
        ("cursorWordEndRight", b(MoveWordRight)),
        ("cursorWordLeftSelect", b(SelectWordLeft)),
        ("cursorWordEndRightSelect", b(SelectWordRight)),
        ("cursorHome", b(MoveLineStart)),
        ("cursorEnd", b(MoveLineEnd)),
        ("cursorHomeSelect", b(SelectLineStart)),
        ("cursorEndSelect", b(SelectLineEnd)),
        ("cursorTop", b(MoveDocumentStart)),
        ("cursorBottom", b(MoveDocumentEnd)),
        ("cursorTopSelect", b(SelectDocumentStart)),
        ("cursorBottomSelect", b(SelectDocumentEnd)),
        ("cursorLineStart", b(MoveLineStartAbsolute)),
        ("cursorLineEnd", b(MoveLineEnd)),
        ("cursorWordPartLeft", b(MoveWordPartLeft)),
        ("cursorWordPartRight", b(MoveWordPartRight)),
        ("cursorWordPartLeftSelect", b(SelectWordPartLeft)),
        ("cursorWordPartRightSelect", b(SelectWordPartRight)),
        ("cursorColumnSelectUp", b(ColumnSelectUp)),
        ("cursorColumnSelectDown", b(ColumnSelectDown)),
        ("cursorColumnSelectLeft", b(ColumnSelectLeft)),
        ("cursorColumnSelectRight", b(ColumnSelectRight)),
        ("editor.action.transposeLetters", b(TransposeLetters)),
        ("editor.action.addCommentLine", b(AddLineComment)),
        ("editor.action.removeCommentLine", b(RemoveLineComment)),
        (
            "editor.action.trimTrailingWhitespace",
            b(TrimTrailingWhitespace),
        ),
        (
            "editor.action.insertCursorAtEndOfEachLineSelected",
            b(InsertCursorsAtLineEnds),
        ),
        (
            "editor.action.moveSelectionToNextFindMatch",
            b(MoveSelectionToNextFindMatch),
        ),
        ("cursorPageUp", b(PageUp)),
        ("cursorPageDown", b(PageDown)),
        ("cursorPageUpSelect", b(SelectPageUp)),
        ("cursorPageDownSelect", b(SelectPageDown)),
        ("deleteLeft", b(DeleteLeft)),
        ("deleteRight", b(DeleteRight)),
        ("deleteWordLeft", b(DeleteWordLeft)),
        ("deleteWordRight", b(DeleteWordRight)),
        ("deleteAllLeft", b(DeleteAllLeft)),
        ("deleteAllRight", b(DeleteAllRight)),
        ("undo", b(Undo)),
        ("redo", b(Redo)),
        ("editor.action.clipboardCutAction", b(Cut)),
        ("editor.action.clipboardCopyAction", b(Copy)),
        ("editor.action.clipboardPasteAction", b(Paste)),
        ("editor.action.commentLine", b(ToggleLineComment)),
        ("editor.action.blockComment", b(ToggleBlockComment)),
        ("editor.action.indentLines", b(IndentLines)),
        ("editor.action.outdentLines", b(OutdentLines)),
        ("tab", b(Tab)),
        ("outdent", b(Outdent)),
        ("jumpToNextSnippetPlaceholder", b(NextTabstop)),
        ("jumpToPrevSnippetPlaceholder", b(PrevTabstop)),
        ("leaveSnippet", b(LeaveSnippet)),
        ("editor.action.moveLinesUpAction", b(MoveLinesUp)),
        ("editor.action.moveLinesDownAction", b(MoveLinesDown)),
        ("editor.action.copyLinesUpAction", b(CopyLinesUp)),
        ("editor.action.copyLinesDownAction", b(CopyLinesDown)),
        ("editor.action.deleteLines", b(DeleteLines)),
        ("editor.action.insertLineAfter", b(InsertLineAfter)),
        ("editor.action.insertLineBefore", b(InsertLineBefore)),
        ("editor.action.joinLines", b(JoinLines)),
        ("editor.action.selectAll", b(SelectAll)),
        ("expandLineSelection", b(ExpandLineSelection)),
        ("editor.action.insertCursorAbove", b(AddCursorAbove)),
        ("editor.action.insertCursorBelow", b(AddCursorBelow)),
        (
            "editor.action.addSelectionToNextFindMatch",
            b(SelectNextOccurrence),
        ),
        ("editor.action.selectHighlights", b(SelectAllOccurrences)),
        ("editor.action.changeAll", b(ChangeAll)),
        ("editor.action.smartSelect.expand", b(ExpandSelection)),
        ("editor.action.smartSelect.shrink", b(ShrinkSelection)),
        ("cursorUndo", b(CursorUndo)),
        ("removeSecondaryCursors", b(RemoveSecondaryCursors)),
        ("cancelSelection", b(Cancel)),
        ("editor.action.jumpToBracket", b(GoToBracket)),
        ("editor.emmet.action.matchTag", b(GoToMatchingTag)),
        ("editor.action.linkedEditing", b(StartLinkedEditing)),
        ("cancelLinkedEditingInput", b(CancelLinkedEditing)),
        ("editor.action.marker.next", b(NextProblem)),
        ("editor.action.marker.prev", b(PreviousProblem)),
        ("editor.action.marker.nextInFiles", b(NextProblem)),
        ("editor.action.marker.prevInFiles", b(PreviousProblem)),
        ("actions.find", b(Find)),
        ("editor.action.startFindReplaceAction", b(StartFindReplace)),
        ("editor.action.nextMatchFindAction", b(FindNext)),
        ("editor.action.previousMatchFindAction", b(FindPrevious)),
        ("closeFindWidget", b(CloseFind)),
        ("editor.action.selectAllMatches", b(SelectAllMatches)),
        ("editor.action.replaceOne", b(ReplaceOne)),
        ("editor.action.replaceAll", b(ReplaceAll)),
        ("toggleFindCaseSensitive", b(ToggleCaseSensitive)),
        ("toggleFindWholeWord", b(ToggleWholeWord)),
        ("toggleFindRegex", b(ToggleRegex)),
        ("editor.fold", b(Fold)),
        ("editor.unfold", b(Unfold)),
        ("editor.foldAll", b(FoldAll)),
        ("editor.unfoldAll", b(UnfoldAll)),
        ("editor.toggleFold", b(ToggleFold)),
        ("selectNextSuggestion", b(SelectNextSuggestion)),
        ("selectPrevSuggestion", b(SelectPrevSuggestion)),
        ("selectNextPageSuggestion", b(SelectNextPageSuggestion)),
        ("selectPrevPageSuggestion", b(SelectPrevPageSuggestion)),
        ("acceptSelectedSuggestion", b(AcceptSelectedSuggestion)),
        ("hideSuggestWidget", b(HideSuggestWidget)),
        ("editor.action.triggerSuggest", b(TriggerSuggest)),
        ("editor.action.showHover", b(ShowHover)),
        ("editor.action.revealDefinition", b(RevealDefinition)),
        ("editor.action.openLink", b(OpenLink)),
        ("editor.action.goToReferences", b(GoToReferences)),
        ("editor.action.rename", b(RenameSymbol)),
        ("editor.action.quickFix", b(QuickFix)),
        ("selectNextCodeAction", b(SelectNextCodeAction)),
        ("selectPrevCodeAction", b(SelectPrevCodeAction)),
        ("acceptSelectedCodeAction", b(AcceptSelectedCodeAction)),
        ("hideCodeActionWidget", b(HideCodeActionWidget)),
    ]
}

/// Binds the keys VS Code handles without a command id, in [`KEY_CONTEXT`]: Enter and
/// Shift+Enter (newline) and Escape ([`Cancel`]); and the keys of the completion list
/// in [`SUGGEST_CONTEXT`] (↑ ↓ ⌃P ⌃N PageUp PageDown Tab Enter Escape), and of the
/// code action list in [`CODE_ACTION_CONTEXT`] (↑ ↓ ⌃P ⌃N Enter Tab Escape). Call once at
/// startup, next to the keymap bindings.
pub fn bind_builtin_keys(cx: &mut App) {
    let ctx = Some(KEY_CONTEXT);
    let suggest = Some(SUGGEST_CONTEXT);
    let actions = Some(CODE_ACTION_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", SelectNextCodeAction, actions),
        KeyBinding::new("up", SelectPrevCodeAction, actions),
        KeyBinding::new("ctrl-n", SelectNextCodeAction, actions),
        KeyBinding::new("ctrl-p", SelectPrevCodeAction, actions),
        KeyBinding::new("enter", AcceptSelectedCodeAction, actions),
        KeyBinding::new("tab", AcceptSelectedCodeAction, actions),
        KeyBinding::new("escape", HideCodeActionWidget, actions),
        KeyBinding::new("enter", Newline, ctx),
        KeyBinding::new("shift-enter", Newline, ctx),
        KeyBinding::new("escape", Cancel, ctx),
        KeyBinding::new("down", SelectNextSuggestion, suggest),
        KeyBinding::new("up", SelectPrevSuggestion, suggest),
        KeyBinding::new("ctrl-n", SelectNextSuggestion, suggest),
        KeyBinding::new("ctrl-p", SelectPrevSuggestion, suggest),
        KeyBinding::new("pagedown", SelectNextPageSuggestion, suggest),
        KeyBinding::new("pageup", SelectPrevPageSuggestion, suggest),
        KeyBinding::new("tab", AcceptSelectedSuggestion, suggest),
        KeyBinding::new("enter", AcceptSuggestionOnEnter, suggest),
        KeyBinding::new("escape", HideSuggestWidget, suggest),
    ]);
}
