//! # glint-tools
//!
//! The tool views that live in Glint islands, each a GPUI entity
//! (`Render + Focusable + EventEmitter<…>`) built from explicit inputs (a
//! `glint_project::Project` or repository, texts, symbols, diagnostics, paths)
//! that reports what the user wants through typed events. Tools never reach
//! into each other, the editor or the app.
//!
//! | Module | View | Input | Events |
//! |---|---|---|---|
//! | [`files`] | [`files::FilesTool`]: virtualized tree, git decorations, keyboard + type-to-select, inline create/rename, delete with confirm, context menu | `set_project`, `apply_events`, `set_git_status` | `OpenFile { path, preview }`, `Created`, `Renamed`, `Deleted`, `OpenFolder`, `CloneRepository` |
//! | [`search`] | [`search::SearchTool`]: streaming, cancellable project search grouped by file; replace in files with preview + confirm | `set_root`, `set_buffers`, `set_query` | `OpenAt { path, range, preview }`, `FilesReplaced` |
//! | [`structure`] | [`structure::StructureTool`]: outline tree with kind badges, filter, follow-caret | `set_outline(symbols, caret)`, `set_active` | `RevealRange { range, name_range }` |
//! | [`actions`] | [`actions::ActionsTool`]: GitHub Actions — the current branch's runs and the workflows, a run's jobs and steps | `set_model` | `SignIn`, `Refresh`, `OpenUrl`, `LoadJobs`, `LoadWorkflowRuns`, `OpenLog { run, job, step }`: `Rerun`, `RerunFailedJobs`, `Cancel`, `RunWorkflow`, `StopAskingBeforeCancel` |
//! | [`problems`] | [`problems::ProblemsTool`]: diagnostics grouped by file, severity counters/filters | `set_diagnostics` | `OpenAt { path, range, preview }` |
//! | [`welcome`] | [`welcome::WelcomeView`]: no-folder screen with actions and recent workspaces | `set_recent` | `OpenFolder`, `CloneRepository`, `NewFile`, `OpenSettings`, `OpenRecent` |
//! | [`onboarding`] | [`onboarding::OnboardingView`]: theme → import from another editor (preview, conflicts, keymap preset) → project | config dir, `detect(home)` | `ThemeSelected`, `Applied`, `Skipped`, `Finished`, … |
//! | [`settings_view`] | [`settings_view::SettingsView`]: settings UI generated from the JSON schema, User / Workspace | `SettingsPaths` | `SettingChanged`, `OpenSettingsJson` |
//!
//! Everything blocking (git, directory listings, search, import planning,
//! replace, syntax parsing for diffs) runs on the GPUI background executor.
//!
//! ## Setup
//!
//! ```ignore
//! gpui_kit::application().with_assets(glint_tools::Assets).run(|cx| {
//!     gpui_kit::init(cx);
//!     glint_theme::init(cx);
//!     glint_ui::init(cx);
//!     glint_tools::init(cx); // default key bindings in every tool context
//!     // …
//! });
//! ```
//!
//! [`Assets`] is `glint_ui::Assets` plus the extra Lucide icons the tools use;
//! pass it instead of `glint_ui::Assets`.
//!
//! ## Commands, contexts and keys
//!
//! Each module has a `KEY_CONTEXT` (`"Files"`, `"Search"`, `"Structure"`,
//! `"Problems"`, `"Welcome"`, `"Onboarding"`, `"SettingsEditor"`), `command_actions()` (command id → GPUI action) and
//! `key_bindings(platform)` (default keys per platform). [`commands`] lists every command with
//! the context predicate to bind it in and a palette title; list navigation
//! (`list.focusDown`, `list.select`, …) is one shared set of actions in
//! [`list`], bound per tool with `"<Context> && !Input"` so text fields keep
//! their keys.
//!
//! ```ignore
//! for command in glint_tools::commands() {
//!     // keymap.json gives the key for `command.id`; GPUI wants a context predicate.
//!     let key = keymap.primary_keys(command.id);
//!     bind(key, command.action, command.context);
//! }
//! ```
//!
//! ## Example
//!
//! ```ignore
//! use glint_tools::files::{FilesEvent, FilesTool};
//! let files = cx.new(|cx| FilesTool::new(window, cx));
//! files.update(cx, |files, cx| files.set_project(Some(project.clone()), cx));
//! cx.subscribe(&files, |workspace, _, event: &FilesEvent, cx| match event {
//!     FilesEvent::OpenFile { path, preview } => workspace.open(path, *preview, cx),
//!     _ => {}
//! }).detach();
//! ```
//!
//! Headless PNGs of every view, Git and the diff too (dark + light, realistic data from
//! a temp git repository): `cargo run -p glint-git-ui --example tools-gallery -- <out-dir>`.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

