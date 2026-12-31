//! Rendering of the workspace: title bar, islands with resize gutters and splits,
//! info bar, title-bar popovers and the ⌘K popup overlay.

use std::path::PathBuf;

use glint_kit::button::Button;
use glint_ui::Says as _;
use glint_ui::picker::PickerOverlay;
use glint_ui::{
    Breadcrumbs, IconButton, IconButtonSize, IconName, InfoBar, InfoItem, Island, KeyChord,
    TitleBar, icon,
};
use gpui_kit::base::Selectable as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Div, DragMoveEvent, Entity,
    ExternalPaths, Hsla, InteractiveElement, IntoElement, KeyContext, MouseButton, ParentElement,
    Pixels, Render, SharedString, StatefulInteractiveElement, Styled, TestSupportExt as _, Window,
    div, prelude::FluentBuilder as _, px,
};

use super::markdown_preview::Placement;
use super::split::{Axis, Direction, Member};
use crate::layout::{self, GAP, SPLIT_MIN};
use glint_work::host::work_asks::{
    WorkPickers as _, WorkRunner as _, WorkSending as _, WorkTasks as _, WorkYouTrack as _,
};

use super::integration::EditCommand;
use super::{IslandRef, Overlay, Workspace};
use glint_base::actions::*;
use glint_base::config;
use glint_base::github::RowCommand;
use glint_base::item::display_path;
use glint_base::tools::{Dock, ToolId};
use glint_l10n::tr;
use glint_pickers::branches::BranchStart;
use glint_pickers::popup::PopupMode;
use glint_pickers::status_picker::{StatusChoice, StatusMenu};

/// Drag payload of a panel gutter.
#[derive(Clone, Copy, Debug)]
pub struct DraggedDockGutter(pub Dock);

/// Drag payload of an editor split gutter.
#[derive(Clone, Debug)]
pub struct DraggedSplitGutter {
    path: Vec<usize>,
    ix: usize,
}

struct EmptyDrag;

impl Render for EmptyDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// An island as a cached view: a frame caused by one island (a caret blink, a
/// terminal tick) reuses the others' layout and paint instead of rebuilding the
/// whole window (GPUI re-renders a cached view only when it or a child notified).
fn cached(pane: &Entity<super::pane::Pane>) -> impl IntoElement {
    pane.clone()
        .cached(gpui_kit::StyleRefinement::default().size_full())
}

fn with_key(label: &str, command: &str, cx: &App) -> SharedString {
    config::label_with_key(label, command, cx)
}

/// ⚡'s tooltip from its parts, in a project window and the Agents window alike: the file's language
/// server (the server, the program that runs and where it comes from, and its state), its linters,
/// and its formatter.
pub(crate) fn code_intel_text(
    server: Option<String>,
    linters: Option<String>,
    formatter: Option<String>,
) -> String {
    let linters = match linters {
        Some(names) => format!("Linters of this file: {names}"),
        None => "Linters: none for this file".to_string(),
    };
    let formatter = match formatter {
        Some(formatter) => format!("Formatter: {formatter}"),
        None => "Formatter: none for this file".to_string(),
    };
    let linters = format!("{linters}\n{formatter}");
    match server {
        Some(server) => format!("Language server: {server}\n{linters}"),
        None => linters,
    }
}

/// The title bar's robot: Chats in front, every project's chats, with the number of chats that wait
/// for the person in any project (not drawn while none do). The number is the chats' own state, the
/// one their tabs' "!" shows.
fn render_agents_button(cx: &mut App) -> AnyElement {
    let t = glint_theme::theme(cx).clone();
    let waiting = glint_agent_ui::agent::chats_list::chats(cx)
        .read(cx)
        .waiting();
    let locale = glint_ui::locale(cx);
    let button = IconButton::new("title-agents", IconName::Bot)
        .size(IconButtonSize::TitleBar)
        .tooltip(with_key(tr!(locale, "Chats"), "glint.agents.showChats", cx))
        .on_click(|_, window, cx| {
            window.dispatch_action(Box::new(glint_base::actions::ShowChats), cx)
        });
    div()
        .debug_selector(|| "title-agents".into())
        .child(glint_ui::count_badge(waiting, t.status.warning, button))
        .into_any_element()
}

