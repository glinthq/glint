//! Commit details: what a click on a History row opens (Fleet's "Detail for …" tab,
//! the commit's changes in VS Code and Cursor).
//!
//! A header with the message, the author, the date, the parents (each opens its own
//! details) and the id (copy button); below it the changed files on the left and the
//! read-only diff of the selected one ([`DiffView`]) against the first parent.
//!
//! ```ignore
//! use glint_git_ui::git::commit::{CommitEvent, CommitView};
//! let view = cx.new(|cx| CommitView::new(repo.clone(), oid, window, cx));
//! cx.subscribe(&view, |_, _, event: &CommitEvent, cx| match event {
//!     CommitEvent::ShowCommit { oid } => { /* open the parent's details */ }
//!     CommitEvent::OpenFile { path } => { /* open the work-tree file */ }
//!     CommitEvent::ModeChanged { side_by_side } => { /* persist the diff layout */ }
//! }).detach();
//! ```
//!
//! Keys (context [`KEY_CONTEXT`], the file list): ↑ ↓ choose the file, ↵ opens it.

use glint_theme::Platform;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use glint_project::git::{CommitDetails, CommitFile, CommitFileKind, Repository};
use glint_ui::{FileIcon, GitStatus, IconButton, IconName, icon};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, ClipboardItem, Context, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, InteractiveElement, IntoElement, KeyBinding, ParentElement,
    Render, ScrollStrategy, SharedString, StatefulInteractiveElement, Styled, Subscription, Task,
    TestSupportExt as _, UniformListScrollHandle, Window, div, prelude::FluentBuilder as _, px,
    uniform_list,
};

use crate::diff::{DiffEvent, DiffView, HunkActions};
use glint_tools::common::{format_since_unix, parent_dir};
use glint_tools::list::{self, PAGE};
use glint_tools::ui::{selected_row, tool_root};
use glint_ui::EmptyState;

/// Key context of the changed-file list.
pub const KEY_CONTEXT: &str = "CommitView";
const ROW: gpui_kit::Pixels = px(28.);
const FILES_WIDTH: gpui_kit::Pixels = px(300.);
/// How long the copy button shows its check mark.
const COPIED_FOR: Duration = Duration::from_millis(1200);

/// Command ids the file list handles (the shared `list.*` navigation).
pub fn command_actions() -> Vec<(&'static str, Box<dyn gpui_kit::Action>)> {
    list::command_actions()
}

/// Default keys of the file list.
pub fn key_bindings(platform: Platform) -> Vec<KeyBinding> {
    list::key_bindings(KEY_CONTEXT, platform)
}

/// Events emitted by [`CommitView`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommitEvent {
    /// Show another commit (a parent was clicked).
    ShowCommit {
        /// Its id.
        oid: String,
    },
    /// Open a changed file from the work tree (↵ or a double click). Absolute.
    OpenFile {
        /// The file.
        path: PathBuf,
    },
    /// The diff layout changed (persist `diffEditor.renderSideBySide`).
    ModeChanged {
        /// Side by side now.
        side_by_side: bool,
    },
}

/// The commit details view. See the [module docs](self).
pub struct CommitView {
    focus_handle: FocusHandle,
    repo: Arc<Repository>,
    oid: String,
    details: Option<Arc<CommitDetails>>,
    error: Option<SharedString>,
    selected: Option<usize>,
    diff: Entity<DiffView>,
    scroll: UniformListScrollHandle,
    /// Which file the diff shows (a newer selection wins over a slower load).
    generation: u64,
    copied: bool,
    _load: Option<Task<()>>,
    _file_load: Option<Task<()>>,
    _copy_reset: Option<Task<()>>,
    _diff_subscription: Subscription,
}

impl EventEmitter<CommitEvent> for CommitView {}

