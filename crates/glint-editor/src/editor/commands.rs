//! Action handlers: every editor command.

use std::ops::Range;

use glint_platform::num::saturate;
use glint_text::{
    Applied, ChangeSet, ClipboardItem, ColumnDirection, Edit, EditKind, Goal, Motion, RopeExt,
    Selection, SelectionSet,
};
use gpui_kit::{Context, Div, InteractiveElement, Stateful, Window};

use super::{Autoscroll, Editor, EditorEvent};
use crate::actions::*;
use crate::clipboard;
use crate::layout::LayoutCache;

#[derive(Clone, Copy)]
enum LineCommentCommand {
    Add,
    Remove,
}

/// Registers the text-area actions.
pub(super) fn register(div: Stateful<Div>, cx: &mut Context<Editor>) -> Stateful<Div> {
    macro_rules! on {
        ($div:expr, $($action:ident => $method:expr),* $(,)?) => {
            $div$(.on_action(cx.listener(|this: &mut Editor, _: &$action, window: &mut Window, cx: &mut Context<Editor>| {
                #[allow(clippy::redundant_closure_call)]
                ($method)(this, window, cx)
            })))*
        };
    }
    on!(div,
        MoveUp => |e: &mut Editor, _, cx| e.vertical(-1, false, cx),
        MoveDown => |e: &mut Editor, _, cx| e.vertical(1, false, cx),
        SelectUp => |e: &mut Editor, _, cx| e.vertical(-1, true, cx),
        SelectDown => |e: &mut Editor, _, cx| e.vertical(1, true, cx),
        PageUp => |e: &mut Editor, _, cx| e.page(-1, false, cx),
        PageDown => |e: &mut Editor, _, cx| e.page(1, false, cx),
        SelectPageUp => |e: &mut Editor, _, cx| e.page(-1, true, cx),
        SelectPageDown => |e: &mut Editor, _, cx| e.page(1, true, cx),
        MoveLeft => |e: &mut Editor, _, cx| e.motion(Motion::Left, false, cx),
        MoveRight => |e: &mut Editor, _, cx| e.motion(Motion::Right, false, cx),
        SelectLeft => |e: &mut Editor, _, cx| e.motion(Motion::Left, true, cx),
        SelectRight => |e: &mut Editor, _, cx| e.motion(Motion::Right, true, cx),
        MoveWordLeft => |e: &mut Editor, _, cx| e.motion(Motion::WordLeft, false, cx),
        MoveWordRight => |e: &mut Editor, _, cx| e.motion(Motion::WordRight, false, cx),
        SelectWordLeft => |e: &mut Editor, _, cx| e.motion(Motion::WordLeft, true, cx),
        SelectWordRight => |e: &mut Editor, _, cx| e.motion(Motion::WordRight, true, cx),
        MoveLineStart => |e: &mut Editor, _, cx| e.line_edge(false, false, cx),
        MoveLineEnd => |e: &mut Editor, _, cx| e.line_edge(true, false, cx),
        SelectLineStart => |e: &mut Editor, _, cx| e.line_edge(false, true, cx),
        SelectLineEnd => |e: &mut Editor, _, cx| e.line_edge(true, true, cx),
        MoveDocumentStart => |e: &mut Editor, _, cx| e.motion(Motion::DocumentStart, false, cx),
        MoveDocumentEnd => |e: &mut Editor, _, cx| e.motion(Motion::DocumentEnd, false, cx),
        SelectDocumentStart => |e: &mut Editor, _, cx| e.motion(Motion::DocumentStart, true, cx),
        SelectDocumentEnd => |e: &mut Editor, _, cx| e.motion(Motion::DocumentEnd, true, cx),
        GoToBracket => |e: &mut Editor, _, cx| e.motion(Motion::MatchingBracket, false, cx),
        GoToMatchingTag => |e: &mut Editor, _, cx| e.go_to_matching_tag(cx),
        StartLinkedEditing => |e: &mut Editor, _, cx| e.start_linked_editing(cx),
        CancelLinkedEditing => |e: &mut Editor, _, cx| e.cancel_linked_editing(cx),
        MoveLineStartAbsolute => |e: &mut Editor, _, cx| e.motion(Motion::LineStartAbsolute, false, cx),
        MoveWordPartLeft => |e: &mut Editor, _, cx| e.select(Some(Autoscroll::Fit), cx, |t| t.move_word_part(false, false)),
        MoveWordPartRight => |e: &mut Editor, _, cx| e.select(Some(Autoscroll::Fit), cx, |t| t.move_word_part(true, false)),
        SelectWordPartLeft => |e: &mut Editor, _, cx| e.select(Some(Autoscroll::Fit), cx, |t| t.move_word_part(false, true)),
        SelectWordPartRight => |e: &mut Editor, _, cx| e.select(Some(Autoscroll::Fit), cx, |t| t.move_word_part(true, true)),
        ColumnSelectUp => |e: &mut Editor, _, cx| e.select(Some(Autoscroll::Fit), cx, |t| t.column_select(ColumnDirection::Up)),
        ColumnSelectDown => |e: &mut Editor, _, cx| e.select(Some(Autoscroll::Fit), cx, |t| t.column_select(ColumnDirection::Down)),
        ColumnSelectLeft => |e: &mut Editor, _, cx| e.select(Some(Autoscroll::Fit), cx, |t| t.column_select(ColumnDirection::Left)),
        ColumnSelectRight => |e: &mut Editor, _, cx| e.select(Some(Autoscroll::Fit), cx, |t| t.column_select(ColumnDirection::Right)),
        TransposeLetters => |e: &mut Editor, _, cx| e.edit(false, cx, |t, out| out.extend(t.transpose_letters())),
        TrimTrailingWhitespace => |e: &mut Editor, _, cx| e.edit(false, cx, |t, out| out.extend(t.trim_trailing_whitespace())),
        AddLineComment => |e: &mut Editor, _, cx| e.line_comment_command(LineCommentCommand::Add, cx),
        RemoveLineComment => |e: &mut Editor, _, cx| e.line_comment_command(LineCommentCommand::Remove, cx),
        InsertCursorsAtLineEnds => |e: &mut Editor, _, cx| e.select(Some(Autoscroll::Fit), cx, |t| t.insert_cursors_at_line_ends()),
        MoveSelectionToNextFindMatch => |e: &mut Editor, _, cx| e.select(Some(Autoscroll::Center), cx, |t| { t.move_selection_to_next_occurrence(); }),
        DeleteLeft => |e: &mut Editor, _, cx| e.edit(true, cx, |t, out| out.extend(t.backspace())),
        DeleteRight => |e: &mut Editor, _, cx| e.edit(true, cx, |t, out| out.extend(t.delete())),
        DeleteWordLeft => |e: &mut Editor, _, cx| e.edit(true, cx, |t, out| out.extend(t.delete_word_left())),
        DeleteWordRight => |e: &mut Editor, _, cx| e.edit(true, cx, |t, out| out.extend(t.delete_word_right())),
        DeleteAllLeft => |e: &mut Editor, _, cx| e.edit(false, cx, |t, out| out.extend(t.delete_to_line_start())),
        DeleteAllRight => |e: &mut Editor, _, cx| e.edit(false, cx, |t, out| out.extend(t.delete_to_line_end())),
        Newline => |e: &mut Editor, _, cx| e.edit(true, cx, |t, out| out.extend(t.newline())),
        Tab => |e: &mut Editor, _, cx: &mut Context<Editor>| {
            if !e.tab_complete(cx) {
                e.edit(true, cx, |t, out| out.extend(t.tab()))
            }
        },
        // A stale `inSnippetMode` (a click left the tabstop) falls back to Tab
        // and Shift+Tab.
        NextTabstop => |e: &mut Editor, _, cx| e.edit(true, cx, |t, out| {
            if !t.next_tabstop() {
                out.extend(t.tab())
            }
        }),
        PrevTabstop => |e: &mut Editor, _, cx| e.edit(false, cx, |t, out| {
            if !t.prev_tabstop() {
                out.extend(t.shift_tab())
            }
        }),
        LeaveSnippet => |e: &mut Editor, _, cx| e.select(None, cx, |t| t.leave_snippet()),
        Outdent => |e: &mut Editor, _, cx| e.edit(false, cx, |t, out| out.extend(t.shift_tab())),
        IndentLines => |e: &mut Editor, _, cx| e.edit(false, cx, |t, out| out.extend(t.indent_lines())),
        OutdentLines => |e: &mut Editor, _, cx| e.edit(false, cx, |t, out| out.extend(t.outdent_lines())),
        MoveLinesUp => |e: &mut Editor, _, cx| e.edit(false, cx, |t, out| out.extend(t.move_lines_up())),
        MoveLinesDown => |e: &mut Editor, _, cx| e.edit(false, cx, |t, out| out.extend(t.move_lines_down())),
        CopyLinesUp => |e: &mut Editor, _, cx| e.edit(false, cx, |t, out| out.extend(t.duplicate_lines_up())),
        CopyLinesDown => |e: &mut Editor, _, cx| e.edit(false, cx, |t, out| out.extend(t.duplicate_lines_down())),
        DeleteLines => |e: &mut Editor, _, cx| e.edit(false, cx, |t, out| out.extend(t.delete_lines())),
        InsertLineAfter => |e: &mut Editor, _, cx| e.edit(false, cx, |t, out| out.extend(t.insert_line_below())),
        InsertLineBefore => |e: &mut Editor, _, cx| e.edit(false, cx, |t, out| out.extend(t.insert_line_above())),
        JoinLines => |e: &mut Editor, _, cx| e.edit(false, cx, |t, out| out.extend(join_lines(t))),
        ToggleLineComment => |e: &mut Editor, _, cx| e.toggle_line_comment(cx),
        ToggleBlockComment => |e: &mut Editor, _, cx| e.toggle_block_comment(cx),
        Undo => |e: &mut Editor, _, cx| e.edit(false, cx, |t, out| out.extend(t.undo())),
        Redo => |e: &mut Editor, _, cx| e.edit(false, cx, |t, out| out.extend(t.redo())),
        Copy => |e: &mut Editor, _, cx| e.copy(cx),
        Cut => |e: &mut Editor, _, cx| e.cut(cx),
        Paste => |e: &mut Editor, _, cx| e.paste(cx),
        SelectAll => |e: &mut Editor, _, cx| e.select(None, cx, |t| t.select_all()),
        ExpandLineSelection => |e: &mut Editor, _, cx| e.select(Some(Autoscroll::Fit), cx, |t| t.select_line()),
        AddCursorAbove => |e: &mut Editor, _, cx| e.select(Some(Autoscroll::Fit), cx, |t| t.add_cursor_above()),
        AddCursorBelow => |e: &mut Editor, _, cx| e.select(Some(Autoscroll::Fit), cx, |t| t.add_cursor_below()),
        SelectNextOccurrence => |e: &mut Editor, _, cx| e.select(Some(Autoscroll::Center), cx, |t| { t.select_next_occurrence(); }),
        SelectAllOccurrences => |e: &mut Editor, _, cx| e.select(None, cx, |t| { t.select_all_occurrences(); }),
        ChangeAll => |e: &mut Editor, _, cx| e.select(None, cx, |t| { t.select_all_occurrences(); }),
        ExpandSelection => |e: &mut Editor, _, cx| e.expand_selection(cx),
        ShrinkSelection => |e: &mut Editor, _, cx| e.shrink_selection(cx),
        CursorUndo => |e: &mut Editor, _, cx| e.cursor_undo(cx),
        RemoveSecondaryCursors => |e: &mut Editor, window, cx| e.cancel(window, cx),
        Cancel => |e: &mut Editor, window, cx| e.cancel(window, cx),
        NextProblem => |e: &mut Editor, _, cx| e.go_to_problem(true, cx),
        PreviousProblem => |e: &mut Editor, _, cx| e.go_to_problem(false, cx),
        Fold => |e: &mut Editor, _, cx| e.fold(cx),
        Unfold => |e: &mut Editor, _, cx| e.unfold(cx),
        ToggleFold => |e: &mut Editor, _, cx| e.toggle_fold(cx),
        FoldAll => |e: &mut Editor, _, cx| e.fold_all(cx),
        UnfoldAll => |e: &mut Editor, _, cx| e.unfold_all(cx),
        SelectNextSuggestion => |e: &mut Editor, _, cx| e.select_completion(1, cx),
        SelectPrevSuggestion => |e: &mut Editor, _, cx| e.select_completion(-1, cx),
        SelectNextPageSuggestion => |e: &mut Editor, _, cx| e.select_completion_page(true, cx),
        SelectPrevPageSuggestion => |e: &mut Editor, _, cx| e.select_completion_page(false, cx),
        AcceptSelectedSuggestion => |e: &mut Editor, _, cx| e.accept_completion(cx),
        AcceptSuggestionOnEnter => |e: &mut Editor, _, cx| {
            if e.options.accept_suggestion_on_enter {
                e.accept_completion(cx);
            } else {
                e.hide_completions(cx);
                e.edit(true, cx, |t, out| out.extend(t.newline()));
            }
        },
        HideSuggestWidget => |e: &mut Editor, _, cx| e.hide_completions(cx),
        TriggerSuggest => |_: &mut Editor, _, cx: &mut Context<Editor>| cx.emit(EditorEvent::CompletionRequested),
        ShowHover => |e: &mut Editor, _, cx| e.show_hover_at_caret(cx),
        RevealDefinition => |e: &mut Editor, _, cx: &mut Context<Editor>| {
            let offset = e.selections.primary().head;
            cx.emit(EditorEvent::DefinitionRequested { offset });
        },
        OpenLink => |e: &mut Editor, _, cx: &mut Context<Editor>| {
            let caret = e.selections.primary().head;
            if let Some(id) = e.link_at(caret).map(|link| link.id) {
                cx.emit(EditorEvent::FollowLink { id });
            }
        },
        QuickFix => |e: &mut Editor, _, cx: &mut Context<Editor>| e.request_code_actions(cx),
        SelectNextCodeAction => |e: &mut Editor, _, cx: &mut Context<Editor>| e.select_code_action(1, cx),
        SelectPrevCodeAction => |e: &mut Editor, _, cx: &mut Context<Editor>| e.select_code_action(-1, cx),
        AcceptSelectedCodeAction => |e: &mut Editor, _, cx: &mut Context<Editor>| e.accept_code_action(cx),
        HideCodeActionWidget => |e: &mut Editor, _, cx: &mut Context<Editor>| e.hide_code_actions(cx),
        GoToReferences => |e: &mut Editor, _, cx: &mut Context<Editor>| {
            let offset = e.selections.primary().head;
            cx.emit(EditorEvent::ReferencesRequested { offset });
        },
        RenameSymbol => |e: &mut Editor, _, cx: &mut Context<Editor>| {
            if e.can_edit(cx) {
                let offset = e.selections.primary().head;
                cx.emit(EditorEvent::RenameRequested { offset });
            }
        },
    )
}

