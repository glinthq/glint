//! The ⌘. list (`editor.action.quickFix`, the lightbulb, Quick Fix… in the editor's context menu):
//! the file's language server's code actions and ESLint's quick fixes, in one list.
//!
//! - **Asked.** Both at once, about the caret's line or the selection's lines:
//!   the server through `lsp.rs`, ESLint from its last answer about the text
//!   (`lint.rs` keeps it with the version it read). When ESLint has not read
//!   the text yet (just typed, or `glint.lint.run` `onSave`), it reads it now,
//!   without waiting for the typing pause, and the list waits for it.
//! - **Shown** when both have answered, if the text and the caret are still
//!   where they were: preferred fixes first, then the other fixes of the
//!   problems, ESLint's other rows, the server's refactorings and file
//!   actions; within each, the server's rows first. Rows that cannot be picked
//!   come last.
//! - **Picked.** A server's action is made by `lsp.rs`. An ESLint row's edit
//!   is one undo step, cut to the part that changes so the caret stays with
//!   its text; "Show documentation for …" opens the rule's page; "Fix all
//!   auto-fixable problems" runs ESLint's safe fixes on the text.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

use glint_editor::{CodeActionItem, CodeActionKind, Document, Editor};
use glint_lint::{
    Cancel, DisableComment, Error, QuickFix, QuickFixAction, QuickFixOptions, Report,
};
use glint_lsp::ServerId;
use glint_lsp::features::{self, ActionKind};
use glint_platform::num::saturate;
use glint_settings::settings::{EslintCommentLocation, EslintCommentStyle};
use glint_text::{ChangeSet, Rope, RopeExt};
use gpui_kit::{App, AppContext as _, Context, Entity, EntityId, Task, WeakEntity, Window};

use super::Workspace;
use super::lsp::{DEFINITION_TIMEOUT, EditorRequests, NotAsked, ServerAsk, code_action_item};
use glint_base::config;
use glint_base::notifications::Notification;
use glint_project_host::project_host::ProjectHost;

/// The ⌘. list: the request being answered, and the list on screen.
#[derive(Default)]
pub(super) struct QuickFixState {
    /// Waiting for the server or ESLint; a newer ⌘. replaces it.
    asked: Option<Asked>,
    /// On screen, waiting for a pick.
    shown: Option<Shown>,
    /// The id of the next request.
    next: u64,
    /// ESLint's safe fixes being made ("Fix all auto-fixable problems").
    fixing: Option<Task<()>>,
}

/// A ⌘. being answered.
struct Asked {
    id: u64,
    editor: WeakEntity<Editor>,
    document: WeakEntity<Document>,
    path: Option<PathBuf>,
    /// The text's version and the selection when it was asked.
    version: u64,
    selection: Range<usize>,
    /// ESLint's rows; `None` while ESLint reads the text.
    eslint: Option<Vec<QuickFix>>,
    /// The server's actions; `None` while it answers.
    server: Option<Vec<features::CodeAction>>,
    /// The server could not answer (said nothing then, as before).
    server_failed: bool,
    /// ESLint ended without an answer about this text: it failed (and
    /// `lint.rs` said so, once) or was stopped.
    eslint_failed: bool,
    /// The server and the open texts it was asked against.
    asked_server: Option<(ServerId, HashMap<PathBuf, Rope>)>,
    _answer: Option<Task<()>>,
}

/// A list on screen.
struct Shown {
    editor: EntityId,
    document: WeakEntity<Document>,
    path: Option<PathBuf>,
    version: u64,
    server: Option<(ServerId, HashMap<PathBuf, Rope>)>,
    rows: Vec<Row>,
}

/// A row of the list.
enum Row {
    Server(Box<features::CodeAction>),
    Eslint(QuickFix),
}

/// Where a server's action goes in the list (see the module's order).
fn server_rank(action: &features::CodeAction) -> u8 {
    if action.disabled.is_some() {
        return 6;
    }
    if action.preferred {
        return 0;
    }
    match action.kind {
        ActionKind::QuickFix => 1,
        ActionKind::Refactor => 3,
        ActionKind::Source => 4,
        ActionKind::Other => 5,
    }
}

