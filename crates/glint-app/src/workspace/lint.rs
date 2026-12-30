//! Linters in the window: what a folder's linters say, shown in Problems and in the status bar.
//! They run on the folder's host ([`glint_project_host::project_host::lint`]).

use std::collections::HashMap;
use std::path::Path;

use glint_editor::Document;
use glint_lint::Finding;
use gpui_kit::{Context, Entity, EntityId, Window};

use super::Workspace;
use glint_base::item::TabItem as _;
use glint_base::notifications::Notification;
use glint_project_host::project_host::lint::{LintShared, LinterStatus};
use glint_tabs::items::editor::EditorItem;
use glint_tabs::items::tools::ProblemsItem;

/// A window's part of linting.
#[derive(Default)]
pub(super) struct LintWindow {
    /// Linters run although the workspace keeps no state (tests, screenshots): a host it
    /// opens later is told too.
    pub(super) unattended: bool,
    /// The findings each Problems tool shows.
    shown: HashMap<EntityId, u64>,
    /// What the folder's linters said ([`LintShared`], the host's).
    pub(super) shared: LintShared,
}

// ----- the window's side -----

impl Workspace {
    /// Whether linters may run here: smart mode and `glint.lint.enabled` are
    /// on, a project is open and its folder is trusted.
    pub fn lint_allowed(&mut self, cx: &mut Context<Self>) -> bool {
        self.folder
            .host
            .update(cx, |host, cx| host.lint_allowed(cx))
    }

    /// Lets linters run in a workspace that keeps no state (tests,
    /// screenshots): they stay off there otherwise.
    pub fn lint_unattended(&mut self, cx: &mut Context<Self>) {
        self.tooling.lint.unattended = true;
        self.folder
            .host
            .update(cx, |host, cx| host.lint_unattended(cx));
    }

    /// Everything said about `path`, by every linter.
    pub fn lint_findings(&self, path: &Path) -> Vec<Finding> {
        self.tooling.lint.shared.borrow().of(path)
    }

    /// Gives every Problems tool the findings, if it shows older ones (a tool
    /// opened later gets them when its tab is shown).
    pub(super) fn show_problems(&mut self, cx: &mut Context<Self>) {
        let tools = self.items_of::<ProblemsItem>(cx);
        // The Problems tools show the folder in front.
        let host = self.folder.host.clone();
        let generation = host.read(cx).lint.generation;
        self.tooling
            .lint
            .shown
            .retain(|id, _| tools.iter().any(|tool| tool.entity_id() == *id));
        let stale: Vec<_> = tools
            .into_iter()
            .filter(|tool| self.tooling.lint.shown.get(&tool.entity_id()) != Some(&generation))
            .collect();
        if stale.is_empty() {
            return;
        }
        let all = host.read(cx).problems();
        for tool in stale {
            self.tooling.lint.shown.insert(tool.entity_id(), generation);
            let view = tool.read(cx).tool().clone();
            let all = all.clone();
            view.update(cx, |view, cx| view.set_diagnostics(all, cx));
        }
    }

    /// The linters of `path`, as far as they are known, with what they are
    /// doing (the status bar).
    pub fn linters_of(&self, path: &Path, cx: &Context<Self>) -> Vec<LinterStatus> {
        self.host_of_path(path, cx).read(cx).linters_of(path, cx)
    }

    /// The names of the active file's linters ("ESLint · Biome"), if it has
    /// any; one its project configures that Glint installs and that is
    /// installed nowhere says so: "Ruff (not installed: Extensions › Glint)".
    pub fn active_linters(&self, cx: &Context<Self>) -> Option<String> {
        let path = self.active_item(cx)?.project_path(cx)?;
        self.host_of_path(&path, cx)
            .read(cx)
            .linters_line(&path, cx)
    }
}

impl Workspace {
    /// Whether any linter is running.
    pub fn is_linting(&self) -> bool {
        !self.tooling.lint.shared.borrow().running.is_empty()
    }

    /// "Lint: Run Linters": looks for the linters again and lints every open
    /// file.
    pub fn run_linters(&mut self, cx: &mut Context<Self>) {
        if !self.lint_allowed(cx) {
            self.notify(
                Notification::info("Linters are off").message(
                    "They run in a trusted folder, with \"glint.smartMode\" and \
                         \"glint.lint.enabled\" on.",
                ),
                cx,
            );
            return;
        }
        self.folder.host.update(cx, |host, cx| host.lint_reset(cx));
    }

    /// "Lint: Fix All Auto-Fixable Problems": the active file's text with its
    /// linters' safe fixes.
    pub fn fix_all(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor(cx) else {
            return;
        };
        let document = editor.read(cx).document(cx);
        self.host_of_document(&document, cx)
            .update(cx, |host, cx| host.fix_document(&document, false, cx));
    }

    /// The host fixed `document` as it was saved: this window saves it, if it shows it.
    pub(super) fn save_fixed(
        &mut self,
        document: &Entity<Document>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = self
            .items_of::<EditorItem>(cx)
            .into_iter()
            .find(|editor| editor.read(cx).document(cx) == *document);
        if let Some(editor) = editor {
            editor
                .update(cx, |editor, cx| editor.save(window, cx))
                .detach();
        }
    }
}