/// Registers the actions that also work while the find bar has focus.
pub(super) fn register_find(div: Stateful<Div>, cx: &mut Context<Editor>) -> Stateful<Div> {
    div.on_action(
        cx.listener(|e: &mut Editor, _: &Find, window, cx| e.open_find(false, window, cx)),
    )
    .on_action(
        cx.listener(|e: &mut Editor, _: &StartFindReplace, window, cx| {
            e.open_find(true, window, cx)
        }),
    )
    .on_action(cx.listener(|e: &mut Editor, _: &FindNext, _, cx| e.find_step(true, cx)))
    .on_action(cx.listener(|e: &mut Editor, _: &FindPrevious, _, cx| e.find_step(false, cx)))
    .on_action(cx.listener(|e: &mut Editor, _: &CloseFind, window, cx| e.cancel(window, cx)))
    .on_action(
        cx.listener(|e: &mut Editor, _: &SelectAllMatches, window, cx| {
            e.select_all_matches(window, cx)
        }),
    )
    .on_action(cx.listener(|e: &mut Editor, _: &ReplaceOne, _, cx| e.replace_one(cx)))
    .on_action(cx.listener(|e: &mut Editor, _: &ReplaceAll, _, cx| e.replace_all(cx)))
    .on_action(
        cx.listener(|e: &mut Editor, _: &ToggleCaseSensitive, _, cx| {
            e.toggle_find_option(super::find::FindOption::Case, cx)
        }),
    )
    .on_action(cx.listener(|e: &mut Editor, _: &ToggleWholeWord, _, cx| {
        e.toggle_find_option(super::find::FindOption::Word, cx)
    }))
    .on_action(cx.listener(|e: &mut Editor, _: &ToggleRegex, _, cx| {
        e.toggle_find_option(super::find::FindOption::Regex, cx)
    }))
}