impl Workspace {
    /// The title bar's word about updates: how far a download is, then "Update"
    /// (shadcn's small primary button) once the new version is installed and a
    /// restart runs it. Nothing the rest of the time.
    fn render_update_status(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use glint_base::updater::Status;
        let t = glint_theme::theme(cx);
        let progress = |text: String| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .mr(px(6.))
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.muted)
                .child(icon(IconName::ArrowDownToLine, px(14.), t.text.muted))
                .child(text)
                .into_any_element()
        };
        match glint_base::updater::status(cx) {
            Status::Quiet => None,
            Status::Downloading { percent, .. } => Some(progress(format!("Updating · {percent}%"))),
            Status::Installing { .. } => Some(progress("Updating…".into())),
            Status::Ready { version } => {
                let tooltip: SharedString = format!("Restart to update to Glint {version}").into();
                Some(
                    // The kit's primary `Button` as it draws itself. The press is the
                    // button's, not a drag of the window, and leaves the focus alone.
                    glint_ui::style::keeps_focus(
                        Button::new("title-update")
                            .primary()
                            .xsmall()
                            .icon(IconName::ArrowDownToLine)
                            .label("Update")
                            .says(tooltip)
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.stop_propagation();
                                glint_base::updater::restart_to_update(cx);
                            })),
                    )
                    .mr(px(6.))
                    .into_any_element(),
                )
            }
        }
    }

    fn render_traffic_lights(&self) -> impl IntoElement {
        // As macOS 26 draws them: 14pt, 9pt apart, then the bar's margin.
        let light = |hex: u32| {
            div()
                .size(px(14.))
                .rounded_full()
                .bg(Hsla::from(gpui_kit::rgb(hex)))
        };
        div()
            .flex()
            .flex_none()
            .gap(px(9.))
            .mr(glint_ui::style::sizes::TRAFFIC_LIGHT_TRAILING)
            .child(light(0xFF5F57))
            .child(light(0xFEBC2E))
            .child(light(0x28C840))
    }

    fn render_title_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let fake = self.options.fake_traffic_lights;
        let has_project = self.project.is_some();
        // The panel toggles: a window without a folder has its panels too once a tab is open (Chats
        // is in every window).
        let has_panels = has_project || !self.shows_welcome(cx);
        let platform = glint_theme::platform(cx);
        let mut bar = TitleBar::new().traffic_light_space(!fake);
        if let Some(chrome) = self.options.chrome {
            bar = bar.chrome(chrome);
        }
        // The window's own buttons (Linux): closing asks about unsaved changes.
        let workspace = cx.entity().downgrade();
        bar = bar.on_window_control(move |control, window, cx| {
            workspace
                .update(cx, |ws, cx| ws.window_control(control, window, cx))
                .ok();
        });
        if fake {
            bar = bar.left(self.render_traffic_lights());
        }
        if !platform.is_mac() {
            // No menu bar of the system's here: the menus open from this button.
            bar = bar
                .left(
                    IconButton::new("title-menu", IconName::Menu)
                        .icon_selector("title-menu")
                        .size(IconButtonSize::TitleBar)
                        .toggled(self.popups.overlay == Some(Overlay::AppMenu))
                        .tooltip("Menu")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_title_menu(Overlay::AppMenu, window, cx)
                        })),
                )
                .left(TitleBar::separator());
        }
        if has_panels {
            // The panel toggles' names, in the person's language.
            let locale = glint_ui::locale(cx);
            for (id, dock, command, name) in [
                (
                    "toggle-left",
                    Dock::Left,
                    "workbench.action.toggleSidebarVisibility",
                    tr!(locale, "Left panel"),
                ),
                (
                    "toggle-bottom",
                    Dock::Bottom,
                    "workbench.action.togglePanel",
                    tr!(locale, "Bottom panel"),
                ),
                (
                    "toggle-right",
                    Dock::Right,
                    "workbench.action.toggleAuxiliaryBar",
                    tr!(locale, "Right panel"),
                ),
            ] {
                // A panel hidden by a maximized island shows as closed; clicking it
                // restores the layout.
                let open = self.docks[dock.index()].open && !self.is_covered(IslandRef::Dock(dock));
                bar = bar.left(
                    IconButton::panel_toggle(id, dock.side(), open)
                        .tooltip(with_key(name, command, cx))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.toggle_dock(dock, window, cx)
                        })),
                );
            }
            bar = bar.left(TitleBar::separator()).left(
                IconButton::new("title-tools", IconName::LayoutGrid)
                    .size(IconButtonSize::TitleBar)
                    .tooltip(with_key("Tools", "glint.showTools", cx))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_popup(PopupMode::Tools, "", window, cx)
                    })),
            );
            bar = bar.left(render_agents_button(cx));
            bar = bar.center(self.render_workspace_title(cx));
        } else {
            bar = bar.left(render_agents_button(cx));
        }

        // Right cluster.
        if let Some(update) = self.render_update_status(cx) {
            bar = bar.right(update);
        }
        if let Some(project) = &self.project {
            let status = project.read(cx).index_status();
            if let glint_project::IndexStatus::Indexing { files } = status {
                bar = bar.right(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .mr(px(6.))
                        .max_w(px(200.))
                        .text_size(t.font.ui_size_sm)
                        .text_color(t.text.muted)
                        .child(glint_ui::spinner(px(14.), t.text.muted, cx))
                        .child(format!("Indexing · {files} files")),
                );
            }
        }
        // What a language server is busy with (rust-analyzer loads and
        // indexes the workspace for a while).
        if let Some(activity) = self.lsp_activity() {
            bar = bar.right(
                div()
                    .id("title-lsp-activity")
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .mr(px(6.))
                    .max_w(px(280.))
                    .overflow_hidden()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.muted)
                    .child(glint_ui::spinner(px(14.), t.text.muted, cx))
                    .child(div().truncate().child(activity)),
            );
        }
        let unread = self.notices.notifications.unread();
        // ⚡ and Go to File act on the window's own folder.
        if self.project.is_some() {
            bar = bar
                .right(
                    IconButton::new("title-code-intel", IconName::Zap)
                        .icon_selector("title-code-intel")
                        .size(IconButtonSize::TitleBar)
                        .tooltip(self.code_intel_tooltip(cx))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_popup(PopupMode::Actions, "Lint: ", window, cx)
                        })),
                )
                // No Run button until run configurations exist (fleet-ux-spec §7: no
                // buttons for features that do not exist yet); Run stays in Tools.
                .right(
                    IconButton::new("title-search", IconName::Search)
                        .size(IconButtonSize::TitleBar)
                        .tooltip(with_key(
                            "Search everywhere",
                            "workbench.action.quickOpen",
                            cx,
                        ))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_popup(PopupMode::All, "", window, cx)
                        })),
                );
        }
        bar = bar
            .right(crate::notices::bell(
                "title-bell",
                unread,
                self.popups.overlay == Some(Overlay::Notifications),
                with_key("Notifications", "glint.showNotifications", cx),
                cx.listener(|this, _, _, cx| this.toggle_overlay(Overlay::Notifications, cx)),
                cx,
            ))
            .right(
                IconButton::new("title-settings", IconName::Settings)
                    .icon_selector("title-settings")
                    .size(IconButtonSize::TitleBar)
                    .toggled(self.popups.overlay == Some(Overlay::SettingsMenu))
                    .tooltip(with_key("Settings", "workbench.action.openSettings", cx))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_title_menu(Overlay::SettingsMenu, window, cx)
                    })),
            );
        let _ = window;
        bar.into_any_element()
    }

    /// ⚡'s tooltip: what the active file's language server, linters and formatter are, from the
    /// host of the file's folder.
    pub fn code_intel_tooltip(&mut self, cx: &mut Context<Self>) -> String {
        let linters = self.active_linters(cx);
        let formatter = self.active_formatter(cx);
        let server = self.language_server_line(cx);
        code_intel_text(server, linters, formatter)
    }

    fn render_workspace_title(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        // The window's own folder, whatever tab is in front.
        let Some(project) = self.project.clone() else {
            return div().into_any_element();
        };
        let name = self.title_name(cx).unwrap_or_default();
        let project = project.read(cx);
        let git = project.git().clone();
        let has_repo = project.project().repository().is_some();
        let sync = {
            let mut parts = Vec::new();
            if git.ahead > 0 {
                parts.push(format!("↑{}", git.ahead));
            }
            if git.behind > 0 {
                parts.push(format!("↓{}", git.behind));
            }
            parts.join(" ")
        };
        // The kit's ghost `Button`s as they draw themselves; a press is theirs, not a
        // drag of the window, and leaves the focus alone.
        let name_button = glint_ui::style::keeps_focus(
            Button::new("workspace-name")
                .ghost()
                .small()
                .label(name)
                .dropdown_caret(true)
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.toggle_title_menu(Overlay::WorkspaceMenu, window, cx)
                })),
        );
        let branch = if has_repo {
            let (glyph, label) = if git.detached {
                (IconName::GitCommitHorizontal, git.head.unwrap_or_default())
            } else {
                (IconName::GitBranch, git.head.unwrap_or_else(|| "…".into()))
            };
            let label: String = if label.chars().count() > 28 {
                let head: String = label.chars().take(13).collect();
                let tail: String = label
                    .chars()
                    .rev()
                    .take(13)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                format!("{head}…{tail}")
            } else {
                label
            };
            glint_ui::style::keeps_focus(
                Button::new("workspace-branch")
                    .ghost()
                    .small()
                    .icon(glyph)
                    .label(label)
                    .children(self.render_actions_status(cx))
                    .when(!sync.is_empty(), |this| this.child(div().child(sync)))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.open_branch_picker(BranchStart::Checkout, window, cx)
                    })),
            )
            .into_any_element()
        } else {
            div()
                .text_color(t.text.faint)
                .text_size(t.font.ui_size)
                .child("No repository")
                .into_any_element()
        };
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .text_size(px(13.))
            .whitespace_nowrap()
            .child(name_button)
            .child(branch)
            .into_any_element()
    }

    fn render_info_bar(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let item = self.active_item(cx);
        let mut bar = self.with_usage_items(InfoBar::new(), window, cx);
        bar = self.panel_status_items(bar, window, cx);
        // Shown only while ⌘+ / ⌘− have changed the size; a click resets it.
        let zoom = crate::zoom::percent(cx);
        if zoom != 100 {
            bar = bar.item(
                InfoItem::new(format!("{zoom}%"))
                    .on_click("info-zoom", |_, _, cx| crate::zoom::reset(cx)),
            );
        }
        let t = glint_theme::theme(cx).clone();
        // Following the agent stopped on the person's own move, for a moment.
        if self.follow_stopped_note() {
            let locale = glint_ui::locale(cx);
            bar = bar.item(
                div()
                    .debug_selector(|| "info-follow-stopped".into())
                    .mr(px(6.))
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.muted)
                    .child(glint_l10n::tr!(locale, "Stopped following the agent")),
            );
        }
        // A worktree's file has no language servers here: the note says so, with Open in New
        // Window, where it has them all.
        if let Some(worktree) = self.active_worktree_file(cx) {
            bar = bar.item(
                div()
                    .id("info-worktree-lsp")
                    .debug_selector(|| "info-worktree-lsp".into())
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .mr(px(6.))
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.muted)
                    .child("No language servers in a worktree ·")
                    .child(
                        div().debug_selector(|| "info-worktree-open".into()).child(
                            glint_kit::link::Link::new("info-worktree-open")
                                .inline(true)
                                .child("Open in New Window")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_workspace(worktree.clone(), window, cx)
                                })),
                        ),
                    ),
            );
        }
        let Some(item) = item else {
            return self.with_version_item(bar, cx).into_any_element();
        };
        let status = item.status(cx);
        if let Some(path) = item.status_path(cx) {
            // A guest's file is shown from its own folder.
            let base = item
                .breadcrumb_root(cx)
                .or_else(|| self.folder_of_path(&path, cx));
            let rel = display_path(&path, base.as_deref());
            bar = bar.left(Breadcrumbs::from_path(&rel).symbols(status.symbols.clone()));
        }
        // What the linter says where the caret is (the worst, if several):
        // its first line; a click goes to Problems.
        if let Some(editor) = self.active_editor(cx) {
            let editor = editor.read(cx);
            let head = editor.editor().read(cx).selections().primary().head;
            let document = editor.document(cx);
            let said = document
                .read(cx)
                .diagnostics()
                .iter()
                .filter(|d| d.range.start <= head && head <= d.range.end)
                .min_by_key(|d| d.severity as u8)
                .map(|d| {
                    (
                        d.severity,
                        d.message.lines().next().unwrap_or_default().to_string(),
                    )
                });
            if let Some((severity, mut message)) = said {
                if message.chars().count() > 90 {
                    message = message.chars().take(89).collect::<String>() + "…";
                }
                let tone = match severity {
                    glint_editor::Severity::Error => glint_ui::Tone::Error,
                    glint_editor::Severity::Warning => glint_ui::Tone::Warning,
                    _ => glint_ui::Tone::Info,
                };
                bar = bar.item(InfoItem::new(message).dot(tone).on_click(
                    "info-problem",
                    cx.listener(|this, _, window, cx| {
                        this.focus_tool(ToolId::Problems, window, cx)
                    }),
                ));
            }
        }
        // Who changed the caret's line: a click opens the commit, the pointer shows its card.
        if let Some(editor) = self.active_editor(cx) {
            let status = editor.read(cx).blame_status(cx);
            if let Some((label, commit)) = status {
                let card = commit.clone().map(|commit| {
                    glint_tabs::items::editor::EditorItem::blame_card(&editor, commit, cx)
                });
                // A line not committed yet has no commit to open: no click.
                let entry = match commit {
                    Some(commit) => InfoItem::new(label).on_click(
                        "info-blame",
                        cx.listener(move |this, _, window, cx| {
                            this.open_commit(
                                &commit.oid,
                                glint_base::item::OpenMode::Permanent,
                                window,
                                cx,
                            );
                        }),
                    ),
                    None => InfoItem::new(label),
                };
                // Where the item was drawn: its card opens above the bar, not over it.
                let drawn: std::rc::Rc<std::cell::Cell<Option<gpui_kit::Bounds<Pixels>>>> =
                    std::rc::Rc::default();
                let record = drawn.clone();
                bar = bar.item(
                    div()
                        .id("info-blame-card")
                        .debug_selector(|| "info-blame-card".into())
                        .test_support()
                        .relative()
                        .child(
                            gpui_kit::canvas(
                                move |bounds, _, _| record.set(Some(bounds)),
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .size_full(),
                        )
                        .when_some(card, |this, card| {
                            this.hoverable_tooltip(move |window, cx| {
                                let pointer = window.mouse_position().y;
                                let room = drawn.get().map_or(px(0.), |bounds| {
                                    glint_project_host::blame::room_below_card(
                                        bounds.top(),
                                        pointer,
                                    )
                                });
                                let card = card(window, cx);
                                cx.new(|_| glint_project_host::blame::AboveTheBar::new(card, room))
                                    .into()
                            })
                        })
                        .child(entry),
                );
            }
        }
        if let Some((line, column)) = status.cursor {
            let label = match status.selection {
                Some(n) if n > 0 => format!("{line}:{column} ({n} chars)"),
                _ => format!("{line}:{column}"),
            };
            bar = bar.item(InfoItem::new(label).on_click(
                "info-cursor",
                cx.listener(|this, _, window, cx| {
                    this.toggle_popup(PopupMode::GoTo, ":", window, cx)
                }),
            ));
        }
        // Each opens its menu, as in VS Code: the indentation, the encoding,
        // the end of line.
        let menus = [
            (status.indent, "info-indent", StatusMenu::Indentation),
            (status.encoding, "info-encoding", StatusMenu::Encoding),
            (status.line_ending, "info-eol", StatusMenu::LineEnding),
        ];
        for (value, id, menu) in menus {
            let Some(value) = value else { continue };
            bar = bar.item(InfoItem::new(value).on_click(
                id,
                cx.listener(move |this, _, window, cx| this.open_status_picker(menu, window, cx)),
            ));
        }
        // The linters of the file: "ESLint", "Clippy…" while it builds, a dot
        // when one could not run. A click lists what they can do.
        if let Some(path) = item.project_path(cx) {
            let linters = self.linters_of(&path, cx);
            if !linters.is_empty() {
                let label = linters
                    .iter()
                    .map(|status| {
                        let project = status.linter.scope() == glint_lint::Scope::Project;
                        if status.running && project {
                            format!("{}…", status.linter.name())
                        } else {
                            status.linter.name().to_string()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" · ");
                let failed = linters.iter().any(|status| status.failed.is_some());
                let mut entry = InfoItem::new(label);
                if failed {
                    entry = entry.dot(glint_ui::Tone::Warning);
                }
                bar = bar.item(entry.on_click(
                    "info-linters",
                    cx.listener(|this, _, window, cx| {
                        this.toggle_popup(PopupMode::Actions, "Lint: ", window, cx)
                    }),
                ));
            }
        }
        if let Some(language) = status.language {
            bar = bar.item(InfoItem::new(language).emphasized().on_click(
                "info-language",
                cx.listener(|this, _, window, cx| this.open_language_picker(window, cx)),
            ));
        }
        self.with_version_item(bar, cx).into_any_element()
    }

    /// `bar` with the version item at its end, when it is shown. Every signed-in agent account's
    /// limits at the bar's left end, unless `workbench.statusBar.usage` is off; a click opens the
    /// usage popover.
    fn with_usage_items(&self, bar: InfoBar, window: &Window, cx: &mut Context<Self>) -> InfoBar {
        use glint_agent_ui::agent::usage as chat_usage;
        if !config::settings(cx).workbench.status_bar_usage {
            return bar;
        }
        let items = chat_usage::bar_items(
            &chat_usage::usage(cx),
            &glint_tools::agents::profiles(cx),
            &glint_tools::agents::default_names(cx),
            chat_usage::mode(cx),
            std::time::SystemTime::now(),
            glint_ui::locale(cx),
        );
        if items.is_empty() {
            return bar;
        }
        let narrow = window.viewport_size().width < px(chat_usage::BAR_ITEMS_NARROW_BELOW);
        let this = cx.entity().downgrade();
        let on_open_change =
            move |shown: Option<chat_usage::Shown>, _: &mut Window, cx: &mut App| {
                this.update(cx, |this, cx| this.show_usage_of(shown, cx))
                    .ok();
            };
        let this = cx.entity().downgrade();
        let on_profiles: chat_usage::OpenProfiles = std::rc::Rc::new(move |window, cx| {
            this.update(cx, |this, cx| {
                this.set_usage_open(false, cx);
                this.run_command("glint.agent.profiles.open", window, cx);
            })
            .ok();
        });
        bar.lead(chat_usage::status_bar_usage(
            &items,
            narrow,
            self.popups.usage_open.as_ref(),
            on_open_change,
            on_profiles,
            cx,
        ))
    }

    /// Opens or closes the status bar's usage popover; opening asks every account when the numbers
    /// are old. `true` shows every account.
    pub fn set_usage_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.show_usage_of(open.then_some(glint_agent_ui::agent::usage::Shown::All), cx);
    }

    /// Opens the status bar's usage popover on every account or on one, or closes it
    /// (`None`); opening asks every account when the numbers are old.
    fn show_usage_of(
        &mut self,
        shown: Option<glint_agent_ui::agent::usage::Shown>,
        cx: &mut Context<Self>,
    ) {
        if shown.is_some() && self.popups.usage_open.is_none() {
            glint_agent_ui::agent::usage::ask_if_due(cx.active_window().is_some(), true, cx);
        }
        self.popups.usage_open = shown;
        cx.notify();
    }

    fn with_version_item(&self, bar: InfoBar, cx: &mut Context<Self>) -> InfoBar {
        // The tasks' agents at work, only while one works; a click opens the board.
        let (working, limit) = self.agents_working();
        // Another Glint's agents at work on this computer; a click opens the host page.
        let bar = match crate::hosting::state(cx).status_item(glint_ui::locale(cx)) {
            Some(label) => bar.item(InfoItem::new(label).on_click(
                "info-hosted-agents",
                cx.listener(|this, _, window, cx| this.open_host_page(window, cx)),
            )),
            None => bar,
        };
        // With another machine set up, one count per machine; a click opens the Machines page.
        let bar = if let Some(label) = self.machines_status(cx) {
            bar.item(InfoItem::new(label).on_click(
                "info-agents-working",
                cx.listener(|this, _, window, cx| this.open_machines(None, window, cx)),
            ))
        } else if working > 0 {
            let locale = glint_ui::locale(cx);
            let label = format!(
                "{} · {}",
                glint_l10n::trn!(locale, working, "{n} agent working", "{n} agents working"),
                glint_l10n::tr!(locale, "limit {limit}", limit = limit)
            );
            bar.item(InfoItem::new(label).on_click(
                "info-agents-working",
                cx.listener(|this, _, window, cx| this.open_board(window, cx)),
            ))
        } else {
            bar
        };
        match self.render_version_item(cx) {
            Some(version) => bar.item(version),
            None => bar,
        }
    }

    /// The last item of the info bar: Glint's version, the release notes one
    /// click away, and a dot while an installed update waits for a restart
    /// (`workbench.statusBar.version`).
    fn render_version_item(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let item = glint_base::updater::status_version(cx)?;
        let t = glint_theme::theme(cx).clone();
        let active = self.release_notes_active(cx);
        let tooltip = item.tooltip.clone();
        let button = Button::new("info-version")
            .ghost()
            .xsmall()
            .selected(active)
            .child(glint_tabs::items::release_notes::sparkle(px(12.), cx))
            .child(item.label)
            .when(item.waiting.is_some(), |this| {
                this.child(
                    div()
                        .size(px(6.))
                        .flex_none()
                        .rounded_full()
                        .bg(t.accent.primary),
                )
            })
            .says(tooltip)
            .on_click(|_, _, cx| glint_base::updater::show_release_notes(cx));
        // The status bar keeps the editor's focus, as VS Code's does.
        Some(
            glint_ui::style::keeps_focus(button)
                .debug_selector(|| "info-version".into())
                .into_any_element(),
        )
    }

    fn render_gutter(
        &self,
        id: SharedString,
        vertical: bool,
        drag: GutterDrag,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let group = SharedString::from(format!("{id}-group"));
        let line = div()
            .absolute()
            .bg(t.border.focus)
            .rounded_full()
            .invisible()
            .group_hover(group.clone(), |s| s.visible())
            .map(|this| {
                if vertical {
                    this.top(px(4.)).bottom(px(4.)).left(px(3.)).w(px(2.))
                } else {
                    this.left(px(4.)).right(px(4.)).top(px(3.)).h(px(2.))
                }
            });
        let base = div()
            .id(id)
            .group(group)
            .relative()
            .flex_none()
            .map(|this| {
                if vertical {
                    this.w(px(GAP)).h_full().cursor_col_resize()
                } else {
                    this.h(px(GAP)).w_full().cursor_row_resize()
                }
            })
            .child(line);
        match drag {
            GutterDrag::Dock(dock) => base
                .on_drag(DraggedDockGutter(dock), |_, _, _, cx| cx.new(|_| EmptyDrag))
                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                    if event.click_count() == 2 {
                        this.reset_dock_size(dock, cx);
                    }
                }))
                .test_support()
                .into_any_element(),
            GutterDrag::Split(payload) => base
                .on_drag(payload, |_, _, _, cx| cx.new(|_| EmptyDrag))
                .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                    if event.click_count() == 2 {
                        this.equalize_splits(cx);
                    }
                }))
                .test_support()
                .into_any_element(),
        }
    }

    fn render_member(
        &self,
        member: &Member,
        path: Vec<usize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match member {
            Member::Pane(id) => match self.panes.get(id) {
                Some(pane) => div().size_full().child(cached(pane)).into_any_element(),
                None => div().size_full().into_any_element(),
            },
            Member::Split {
                axis,
                members,
                flexes,
            } => {
                let horizontal = *axis == Axis::Horizontal;
                let flexes_owned = flexes.clone();
                let my_path = path.clone();
                let mut container = div()
                    .id(SharedString::from(format!("split-{path:?}")))
                    .size_full()
                    .flex()
                    .when(!horizontal, |this| this.flex_col())
                    .on_drag_move::<DraggedSplitGutter>(cx.listener(
                        move |this, event: &DragMoveEvent<DraggedSplitGutter>, _, cx| {
                            let drag = event.drag(cx).clone();
                            if drag.path != my_path {
                                return;
                            }
                            let bounds = event.bounds;
                            let position = event.event.position;
                            let (pos, start, len) = if horizontal {
                                (position.x, bounds.origin.x, bounds.size.width)
                            } else {
                                (position.y, bounds.origin.y, bounds.size.height)
                            };
                            if let Some((fraction, min)) = split_fraction(
                                &flexes_owned,
                                drag.ix,
                                f32::from(pos - start),
                                f32::from(len),
                            ) {
                                this.resize_split(&drag.path, drag.ix, fraction, min, cx);
                            }
                        },
                    ));
                for (ix, (child, flex)) in members.iter().zip(flexes.iter()).enumerate() {
                    if ix > 0 {
                        let payload = DraggedSplitGutter {
                            path: path.clone(),
                            ix: ix - 1,
                        };
                        container = container.child(self.render_gutter(
                            format!("split-gutter-{path:?}-{ix}").into(),
                            horizontal,
                            GutterDrag::Split(payload),
                            cx,
                        ));
                    }
                    let mut child_path = path.clone();
                    child_path.push(ix);
                    container = container.child(
                        div()
                            .flex_grow(*flex)
                            .flex_shrink(1.)
                            .flex_basis(px(0.))
                            .min_w_0()
                            .min_h_0()
                            .child(self.render_member(child, child_path, cx)),
                    );
                }
                container.into_any_element()
            }
        }
    }

    fn render_islands(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let viewport = window.viewport_size();
        let size = (f32::from(viewport.width), f32::from(viewport.height));
        if let Some(island) = self.maximized {
            let pane = match island {
                IslandRef::Editor(id) => self.panes.get(&id).cloned(),
                IslandRef::Dock(dock) => Some(self.docks[dock.index()].pane.clone()),
            };
            if let Some(pane) = pane {
                return div()
                    .flex_1()
                    .min_h_0()
                    .px(px(GAP))
                    .child(cached(&pane))
                    .into_any_element();
            }
        }
        let mut geometry = self.panel_geometry();
        if self.project.is_none() {
            // A window without a folder (a tab opened from the welcome page) keeps the panels that
            // have tools, Chats among them (every window has it); its empty panels stay out of the
            // way.
            for dock in Dock::ALL {
                let state = &self.docks[dock.index()];
                if state.pane.read(cx).is_empty() && state.pending.is_empty() {
                    geometry[dock.index()].open = false;
                }
            }
        }
        let resolved = layout::resolve(size, geometry);
        let dock_view = |dock: Dock, extent: f32, vertical: bool| {
            let pane = self.docks[dock.index()].pane.clone();
            div()
                .flex_none()
                .map(|this| {
                    if vertical {
                        this.w(px(extent)).h_full()
                    } else {
                        this.h(px(extent)).w_full()
                    }
                })
                .child(cached(&pane))
        };
        let mut center_column = div().flex_1().min_w_0().h_full().flex().flex_col().child(
            div()
                .flex_1()
                .min_h_0()
                .child(self.render_member(&self.center, Vec::new(), cx)),
        );
        if let Some(height) = resolved.bottom {
            center_column = center_column
                .child(self.render_gutter(
                    "gutter-bottom".into(),
                    false,
                    GutterDrag::Dock(Dock::Bottom),
                    cx,
                ))
                .child(dock_view(Dock::Bottom, height, false));
        }
        let mut row = div()
            .id("islands")
            .flex_1()
            .min_h_0()
            .flex()
            .px(px(GAP))
            .on_drag_move::<DraggedDockGutter>(cx.listener(
                move |this, event: &DragMoveEvent<DraggedDockGutter>, _, cx| {
                    let dock = event.drag(cx).0;
                    let position = event.event.position;
                    let size = layout::drag_size(
                        dock,
                        (f32::from(position.x), f32::from(position.y)),
                        size,
                    );
                    this.set_dock_size(dock, size, cx);
                },
            ));
        if let Some(width) = resolved.left {
            row = row
                .child(dock_view(Dock::Left, width, true))
                .child(self.render_gutter(
                    "gutter-left".into(),
                    true,
                    GutterDrag::Dock(Dock::Left),
                    cx,
                ));
        }
        row = row.child(center_column);
        if let Some(width) = resolved.right {
            row = row
                .child(self.render_gutter(
                    "gutter-right".into(),
                    true,
                    GutterDrag::Dock(Dock::Right),
                    cx,
                ))
                .child(dock_view(Dock::Right, width, true));
        }
        row.into_any_element()
    }

    /// A window without a folder: the welcome page, or the setup in its place
    /// until it is done or skipped.
    fn render_welcome(&self) -> AnyElement {
        let island = Island::new("welcome-island").header(false).size_full();
        let island = match &self.start.setup {
            Some(setup) => island.child(setup.item.clone()),
            None => island.child(self.start.welcome.clone()),
        };
        div()
            .flex_1()
            .min_h_0()
            .px(px(GAP))
            .pb(px(GAP))
            .child(island)
            .into_any_element()
    }

    // ----- popovers -----

    fn render_overlay(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let overlay = self.popups.overlay?;
        let content = match overlay {
            // Drawn over this one, see `render_notification_center`.
            Overlay::Notifications => None,
            _ => Some(self.render_title_menu(window, cx)?),
        };
        Some(
            div()
                .id("overlay-layer")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(
                    div()
                        .id("overlay-backdrop")
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.popups.overlay = None;
                                cx.notify();
                            }),
                        ),
                )
                .children(content)
                .into_any_element(),
        )
    }

    /// The bell's list, when it is open, in the window's corner. Its rows keep the buttons that
    /// still have something to do.
    ///
    /// What is around it is always drawn: closed with the keyboard in it, the list is told by it
    /// (`list_focus`). It has no size, so a press on the list's words does not bring the keyboard
    /// there.
    fn render_notification_center(&self, cx: &mut Context<Self>) -> Div {
        let open = self.popups.overlay == Some(Overlay::Notifications);
        let list = open.then(|| {
            let offers = |button: &_, cx: &App| self.offers_notice_button(button, cx);
            crate::notices::list(&self.notices.notifications, offers, cx).child(
                div()
                    .absolute()
                    .size_0()
                    .track_focus(&self.notices.in_list_focus),
            )
        });
        div()
            .absolute()
            .top_0()
            .right_0()
            .size_0()
            .track_focus(&self.notices.list_focus)
            .children(list)
    }

    fn render_language_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.language_picker()?.clone();
        let workspace = cx.entity().downgrade();
        Some(
            PickerOverlay::new(picker)
                .on_dismiss(move |window, cx| {
                    workspace
                        .update(cx, |this, cx| this.close_language_picker(window, cx))
                        .ok();
                })
                .into_any_element(),
        )
    }

    fn render_theme_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.theme_picker()?.clone();
        let workspace = cx.entity().downgrade();
        Some(
            PickerOverlay::new(picker)
                .on_dismiss(move |window, cx| {
                    workspace
                        .update(cx, |this, cx| this.close_theme_picker(window, cx))
                        .ok();
                })
                .into_any_element(),
        )
    }

    fn render_extensions_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.extensions_picker()?.clone();
        let workspace = cx.entity().downgrade();
        Some(
            PickerOverlay::new(picker)
                .on_dismiss(move |window, cx| {
                    workspace
                        .update(cx, |this, cx| this.close_extensions_picker(window, cx))
                        .ok();
                })
                .into_any_element(),
        )
    }

    fn render_agents_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.agents_picker()?.clone();
        let workspace = cx.entity().downgrade();
        Some(
            PickerOverlay::new(picker)
                .on_dismiss(move |window, cx| {
                    workspace
                        .update(cx, |this, cx| this.close_agents_picker(window, cx))
                        .ok();
                })
                .into_any_element(),
        )
    }

    fn render_mcp_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.mcp_picker_entity()?;
        let workspace = cx.entity().downgrade();
        Some(
            PickerOverlay::new(picker)
                .on_dismiss(move |window, cx| {
                    workspace
                        .update(cx, |this, cx| this.close_mcp_servers(window, cx))
                        .ok();
                })
                .into_any_element(),
        )
    }

    fn render_profiles_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.profiles_picker()?;
        let workspace = cx.entity().downgrade();
        Some(
            PickerOverlay::new(picker)
                .on_dismiss(move |window, cx| {
                    workspace
                        .update(cx, |this, cx| this.close_profiles(window, cx))
                        .ok();
                })
                .into_any_element(),
        )
    }

    fn render_locations_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.locations_picker()?.clone();
        let workspace = cx.entity().downgrade();
        Some(
            PickerOverlay::new(picker)
                .on_dismiss(move |window, cx| {
                    workspace
                        .update(cx, |this, cx| this.close_locations_picker(window, cx))
                        .ok();
                })
                .into_any_element(),
        )
    }

    fn render_snippet_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.snippet_picker()?.clone();
        let workspace = cx.entity().downgrade();
        Some(
            PickerOverlay::new(picker)
                .on_dismiss(move |window, cx| {
                    workspace
                        .update(cx, |this, cx| this.close_snippet_picker(window, cx))
                        .ok();
                })
                .into_any_element(),
        )
    }

    fn render_status_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.status_picker()?.clone();
        let workspace = cx.entity().downgrade();
        Some(
            PickerOverlay::new(picker)
                .on_dismiss(move |window, cx| {
                    workspace
                        .update(cx, |this, cx| this.close_status_picker(window, cx))
                        .ok();
                })
                .into_any_element(),
        )
    }

    fn render_branch_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.popups.branch_picker.as_ref()?.picker.clone();
        let workspace = cx.entity().downgrade();
        Some(
            PickerOverlay::new(picker)
                .on_dismiss(move |window, cx| {
                    workspace
                        .update(cx, |this, cx| this.close_branch_picker(window, cx))
                        .ok();
                })
                .into_any_element(),
        )
    }

    fn render_popup(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.popups.popup.as_ref()?.picker.clone();
        let workspace = cx.entity().downgrade();
        Some(
            PickerOverlay::new(picker)
                .on_dismiss(move |window, cx| {
                    workspace
                        .update(cx, |this, cx| this.close_popup(window, cx))
                        .ok();
                })
                .into_any_element(),
        )
    }
}

