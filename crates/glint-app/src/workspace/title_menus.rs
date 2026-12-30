//! The title bar's menus: ☰ (Windows and Linux), the gear's and the project's. Each is the
//! kit's menu, under the title bar.

use glint_kit::menu::{PopupMenu, PopupMenuItem};
use glint_l10n::tr;
use glint_ui::IconName;
use glint_ui::menu::{command_row, fit_menu, note};
use gpui_kit::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Pixels, SharedString, Styled as _, TestSupportExt as _, WeakEntity, Window, div, px,
};

use super::editor_menu::EditorMenus as _;
use super::{Overlay, Workspace};
use crate::layout::GAP;
use glint_base::open_menu::{Before, MARGIN, OpenMenu};

/// The project menu's width: its rows are paths, which are cut at it.
const PROJECT_MENU_WIDTH: Pixels = px(320.);

/// How many recent folders the project menu lists.
const RECENT: usize = 6;

impl Workspace {
    /// Opens or closes a title-bar menu and gives it the keyboard, as its button and its
    /// command do. ([`Workspace::toggle_overlay`] leaves the keyboard where it is.)
    pub fn toggle_title_menu(
        &mut self,
        overlay: Overlay,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // By key it can open over a context menu, whose keyboard must go back first: the new
        // menu notes where it is.
        self.close_editor_menu(window, cx);
        for (_, pane) in self.all_panes() {
            pane.update(cx, |pane, cx| pane.close_tab_menu(window, cx));
        }
        self.toggle_overlay(overlay, cx);
        self.sync_title_menu(window, cx);
        if let Some((_, menu)) = &self.popups.title_menu {
            menu.take_keyboard(window, cx);
        }
    }

    /// Closes what is open under the title bar, now and not with the next frame: a picker that
    /// opens in its place must note the focus from before the menu, not the menu's own.
    pub(super) fn clear_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.popups.overlay = None;
        self.sync_title_menu(window, cx);
    }

    /// Makes the open menu follow `overlay`, which many places clear: builds the menu that is
    /// open, and closes the one that no longer is.
    pub(super) fn sync_title_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.popups.title_menu.as_ref().map(|(overlay, _)| *overlay);
        if open == self.popups.overlay {
            return;
        }
        if let Some((_, menu)) = self.popups.title_menu.take() {
            menu.close(window, cx);
        }
        let Some(overlay) = self.popups.overlay else {
            return;
        };
        let build = match overlay {
            // The bell's list is no menu: its rows are read, not chosen.
            Overlay::Notifications => return,
            Overlay::AppMenu => app_menu,
            Overlay::SettingsMenu => settings_menu,
            Overlay::WorkspaceMenu => project_menu,
        };
        let root = self.root(cx);
        let view = cx.entity().downgrade();
        let menu = OpenMenu::new(
            window,
            cx,
            |menu, before, window, cx| {
                let rows = Rows {
                    before: before.clone(),
                    view,
                    root,
                };
                build(menu, &rows, window, cx)
            },
            move |this: &mut Self, _| {
                // A chosen row may have opened another one already.
                if this.popups.overlay == Some(overlay) {
                    this.popups.overlay = None;
                }
            },
        );
        self.popups.title_menu = Some((overlay, menu));
    }

    /// The open title-bar menu, under its button.
    pub(super) fn render_title_menu(&self, window: &Window, cx: &App) -> Option<AnyElement> {
        let (overlay, menu) = self.popups.title_menu.as_ref()?;
        let place = div().absolute().top(under_title_bar(cx)).child(menu.view());
        let place = match overlay {
            Overlay::Notifications => return None,
            Overlay::AppMenu => place.left(px(GAP)),
            Overlay::SettingsMenu => place.right(px(GAP)),
            Overlay::WorkspaceMenu => {
                let middle = (window.viewport_size().width - PROJECT_MENU_WIDTH) / 2.;
                place.left((middle - px(60.)).max(MARGIN))
            }
        };
        Some(place.into_any_element())
    }
}

fn under_title_bar(cx: &App) -> Pixels {
    glint_theme::theme(cx).metrics.titlebar_height + px(2.)
}

/// What the rows of a title-bar menu need to run.
struct Rows {
    before: Before,
    view: WeakEntity<Workspace>,
    /// The window's folder, which the recent ones leave out.
    root: Option<std::path::PathBuf>,
}

impl Rows {
    /// A row that runs `command`.
    fn command(
        &self,
        id: impl Into<gpui_kit::ElementId>,
        label: impl Into<SharedString>,
        command: &'static str,
        cx: &App,
    ) -> PopupMenuItem {
        command_row(id, label, Some(command), cx).on_click(self.before.then(
            &self.view,
            move |this, window, cx| {
                this.popups.overlay = None;
                this.run_command(command, window, cx);
            },
        ))
    }
}

/// How high a title-bar menu can be in this window.
fn room(window: &Window, cx: &App) -> Pixels {
    window.viewport_size().height - under_title_bar(cx) - MARGIN
}

