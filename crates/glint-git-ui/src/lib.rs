//! # glint-git-ui
//!
//! Git in the window, over `glint-tools`' shared parts: the Git tool, a commit, and the diff with
//! its review comments and findings.
//!
//! | Module | View | Input | Events |
//! |---|---|---|---|
//! | [`git`] | [`git::GitTool`]: branch + one sync button, commit box (⌘↵) + amend, Staged / Unstaged with checkboxes on the left, stashes, history | `set_repository`, `apply_events` | `OpenDiff { path, staged }`, `OpenFile`, `ShowCommit { oid, preview }`, `Committed`, `RepositoryChanged` |
//! | [`git::commit`] | [`git::commit::CommitView`]: one commit — message, author, date, parents, id (copy); changed files beside a read-only diff of the selected one | repository + commit id | `ShowCommit` (a parent), `OpenFile`, `ModeChanged` |
//! | [`diff`] | [`diff::DiffView`]: read-only diff, inline (one number column) or side by side, syntax + word highlights, folds, hunk navigation | `set_texts(old, new, path)` | `StageHunk`, `UnstageHunk`, `RevertHunk` (with a ready patch), `ModeChanged` |
//!
//! The chats and Changes (`glint-agent-ui`) stand on this crate and are not named here.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

// GPUI derive macros (`IntoElement`, `Action`) emit `gpui::` paths.
extern crate gpui_kit as gpui;

pub mod diff;
pub mod git;

use glint_tools::ToolCommand;
use gpui_kit::App;

/// Binds the default keys of Git, a commit and the diff. Call after `glint_tools::init`.
pub fn init(cx: &mut App) {
    let platform = glint_theme::platform(cx);
    cx.bind_keys(git::key_bindings(platform));
    cx.bind_keys(git::commit::key_bindings(platform));
    cx.bind_keys(diff::key_bindings(platform));
}

/// Commands that must work while the commit message has the keyboard: they are bound in the plain
/// context of the Git tool, not in `"Git && !Input"`.
const INPUT_SAFE: &[&str] = &["git.commit", "glint.git.generateCommitMessage"];

/// Every command of Git and the diff, with the key context to bind it in, as
/// [`glint_tools::commands`] lists the tools'.
pub fn commands() -> Vec<ToolCommand> {
    [
        (
            git::command_actions(),
            git::KEY_CONTEXT,
            git::BINDING_CONTEXT,
        ),
        (
            git::commit::command_actions(),
            git::commit::KEY_CONTEXT,
            git::commit::KEY_CONTEXT,
        ),
        (
            diff::command_actions(),
            diff::KEY_CONTEXT,
            diff::KEY_CONTEXT,
        ),
    ]
    .into_iter()
    .flat_map(|(actions, plain, guarded)| {
        actions.into_iter().map(move |(id, action)| ToolCommand {
            id,
            action,
            context: if INPUT_SAFE.contains(&id) {
                plain
            } else {
                guarded
            },
        })
    })
    .collect()
}
