//! The welcome view shown when no folder is open (FleetWelcome): the main
//! actions with their shortcuts on the left, recent workspaces on the right.
//!
//! ```ignore
//! use glint_tools::welcome::{RecentWorkspace, WelcomeEvent, WelcomeView};
//! let welcome = cx.new(|cx| WelcomeView::new(window, cx));
//! welcome.update(cx, |w, cx| w.set_recent(recent_workspaces, cx));
//! cx.subscribe(&welcome, |_, _, event: &WelcomeEvent, cx| match event {
//!     WelcomeEvent::OpenRecent { path } => { /* open the workspace */ }
//!     _ => {}
//! }).detach();
//! ```
//!
//! Keys (context [`KEY_CONTEXT`]): ↑ ↓ move through actions and recent
//! workspaces, ↵ activates.

use glint_kit::button::Button;
use glint_theme::Platform;
use std::path::PathBuf;
use std::time::SystemTime;

use glint_ui::{IconName, KeyChord, Logo, icon};
use gpui_kit::{
    Action, AnyElement, App, Context, EventEmitter, FocusHandle, Focusable, InteractiveElement,
    IntoElement, KeyBinding, ParentElement, Render, SharedString, StatefulInteractiveElement,
    Styled, TestSupportExt as _, Window, div, prelude::FluentBuilder as _, px,
};

use crate::common::{format_since, tildify};
use crate::list;

/// Key context of the welcome view.
pub const KEY_CONTEXT: &str = "Welcome";

/// Command ids handled by the welcome view (the shared `list.*` ids).
pub fn command_actions() -> Vec<(&'static str, Box<dyn Action>)> {
    list::command_actions()
}

/// Default key bindings, on `platform`, of the welcome view.
pub fn key_bindings(platform: Platform) -> Vec<KeyBinding> {
    list::key_bindings(KEY_CONTEXT, platform)
}

/// A recently opened workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentWorkspace {
    /// Display name (usually the folder name).
    pub name: String,
    /// Folder path.
    pub path: PathBuf,
    /// Current branch, if it is a git repository.
    pub branch: Option<String>,
    /// When it was last opened.
    pub last_opened: SystemTime,
}

/// Events emitted by [`WelcomeView`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WelcomeEvent {
    /// "Open folder…".
    OpenFolder,
    /// "Clone repository…".
    CloneRepository,
    /// "New file".
    NewFile,
    /// "Settings".
    OpenSettings,
    /// A recent workspace was chosen.
    OpenRecent {
        /// Its folder.
        path: PathBuf,
    },
    /// "Show all" under the recent list.
    ShowAllRecent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Item {
    Action(usize),
    Recent(usize),
}

struct ActionSpec {
    label: &'static str,
    icon: IconName,
    /// The command whose key is shown beside the row.
    command: Option<&'static str>,
    /// A fixed shortcut set by the host instead ([`WelcomeView::set_shortcut`]).
    keys: Option<&'static str>,
    event: WelcomeEvent,
    /// Built: an action that is not reads faint, tagged "Soon".
    available: bool,
}

const MAX_RECENT: usize = 6;

/// The welcome view. See the [module docs](self).
pub struct WelcomeView {
    focus_handle: FocusHandle,
    recent: Vec<RecentWorkspace>,
    home: Option<PathBuf>,
    version: SharedString,
    selected: Option<Item>,
    actions: Vec<ActionSpec>,
}

impl EventEmitter<WelcomeEvent> for WelcomeView {}