enum GutterDrag {
    Dock(Dock),
    Split(DraggedSplitGutter),
}

/// The fraction of the member pair `ix`/`ix + 1` that member `ix` gets when the
/// pointer is `offset` pixels into a split of `length` pixels; with the minimum
/// fraction. `None` for invalid input.
pub fn split_fraction(flexes: &[f32], ix: usize, offset: f32, length: f32) -> Option<(f32, f32)> {
    if ix + 1 >= flexes.len() || length <= 0. {
        return None;
    }
    let n = flexes.len() as f32;
    let total: f32 = flexes.iter().sum();
    if total <= 0. {
        return None;
    }
    let available = (length - GAP * (n - 1.)).max(1.);
    let start: f32 = flexes[..ix].iter().sum::<f32>() / total * available + ix as f32 * GAP;
    let pair = (flexes[ix] + flexes[ix + 1]) / total * available;
    if pair <= 0. {
        return None;
    }
    let first = offset - start - GAP / 2.;
    let min = (SPLIT_MIN / pair).min(0.45);
    Some(((first / pair).clamp(0., 1.), min))
}

/// A project window shows its notifications as toasts and in the bell's list, drawn as the
/// Agents window's are ([`crate::notices`]).
impl crate::notices::ShowsNotifications for Workspace {
    fn notification_list(&mut self) -> &mut glint_base::notifications::Notifications {
        &mut self.notices.notifications
    }