impl Focusable for CommitView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl CommitView {
    /// The details of commit `oid` in `repo`, loaded in the background.
    pub fn new(
        repo: Arc<Repository>,
        oid: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let diff = cx.new(|cx| DiffView::new(window, cx));
        diff.update(cx, |d, cx| d.set_hunk_actions(HunkActions::None, cx));
        let diff_subscription = cx.subscribe(&diff, |_, _, event: &DiffEvent, cx| {
            if let DiffEvent::ModeChanged { side_by_side } = event {
                cx.emit(CommitEvent::ModeChanged {
                    side_by_side: *side_by_side,
                });
            }
        });
        let mut this = Self {
            focus_handle: cx.focus_handle(),
            repo,
            oid: oid.into(),
            details: None,
            error: None,
            selected: None,
            diff,
            scroll: UniformListScrollHandle::new(),
            generation: 0,
            copied: false,
            _load: None,
            _file_load: None,
            _copy_reset: None,
            _diff_subscription: diff_subscription,
        };
        this.load(cx);
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let repo = self.repo.clone();
        let oid = self.oid.clone();
        let task = cx.background_spawn(async move { repo.commit_details(&oid) });
        self._load = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(details) => {
                        this.set_details(details, cx);
                    }
                    Err(err) => {
                        this.error = Some(super::git_error_message(&err).into());
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Shows `details` (tests and the gallery pass them in directly) and the first file.
    pub fn set_details(&mut self, details: CommitDetails, cx: &mut Context<Self>) {
        let short = details.info.short_oid.clone();
        let base = details
            .base()
            .map(|b| b.chars().take(short.len().max(7)).collect::<String>())
            .unwrap_or_else(|| "Empty".into());
        self.diff
            .update(cx, |d, cx| d.set_labels(base, short.clone(), cx));
        self.oid = details.info.oid.clone();
        let has_files = !details.files.is_empty();
        self.details = Some(Arc::new(details));
        self.error = None;
        self.selected = None;
        if has_files {
            self.select(0, cx);
        }
        cx.notify();
    }

    /// The commit (once loaded).
    pub fn details(&self) -> Option<&CommitDetails> {
        self.details.as_deref()
    }

    /// The commit id this view shows.
    pub fn oid(&self) -> &str {
        &self.oid
    }

    /// The index of the selected file.
    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// The diff of the selected file.
    pub fn diff(&self) -> &Entity<DiffView> {
        &self.diff
    }

    /// The selected file.
    pub fn selected_file(&self) -> Option<&CommitFile> {
        self.details.as_ref()?.files.get(self.selected?)
    }

    /// Selects file `ix` and loads both of its sides into the diff.
    pub fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(details) = self.details.clone() else {
            return;
        };
        let Some(file) = details.files.get(ix).cloned() else {
            return;
        };
        if self.selected == Some(ix) {
            return;
        }
        self.selected = Some(ix);
        self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        cx.notify();
        if file.lines.is_none() && file.kind != CommitFileKind::Deleted {
            // A binary file: the view says so instead of a diff.
            self._file_load = None;
            return;
        }
        self.generation += 1;
        let generation = self.generation;
        let repo = self.repo.clone();
        let oid = details.info.oid.clone();
        let base = details.base().map(str::to_owned);
        let load = cx.background_spawn(async move {
            let old = match &base {
                Some(base) => repo.text_at(base, file.base_path()).ok().flatten(),
                None => None,
            };
            let new = repo.text_at(&oid, &file.path).ok().flatten();
            (file.path, old.unwrap_or_default(), new.unwrap_or_default())
        });
        self._file_load = Some(cx.spawn(async move |this, cx| {
            let (path, old, new) = load.await;
            this.update(cx, |this, cx| {
                if this.generation == generation {
                    this.diff
                        .update(cx, |d, cx| d.set_texts(&old, &new, Some(&path), cx));
                }
            })
            .ok();
        }));
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.details.as_ref().map_or(0, |d| d.files.len());
        if let Some(ix) = list::step(self.selected, delta, len) {
            self.select(ix, cx);
        }
    }

    fn open_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(file) = self.selected_file()
            && file.kind != CommitFileKind::Deleted
        {
            let path = self.repo.work_dir().join(&file.path);
            cx.emit(CommitEvent::OpenFile { path });
        }
    }