impl Editor {
    /// Runs a text-changing command (ignored when the document is read-only).
    pub(crate) fn edit(
        &mut self,
        typing: bool,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut glint_text::Editor, &mut Vec<Applied>),
    ) {
        if !self.can_edit(cx) {
            return;
        }
        self.arm_linked_editing(cx);
        self.typing = typing;
        self.expand_stack.clear();
        let id = cx.entity_id();
        let mut sels = self.selections.clone();
        self.document
            .update(cx, |doc, cx| doc.run(Some(id), &mut sels, f, cx));
        self.pause_blink();
        self.commit_selections(sels, Some(Autoscroll::Fit), cx);
        self.typing = false;
    }

    /// Runs a selection-only command (works in read-only views too).
    pub(crate) fn select(
        &mut self,
        autoscroll: Option<Autoscroll>,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut glint_text::Editor),
    ) {
        self.typing = false;
        let mut sels = self.selections.clone();
        self.document.update(cx, |doc, cx| {
            doc.run(None, &mut sels, |t, _| f(t), cx);
        });
        self.pause_blink();
        self.commit_selections(sels, autoscroll, cx);
    }

    /// Installs selections produced by a command.
    pub(crate) fn commit_selections(
        &mut self,
        sels: SelectionSet,
        autoscroll: Option<Autoscroll>,
        cx: &mut Context<Self>,
    ) {
        self.upstream = None;
        if sels != self.selections {
            self.change_selections(sels, autoscroll, cx);
        } else {
            self.autoscroll = autoscroll.or(self.autoscroll);
            cx.notify();
        }
    }

    pub(crate) fn motion(&mut self, motion: Motion, extend: bool, cx: &mut Context<Self>) {
        self.expand_stack.clear();
        self.select(Some(Autoscroll::Fit), cx, |t| {
            t.move_cursors(motion, extend)
        });
    }

    /// Up/Down by display rows (folded regions are skipped), keeping the goal column.
    pub(crate) fn vertical(&mut self, delta: isize, extend: bool, cx: &mut Context<Self>) {
        self.expand_stack.clear();
        if self.display.wraps.is_active() {
            self.vertical_wrapped(delta, extend, cx);
            return;
        }
        let next = {
            let doc = self.document.read(cx);
            let rope = doc.text();
            let tab = doc.tab_size();
            let rows = self.display.folds.display_row_count(rope.line_count());
            let folds = &self.display.folds;
            let mut next = self.selections.clone();
            next.map_each(|sel| {
                let pos = if !extend && !sel.is_empty() {
                    if delta < 0 { sel.start() } else { sel.end() }
                } else {
                    sel.head
                };
                let column = match sel.goal {
                    Goal::Column(c) => c,
                    Goal::None => rope.display_column(pos, tab),
                };
                let display = folds.to_display(rope.row_of(pos));
                let head = match display.checked_add_signed(delta) {
                    None => 0,
                    Some(target) if target >= rows => rope.len(),
                    Some(target) => {
                        let row = folds.to_buffer(target);
                        rope.offset_for_display_column(row, column, tab)
                    }
                };
                let goal = Goal::Column(column);
                if extend {
                    Selection {
                        anchor: sel.anchor,
                        head,
                        goal,
                    }
                } else {
                    Selection::cursor(head).with_goal(goal)
                }
            });
            next
        };
        self.select(Some(Autoscroll::Fit), cx, |t| t.set_selections(next));
    }

    /// Page Up/Down: moves the carets and the viewport by one page.
    pub(crate) fn page(&mut self, direction: isize, extend: bool, cx: &mut Context<Self>) {
        let rows = saturate::<isize>(self.viewport_rows().saturating_sub(1).max(1));
        let lh = self.line_height();
        let (x, y) = self.scroll_target();
        self.scroll_to(x, y + (direction * rows) as f32 * lh, true, cx);
        self.vertical(direction * rows, extend, cx);
    }

    /// ⌘K ⌘C / ⌘K ⌘U: add or remove line comments (the language's line token;
    /// nothing in languages without one).
    fn line_comment_command(&mut self, command: LineCommentCommand, cx: &mut Context<Self>) {
        let token = {
            let doc = self.document.read(cx);
            let head = self.selections.primary().head;
            doc.syntax_tree()
                .map(|t| t.language_at(head))
                .or(doc.language())
                .and_then(|l| l.line_comment())
                .map(str::to_string)
        };
        let Some(token) = token else { return };
        self.edit(false, cx, |t, out| {
            out.extend(match command {
                LineCommentCommand::Add => t.add_line_comment(&token),
                LineCommentCommand::Remove => t.remove_line_comment(&token),
            })
        });
    }

    fn toggle_line_comment(&mut self, cx: &mut Context<Self>) {
        let (line, block) = {
            let doc = self.document.read(cx);
            let head = self.selections.primary().head;
            let language = doc
                .syntax_tree()
                .map(|t| t.language_at(head))
                .or(doc.language());
            match language {
                Some(l) => (l.line_comment(), l.block_comment()),
                None => (None, None),
            }
        };
        match (line, block) {
            (Some(token), _) => {
                let token = token.to_string();
                self.edit(false, cx, |t, out| {
                    out.extend(t.toggle_line_comment(&token))
                });
            }
            (None, Some(_)) => self.toggle_block_comment(cx),
            (None, None) => {}
        }
    }

    fn toggle_block_comment(&mut self, cx: &mut Context<Self>) {
        let tokens = {
            let doc = self.document.read(cx);
            let head = self.selections.primary().head;
            doc.syntax_tree()
                .map(|t| t.language_at(head))
                .or(doc.language())
                .and_then(|l| l.block_comment())
        };
        let Some((open, close)) = tokens else {
            return;
        };
        self.edit(false, cx, |t, out| {
            out.extend(toggle_block_comment(t, open, close));
        });
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let mut sels = self.selections.clone();
        let item = self
            .document
            .update(cx, |doc, cx| doc.run(None, &mut sels, |t, _| t.copy(), cx));
        if let Some(item) = item {
            let crlf = self.crlf(cx);
            write_clipboard(&item, crlf, cx);
        }
    }

    /// Whether the document saves with CRLF (the clipboard then gets CRLF, as in VS
    /// Code, which copies with the model's end of line).
    fn crlf(&self, cx: &Context<Self>) -> bool {
        self.document.read(cx).line_ending() == glint_text::LineEnding::CrLf
    }

    fn cut(&mut self, cx: &mut Context<Self>) {
        if !self.can_edit(cx) {
            self.copy(cx);
            return;
        }
        let mut item = None;
        self.edit(false, cx, |t, out| {
            if let Some((copied, applied)) = t.cut() {
                item = Some(copied);
                out.extend(applied);
            }
        });
        if let Some(item) = item {
            let crlf = self.crlf(cx);
            write_clipboard(&item, crlf, cx);
        }
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(system) = cx.read_from_clipboard() else {
            return;
        };
        let Some(text) = system.text() else {
            return;
        };
        // The buffer is LF inside; segment metadata counts LF line breaks.
        let text = if text.contains('\r') {
            text.replace("\r\n", "\n")
        } else {
            text
        };
        let item = system
            .metadata()
            .and_then(|meta| clipboard::decode(&text, meta));
        self.edit(false, cx, |t, out| match &item {
            Some(item) => out.extend(t.paste(item)),
            None => out.extend(t.paste_text(&text)),
        });
    }

    fn expand_selection(&mut self, cx: &mut Context<Self>) {
        let next = {
            let doc = self.document.read(cx);
            let rope = doc.text();
            let tree = doc.syntax_tree();
            let text = doc.text_editor();
            let mut next = self.selections.clone();
            next.map_each(|sel| {
                let range = sel.range();
                let expanded = match tree {
                    Some(tree) => tree.expand_selection(range),
                    None => fallback_expand(rope, text, range),
                };
                match expanded {
                    Some(r) => Selection::new(r.start, r.end),
                    None => sel,
                }
            });
            next
        };
        if next != self.selections {
            self.expand_stack.push(self.selections.clone());
            let stack = std::mem::take(&mut self.expand_stack);
            self.select(Some(Autoscroll::Fit), cx, |t| t.set_selections(next));
            self.expand_stack = stack;
        }
    }

    fn shrink_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(previous) = self.expand_stack.pop() {
            let stack = std::mem::take(&mut self.expand_stack);
            self.select(Some(Autoscroll::Fit), cx, |t| t.set_selections(previous));
            self.expand_stack = stack;
            return;
        }
        let next = {
            let doc = self.document.read(cx);
            let Some(tree) = doc.syntax_tree() else {
                return;
            };
            let mut next = self.selections.clone();
            next.map_each(|sel| match tree.shrink_selection(sel.range()) {
                Some(r) => Selection::new(r.start, r.end),
                None => sel,
            });
            next
        };
        self.select(Some(Autoscroll::Fit), cx, |t| t.set_selections(next));
    }

    fn cursor_undo(&mut self, cx: &mut Context<Self>) {
        let Some(previous) = self.selection_history.pop() else {
            return;
        };
        let mut previous = previous;
        previous.clip(self.document.read(cx).text());
        self.typing = true; // do not push the current state back
        self.select(Some(Autoscroll::Fit), cx, |t| t.set_selections(previous));
        self.typing = false;
    }

    /// Escape: the completion list or the hover card, then the find bar,
    /// then secondary carets, then the selection.
    pub(crate) fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.completion.is_some() {
            self.hide_completions(cx);
            return;
        }
        if self.card_open() {
            self.hide_hover(cx);
            return;
        }
        if self.find.open {
            self.close_find(window, cx);
            return;
        }
        self.select(Some(Autoscroll::Fit), cx, |t| t.collapse_selections());
    }

    fn go_to_problem(&mut self, forward: bool, cx: &mut Context<Self>) {
        let diagnostics = self.diagnostics_arc(cx);
        if diagnostics.is_empty() {
            return;
        }
        let head = self.selections.primary().head;
        let target = if forward {
            diagnostics
                .iter()
                .find(|d| d.range.start > head)
                .or(diagnostics.first())
        } else {
            diagnostics
                .iter()
                .rev()
                .find(|d| d.range.start < head)
                .or(diagnostics.last())
        };
        if let Some(d) = target {
            let at = d.range.start;
            self.select(Some(Autoscroll::Center), cx, |t| t.set_cursor(at));
        }
    }

    // ---- folding -------------------------------------------------------------------------

    fn caret_row(&self, cx: &Context<Self>) -> usize {
        self.document
            .read(cx)
            .text()
            .row_of(self.selections.primary().head)
    }

    /// The innermost unfolded fold range containing `row`.
    fn fold_range_for_row(&mut self, row: usize, cx: &mut Context<Self>) -> Option<(usize, usize)> {
        let ranges = self.document.update(cx, |doc, _| doc.folding_ranges());
        if ranges.is_empty() && self.document.read(cx).syntax_tree().is_none() {
            // No syntax tree (plain text, above the size limit): fold by indentation.
            let doc = self.document.read(cx);
            let rope = doc.text();
            let tab = doc.tab_size();
            let mut header = row;
            if indent_fold(rope, row, tab).is_none() {
                let indent = crate::layout::indent_columns(rope, row, tab)?;
                header = (row.saturating_sub(10_000)..row).rev().find(|&r| {
                    crate::layout::indent_columns(rope, r, tab).is_some_and(|i| i < indent)
                })?;
            }
            return indent_fold(rope, header, tab)
                .filter(|r| self.display.folds.fold_at(r.0).is_none());
        }
        ranges
            .iter()
            .filter(|r| r.start_row <= row && row <= r.end_row + 1)
            .filter(|r| self.display.folds.fold_at(r.start_row).is_none())
            .max_by_key(|r| r.start_row)
            .map(|r| (r.start_row, r.end_row))
    }

    fn fold(&mut self, cx: &mut Context<Self>) {
        let row = self.caret_row(cx);
        if let Some((start, end)) = self.fold_range_for_row(row, cx) {
            self.fold_rows(start, end, cx);
        }
    }

    fn unfold(&mut self, cx: &mut Context<Self>) {
        let row = self.caret_row(cx);
        if self.display.folds.unfold_containing(row) {
            self.cache = LayoutCache::default();
            cx.notify();
        }
    }

    fn toggle_fold(&mut self, cx: &mut Context<Self>) {
        let row = self.caret_row(cx);
        if self.display.folds.fold_at(row).is_some() {
            self.unfold(cx);
        } else {
            self.fold(cx);
        }
    }

    /// Toggles the fold whose header is `row` (gutter chevron click).
    pub(crate) fn toggle_fold_at_row(&mut self, row: usize, cx: &mut Context<Self>) {
        if self.display.folds.unfold_row(row) {
            self.cache = LayoutCache::default();
            cx.notify();
            return;
        }
        let ranges = self.document.update(cx, |doc, _| doc.folding_ranges());
        let range = match ranges.iter().find(|r| r.start_row == row) {
            Some(r) => Some((r.start_row, r.end_row)),
            None => {
                let doc = self.document.read(cx);
                indent_fold(doc.text(), row, doc.tab_size())
            }
        };
        if let Some((start, end)) = range {
            self.fold_rows(start, end, cx);
        }
    }

    fn fold_all(&mut self, cx: &mut Context<Self>) {
        let ranges = self.document.update(cx, |doc, _| doc.folding_ranges());
        let doc = self.document.read(cx);
        let rope = doc.text().clone();
        let mut pairs: Vec<(usize, usize)> =
            ranges.iter().map(|r| (r.start_row, r.end_row)).collect();
        if pairs.is_empty() && doc.syntax_tree().is_none() && rope.len() <= doc.syntax_limit() {
            // No syntax tree (plain text): fold every indentation block.
            pairs = indent_fold_ranges(&rope, doc.tab_size());
        }
        let mut changed = false;
        for (start, end) in pairs {
            changed |= self.display.folds.fold(start, end, &rope);
        }
        if changed {
            self.after_fold_change(cx);
        }
    }

    fn unfold_all(&mut self, cx: &mut Context<Self>) {
        if self.display.folds.clear() {
            self.cache = LayoutCache::default();
            self.autoscroll = Some(Autoscroll::Fit);
            cx.notify();
        }
    }
}