/// Where an ESLint row goes in the list.
fn eslint_rank(fix: &QuickFix) -> u8 {
    if fix.preferred {
        0
    } else if fix.about_problem {
        1
    } else {
        2
    }
}

/// The server's actions and ESLint's rows in one list: by rank, the
/// server's first within one.
fn combined(server: Vec<features::CodeAction>, eslint: Vec<QuickFix>) -> Vec<Row> {
    let mut rows: Vec<(u8, Row)> = server
        .into_iter()
        .map(|action| (server_rank(&action), Row::Server(Box::new(action))))
        .chain(
            eslint
                .into_iter()
                .map(|fix| (eslint_rank(&fix), Row::Eslint(fix))),
        )
        .collect();
    rows.sort_by_key(|(rank, _)| *rank);
    rows.into_iter().map(|(_, row)| row).collect()
}

fn item(row: &Row) -> CodeActionItem {
    match row {
        Row::Server(action) => code_action_item(action),
        // All of ESLint's are quick fixes, as in VS Code.
        Row::Eslint(fix) => CodeActionItem {
            title: fix.title.clone().into(),
            kind: CodeActionKind::QuickFix,
            preferred: fix.preferred,
            disabled: None,
        },
    }
}

/// Which of ESLint's rows the settings allow
/// (`eslint.codeAction.disableRuleComment`, `eslint.codeAction.showDocumentation`).
fn eslint_options(cx: &gpui_kit::App) -> QuickFixOptions {
    let settings = config::settings(cx);
    let eslint = &settings.eslint;
    let comment = &eslint.disable_rule_comment;
    QuickFixOptions {
        disable: comment.enable.then_some(DisableComment {
            same_line: comment.location == EslintCommentLocation::SameLine,
            block: comment.comment_style == EslintCommentStyle::Block,
        }),
        documentation: eslint.show_documentation.enable,
    }
}

/// ESLint's rows for `selection` of `document`, from `report` (which read
/// the document's text as it is).
fn eslint_rows(
    report: &Report,
    path: &Path,
    document: &Entity<Document>,
    selection: &Range<usize>,
    cx: &gpui_kit::App,
) -> Vec<QuickFix> {
    let text = document.read(cx).text();
    let lines =
        saturate::<u32>(text.row_of(selection.start))..=saturate::<u32>(text.row_of(selection.end));
    report.quick_fixes(
        path,
        &text.to_string(),
        lines,
        selection.start,
        &eslint_options(cx),
    )
}

/// ⌘. and the lightbulb, in any window whose editors ask their file's server
/// ([`EditorRequests`]): the server's code actions and ESLint's quick fixes in one list.
pub(crate) trait QuickFixes: EditorRequests {
    /// The editors this window shows (the lightbulb of each).
    fn editors_shown(&self, cx: &App) -> Vec<Entity<Editor>>;

    /// Tells every editor whether its file has quick fixes: its server's code actions, or
    /// ESLint's (the lightbulb).
    fn refresh_offers(&mut self, cx: &mut Context<Self>) {
        for editor in self.editors_shown(cx) {
            let offered = self.quick_fix_offered(&editor, cx);
            editor.update(cx, |e, cx| e.set_code_actions_offered(offered, cx));
        }
    }

    /// Whether `editor`'s file has quick fixes: its server's code actions, or
    /// ESLint's (the lightbulb, Quick Fix… in the context menu).
    fn quick_fix_offered(&mut self, editor: &Entity<Editor>, cx: &mut Context<Self>) -> bool {
        if self.lsp_offers(editor, cx).code_actions {
            return true;
        }
        let path = editor
            .read(cx)
            .document()
            .read(cx)
            .path()
            .map(Path::to_path_buf);
        let Some(host) = self.host_of_editor(editor.entity_id(), cx) else {
            return false;
        };
        path.is_some_and(|path| {
            host.update(cx, |host, cx| host.eslint_of(&path, cx))
                .is_some()
        })
    }