impl Focusable for WelcomeView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl WelcomeView {
    /// A welcome view without recent workspaces.
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            recent: Vec::new(),
            home: crate::common::home_dir(),
            version: concat!("v", env!("CARGO_PKG_VERSION")).into(),
            selected: Some(Item::Action(0)),
            actions: vec![
                ActionSpec {
                    label: "Open Folder…",
                    icon: IconName::FolderOpen,
                    command: Some("workbench.action.files.openFileFolder"),
                    keys: None,
                    event: WelcomeEvent::OpenFolder,
                    available: true,
                },
                ActionSpec {
                    label: "Clone Repository…",
                    icon: IconName::FolderGit2,
                    command: None,
                    keys: None,
                    event: WelcomeEvent::CloneRepository,
                    available: true,
                },
                ActionSpec {
                    label: "New File",
                    icon: IconName::FilePlus,
                    command: Some("workbench.action.files.newUntitledFile"),
                    keys: None,
                    event: WelcomeEvent::NewFile,
                    available: true,
                },
                ActionSpec {
                    label: "Settings",
                    icon: IconName::Settings,
                    command: Some("workbench.action.openSettings"),
                    keys: None,
                    event: WelcomeEvent::OpenSettings,
                    available: true,
                },
            ],
        }
    }

    /// Replaces the recent workspaces (most recent first; the first six show).
    pub fn set_recent(&mut self, mut recent: Vec<RecentWorkspace>, cx: &mut Context<Self>) {
        recent.sort_by_key(|r| std::cmp::Reverse(r.last_opened));
        self.recent = recent;
        // A selection past the end of a shorter list moves to its last row.
        if let Some(Item::Recent(ix)) = self.selected {
            let shown = self.recent.len().min(MAX_RECENT);
            self.selected = Some(match shown {
                0 => Item::Action(0),
                n => Item::Recent(ix.min(n - 1)),
            });
        }
        cx.notify();
    }

    /// The home directory used to shorten paths to `~/…`.
    pub fn set_home(&mut self, home: Option<PathBuf>, cx: &mut Context<Self>) {
        self.home = home;
        cx.notify();
    }

    /// The version shown under the name.
    pub fn set_version(&mut self, version: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.version = version.into();
        cx.notify();
    }

    /// Replaces the shortcut shown for an action (GPUI keystroke syntax, `None`
    /// hides it), e.g. after loading the user's keymap.
    pub fn set_shortcut(
        &mut self,
        event: &WelcomeEvent,
        keys: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        if let Some(action) = self.actions.iter_mut().find(|a| &a.event == event) {
            action.keys = keys;
            // The host's word replaces the keymap's.
            action.command = None;
            cx.notify();
        }
    }

    /// Marks an action as not built yet (or built): it reads faint and is
    /// tagged "Soon"; choosing it still emits its event, whose command says
    /// it is not available.
    pub fn set_available(&mut self, event: &WelcomeEvent, available: bool, cx: &mut Context<Self>) {
        if let Some(action) = self.actions.iter_mut().find(|a| &a.event == event) {
            action.available = available;
            cx.notify();
        }
    }

    fn items(&self) -> Vec<Item> {
        (0..self.actions.len())
            .map(Item::Action)
            .chain((0..self.recent.len().min(MAX_RECENT)).map(Item::Recent))
            .collect()
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let items = self.items();
        let current = self
            .selected
            .and_then(|sel| items.iter().position(|i| *i == sel));
        if let Some(ix) = list::step(current, delta, items.len()) {
            self.selected = Some(items[ix]);
            cx.notify();
        }
    }

    fn activate(&mut self, item: Item, cx: &mut Context<Self>) {
        match item {
            Item::Action(ix) => {
                if let Some(action) = self.actions.get(ix) {
                    cx.emit(action.event.clone());
                }
            }
            Item::Recent(ix) => {
                if let Some(recent) = self.recent.get(ix) {
                    cx.emit(WelcomeEvent::OpenRecent {
                        path: recent.path.clone(),
                    });
                }
            }
        }
    }

    fn render_action(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let action = &self.actions[ix];
        let selected = self.selected == Some(Item::Action(ix));
        let hover = t.surface.hover;
        div()
            .id(("welcome-action", ix))
            .test_support()
            .flex()
            .items_center()
            .gap(px(12.))
            .h(px(40.))
            .px(px(12.))
            .rounded(t.radius.lg)
            .text_size(px(13.))
            .text_color(t.text.primary)
            .cursor_pointer()
            .map(|this| {
                if selected {
                    crate::ui::selected_row(this, &t)
                } else {
                    this.hover(move |s| s.bg(hover))
                }
            })
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(28.))
                    .rounded(t.radius.md)
                    .bg(if selected {
                        glint_ui::style::raised(&t)
                    } else {
                        t.surface.selected
                    })
                    .child(icon(
                        action.icon,
                        px(15.),
                        if action.available {
                            t.text.secondary
                        } else {
                            t.text.faint
                        },
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .when(!action.available, |label| label.text_color(t.text.faint))
                    .child(action.label),
            )
            .when(action.available, |row| {
                let keys = action.keys.map(str::to_string).or_else(|| {
                    action
                        .command
                        .and_then(|command| crate::ui::command_keys(command, cx))
                });
                row.children(keys.map(|keys| KeyChord::new(&keys).on_selected(selected)))
            })
            .when(!action.available, |row| {
                row.child(crate::ui::soon_tag(&t, glint_ui::locale(cx)))
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected = Some(Item::Action(ix));
                this.activate(Item::Action(ix), cx);
            }))
            .into_any_element()
    }

    fn render_recent(&self, ix: usize, now: SystemTime, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let recent = &self.recent[ix];
        let selected = self.selected == Some(Item::Recent(ix));
        let hover = t.surface.hover;
        let detail = glint_ui::middle_ellipsis(&tildify(&recent.path, self.home.as_deref()), 40);
        let branch = recent.branch.clone();
        div()
            .id(("welcome-recent", ix))
            .flex()
            .items_center()
            .gap(px(12.))
            .h(px(44.))
            .px(px(12.))
            .rounded(t.radius.lg)
            .cursor_pointer()
            .map(|this| {
                if selected {
                    crate::ui::selected_row(this, &t)
                } else {
                    this.hover(move |s| s.bg(hover))
                }
            })
            .child(glint_ui::avatar(&recent.name))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.))
                            .text_color(t.text.primary)
                            .child(recent.name.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .min_w_0()
                            .text_size(t.font.ui_size_sm)
                            .text_color(t.text.faint)
                            .child(div().min_w_0().truncate().child(detail))
                            .when_some(branch, |this, branch| {
                                this.child(div().flex_none().child("·"))
                                    .child(icon(IconName::GitBranch, px(11.), t.text.faint))
                                    .child(
                                        div().flex_none().max_w(px(120.)).truncate().child(branch),
                                    )
                            }),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.faint)
                    .child(format_since(now, recent.last_opened)),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected = Some(Item::Recent(ix));
                this.activate(Item::Recent(ix), cx);
            }))
            .into_any_element()
    }
}

