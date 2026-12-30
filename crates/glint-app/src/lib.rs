//! # glint-app
//!
//! The Glint IDE shell: window, title bar, islands, tab strips and splits, the ⌘K
//! CommandPopup, keymap dispatch, live settings, the terminal, the info bar,
//! notifications, persistence and the native menu bar. Binaries: `glint` (the IDE)
//! and `glint-shot` (headless PNG scenes of the whole app).
//!
//! | Module | What it does |
//! |---|---|
//! | [`app`] | Bootstrap ([`app::init`], [`app::run`]), windows, app-level actions, CLI targets |
//! | [`keymap_bridge`], [`command_lists`] | `keymap.json` + VS Code `when` clauses → GPUI key bindings, and every crate's commands |
//! | [`workspace`] | [`workspace::Workspace`]: islands, panes, splits, focus rules, persistence |
//! | [`menus`] | The macOS menu bar |
//! | [`brand`] | The app icon (Dock, ⌘Tab) and the About panel |
//!
//! What the window is made of is in crates of its own: `glint_base` (settings, saved state,
//! commands, the contract of a tab), `glint_extensions_ui`, `glint_pickers`, `glint_project_host`
//! and `glint_tabs`.
//!
//! ## Running
//!
//! ```text
//! cargo run -p glint-app -- <dir|file>               # the IDE (binary `Glint`)
//! cargo run -p glint-shot -- <out-dir>  # headless PNGs of every scene
//! GLINT_TIMING=1 Glint <dir>                            # print startup / popup latency
//! ```
//!
//! ## How the editor and the tools are wired in
//!
//! - **Editor tabs.** [`glint_tabs::items::editor::EditorItem`] puts `glint_editor::Editor` behind
//!   [`glint_base::item::TabItem`]; the workspace keeps one `Document` per path
//!   ([`glint_tabs::items::editor::Documents`]) shared by splits, maps settings onto
//!   `EditorOptions` (re-applied on every configuration change, per language), calls
//!   `Document::check_disk` on watcher batches and window activation, turns
//!   conflicts and failed saves into notifications (Reload / Keep Mine), and feeds
//!   the git gutter ([`glint_tabs::items::editor::GitGutter`]: `HEAD` text from glint-project,
//!   `diff_hunks` on the background executor, debounced after edits).
//! - **Tools.** [`glint_tabs::items::tools`] adapts every glint-tools view (Files, Git, Search,
//!   Structure, Problems, diffs, welcome, onboarding, settings) and translates its
//!   events into [`glint_base::item::ItemEvent`]s and workspace [`glint_base::item::Request`]s (diff tabs and
//!   hunk patches, renames, the active editor's selection, settings files). The
//!   workspace feeds Structure from the active editor and Search with unsaved
//!   buffers.
//! - **Commands and keys.** [`command_lists`] registers the
//!   workspace, editor, terminal and tool actions (tools with one context predicate
//!   per command); glint-settings registers every id with its title, category and
//!   VS Code key; [`keymap_bridge`] binds `keymap.json` in each owner context. The
//!   editor sets the `when` keys (`editorHasSelection`, `findWidgetVisible`,
//!   `editorLangId`, …) on its key context; the native Edit menu is routed to the
//!   focused editor, terminal or text field.
//!
//! Items report back through [`glint_base::item::ItemEvent`]s (open a file, title/dirty
//! changed, status changed, close me, notify, requests), so tools never reach into
//! the shell.
//!
//! Contracts worth knowing when plugging in:
//! - Positions (`ItemEvent::OpenPath`, `TabItem::navigate_to`, `OutlineEntry`) are
//!   0-based lines and **byte** columns within the line, like glint-text `Point`s.
//! - User closes go through `Pane::close_item` (asks `TabItem::close_confirmation`
//!   for dirty items); every close emits `PaneEvent::ItemClosed` (the keyboard, ⇧⌘T history).
//! - Each crate's `KEY_CONTEXT` must be set on the focused element of its views;
//!   `when` identifiers other than the focus keys (e.g. `editorHasSelection`)
//!   are plain key-context identifiers the owning view must add itself.

#![warn(missing_docs)]

// GPUI derive macros (`Action`, `IntoElement`) emit `gpui::` paths.
extern crate gpui_kit as gpui;

pub mod agents;
pub mod app;
pub mod assets;
pub mod attention;
pub mod awake;
pub mod brand;
pub mod child_chats;
pub mod command_lists;
pub mod crash_notice;
pub mod fonts;
pub mod hosting;
pub mod http;
pub mod keymap_bridge;
pub mod layout;
pub mod locale;
pub mod loops;
pub mod menus;
mod notices;
pub mod open_panel;
pub mod os_notifications;
pub mod perf_log;
pub mod task_news;
pub mod timing;
pub mod workspace;
pub mod youtrack;
pub mod zoom;

pub use app::{LaunchTarget, init, open_window, run};
pub use assets::AppAssets;
pub use workspace::{Workspace, WorkspaceOptions};