    /// ⌘. or the lightbulb: asks the server and ESLint about `range` of
    /// `editor`, and lists their answers once both are in.
    fn quick_fixes_requested(
        &mut self,
        editor: &Entity<Editor>,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let document = editor.read(cx).document().clone();
        let (path, version) = {
            let document = document.read(cx);
            (document.path().map(Path::to_path_buf), document.version())
        };
        let Some(host) = self.host_of_editor(editor.entity_id(), cx) else {
            return;
        };
        let eslint = path
            .as_ref()
            .and_then(|path| host.update(cx, |host, cx| host.eslint_of(path, cx)));
        let server = match self.lsp_ask_code_actions(editor, range.clone(), cx) {
            Ok(ask) => Some(ask),
            Err(_) if eslint.is_some() => None,
            Err(NotAsked::NoServer) => {
                self.say(
                    Notification::info("No quick fixes for this file")
                        .message("They come from the file's language server and from ESLint."),
                    cx,
                );
                return;
            }
            Err(NotAsked::NoQuickFixes(name)) => {
                self.say(Notification::info(format!("{name} has no quick fixes")), cx);
                return;
            }
            Err(NotAsked::Failed) => return,
        };
        self.requests().quick_fixes.shown = None;
        let id = self.requests().quick_fixes.next;
        self.requests().quick_fixes.next += 1;

        let eslint_rows = match (eslint, &path) {
            (Some(found), Some(path)) => {
                let known = host
                    .read(cx)
                    .eslint_report(path, version)
                    .map(|report| eslint_rows(report, path, &document, &range, cx));
                match known {
                    Some(rows) => Some(rows),
                    // It has not read this text: now, and the list waits.
                    None if host.update(cx, |host, cx| {
                        host.eslint_read_now(&document, path, found, cx)
                    }) =>
                    {
                        None
                    }
                    None => Some(Vec::new()),
                }
            }
            _ => Some(Vec::new()),
        };

        let (asked_server, answer, server_actions) = match server {
            Some(ServerAsk {
                server,
                texts,
                answer,
            }) => {
                let executor = cx.background_executor().clone();
                let task = cx.spawn_in(window, async move |this, cx| {
                    let answer =
                        glint_lsp::within(answer, executor.timer(DEFINITION_TIMEOUT)).await;
                    let (actions, failed) = match answer {
                        Some(Ok(value)) => (features::code_actions(value), false),
                        _ => (Vec::new(), true),
                    };
                    this.update(cx, |this, cx| {
                        this.quick_fix_server_answered(id, actions, failed, cx)
                    })
                    .ok();
                });
                (Some((server, texts)), Some(task), None)
            }
            None => (None, None, Some(Vec::new())),
        };
        self.requests().quick_fixes.asked = Some(Asked {
            id,
            editor: editor.downgrade(),
            document: document.downgrade(),
            path,
            version,
            selection: range,
            eslint: eslint_rows,
            server: server_actions,
            server_failed: false,
            eslint_failed: false,
            asked_server,
            _answer: answer,
        });
        self.quick_fix_show(cx);
    }

    fn quick_fix_server_answered(
        &mut self,
        id: u64,
        actions: Vec<features::CodeAction>,
        failed: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(asked) = self.requests().quick_fixes.asked.as_mut() else {
            return;
        };
        if asked.id != id {
            return;
        }
        asked.server = Some(actions);
        asked.server_failed = failed;
        self.quick_fix_show(cx);
    }