fn write_clipboard(item: &ClipboardItem, crlf: bool, cx: &mut Context<Editor>) {
    let metadata = clipboard::encode(item);
    let text = if crlf {
        item.text.replace('\n', "\r\n")
    } else {
        item.text.clone()
    };
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string_with_metadata(
        text, metadata,
    ));
}

/// The indentation block under `row`: the following rows that are blank or indented
/// deeper, up to the last non-blank one. `None` when the next non-blank row is not deeper.
pub(crate) fn indent_fold(
    rope: &glint_text::Rope,
    row: usize,
    tab: usize,
) -> Option<(usize, usize)> {
    let base = crate::layout::indent_columns(rope, row, tab)?;
    let last = rope.line_count().saturating_sub(1);
    let mut end = None;
    let limit = (row + 100_000).min(last);
    for r in row + 1..=limit {
        match crate::layout::indent_columns(rope, r, tab) {
            Some(i) if i > base => end = Some(r),
            Some(_) => break,
            None => {}
        }
    }
    end.map(|e| (row, e))
}

/// Every indentation block of the document as `(header row, last row)`, outermost first
/// for equal headers (one pass with a stack).
pub(crate) fn indent_fold_ranges(rope: &glint_text::Rope, tab: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    // (header row, header indent, last deeper non-blank row)
    let mut stack: Vec<(usize, usize, Option<usize>)> = Vec::new();
    for row in 0..rope.line_count() {
        let Some(indent) = crate::layout::indent_columns(rope, row, tab) else {
            continue;
        };
        while let Some(&(header, base, last)) = stack.last() {
            if indent > base {
                break;
            }
            stack.pop();
            if let Some(last) = last {
                out.push((header, last));
            }
        }
        for entry in stack.iter_mut() {
            entry.2 = Some(row);
        }
        stack.push((row, indent, None));
    }
    while let Some((header, _, last)) = stack.pop() {
        if let Some(last) = last {
            out.push((header, last));
        }
    }
    out.sort_by_key(|&(start, end)| (start, std::cmp::Reverse(end)));
    out
}