/// The application's menus (Windows and Linux, where the system has no menu bar): a row for
/// each, with its entries in a submenu. A row runs the same command as its key.
fn app_menu(
    menu: PopupMenu,
    rows: &Rows,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    crate::menus::menus(glint_theme::platform(cx), glint_ui::locale(cx))
        .into_iter()
        .enumerate()
        .fold(menu.min_w(px(160.)), |menu, (ix, entries)| {
            let submenu = PopupMenu::build(window, cx, |menu, window, cx| {
                let menu = fit_menu(menu.min_w(px(240.)), room(window, cx));
                app_menu_entries(menu, ix, &entries.items, rows, cx)
            });
            menu.item(PopupMenuItem::submenu(entries.name, submenu))
        })
}

fn app_menu_entries(
    menu: PopupMenu,
    menu_ix: usize,
    entries: &[gpui_kit::MenuItem],
    rows: &Rows,
    cx: &App,
) -> PopupMenu {
    entries
        .iter()
        .enumerate()
        .fold(menu, |menu, (ix, entry)| match entry {
            gpui_kit::MenuItem::Action { name, action, .. } => {
                let command = cx
                    .global::<glint_base::command_hub::CommandHub>()
                    .command_for_action(action.as_ref())
                    .map(str::to_string);
                let id = SharedString::from(format!("app-menu-{menu_ix}-{ix}"));
                let row = command_row(id, name.clone(), command.as_deref(), cx);
                let action = action.boxed_clone();
                menu.item(
                    row.on_click(rows.before.then(&rows.view, move |this, window, cx| {
                        this.popups.overlay = None;
                        match &command {
                            Some(command) => this.run_command(command, window, cx),
                            None => window.dispatch_action(action.boxed_clone(), cx),
                        }
                    })),
                )
            }
            gpui_kit::MenuItem::Separator => menu.separator(),
            // The system's own menus (Services) are macOS's.
            _ => menu,
        })
}

/// The gear's menu.
fn settings_menu(
    menu: PopupMenu,
    rows: &Rows,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let locale = glint_ui::locale(cx);
    let menu = fit_menu(menu.min_w(px(280.)), room(window, cx));
    menu.item(
        rows.command(
            "menu-settings",
            tr!(locale, "Settings"),
            "workbench.action.openSettings",
            cx,
        )
        .icon(IconName::Settings),
    )
    .item(
        rows.command(
            "menu-project-settings",
            tr!(locale, "Project Settings"),
            "workbench.action.openWorkspaceSettingsFile",
            cx,
        )
        .icon(IconName::FileText),
    )
    .item(
        rows.command(
            "menu-keymap",
            tr!(locale, "Keyboard Shortcuts (JSON)"),
            "workbench.action.openGlobalKeybindings",
            cx,
        )
        .icon(IconName::Keyboard),
    )
    .separator()
    .item(
        rows.command(
            "menu-theme",
            tr!(locale, "Toggle Light/Dark Theme"),
            "workbench.action.toggleLightDarkThemes",
            cx,
        )
        .icon(IconName::Palette),
    )
    .item(
        rows.command(
            "menu-onboarding",
            tr!(locale, "Import from Another Editor"),
            "glint.importSettings",
            cx,
        )
        .icon(IconName::Sparkles),
    )
}

/// The project's menu, under its name: open another folder, or a recent one.
fn project_menu(
    menu: PopupMenu,
    rows: &Rows,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let menu = menu.min_w(PROJECT_MENU_WIDTH).max_w(PROJECT_MENU_WIDTH);
    let mut menu = fit_menu(menu, room(window, cx))
        .item(
            rows.command(
                "menu-open",
                "Open Folder…",
                "workbench.action.files.openFileFolder",
                cx,
            )
            .icon(IconName::FolderOpen),
        )
        .item(
            rows.command(
                "menu-new-window",
                "New Window",
                "workbench.action.newWindow",
                cx,
            )
            .icon(IconName::Plus),
        );
    let recent: Vec<_> = glint_base::persistence::load_recent()
        .into_iter()
        .filter(|recent| Some(&recent.path) != rows.root.as_ref())
        .take(RECENT)
        .collect();
    if !recent.is_empty() {
        menu = menu.separator().label("Recent");
        for (ix, recent) in recent.into_iter().enumerate() {
            menu = menu.item(recent_row(ix, recent, rows));
        }
    }
    menu.separator().item(rows.command(
        "menu-close-window",
        "Close Window",
        "workbench.action.closeWindow",
        cx,
    ))
}

/// A recent folder: its name, and its path under it.
fn recent_row(
    ix: usize,
    recent: glint_base::persistence::RecentWorkspace,
    rows: &Rows,
) -> PopupMenuItem {
    let name = SharedString::from(recent.name.clone());
    let shown = SharedString::from(recent.path.display().to_string());
    let label = name.clone();
    PopupMenuItem::element(move |_, cx| {
        div()
            .id(("recent-workspace", ix))
            .flex()
            .flex_col()
            // Takes the width the menu has and asks for none: the kit's row would grow with a
            // long path instead of cutting it.
            .w_0()
            .flex_grow(1.)
            .child(div().truncate().child(name.clone()))
            .child(note(shown.clone(), cx).truncate())
            .test_support()
    })
    .accessibility_label(label)
    .on_click(rows.before.then(&rows.view, move |this, window, cx| {
        this.popups.overlay = None;
        this.open_workspace(recent.path.clone(), window, cx);
    }))
}