    /// ESLint ended a run on `path` (`lint.rs`): a ⌘. waiting for it gets its
    /// rows, or none if it failed, was stopped, or read another text.
    fn quick_fix_linted(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(asked) = self.requests().quick_fixes.asked.as_ref() else {
            return;
        };
        if asked.eslint.is_some() || asked.path.as_deref() != Some(path) {
            return;
        }
        let (version, selection) = (asked.version, asked.selection.clone());
        let editor = asked.editor.upgrade().map(|editor| editor.entity_id());
        let Some(document) = asked
            .document
            .upgrade()
            .filter(|document| document.read(cx).version() == version)
        else {
            // The text moved on: the list would be about another one.
            self.requests().quick_fixes.asked = None;
            return;
        };
        let Some(host) = editor.and_then(|editor| self.host_of_editor(editor, cx)) else {
            return;
        };
        let host = host.read(cx);
        let (rows, failed) = match host.eslint_report(path, version) {
            Some(report) => (eslint_rows(report, path, &document, &selection, cx), false),
            // A run of this text is still to end.
            None if host.eslint_running(path) => return,
            None => (Vec::new(), true),
        };
        if let Some(asked) = self.requests().quick_fixes.asked.as_mut() {
            asked.eslint = Some(rows);
            asked.eslint_failed = failed;
        }
        self.quick_fix_show(cx);
    }

    /// Shows the list once the server and ESLint have both answered, if the
    /// text and the selection are still the ones asked about.
    fn quick_fix_show(&mut self, cx: &mut Context<Self>) {
        let ready = self
            .requests()
            .quick_fixes
            .asked
            .as_ref()
            .is_some_and(|asked| asked.eslint.is_some() && asked.server.is_some());
        if !ready {
            return;
        }
        let Some(asked) = self.requests().quick_fixes.asked.take() else {
            return;
        };
        let (Some(editor), Some(document)) = (asked.editor.upgrade(), asked.document.upgrade())
        else {
            return;
        };
        let moved = document.read(cx).version() != asked.version
            || editor.read(cx).selections().primary().range() != asked.selection;
        if moved {
            return;
        }
        let eslint = asked.eslint.unwrap_or_default();
        // With nothing to list, a source that never answered keeps it quiet:
        // "No quick fixes here" would claim it found none.
        let quiet = asked.server_failed || asked.eslint_failed;
        let rows = combined(asked.server.unwrap_or_default(), eslint);
        if rows.is_empty() {
            if !quiet {
                self.say(Notification::info("No quick fixes here"), cx);
            }
            return;
        }
        let items = rows.iter().map(item).collect();
        editor.update(cx, |e, cx| e.show_code_actions(items, cx));
        self.requests().quick_fixes.shown = Some(Shown {
            editor: editor.entity_id(),
            document: asked.document,
            path: asked.path,
            version: asked.version,
            server: asked.asked_server,
            rows,
        });
    }

