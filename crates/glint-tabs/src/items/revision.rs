//! A file as one commit has it, opened from a file's history: what the commit did to the file
//! ("element.rs (a1b2c3d)", its text before and after the commit, side by side or inline as the
//! person last chose), and the file as the commit left it, read-only. Both read their text from git
//! in the background and are not restored after a restart.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use glint_editor::{Document, Editor};
use glint_git_ui::diff::{DiffEvent, DiffView, HunkActions};
use glint_project::git::Repository;
use glint_ui::IconName;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Task, Window, div,
};

pub use glint_base::item::Revision;
use glint_base::item::{ItemEvent, Request, TabIcon, TabItem};

/// What a commit did to one file: its text in the commit's first parent against its text
/// in the commit. Read-only.
pub struct RevisionDiffItem {
    revision: Revision,
    /// The file's path in the parent (another one on the commit that renamed it).
    previous_path: String,
    view: Entity<DiffView>,
    /// git could not read a side: what it said.
    error: Option<SharedString>,
    _load: Task<()>,
    _subscription: Subscription,
}

impl RevisionDiffItem {
    /// The diff of `revision`'s file against the commit's first parent, read from `repo`.
    pub fn new(
        repo: Arc<Repository>,
        revision: Revision,
        previous_path: String,
        side_by_side: bool,
        options: glint_editor::EditorOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let view = cx.new(|cx| DiffView::new(window, cx));
        let parent = format!("{}^", revision.short_oid);
        view.update(cx, |v, cx| {
            v.set_labels(parent, revision.short_oid.clone(), cx);
            v.set_hunk_actions(HunkActions::None, cx);
            v.set_patch_path(revision.path.clone());
            v.set_side_by_side(side_by_side, cx);
            v.set_editor_options(options, cx);
        });
        let subscription = cx.subscribe(&view, |_, _, event: &DiffEvent, cx| {
            if let DiffEvent::ModeChanged { side_by_side } = event {
                cx.emit(ItemEvent::Request(Request::DiffModeChanged {
                    side_by_side: *side_by_side,
                }));
            }
        });
        let read = cx.background_spawn({
            let (oid, path, previous) = (
                revision.oid.clone(),
                revision.path.clone(),
                previous_path.clone(),
            );
            async move {
                // A root commit has no parent, and a commit that added the file had no
                // such file in it: the old side is empty, everything is new. A side git
                // cannot read is an error, never an empty side.
                let parent = format!("{oid}^");
                let old = repo
                    .text_at(&parent, Path::new(&previous))
                    .map_err(|err| Some(err.to_string()))?;
                let new = repo
                    .text_at(&oid, Path::new(&path))
                    .map_err(|err| Some(err.to_string()))?;
                // Neither side has the file: not this file's commit (or no such commit).
                if old.is_none() && new.is_none() {
                    return Err(None);
                }
                Ok::<_, Option<String>>((old.unwrap_or_default(), new.unwrap_or_default()))
            }
        });
        let shown = PathBuf::from(&revision.path);
        let load = cx.spawn(async move |this, cx| {
            let texts = read.await;
            this.update(cx, |this, cx| {
                match texts {
                    Ok((old, new)) => this
                        .view
                        .update(cx, |v, cx| v.set_texts(&old, &new, Some(&shown), cx)),
                    Err(Some(error)) => this.error = Some(error.into()),
                    Err(None) => {
                        let locale = glint_ui::locale(cx);
                        this.error =
                            Some(glint_l10n::tr!(locale, "The file is not in this commit").into())
                    }
                }
                cx.emit(ItemEvent::Changed);
                cx.notify();
            })
            .ok();
        });
        Self {
            revision,
            previous_path,
            view,
            error: None,
            _load: load,
            _subscription: subscription,
        }
    }

    /// The commit and the file.
    pub fn revision(&self) -> &Revision {
        &self.revision
    }

    /// The file's path in the commit's parent.
    pub fn previous_path(&self) -> &str {
        &self.previous_path
    }

    /// The diff view.
    pub fn view(&self) -> &Entity<DiffView> {
        &self.view
    }

    /// Inline or side by side.
    pub fn set_side_by_side(&self, side_by_side: bool, cx: &mut App) {
        self.view
            .update(cx, |v, cx| v.set_side_by_side(side_by_side, cx));
    }
}

impl EventEmitter<ItemEvent> for RevisionDiffItem {}