    fn copy_id(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.oid.clone()));
        self.copied = true;
        self._copy_reset = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            this.update(cx, |this, cx| {
                this.copied = false;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    // ----- rendering -----

    fn render_header(&self, details: &CommitDetails, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let info = &details.info;
        let body = details.body().to_string();
        let age = format_since_unix(SystemTime::now(), info.time);
        let age = if age == "now" {
            "just now".to_string()
        } else {
            format!("{age} ago")
        };
        let short_len = info.short_oid.len().max(7);
        let parents = details.parents.iter().enumerate().map(|(ix, parent)| {
            let oid = parent.clone();
            let label: String = parent.chars().take(short_len).collect();
            glint_kit::button::Button::new(("commit-parent", ix))
                .outline()
                .xsmall()
                .flex_none()
                .font_family(t.font.code_family.clone())
                .label(label)
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(CommitEvent::ShowCommit { oid: oid.clone() })
                }))
        });
        let parent_label = match details.parents.len() {
            0 => None,
            1 => Some("Parent"),
            _ => Some("Parents"),
        };
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(10.))
            .px(px(20.))
            .pt(px(16.))
            .pb(px(14.))
            .border_b_1()
            .border_color(t.border.divider)
            .child(
                div()
                    .text_size(t.font.ui_size_lg)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text.primary)
                    .child(info.summary.clone()),
            )
            .when(!body.is_empty(), |this| {
                this.child(
                    div()
                        .id("commit-body")
                        .max_h(px(132.))
                        .overflow_y_scroll()
                        .text_color(t.text.secondary)
                        .line_height(px(20.))
                        .child(body),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(px(8.))
                    .text_size(t.font.ui_size_sm)
                    .text_color(t.text.faint)
                    .child(glint_ui::avatar(&info.author_name))
                    .child(
                        div()
                            .flex_none()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.text.primary)
                            .child(info.author_name.clone()),
                    )
                    .child(div().flex_none().child(info.author_email.clone()))
                    .child(div().flex_none().child("·"))
                    .child(
                        div()
                            .flex_none()
                            .text_color(t.text.secondary)
                            .child(details.date.clone()),
                    )
                    .child(div().flex_none().child(age))
                    .when(details.committer_name != info.author_name, |this| {
                        this.child(div().flex_none().child("·")).child(
                            div()
                                .flex_none()
                                .child(format!("committed by {}", details.committer_name)),
                        )
                    })
                    .child(div().flex_1())
                    .when_some(parent_label, |this, label| {
                        this.child(div().flex_none().child(label)).children(parents)
                    })
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(2.))
                            .pl(px(4.))
                            .child(
                                div()
                                    .font_family(t.font.code_family.clone())
                                    .text_color(t.text.secondary)
                                    .child(info.short_oid.clone()),
                            )
                            .child(
                                IconButton::new(
                                    "commit-copy-id",
                                    if self.copied {
                                        IconName::Check
                                    } else {
                                        IconName::Copy
                                    },
                                )
                                .tooltip(if self.copied {
                                    "Copied"
                                } else {
                                    "Copy Commit ID"
                                })
                                .on_click(cx.listener(|this, _, _, cx| this.copy_id(cx))),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_file(&self, ix: usize, file: &CommitFile, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let selected = self.selected == Some(ix);
        let status = match file.kind {
            CommitFileKind::Added | CommitFileKind::Copied => GitStatus::Added,
            CommitFileKind::Deleted => GitStatus::Deleted,
            CommitFileKind::Renamed => GitStatus::Renamed,
            CommitFileKind::Modified | CommitFileKind::TypeChanged => GitStatus::Modified,
        };
        let name = file
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let dir = match &file.old_path {
            Some(old) if old.parent() != file.path.parent() => {
                format!("{} → {}", parent_dir(old), parent_dir(&file.path))
            }
            Some(old) => format!(
                "from {}",
                old.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            ),
            None => parent_dir(&file.path),
        };
        let hover = t.surface.hover;
        let row = div()
            .id(("commit-file", ix))
            .flex()
            .items_center()
            .gap(px(8.))
            .h(ROW)
            .w_full()
            .px(px(8.))
            .rounded(t.radius.sm)
            .whitespace_nowrap()
            .cursor_pointer()
            .map(|this| {
                if selected {
                    selected_row(this, &t).text_color(t.text.primary)
                } else {
                    this.text_color(t.text.secondary)
                        .hover(move |s| s.bg(hover))
                }
            })
            .test_support()
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.select(ix, cx);
                if event.click_count() == 2 {
                    this.open_selected(cx);
                }
            }));
        let stats = match file.lines {
            Some((added, removed)) => div()
                .flex()
                .flex_none()
                .gap(px(6.))
                .when(added > 0, |d| {
                    d.child(div().text_color(t.git.added).child(format!("+{added}")))
                })
                .when(removed > 0, |d| {
                    d.child(div().text_color(t.git.deleted).child(format!("−{removed}")))
                }),
            None => div().flex_none().text_color(t.text.faint).child("binary"),
        };
        row.child(
            div()
                .flex_none()
                .w(px(12.))
                .text_size(t.font.ui_size_sm)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(status.color(&t))
                .child(file.kind.letter()),
        )
        .child(FileIcon::for_path(&name))
        .child(
            div()
                .flex_none()
                .max_w(px(180.))
                .truncate()
                .when(file.kind == CommitFileKind::Deleted, |d| {
                    d.line_through().text_color(t.text.faint)
                })
                .child(name),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(t.font.ui_size_sm)
                .text_color(t.text.faint)
                .child(dir),
        )
        .child(div().text_size(t.font.ui_size_sm).child(stats))
        .into_any_element()
    }

    fn render_files(&self, details: &CommitDetails, cx: &mut Context<Self>) -> AnyElement {
        let t = glint_theme::theme(cx).clone();
        let count = details.files.len();
        let (added, removed) = details.line_totals();
        let list = uniform_list(
            "commit-files",
            count,
            cx.processor(|this, range: std::ops::Range<usize>, _window, cx| {
                let Some(details) = this.details.clone() else {
                    return Vec::new();
                };
                range
                    .filter_map(|ix| {
                        let file = details.files.get(ix)?;
                        Some(
                            div()
                                .w_full()
                                .px(px(6.))
                                .child(this.render_file(ix, file, cx)),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .pb(px(8.))
        .size_full();
        div()
            .id("commit-file-list")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .flex_none()
            .w(FILES_WIDTH)
            .h_full()
            .min_h_0()
            .border_r_1()
            .border_color(t.border.divider)
            .on_action(cx.listener(|this, _: &list::SelectNext, _, cx| this.move_selection(1, cx)))
            .on_action(
                cx.listener(|this, _: &list::SelectPrevious, _, cx| this.move_selection(-1, cx)),
            )
            .on_action(
                cx.listener(|this, _: &list::SelectPageDown, _, cx| this.move_selection(PAGE, cx)),
            )
            .on_action(
                cx.listener(|this, _: &list::SelectPageUp, _, cx| this.move_selection(-PAGE, cx)),
            )
            .on_action(cx.listener(|this, _: &list::SelectFirst, _, cx| {
                this.selected = None;
                this.move_selection(1, cx)
            }))
            .on_action(cx.listener(|this, _: &list::SelectLast, _, cx| {
                this.selected = None;
                this.move_selection(-1, cx)
            }))
            .on_action(cx.listener(|this, _: &list::OpenSelected, _, cx| this.open_selected(cx)))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .h(px(36.))
                    .px(px(14.))
                    .text_size(t.font.ui_size_sm)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.text.faint)
                    .child(if count == 1 {
                        "1 file changed".to_string()
                    } else {
                        format!("{count} files changed")
                    })
                    .child(div().flex_1())
                    .child(div().text_color(t.git.added).child(format!("+{added}")))
                    .child(div().text_color(t.git.deleted).child(format!("−{removed}"))),
            )
            .child(div().flex_1().min_h_0().child(list))
            .into_any_element()
    }

    fn render_diff(&self) -> AnyElement {
        let body = div().flex_1().min_w_0().h_full().min_h_0();
        match self.selected_file() {
            None => body
                .child(
                    EmptyState::new("No changes")
                        .icon(IconName::FileDiff)
                        .description("This commit changes no files."),
                )
                .into_any_element(),
            Some(file) if file.lines.is_none() && file.kind != CommitFileKind::Deleted => body
                .child(
                    EmptyState::new("Binary file")
                        .icon(IconName::FileDiff)
                        .description(format!("{} is not shown as text.", file.path.display())),
                )
                .into_any_element(),
            Some(_) => body.child(self.diff.clone()).into_any_element(),
        }
    }
}

impl Render for CommitView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let root = tool_root(&t).id("commit-view");
        if let Some(error) = &self.error {
            return root
                .track_focus(&self.focus_handle)
                .child(
                    EmptyState::new("Cannot show the commit")
                        .icon(IconName::GitCommitHorizontal)
                        .description(error.clone()),
                )
                .into_any_element();
        }
        let Some(details) = self.details.clone() else {
            return root
                .track_focus(&self.focus_handle)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .p(px(20.))
                        .text_color(t.text.faint)
                        .child(icon(IconName::GitCommitHorizontal, px(14.), t.text.faint))
                        .child(format!(
                            "Loading {}…",
                            self.oid.chars().take(7).collect::<String>()
                        )),
                )
                .into_any_element();
        };
        root.child(self.render_header(&details, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_files(&details, cx))
                    .child(self.render_diff()),
            )
            .into_any_element()
    }
}