impl Render for WelcomeView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let now = SystemTime::now();
        let actions: Vec<AnyElement> = (0..self.actions.len())
            .map(|ix| self.render_action(ix, cx))
            .collect();
        let recent: Vec<AnyElement> = (0..self.recent.len().min(MAX_RECENT))
            .map(|ix| self.render_recent(ix, now, cx))
            .collect();
        let logo = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .px(px(12.))
            .pb(px(6.))
            .child(Logo::new(px(30.)))
            .child(
                div()
                    .text_size(t.font.ui_size)
                    .text_color(t.text.faint)
                    .child(format!("{} · a fast native IDE", self.version)),
            );
        let help = div()
            .mt(px(26.))
            .px(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .text_size(t.font.ui_size)
            .text_color(t.text.faint)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child("Everything else:")
                    .child(KeyChord::new(&crate::ui::command_keys_or(
                        "workbench.action.showCommands",
                        "secondary-shift-p",
                        cx,
                    )))
                    .child("actions,")
                    .child(KeyChord::new(&crate::ui::command_keys_or(
                        "workbench.action.quickOpen",
                        "secondary-p",
                        cx,
                    )))
                    .child("files"),
            )
            .child("Drop a folder on the window to open it.");
        let left = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(320.))
            .child(logo)
            .child(div().h(px(26.)))
            .children(actions)
            .child(help);
        let right = div()
            .flex()
            .flex_col()
            .w(px(400.))
            .flex_shrink(1.)
            .min_w(px(280.))
            .child(
                div()
                    .px(px(12.))
                    .pt(px(12.))
                    .pb(px(8.))
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.faint)
                    .child("Recent projects"),
            )
            .map(|this| {
                if recent.is_empty() {
                    this.child(
                        div()
                            .px(px(12.))
                            .py(px(10.))
                            .text_color(t.text.faint)
                            .child("Folders you open appear here."),
                    )
                } else {
                    this.children(recent)
                        .when(self.recent.len() > MAX_RECENT, |this| {
                            this.child(
                                Button::new("welcome-show-all")
                                    .ghost()
                                    .small()
                                    .mx(px(4.))
                                    .my(px(4.))
                                    .label(format!("Show all {}", self.recent.len()))
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.emit(WelcomeEvent::ShowAllRecent)
                                    })),
                            )
                        })
                }
            });
        div()
            .id("welcome-view")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p(px(32.))
            .font_family(t.font.ui_family.clone())
            .text_color(t.text.secondary)
            .on_action(cx.listener(|this, _: &list::SelectNext, _, cx| this.move_selection(1, cx)))
            .on_action(
                cx.listener(|this, _: &list::SelectPrevious, _, cx| this.move_selection(-1, cx)),
            )
            .on_action(cx.listener(|this, _: &list::OpenSelected, _, cx| {
                if let Some(item) = this.selected {
                    this.activate(item, cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .w_full()
                    .max_w(px(880.))
                    .gap(px(56.))
                    .child(left)
                    .child(right),
            )
    }
}