/// Word, then line, then the whole document (expand without a syntax tree).
fn fallback_expand(
    rope: &glint_text::Rope,
    text: &glint_text::Editor,
    range: Range<usize>,
) -> Option<Range<usize>> {
    if range.is_empty()
        && let Some(word) = text.word_at(range.start)
        && word != range
    {
        return Some(word);
    }
    let start_row = rope.row_of(range.start);
    let end_row = rope.row_of(range.end);
    let lines = rope.line_start(start_row)..rope.line_end(end_row);
    if lines != range && lines.start <= range.start && range.end <= lines.end {
        return Some(lines);
    }
    let all = 0..rope.len();
    (all != range).then_some(all)
}

/// `editor.action.joinLines`: joins each selection's lines (or the caret line with the
/// next) with single spaces.
pub(crate) fn join_lines(t: &mut glint_text::Editor) -> Option<Applied> {
    let rope = t.rope().clone();
    let last = rope.line_count() - 1;
    let mut rows: Vec<(usize, usize)> = Vec::new();
    for sel in t.selections().iter() {
        let start = rope.row_of(sel.start());
        let mut end = rope.row_of(sel.end());
        if end == start {
            end = (start + 1).min(last);
        }
        match rows.last_mut() {
            Some(prev) if start <= prev.1 => prev.1 = prev.1.max(end),
            _ => rows.push((start, end)),
        }
    }
    let mut edits = Vec::new();
    for (start, end) in rows {
        let mut has_content = !rope.line_text(start).trim().is_empty();
        let mut previous_end = 0;
        for row in start..end {
            let line = rope.line_range(row);
            let text = rope.line_text(row);
            let trimmed = text.trim_end_matches([' ', '\t']).len();
            let from = (line.start + trimmed).max(previous_end);
            let next_first = rope.first_non_whitespace(row + 1);
            let next_blank = next_first == rope.line_end(row + 1);
            let sep = if has_content && !next_blank { " " } else { "" };
            edits.push(Edit::new(from..next_first, sep));
            previous_end = next_first;
            has_content |= !next_blank;
        }
    }
    let changes = ChangeSet::from_vec(edits).ok()?;
    t.apply_changes(changes, EditKind::Other).ok()
}