    fn toasts(&mut self) -> &mut crate::notices::Toasts {
        &mut self.notices.toasts
    }

    fn notification_button(
        &mut self,
        _id: u64,
        action: &glint_base::notifications::NotificationAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.press_notice_button(action, window, cx);
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The performance log measures the frame from here.
        crate::perf_log::frame_started();
        if crate::timing::first_render() {
            crate::timing::mark("first render");
            window.on_next_frame(|_, cx| {
                crate::timing::first_frame();
                crate::menus::install_once(cx);
                if crate::timing::exit_after_first_frame() {
                    cx.quit();
                } else if let Some(after) = crate::timing::exit_after() {
                    cx.spawn(async move |cx| {
                        cx.background_executor().timer(after).await;
                        if crate::timing::enabled() {
                            eprintln!("[glint] GLINT_EXIT_AFTER_SECS elapsed, quitting");
                        }
                        cx.update(|cx| cx.dispatch_action(&Quit));
                    })
                    .detach();
                }
            });
        }
        // A chat's pull request is read only while it is in sight.
        self.sync_chats_in_sight(window, cx);
        let t = glint_theme::theme(cx).clone();
        let mut context = KeyContext::default();
        context.add(KEY_CONTEXT);
        let editor_open = self
            .active_item(cx)
            .is_some_and(|i| i.project_path(cx).is_some());
        if editor_open {
            context.add("editorIsOpen");
        }
        let welcome = self.shows_welcome(cx);
        let title_bar = self.render_title_bar(window, cx);
        let main = if welcome {
            self.render_welcome()
        } else {
            self.render_islands(window, cx)
        };
        let info_bar = (!welcome).then(|| self.render_info_bar(window, cx));
        self.sync_title_menu(window, cx);
        let overlay = self.render_overlay(window, cx);
        let notification_center = self.render_notification_center(cx);
        let editor_menu = self.render_editor_menu();
        let git_prompt = self.render_git_prompt();
        let github_sign_in = self.github_sign_in();
        let github_overlays = self.render_github_overlays(cx);
        let preview_picker = self.render_preview_picker(cx);
        let popup = self.render_popup(cx);
        let branch_picker = self.render_branch_picker(cx);
        let language_picker = self.render_language_picker(cx);
        let status_picker = self.render_status_picker(cx);
        let theme_picker = self.render_theme_picker(cx);
        let extensions_picker = self.render_extensions_picker(cx);
        let agents_picker = self.render_agents_picker(cx);
        let mcp_picker = self.render_mcp_picker(cx);
        let mcp_dialog = self.render_mcp();
        let profiles_picker = self.render_profiles_picker(cx);
        let snippet_picker = self.render_snippet_picker(cx);
        let locations_picker = self.render_locations_picker(cx);
        let formatter_picker = self.render_formatter_picker(cx);
        let locale_picker = self.render_locale_picker(cx);
        let extension_pick = self.render_extension_pick(cx);
        let link_page = self.render_link_page(cx);
        let machines = self.render_machines(cx);
        let clone_picker = self.render_clone_picker(cx);
        let work_picker = self.render_work_picker(cx);
        let youtrack_picker = self.render_youtrack_picker(cx);
        let youtrack_form = self.youtrack_form().cloned();
        let store_dialog = self.store_dialog().cloned();
        let new_task = self.render_new_task();
        let root = div().id("workspace");
        let root = self.locale_listeners(root, cx);
        let root = super::clone::clone_listeners(root, cx);
        let root = super::mcp::mcp_listeners(root, cx);
        let root = super::profiles::profiles_listeners(root, cx);
        let root = super::link_page::link_listeners(root, cx);
        let root = super::machines_page::machines_listeners(root, cx);
        let root = self.dev_tools_listeners(root, cx);
        let root = self.glint_extensions_listeners(root, cx);
        let root = self.extension_code_listeners(root, cx);
        let root = super::perf::perf_listeners(root, cx);
        let root = super::crash_notice::listeners(root, cx);
        let root = self
            .format_listeners(root, cx)
            .key_context(context)
            .track_focus(&self.focus)
            // ⌘ for the editors' links wherever the focus is.
            .on_modifiers_changed(cx.listener(
                |this, event: &gpui_kit::ModifiersChangedEvent, _, cx| {
                    this.links_modifiers(&event.modifiers, cx)
                },
            ))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.surface.canvas)
            .font_family(t.font.ui_family.clone())
            .text_size(t.font.ui_size)
            .text_color(t.text.secondary)
            .on_action(cx.listener(|this, _: &QuickOpen, window, cx| {
                this.toggle_popup(PopupMode::All, "", window, cx)
            }))
            .on_action(cx.listener(|this, _: &GoToAnything, window, cx| {
                this.toggle_popup(PopupMode::All, "", window, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowCommands, window, cx| {
                this.toggle_popup(PopupMode::Actions, "", window, cx)
            }))
            .on_action(cx.listener(|this, _: &GoToLine, window, cx| {
                this.toggle_popup(PopupMode::GoTo, ":", window, cx)
            }))
            .on_action(cx.listener(|this, _: &GoToSymbolInFile, window, cx| {
                this.toggle_popup(PopupMode::GoTo, "@", window, cx)
            }))
            .on_action(cx.listener(|this, _: &GoToSymbolInWorkspace, window, cx| {
                this.toggle_popup(PopupMode::GoTo, "#", window, cx)
            }))
            .on_action(cx.listener(|this, _: &FindInFiles, window, cx| {
                this.toggle_popup(PopupMode::Search, "", window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &NewUntitledFile, window, cx| this.new_untitled(window, cx)),
            )
            .on_action(cx.listener(|this, _: &SaveAs, window, cx| this.save_active_as(window, cx)))
            .on_action(cx.listener(|this, _: &RevertFile, window, cx| {
                this.run_notification_action(super::integration::REVERT_COMMAND, None, window, cx)
            }))
            .on_action(cx.listener(|this, _: &KeepLocalChanges, window, cx| {
                this.run_notification_action(super::integration::KEEP_COMMAND, None, window, cx)
            }))
            .on_action(cx.listener(|this, _: &Undo, window, cx| {
                this.route_edit(EditCommand::Undo, window, cx)
            }))
            .on_action(cx.listener(|this, _: &Redo, window, cx| {
                this.route_edit(EditCommand::Redo, window, cx)
            }))
            .on_action(cx.listener(|this, _: &Cut, window, cx| {
                this.route_edit(EditCommand::Cut, window, cx)
            }))
            .on_action(cx.listener(|this, _: &Copy, window, cx| {
                this.route_edit(EditCommand::Copy, window, cx)
            }))
            .on_action(cx.listener(|this, _: &Paste, window, cx| {
                this.route_edit(EditCommand::Paste, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectAll, window, cx| {
                this.route_edit(EditCommand::SelectAll, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowTools, window, cx| {
                this.toggle_popup(PopupMode::Tools, "", window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenRecent, window, cx| {
                this.toggle_title_menu(Overlay::WorkspaceMenu, window, cx)
            }))
            .on_action(cx.listener(|this, _: &CloseActiveItem, window, cx| {
                let (island, pane) = match this.island_pane(this.last_island) {
                    Some(pane) => (this.last_island, pane),
                    None => (
                        IslandRef::Editor(this.active_pane),
                        this.active_pane().clone(),
                    ),
                };
                let item = pane.read(cx).active_item().map(|i| i.item_id());
                match item {
                    Some(item) => {
                        pane.update(cx, |pane, cx| pane.close_item(item, cx));
                        this.focus_island(island, window, cx);
                    }
                    None => window.dispatch_action(Box::new(CloseWindow), cx),
                }
            }))
            .on_action(cx.listener(|this, _: &CloseAllItems, _, cx| {
                // Through the pane, so dirty items ask before closing.
                for id in this.center.panes() {
                    if let Some(pane) = this.panes.get(&id).cloned() {
                        let items: Vec<_> = pane
                            .read(cx)
                            .tabs()
                            .iter()
                            .map(|t| t.item.item_id())
                            .collect();
                        pane.update(cx, |pane, cx| {
                            for item in items {
                                pane.close_item(item, cx);
                            }
                        });
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &ReopenClosedItem, window, cx| {
                this.reopen_closed_item(window, cx)
            }))
            .on_action(cx.listener(|this, _: &ActivateNextItem, window, cx| {
                this.activate_relative(1, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ActivatePreviousItem, window, cx| {
                this.activate_relative(-1, window, cx)
            }))
            .on_action(cx.listener(|this, action: &ActivateItemAt, window, cx| {
                this.activate_item_at(action.index, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleLeftPanel, window, cx| {
                this.toggle_dock(Dock::Left, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleBottomPanel, window, cx| {
                this.toggle_bottom_panel(window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleRightPanel, window, cx| {
                this.toggle_dock(Dock::Right, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusFiles, window, cx| {
                this.focus_tool(ToolId::Files, window, cx)
            }))
            // Chats in every window: the Agents window's commands act here.
            .on_action(
                cx.listener(|this, _: &glint_base::actions::ShowChats, window, cx| {
                    this.show_chats(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &glint_base::actions::FindChats, window, cx| {
                    this.find_chats(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &glint_base::actions::NewChat, window, cx| {
                    this.new_chat_in_front(window, cx);
                }),
            )
            // The project's main chat.
            .on_action(
                cx.listener(|this, _: &glint_base::actions::ShowMainChat, window, cx| {
                    this.show_main_chat(window, cx);
                }),
            )
            .on_action(cx.listener(
                |this, _: &glint_base::actions::StartMainChatOver, window, cx| {
                    this.start_main_chat_over(None, window, cx)
                },
            ))
            .on_action(cx.listener(
                |this, _: &glint_base::actions::OpenProjectMemory, window, cx| {
                    this.open_project_memory(None, window, cx)
                },
            ))
            .on_action(
                cx.listener(|this, _: &glint_base::actions::NextChat, window, cx| {
                    this.step_chats(1, window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &glint_base::actions::PreviousChat, window, cx| {
                    this.step_chats(-1, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &FocusGit, window, cx| {
                this.focus_tool(ToolId::Git, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowGitHubActions, window, cx| {
                this.focus_tool(ToolId::Actions, window, cx)
            }))
            .on_action(cx.listener(|this, _: &GitHubSignIn, window, cx| {
                this.open_github_sign_in(window, cx)
            }))
            .on_action(cx.listener(|this, _: &GitHubSignOut, _, cx| this.sign_out_of_github(cx)))
            .on_action(
                cx.listener(|this, _: &RefreshGitHubActions, _, cx| {
                    this.refresh_github_actions(cx)
                }),
            )
            .on_action(cx.listener(|this, _: &OpenGitHubActionsInBrowser, _, cx| {
                this.open_github_actions_in_browser(cx)
            }))
            .on_action(cx.listener(|this, _: &RunGitHubWorkflow, window, cx| {
                this.run_github_workflow(window, cx)
            }))
            // The project's tasks.
            .on_action(
                cx.listener(|this, _: &glint_base::actions::FocusWork, window, cx| {
                    this.run_work_command("glint.work.focus", window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &glint_base::actions::ShowTask, window, cx| {
                    this.run_work_command("glint.work.showTask", window, cx);
                }),
            )
            .on_action(cx.listener(
                |this, _: &glint_base::actions::MakeTaskFromChat, window, cx| {
                    this.run_work_command("glint.work.makeTaskFromChat", window, cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &glint_base::actions::LinkChatToTask, window, cx| {
                    this.run_work_command("glint.work.linkChat", window, cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &glint_base::actions::UnlinkChatFromTask, window, cx| {
                    this.run_work_command("glint.work.unlinkChat", window, cx);
                },
            ))
            .on_action(
                cx.listener(|this, _: &glint_base::actions::OpenTaskFile, window, cx| {
                    this.run_work_command("glint.work.openTaskFile", window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &glint_base::actions::OpenBoard, window, cx| {
                    this.run_work_command("glint.work.openBoard", window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &glint_base::actions::NewWorkTask, window, cx| {
                    this.run_work_command("glint.work.newTask", window, cx);
                }),
            )
            .on_action(cx.listener(
                |this, _: &glint_base::actions::MoveToNextStage, window, cx| {
                    this.run_work_command("glint.work.moveToNextStage", window, cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &glint_base::actions::MoveToPreviousStage, window, cx| {
                    this.run_work_command("glint.work.moveToPreviousStage", window, cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &glint_base::actions::ApproveTaskPlan, window, cx| {
                    this.run_work_command("glint.work.approvePlan", window, cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &glint_base::actions::BackToResearch, window, cx| {
                    this.run_work_command("glint.work.backToResearch", window, cx);
                },
            ))
            .on_action(
                cx.listener(|this, _: &glint_base::actions::MergeTask, window, cx| {
                    this.run_work_command("glint.work.mergeTask", window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &glint_base::actions::SendTaskBack, window, cx| {
                    this.run_work_command("glint.work.sendBack", window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &glint_base::actions::StartWorkTask, window, cx| {
                    this.run_work_command("glint.work.startTask", window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &glint_base::actions::StopWorkTask, window, cx| {
                    this.run_work_command("glint.work.stopTask", window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &glint_base::actions::StartWorkLoop, window, cx| {
                    this.run_work_command("glint.work.startLoop", window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &glint_base::actions::CheckWorkLoop, window, cx| {
                    this.run_work_command("glint.work.checkNow", window, cx);
                }),
            )
            .on_action(cx.listener(
                |this, _: &glint_base::actions::TurnWorkLoopOff, window, cx| {
                    this.run_work_command("glint.work.turnLoopOff", window, cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &glint_base::actions::FixWorkTaskStep, window, cx| {
                    this.run_work_command("glint.work.fixTask", window, cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &glint_base::actions::RetryWorkTaskStep, window, cx| {
                    this.run_work_command("glint.work.retryStep", window, cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &glint_base::actions::OpenWorkTaskFixer, window, cx| {
                    this.run_work_command("glint.work.openFixer", window, cx);
                },
            ))
            .on_action(
                cx.listener(|this, _: &glint_base::actions::ChooseMachine, window, cx| {
                    this.run_work_command("glint.work.chooseMachine", window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &glint_base::actions::MoveTask, window, cx| {
                    this.run_work_command("glint.work.moveTask", window, cx);
                }),
            )
            .on_action(cx.listener(
                |this, _: &glint_base::actions::KeepAllLessons, window, cx| {
                    this.run_work_command("glint.work.keepAllLessons", window, cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &glint_base::actions::MoveFindingToTask, window, cx| {
                    this.run_work_command("glint.work.moveFindingToTask", window, cx);
                },
            ))
            .on_action(
                cx.listener(|this, _: &glint_base::actions::RestoreTasks, window, cx| {
                    this.run_work_command("glint.work.restoreTasks", window, cx);
                }),
            )
            .on_action(cx.listener(
                |this, _: &glint_base::actions::ConnectYouTrack, window, cx| {
                    this.run_work_command("glint.work.connectYouTrack", window, cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &glint_base::actions::DisconnectYouTrack, window, cx| {
                    this.run_work_command("glint.work.disconnectYouTrack", window, cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &glint_base::actions::TakeFromYouTrack, window, cx| {
                    this.run_work_command("glint.work.takeFromYouTrack", window, cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &glint_base::actions::UpdateFromYouTrack, window, cx| {
                    this.run_work_command("glint.work.updateFromYouTrack", window, cx);
                },
            ))
            .on_action(
                cx.listener(|this, _: &glint_base::actions::ConvertTasks, window, cx| {
                    this.run_work_command("glint.work.convertTasks", window, cx);
                }),
            )
            .on_action(cx.listener(
                |this, _: &glint_base::actions::MoveTasksIntoGlint, window, cx| {
                    this.run_work_command("glint.work.moveTasksIntoGlint", window, cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &glint_base::actions::KeepTasksFolder, window, cx| {
                    this.run_work_command("glint.work.keepTasksFolder", window, cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &glint_base::actions::RemoveDoneWorktrees, window, cx| {
                    this.run_work_command("glint.work.removeDoneWorktrees", window, cx);
                },
            ))
            .on_action(
                cx.listener(|this, _: &glint_base::actions::SetTaskStage, window, cx| {
                    this.run_work_command("glint.work.setStage", window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &glint_base::actions::ImportSpecs, window, cx| {
                    this.run_work_command("glint.work.importSpecs", window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &glint_base::actions::OpenLessons, window, cx| {
                    this.run_work_command("glint.work.openLessons", window, cx);
                }),
            )
            .on_action(cx.listener(
                |this, _: &glint_base::actions::RunScheduledNow, window, cx| {
                    this.run_work_command("glint.work.runNow", window, cx);
                },
            ))
            .on_action(
                cx.listener(|this, _: &glint_base::actions::PauseSchedule, window, cx| {
                    this.run_work_command("glint.work.pauseSchedule", window, cx);
                }),
            )
            .on_action(cx.listener(
                |this, _: &glint_base::actions::ResumeSchedule, window, cx| {
                    this.run_work_command("glint.work.resumeSchedule", window, cx);
                },
            ))
            .on_action(
                cx.listener(|this, _: &glint_base::actions::MakeRecurring, window, cx| {
                    this.run_work_command("glint.work.makeRecurring", window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &glint_base::actions::FilterWaiting, window, cx| {
                    this.run_work_command("glint.work.filterWaiting", window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &glint_base::actions::GroupListBy, window, cx| {
                    this.run_work_command("glint.work.groupBy", window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &glint_base::actions::MoveCardUp, window, cx| {
                    this.run_work_command("glint.work.moveUp", window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &glint_base::actions::MoveCardDown, window, cx| {
                    this.run_work_command("glint.work.moveDown", window, cx);
                }),
            )
            // A chat's dev servers, from the palette or a key.
            .on_action(cx.listener(|this, _: &StartDevServer, window, cx| {
                this.run_preview_command("glint.preview.start", window, cx)
            }))
            .on_action(cx.listener(|this, _: &StopDevServer, window, cx| {
                this.run_preview_command("glint.preview.stop", window, cx)
            }))
            .on_action(cx.listener(|this, _: &RestartDevServer, window, cx| {
                this.run_preview_command("glint.preview.restart", window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenDevServerInBrowser, window, cx| {
                this.run_preview_command("glint.preview.openInBrowser", window, cx)
            }))
            .on_action(cx.listener(|this, _: &SetUpPreview, window, cx| {
                this.run_preview_command("glint.preview.setUp", window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &RetryGitHubAction, _, cx| this.retry_github_action(cx)),
            )
            .on_action(cx.listener(|this, _: &OpenGitHubTokenSettings, _, cx| {
                this.open_github_token_settings(cx)
            }))
            .on_action(
                cx.listener(|this, _: &OpenStartedGitHubRun, _, cx| {
                    this.open_started_github_run(cx)
                }),
            )
            // GitHub Actions passes these on when it cannot act (signed out, no GitHub
            // remote, a sign-in that can only read): the workspace says why.
            .on_action(
                cx.listener(|this, _: &glint_tools::actions::RerunRun, _, cx| {
                    this.github_row_command(RowCommand::Rerun, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &glint_tools::actions::RerunFailedJobs, _, cx| {
                    this.github_row_command(RowCommand::RerunFailedJobs, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &glint_tools::actions::CancelRun, _, cx| {
                    this.github_row_command(RowCommand::Cancel, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &glint_tools::actions::RunWorkflow, _, cx| {
                    this.github_row_command(RowCommand::RunWorkflow, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &FocusProblems, window, cx| {
                this.focus_tool(ToolId::Problems, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &OpenAgentChat, window, cx| this.open_agent_chat(window, cx)),
            )
            .on_action(cx.listener(|this, _: &LintFixAll, window, cx| this.fix_all(window, cx)))
            .on_action(cx.listener(|this, _: &LintRun, _, cx| this.run_linters(cx)))
            .on_action(cx.listener(|this, _: &LspRestart, _, cx| this.lsp_restart(cx)))
            .on_action(cx.listener(|this, _: &AgentClaude, window, cx| {
                this.open_agent_chat_with(glint_agent::Agent::Claude, window, cx)
            }))
            .on_action(cx.listener(|this, _: &AgentCodex, window, cx| {
                this.open_agent_chat_with(glint_agent::Agent::Codex, window, cx)
            }))
            .on_action(cx.listener(|this, _: &AgentCursor, window, cx| {
                this.open_agent_chat_with(glint_agent::Agent::Cursor, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowAgents, window, cx| {
                this.open_agents_picker(glint_pickers::agents_picker::AgentsTab::Agents, window, cx)
            }))
            .on_action(cx.listener(|this, _: &AddAgent, window, cx| {
                this.open_agents_picker(
                    glint_pickers::agents_picker::AgentsTab::Registry,
                    window,
                    cx,
                )
            }))
            .on_action(cx.listener(|this, _: &NewTerminalChat, window, cx| {
                this.new_terminal_chat(window, cx)
            }))
            .on_action(cx.listener(|this, action: &UseAgent, window, cx| {
                this.use_agent(&action.agent, window, cx)
            }))
            .on_action(cx.listener(|this, action: &RemoveAgent, _, cx| {
                let name = glint_tools::agents::find(&action.agent, cx)
                    .map(|agent| agent.label().to_string())
                    .unwrap_or_else(|| action.agent.to_string());
                this.remove_agent(&action.agent, &name, cx)
            }))
            .on_action(
                cx.listener(|this, _: &FocusEditor, window, cx| this.focus_editor(window, cx)),
            )
            .on_action(cx.listener(|this, _: &DismissOverlays, window, cx| {
                if this.popups.overlay.is_some() {
                    this.popups.overlay = None;
                    cx.notify();
                } else if let Some(view) = this.active_file_view(cx)
                    && gpui_kit::Focusable::focus_handle(view.read(cx), cx)
                        .contains_focused(window, cx)
                    && view.read(cx).view().actions.is_some()
                {
                    view.update(cx, |view, cx| view.cancel_canvas(cx));
                } else if !this.notices.notifications.toasts().is_empty() {
                    this.notices.notifications.mark_all_read();
                    cx.notify();
                } else {
                    cx.propagate();
                }
                let _ = window;
            }))
            .on_action(cx.listener(|this, _: &SplitRight, window, cx| {
                this.split(Direction::Right, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowMarkdownPreview, window, cx| {
                this.show_markdown_preview(Placement::Here, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &ShowMarkdownPreviewToSide, window, cx| {
                    this.show_markdown_preview(Placement::ToSide, window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &ShowLockedMarkdownPreviewToSide, window, cx| {
                    this.show_markdown_preview(Placement::LockedToSide, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &ShowMarkdownSource, window, cx| {
                this.show_markdown_source(window, cx)
            }))
            .on_action(cx.listener(|this, _: &ReopenTextEditor, window, cx| {
                this.reopen_text_editor(window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleEditorType, window, cx| {
                this.toggle_editor_type(window, cx)
            }))
            .on_action(cx.listener(|this, _: &RetryFileView, _, cx| this.retry_file_view(cx)))
            .on_action(
                cx.listener(|this, _: &ToggleMarkdownPreviewLock, window, cx| {
                    this.toggle_markdown_preview_lock(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &SplitDown, window, cx| {
                this.split(Direction::Down, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &ToggleMaximize, window, cx| {
                    this.toggle_maximize(window, cx)
                }),
            )
            .on_action(cx.listener(|_, _: &ToggleFullScreen, window, _| window.toggle_fullscreen()))
            .on_action(cx.listener(|this, _: &ToggleWordWrap, _, cx| {
                // Relative to what the active editor shows: ⌥Z always flips it.
                let wrapping = this.active_editor(cx).is_some_and(|item| {
                    item.read(cx).editor().read(cx).options().soft_wrap
                        != glint_editor::SoftWrap::Off
                });
                glint_base::word_wrap::toggle(wrapping, cx);
            }))
            .on_action(
                cx.listener(|this, _: &ToggleTerminal, window, cx| {
                    this.toggle_terminal(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &FocusTerminal, window, cx| {
                this.focus_tool(ToolId::Terminal, window, cx)
            }))
            .on_action(cx.listener(|this, _: &NewTerminal, window, cx| {
                this.new_tool(ToolId::Terminal, None, window, cx)
            }))
            // The shells to pick from are rows of the Tools popup.
            .on_action(cx.listener(|this, _: &NewTerminalWithProfile, window, cx| {
                this.toggle_popup(PopupMode::Tools, "Terminal: ", window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &SelectDefaultTerminalProfile, window, cx| {
                    this.toggle_popup(PopupMode::Tools, "Default Terminal: ", window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &ToggleNotifications, _, cx| {
                this.toggle_overlay(Overlay::Notifications, cx)
            }))
            .on_action(cx.listener(|this, _: &ChangeLanguageMode, window, cx| {
                this.open_language_picker(window, cx)
            }))
            .on_action(cx.listener(|this, _: &ChangeIndentation, window, cx| {
                this.open_status_picker(StatusMenu::Indentation, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ChangeEol, window, cx| {
                this.open_status_picker(StatusMenu::LineEnding, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ChangeEncoding, window, cx| {
                this.open_status_picker(StatusMenu::Encoding, window, cx)
            }))
            .on_action(cx.listener(|this, _: &IndentUsingSpaces, window, cx| {
                this.open_status_picker(StatusMenu::IndentUsingSpaces, window, cx)
            }))
            .on_action(cx.listener(|this, _: &IndentUsingTabs, window, cx| {
                this.open_status_picker(StatusMenu::IndentUsingTabs, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ChangeTabDisplaySize, window, cx| {
                this.open_status_picker(StatusMenu::TabDisplaySize, window, cx)
            }))
            .on_action(cx.listener(|this, _: &DetectIndentation, window, cx| {
                this.run_status_choice(StatusChoice::DetectIndentation, window, cx)
            }))
            .on_action(cx.listener(|this, _: &IndentationToSpaces, window, cx| {
                this.run_status_choice(StatusChoice::ConvertToSpaces, window, cx)
            }))
            .on_action(cx.listener(|this, _: &IndentationToTabs, window, cx| {
                this.run_status_choice(StatusChoice::ConvertToTabs, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowBranches, window, cx| {
                this.open_branch_picker(BranchStart::Checkout, window, cx)
            }))
            .on_action(cx.listener(|this, _: &CreateBranch, window, cx| {
                this.open_branch_picker(BranchStart::Create, window, cx)
            }))
            .on_action(cx.listener(|this, _: &CreateBranchFrom, window, cx| {
                this.open_branch_picker(BranchStart::CreateFrom, window, cx)
            }))
            .on_action(cx.listener(
                |this, _: &glint_base::actions::ViewFileHistory, window, cx| {
                    this.view_file_history_of_front(window, cx)
                },
            ))
            .on_action(cx.listener(|this, _: &CheckoutDetached, window, cx| {
                this.open_branch_picker(BranchStart::Detached, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &ShowWelcome, window, cx| this.show_welcome(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ShowOnboarding, window, cx| {
                    this.show_onboarding(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &ImportSettings, window, cx| {
                this.show_import_settings(window, cx)
            }))
            .on_action(cx.listener(|this, _: &MoveItemToLeftPanel, window, cx| {
                this.move_active_item_to(IslandRef::Dock(Dock::Left), window, cx)
            }))
            .on_action(cx.listener(|this, _: &MoveItemToBottomPanel, window, cx| {
                this.move_active_item_to(IslandRef::Dock(Dock::Bottom), window, cx)
            }))
            .on_action(cx.listener(|this, _: &MoveItemToRightPanel, window, cx| {
                this.move_active_item_to(IslandRef::Dock(Dock::Right), window, cx)
            }))
            .on_action(cx.listener(|this, _: &MoveItemToEditor, window, cx| {
                let pane = this.active_pane;
                this.move_active_item_to(IslandRef::Editor(pane), window, cx)
            }))
            .on_action(cx.listener(|this, _: &RevealInFiles, window, cx| {
                this.reveal_active_in_files(window, cx)
            }))
            .on_action(cx.listener(|this, _: &Save, window, cx| {
                if let Some(item) = this.active_item(cx) {
                    item.save(window, cx).detach();
                }
            }))
            .on_action(cx.listener(|this, _: &SaveAll, window, cx| {
                this.save_all(window, cx);
            }))
            .on_action(
                cx.listener(|this, _: &OpenSettings, window, cx| this.open_settings(window, cx)),
            )
            .on_action(cx.listener(|this, _: &OpenSettingsJson, window, cx| {
                this.open_config_file(ConfigFile::Settings, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenProjectSettings, window, cx| {
                this.open_config_file(ConfigFile::Project, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenKeymap, window, cx| {
                this.open_config_file(ConfigFile::Keymap, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectColorTheme, window, cx| {
                this.open_theme_picker(glint_pickers::theme_picker::ThemeList::Themes, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectThemeBaseColor, window, cx| {
                this.open_theme_picker(
                    glint_pickers::theme_picker::ThemeList::BaseColors,
                    window,
                    cx,
                )
            }))
            .on_action(cx.listener(|this, _: &SelectThemeStyle, window, cx| {
                this.open_theme_picker(glint_pickers::theme_picker::ThemeList::Styles, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectIconTheme, window, cx| {
                this.open_theme_picker(
                    glint_pickers::theme_picker::ThemeList::IconThemes,
                    window,
                    cx,
                )
            }))
            .on_action(
                cx.listener(|this, _: &ShowInstalledExtensions, window, cx| {
                    this.show_extensions(Some("@installed "), window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &ShowEnabledExtensions, window, cx| {
                this.show_extensions(Some("@enabled "), window, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowDisabledExtensions, window, cx| {
                this.show_extensions(Some("@disabled "), window, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowExtensionUpdates, window, cx| {
                this.show_extensions(Some("@updates "), window, cx)
            }))
            .on_action(cx.listener(|this, _: &ClearExtensionsSearch, window, cx| {
                if let Some(view) = this.extensions_view(cx) {
                    view.update(cx, |view, cx| view.set_text("", window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &InstallExtensions, window, cx| {
                this.open_extensions_picker("@openvsx ", window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &InstallVsix, window, cx| {
                    this.prompt_install_vsix(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &InsertSnippet, window, cx| {
                this.open_snippet_picker(window, cx)
            }))
            .on_action(cx.listener(|this, _: &ConfigureSnippets, window, cx| {
                this.configure_snippets(window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenThemesFolder, _, cx| this.open_themes_folder(cx)))
            .on_action(cx.listener(|this, _: &ToggleLightDark, _, cx| {
                if let Err(error) = glint_extensions_ui::themes::toggle_light_dark(cx) {
                    this.notify(
                        glint_base::notifications::Notification::error("Cannot switch the theme")
                            .message(error.to_string()),
                        cx,
                    );
                }
            }))
            .on_action(cx.listener(|this, _: &OpenFolder, window, cx| this.prompt_open(window, cx)))
            .on_action(
                cx.listener(|this, _: &CloseWindow, window, cx| this.close_window(window, cx)),
            )
            .on_action(cx.listener(|this, _: &TrustWorkspace, _, cx| this.trust_workspace(cx)))
            .on_action(cx.listener(|this, _: &HideFocusedPanel, window, cx| {
                this.hide_focused_panel(window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleAllPanels, window, cx| {
                this.toggle_all_panels(window, cx)
            }))
            .on_action(cx.listener(|this, action: &ChordNotBound, _, cx| {
                let keys = action
                    .keys
                    .split(' ')
                    .map(|k| glint_ui::key_text(k, cx))
                    .collect::<Vec<_>>()
                    .join(", ");
                let here = if action.elsewhere { " here" } else { "" };
                this.notify(
                    glint_base::notifications::Notification::info(format!(
                        "({keys}) is not a command{here}"
                    )),
                    cx,
                );
            }))
            .on_action(cx.listener(|_, _: &MinimizeWindow, window, _| window.minimize_window()))
            .on_action(cx.listener(|_, _: &ZoomWindow, window, _| window.zoom_window()))
            // Folders and files dropped from Finder (the welcome page says so).
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                let paths = paths.paths().to_vec();
                this.open_paths(&paths, window, cx);
            }))
            .child(title_bar)
            .child(main)
            .children(info_bar)
            .when(welcome, |this| this.child(div().h(px(0.))))
            // Under every menu, list and picker: what the person opened is on top.
            .child(self.notices.toasts.element(cx))
            .children(overlay)
            .child(notification_center)
            .children(editor_menu)
            .children(popup)
            .children(branch_picker)
            .children(language_picker)
            .children(status_picker)
            .children(theme_picker)
            .children(extensions_picker)
            .children(agents_picker)
            .children(preview_picker)
            .children(mcp_picker)
            .children(mcp_dialog)
            .children(profiles_picker)
            .children(snippet_picker)
            .children(locations_picker)
            .children(formatter_picker)
            .children(extension_pick)
            .children(locale_picker)
            .children(link_page)
            .children(machines)
            .children(clone_picker)
            .children(work_picker)
            .children(youtrack_picker)
            .children(new_task)
            .children(youtrack_form)
            .children(store_dialog)
            .children(git_prompt)
            .children(github_sign_in)
            .children(github_overlays);
        crate::perf_log::frame(root)
    }
}

/// Configuration files the shell opens in a tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigFile {
    /// `~/.config/glint/settings.json`.
    Settings,
    /// `<project>/.glint/settings.json`.
    Project,
    /// `~/.config/glint/keymap.json`.
    Keymap,
}

impl Workspace {
    /// Opens a configuration file in an editor tab (creating it from a template);
    /// returns its path.
    pub(super) fn open_config_file(
        &mut self,
        file: ConfigFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<PathBuf> {
        let paths = cx.global::<config::AppConfig>().paths().cloned();
        let target = match file {
            ConfigFile::Settings => paths.map(|p| (p.settings(), config::SETTINGS_TEMPLATE)),
            ConfigFile::Keymap => paths.map(|p| (p.keymap(), config::KEYMAP_TEMPLATE)),
            ConfigFile::Project => self.root(cx).map(|root| {
                (
                    glint_settings::paths::project_settings_path(&root),
                    config::SETTINGS_TEMPLATE,
                )
            }),
        };
        let Some((path, template)) = target else {
            self.notify(
                glint_base::notifications::Notification::warning("No configuration directory"),
                cx,
            );
            return None;
        };
        match config::ensure_config_file(&path, template) {
            Ok(path) => {
                self.open_path(
                    &path,
                    glint_base::item::OpenMode::Permanent,
                    None,
                    window,
                    cx,
                );
                Some(path)
            }
            Err(error) => {
                self.notify(
                    glint_base::notifications::Notification::error(format!(
                        "Cannot open {}",
                        path.display()
                    ))
                    .message(error.to_string()),
                    cx,
                );
                None
            }
        }
    }

    fn prompt_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = crate::open_panel::prompt_for_paths(
            gpui_kit::PathPromptOptions {
                files: true,
                directories: true,
                multiple: false,
                prompt: Some("Open".into()),
            },
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            this.update_in(cx, |this, window, cx| {
                this.open_paths(&[path], window, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Opens paths from the Open dialog or dropped on the window: a folder becomes
    /// the workspace (a new window when one is open already); files open in tabs
    /// (with their repository as the workspace when no folder is open).
    // One stat per path the user opens, to tell folders from files.
    #[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
    pub fn open_paths(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        for path in paths {
            if path.is_dir() {
                self.open_workspace(path.clone(), window, cx);
            } else if path.is_file() {
                if self.project.is_none() {
                    let root = super::windows::workspace_root_for(path);
                    self.open_project(&root, window, cx);
                }
                self.open_path(
                    path,
                    glint_base::item::OpenMode::Permanent,
                    None,
                    window,
                    cx,
                );
            }
        }
    }

    fn reveal_active_in_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.active_item(cx).and_then(|i| i.project_path(cx)) {
            self.reveal_in_files(&path, window, cx);
        }
    }

    /// Shows `path` in the Files tool (opening it), expanded and selected.
    pub fn reveal_in_files(
        &mut self,
        path: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_tool(ToolId::Files, window, cx);
        for files in self.files_items(cx) {
            files.update(cx, |files, cx| {
                files.reveal(path, cx);
            });
        }
    }

    /// The pane entity of an island (screenshots, tests).
    pub fn island(&self, island: IslandRef) -> Option<Entity<super::pane::Pane>> {
        self.island_pane(island)
    }

    /// Pixel size helper for tests.
    pub fn resolved_layout(&self, window: &Window) -> layout::Resolved {
        let viewport = window.viewport_size();
        layout::resolve(
            (f32::from(viewport.width), f32::from(viewport.height)),
            self.panel_geometry(),
        )
    }
}

#[allow(dead_code)]
fn _assert_pixels(_: Pixels) {}

#[allow(dead_code)]
fn _keychord(_: KeyChord) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_fractions_follow_the_pointer() {
        // Two equal members in 808px: each 400px, gutter 400..408.
        let (f, min) = split_fraction(&[1., 1.], 0, 404., 808.).expect("valid");
        assert!((f - 0.5).abs() < 1e-3, "{f}");
        assert!((min - SPLIT_MIN / 800.).abs() < 1e-4);
        let (f, _) = split_fraction(&[1., 1.], 0, 204., 808.).expect("valid");
        assert!((f - 0.25).abs() < 1e-3, "{f}");
        // Second boundary of three members.
        // Three members of 264px: the second starts at 272; the pair is 528px.
        let (f, _) = split_fraction(&[1., 1., 1.], 1, 272. + 264. + 4., 808.).expect("valid");
        assert!((f - 0.5).abs() < 1e-3, "{f}");
        assert!(split_fraction(&[1.], 0, 10., 100.).is_none());
        assert!(split_fraction(&[1., 1.], 0, 10., 0.).is_none());
    }
}