// GPUI derive macros (`IntoElement`, `Action`) emit `gpui::` paths.
extern crate gpui_kit as gpui;

pub mod actions;
pub mod agents;
pub mod assets;
pub mod attach;
pub mod common;
pub mod dialog;
pub mod errors;
pub mod files;
pub mod list;
pub mod onboarding;
pub mod problems;
pub mod remote_file;
pub mod search;
pub mod settings_view;
pub mod structure;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod test_support;
pub mod ui;
pub mod welcome;

pub use assets::Assets;
pub use common::{TextPosition, TextRange};

use gpui_kit::{Action, App};

/// Binds the default keys of every tool (see each module's `key_bindings`).
/// Call after `gpui_kit::init`, `glint_theme::init` and `glint_ui::init`.
pub fn init(cx: &mut App) {
    bind_default_keys(cx);
}

/// Binds the default keys of every tool in its key context, as the application's
/// platform has them.
pub fn bind_default_keys(cx: &mut App) {
    let platform = glint_theme::platform(cx);
    cx.bind_keys(files::key_bindings(platform));
    cx.bind_keys(search::key_bindings(platform));
    cx.bind_keys(structure::key_bindings(platform));
    cx.bind_keys(problems::key_bindings(platform));
    cx.bind_keys(welcome::key_bindings(platform));
    cx.bind_keys(onboarding::key_bindings(platform));
    cx.bind_keys(settings_view::key_bindings(platform));
    cx.bind_keys(actions::key_bindings(platform));
}

/// One command of a tool: id, action, where to bind it.
#[derive(Debug)]
pub struct ToolCommand {
    /// Stable command id (VS Code's where one exists).
    pub id: &'static str,
    /// The GPUI action the tool handles.
    pub action: Box<dyn Action>,
    /// GPUI key-context predicate to bind it in (e.g. `"Files && !Input"`).
    pub context: &'static str,
}

/// Commands that must work while a text field of the tool has focus (they are
/// bound in the plain tool context instead of `"<Context> && !Input"`).
const INPUT_SAFE: &[&str] = &[
    "toggleSearchCaseSensitive",
    "toggleSearchWholeWord",
    "toggleSearchRegex",
    "search.action.replaceAll",
    "search.action.cancel",
    "outline.focusFilter",
    "problems.action.focusFilter",
];

type CommandSource = (
    fn() -> Vec<(&'static str, Box<dyn Action>)>,
    &'static str,
    &'static str,
);

/// Every command of every tool, with the context predicate to bind it in.
/// List navigation ids appear once per list tool.
pub fn commands() -> Vec<ToolCommand> {
    let sources: [CommandSource; 8] = [
        (
            files::command_actions,
            files::KEY_CONTEXT,
            files::BINDING_CONTEXT,
        ),
        (
            search::command_actions,
            search::KEY_CONTEXT,
            search::BINDING_CONTEXT,
        ),
        (
            structure::command_actions,
            structure::KEY_CONTEXT,
            structure::BINDING_CONTEXT,
        ),
        (
            problems::command_actions,
            problems::KEY_CONTEXT,
            problems::BINDING_CONTEXT,
        ),
        (
            actions::command_actions,
            actions::KEY_CONTEXT,
            actions::BINDING_CONTEXT,
        ),
        (
            welcome::command_actions,
            welcome::KEY_CONTEXT,
            welcome::KEY_CONTEXT,
        ),
        (
            onboarding::command_actions,
            onboarding::KEY_CONTEXT,
            onboarding::KEY_CONTEXT,
        ),
        (
            settings_view::command_actions,
            settings_view::KEY_CONTEXT,
            settings_view::KEY_CONTEXT,
        ),
    ];
    let mut out = Vec::new();
    for (actions, plain, guarded) in sources {
        for (id, action) in actions() {
            out.push(ToolCommand {
                id,
                action,
                context: if INPUT_SAFE.contains(&id) {
                    plain
                } else {
                    guarded
                },
            });
        }
    }
    out
}