/// `editor.action.blockComment`: wraps each selection (or the caret line's content) in the
/// block comment tokens, or unwraps when every target is already wrapped.
pub(crate) fn toggle_block_comment(
    t: &mut glint_text::Editor,
    open: &str,
    close: &str,
) -> Option<Applied> {
    let rope = t.rope().clone();
    let targets: Vec<Range<usize>> = t
        .selections()
        .iter()
        .map(|sel| {
            if sel.is_empty() {
                let row = rope.row_of(sel.head);
                rope.first_non_whitespace(row)..rope.line_end(row)
            } else {
                sel.range()
            }
        })
        .collect();
    let wrapped = |r: &Range<usize>| -> Option<(Range<usize>, Range<usize>)> {
        let text = rope.text_in(r.clone());
        let trimmed_start = text.len() - text.trim_start().len();
        let inner = text.trim();
        if inner.len() < open.len() + close.len()
            || !inner.starts_with(open)
            || !inner.ends_with(close)
        {
            return None;
        }
        let o_start = r.start + trimmed_start;
        let mut o_end = o_start + open.len();
        if rope.char_at(o_end) == Some(' ') {
            o_end += 1;
        }
        let c_end = r.start + trimmed_start + inner.len();
        let mut c_start = c_end - close.len();
        if c_start > o_end && rope.char_before(c_start) == Some(' ') {
            c_start -= 1;
        }
        Some((o_start..o_end, c_start..c_end))
    };
    let all_wrapped: Option<Vec<_>> = targets.iter().map(wrapped).collect();
    let mut edits = Vec::new();
    match all_wrapped {
        Some(pairs) => {
            for (o, c) in pairs {
                edits.push(Edit::new(o, ""));
                edits.push(Edit::new(c, ""));
            }
        }
        None => {
            for r in &targets {
                edits.push(Edit::new(r.start..r.start, format!("{open} ")));
                edits.push(Edit::new(r.end..r.end, format!(" {close}")));
            }
        }
    }
    let changes = ChangeSet::from_vec(edits).ok()?;
    t.apply_changes(changes, EditKind::Other).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_lines_variants() {
        let mut t = glint_text::Editor::from_str("fn a() {\n    x\n}\n");
        t.set_cursor(2);
        join_lines(&mut t);
        assert_eq!(t.text(), "fn a() { x\n}\n");
        let mut t = glint_text::Editor::from_str("a  \n\nb\nc");
        t.select_range(0, 6);
        join_lines(&mut t);
        assert_eq!(t.text(), "a b\nc");
    }

    #[test]
    fn indentation_folds() {
        let rope = glint_text::Rope::from_str("a:\n  b\n\n  c\nd\n  e\n");
        assert_eq!(indent_fold(&rope, 0, 4), Some((0, 3)));
        assert_eq!(indent_fold(&rope, 1, 4), None);
        assert_eq!(indent_fold(&rope, 4, 4), Some((4, 5)));
        assert_eq!(indent_fold_ranges(&rope, 4), vec![(0, 3), (4, 5)]);
        let nested = glint_text::Rope::from_str("a\n  b\n    c\n  d\ne\n");
        assert_eq!(indent_fold_ranges(&nested, 4), vec![(0, 3), (1, 2)]);
    }

    #[test]
    fn block_comment_round_trip() {
        let mut t = glint_text::Editor::from_str("    let x = 1;\n");
        t.set_cursor(6);
        toggle_block_comment(&mut t, "/*", "*/");
        assert_eq!(t.text(), "    /* let x = 1; */\n");
        t.set_cursor(8);
        toggle_block_comment(&mut t, "/*", "*/");
        assert_eq!(t.text(), "    let x = 1;\n");
        let mut t = glint_text::Editor::from_str("a b c");
        t.select_range(2, 3);
        toggle_block_comment(&mut t, "<!--", "-->");
        assert_eq!(t.text(), "a <!-- b --> c");
    }
}