    /// A row of the list was picked.
    fn quick_fix_chosen(
        &mut self,
        editor: &Entity<Editor>,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shown) = self.requests().quick_fixes.shown.take() else {
            return;
        };
        if shown.editor != editor.entity_id() {
            return;
        }
        let Shown {
            document,
            path,
            version,
            server,
            rows,
            ..
        } = shown;
        let Some(host) = self.host_of_editor(editor.entity_id(), cx) else {
            return;
        };
        match rows.into_iter().nth(index) {
            Some(Row::Server(action)) => {
                if let Some((server, texts)) = server {
                    self.lsp_run_code_action(host, server, texts, *action, window, cx);
                }
            }
            Some(Row::Eslint(fix)) => {
                self.eslint_quick_fix(host, document, path, version, fix, window, cx)
            }
            None => {}
        }
    }

    /// Makes ESLint's row `fix`, picked for `document` at `version`.
    #[allow(clippy::too_many_arguments)]
    fn eslint_quick_fix(
        &mut self,
        host: Entity<ProjectHost>,
        document: WeakEntity<Document>,
        path: Option<PathBuf>,
        version: u64,
        fix: QuickFix,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = document.upgrade() else {
            return;
        };
        // Its edits are of the text it was listed for.
        if document.read(cx).version() != version {
            return;
        }
        match fix.action {
            QuickFixAction::Edit(edits) => {
                let text = document.read(cx).text().to_string();
                let changes = ChangeSet::from_edits(edits.iter().map(|edit| {
                    let edit = edit.trimmed(&text);
                    (edit.range, edit.text)
                }));
                match changes {
                    Ok(changes) => {
                        document.update(cx, |document, cx| document.edit(changes, cx));
                    }
                    Err(error) => self.say(
                        Notification::error(format!("Cannot {}", fix.title))
                            .message(error.to_string()),
                        cx,
                    ),
                }
            }
            QuickFixAction::Open(page) => cx.open_url(&page),
            QuickFixAction::FixAll => {
                let Some(path) = path else {
                    return;
                };
                self.eslint_fix_all(host, &document, path, version, window, cx);
            }
        }
    }

    /// "Fix all auto-fixable problems": ESLint's safe fixes of the text
    /// (`--fix-dry-run`), made as one undo step, if the text is still the
    /// one it read.
    fn eslint_fix_all(
        &mut self,
        host: Entity<ProjectHost>,
        document: &Entity<Document>,
        path: PathBuf,
        version: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(found) = host.update(cx, |host, cx| host.eslint_of(&path, cx)) else {
            return;
        };
        let text = document.read(cx).text().to_string();
        let document = document.downgrade();
        self.requests().quick_fixes.fixing = Some(cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(async move { found.fix(&path, &text, &Cancel::default()) })
                .await;
            this.update(cx, |this, cx| {
                let Some(document) = document.upgrade() else {
                    return;
                };
                match result {
                    Ok(Some(fixed)) => {
                        if document.read(cx).version() == version {
                            document.update(cx, |document, cx| document.set_text(&fixed, cx));
                        }
                    }
                    Ok(None) => this.say(Notification::info("Nothing to fix"), cx),
                    Err(Error::Stopped) => {}
                    Err(Error::Failed(message)) => this.say(
                        Notification::warning("ESLint could not run").message(message),
                        cx,
                    ),
                }
            })
            .ok();
        }));
    }
}

impl QuickFixes for Workspace {
    fn editors_shown(&self, cx: &App) -> Vec<Entity<Editor>> {
        self.items_of::<glint_tabs::items::editor::EditorItem>(cx)
            .into_iter()
            .map(|item| item.read(cx).editor().clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(
        title: &str,
        kind: ActionKind,
        preferred: bool,
        disabled: bool,
    ) -> features::CodeAction {
        features::CodeAction {
            title: title.into(),
            kind,
            preferred,
            disabled: disabled.then(|| "not now".into()),
            edit: None,
            command: None,
            raw: serde_json::Value::Null,
        }
    }

    fn eslint(title: &str, preferred: bool, about_problem: bool) -> QuickFix {
        QuickFix {
            title: title.into(),
            preferred,
            about_problem,
            action: QuickFixAction::FixAll,
        }
    }

    /// The order of "One list with the language server".
    #[test]
    fn one_list_in_vscodes_order() {
        let rows = combined(
            vec![
                server("Change FIXME to TODO", ActionKind::QuickFix, true, false),
                server("Add missing import", ActionKind::QuickFix, false, false),
                server("Cannot now", ActionKind::QuickFix, false, true),
                server("Extract function", ActionKind::Refactor, false, false),
                server("Organize imports", ActionKind::Source, false, false),
                server("Run", ActionKind::Other, false, false),
            ],
            vec![
                eslint("Fix this prefer-const problem", true, true),
                eslint("Use `unknown` (no-explicit-any)", false, true),
                eslint("Disable prefer-const for this line", false, false),
                eslint("Fix all auto-fixable problems", false, false),
            ],
        );
        let titles: Vec<String> = rows.iter().map(|row| item(row).title.to_string()).collect();
        assert_eq!(
            titles,
            [
                "Change FIXME to TODO",
                "Fix this prefer-const problem",
                "Add missing import",
                "Use `unknown` (no-explicit-any)",
                "Disable prefer-const for this line",
                "Fix all auto-fixable problems",
                "Extract function",
                "Organize imports",
                "Run",
                "Cannot now",
            ]
        );
        let eslint_row = item(&rows[1]);
        assert!(eslint_row.preferred && eslint_row.kind == CodeActionKind::QuickFix);
    }
}