impl Focusable for RevisionDiffItem {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.view.read(cx).focus_handle(cx)
    }
}

impl RevisionDiffItem {
    /// What git said when it could not read a side.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

impl Render for RevisionDiffItem {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match &self.error {
            Some(error) => cannot_read(error.clone(), cx),
            None => div()
                .size_full()
                .child(self.view.clone())
                .into_any_element(),
        }
    }
}

/// What a revision tab shows when git could not read the file: why, in git's words.
fn cannot_read(error: SharedString, cx: &App) -> gpui_kit::AnyElement {
    let locale = glint_ui::locale(cx);
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .child(
            glint_ui::EmptyState::new(glint_l10n::tr!(locale, "Cannot read the file"))
                .icon(IconName::FileCode)
                .description(error),
        )
        .into_any_element()
}

impl TabItem for RevisionDiffItem {
    fn tab_title(&self, _: &App) -> SharedString {
        self.revision.title()
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::Lucide(IconName::FileDiff)
    }

    fn tab_tooltip(&self, _: &App) -> Option<SharedString> {
        Some(
            format!(
                "{} · {}^ ↔ {}",
                self.revision.path, self.revision.short_oid, self.revision.short_oid
            )
            .into(),
        )
    }
}

/// The file as one commit left it, read-only.
pub struct RevisionFileItem {
    revision: Revision,
    editor: Entity<Editor>,
    /// git could not read it: why.
    error: Option<SharedString>,
    _load: Task<()>,
}

impl RevisionFileItem {
    /// The file of `revision`, read from `repo`.
    pub fn new(
        repo: Arc<Repository>,
        revision: Revision,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let editor = read_only_editor(&revision.path, window, cx);
        let read = cx.background_spawn({
            let (oid, path) = (revision.oid.clone(), revision.path.clone());
            async move { repo.text_at(&oid, Path::new(&path)) }
        });
        let load = cx.spawn(async move |this, cx| {
            let text = read.await;
            this.update(cx, |this, cx| {
                match text {
                    Ok(Some(text)) => {
                        let document = this.editor.read(cx).document().clone();
                        document.update(cx, |d, cx| {
                            d.set_read_only(false, cx);
                            d.set_text(&text, cx);
                            d.set_read_only(true, cx);
                        });
                    }
                    Ok(None) => {
                        let locale = glint_ui::locale(cx);
                        this.error =
                            Some(glint_l10n::tr!(locale, "The file is not in this commit").into())
                    }
                    Err(err) => this.error = Some(err.to_string().into()),
                }
                cx.emit(ItemEvent::Changed);
                cx.notify();
            })
            .ok();
        });
        Self {
            revision,
            editor,
            error: None,
            _load: load,
        }
    }

    /// The commit and the file.
    pub fn revision(&self) -> &Revision {
        &self.revision
    }

    /// The editor that shows the text.
    pub fn editor(&self) -> &Entity<Editor> {
        &self.editor
    }
}

/// An empty read-only editor, highlighted as `path` is.
fn read_only_editor(path: &str, window: &mut Window, cx: &mut App) -> Entity<Editor> {
    let language = glint_syntax::detect(Path::new(path));
    let document = cx.new(|cx| {
        let mut document = Document::new("", language, cx);
        document.set_read_only(true, cx);
        document
    });
    let mut options = crate::items::editor::editor_options(&glint_base::config::settings(cx));
    glint_base::word_wrap::apply(&mut options, cx);
    options.read_only = true;
    cx.new(|cx| {
        let mut editor = Editor::new(document, window, cx);
        editor.set_options(options, cx);
        editor
    })
}

impl EventEmitter<ItemEvent> for RevisionFileItem {}

impl Focusable for RevisionFileItem {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.read(cx).focus_handle(cx)
    }
}

impl Render for RevisionFileItem {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        match &self.error {
            Some(error) => cannot_read(error.clone(), cx),
            None => div()
                .size_full()
                .bg(t.editor.background)
                .child(self.editor.clone())
                .into_any_element(),
        }
    }
}

impl TabItem for RevisionFileItem {
    fn tab_title(&self, _: &App) -> SharedString {
        self.revision.title()
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::Lucide(IconName::FileCode)
    }

    fn tab_tooltip(&self, _: &App) -> Option<SharedString> {
        Some(format!("{} · {}", self.revision.path, self.revision.short_oid).into())
    }
}
