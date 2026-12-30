//! A GitHub Actions job's log as a read-only tab.
//!
//! The text is the log cut into the job's steps (`glint_github::cut`): each step a header
//! line (`✓ Set up job · 2s`) with its lines indented under it, so the editor's
//! indentation folding folds each step. When the tab opens every step is folded except the
//! first failed one, which stays open with the caret on its header; opened at a step, that
//! step stays open instead. The tab is titled `<job> · #<run>`, is not restored after a
//! restart, and shows "The log is ready when the job finishes" for a job that has not.

use glint_editor::{Document, Editor};
use glint_github::JobLog;
use glint_kit::button::Button;
use glint_ui::{EmptyState, IconName};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Window, div, px,
};

use glint_base::item::{ItemEvent, TabIcon, TabItem};

/// What the tab holds.
#[derive(Clone, Debug, PartialEq, Eq)]
enum State {
    Loading,
    Ready,
    /// The job has not finished: no log yet.
    Pending,
    /// The log could not be read; why.
    Failed(String),
}

/// A job's log. See the [module docs](self).
pub struct LogItem {
    job: u64,
    title: SharedString,
    html_url: String,
    state: State,
    log: Option<JobLog>,
    /// The step to show, by GitHub's `number`; `None`: the first failed one.
    step: Option<u32>,
    editor: Entity<Editor>,
    focus: FocusHandle,
}

impl EventEmitter<ItemEvent> for LogItem {}

impl LogItem {
    /// A tab for job `job`, loading. `html_url` is the job's page on github.com.
    pub fn new(
        job: u64,
        title: String,
        html_url: String,
        step: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let editor = read_only_editor("", window, cx);
        Self {
            job,
            title: title.into(),
            html_url,
            state: State::Loading,
            log: None,
            step,
            editor,
            focus: cx.focus_handle(),
        }
    }

    /// The job whose log this is.
    pub fn job_id(&self) -> u64 {
        self.job
    }

    /// `<job> · #<run>`.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// The editor that shows the log.
    pub fn editor(&self) -> &Entity<Editor> {
        &self.editor
    }

    /// The log, once it is read.
    pub fn log(&self) -> Option<&JobLog> {
        self.log.as_ref()
    }

    /// The log arrived: shows it, folded at `self.step`.
    pub fn set_log(&mut self, log: JobLog, window: &mut Window, cx: &mut Context<Self>) {
        // The tab had the keyboard while it read the log (its placeholder's handle): the
        // log takes it, so the caret shows and the keys move through the log.
        let had_focus = self.focus.contains_focused(window, cx);
        self.editor = read_only_editor(&log.text, window, cx);
        self.log = Some(log);
        self.state = State::Ready;
        self.fold(cx);
        if had_focus {
            let handle = gpui_kit::Focusable::focus_handle(self.editor.read(cx), cx);
            window.focus(&handle, cx);
        }
        cx.emit(ItemEvent::Changed);
        cx.notify();
    }

    /// Whether the log has been read into the tab.
    pub fn has_log(&self) -> bool {
        self.log.is_some()
    }

    /// The log is being read.
    pub fn set_loading(&mut self, cx: &mut Context<Self>) {
        if self.log.is_none() {
            self.state = State::Loading;
            cx.notify();
        }
    }

    /// The job has not finished.
    pub fn set_pending(&mut self, cx: &mut Context<Self>) {
        self.state = State::Pending;
        cx.notify();
    }

    /// The log could not be read.
    pub fn set_failed(&mut self, error: String, cx: &mut Context<Self>) {
        self.state = State::Failed(error);
        cx.notify();
    }

    /// Shows the log at `step` (open, the caret on its header), or at the first failed
    /// step; the other steps fold.
    /// Opened again: at `step`, the step opens with the caret on its header and the
    /// other steps fold; with no step, the log stays as the person left it.
    pub fn show_step(&mut self, step: Option<u32>, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(number) = step else {
            return;
        };
        self.step = step;
        let Some(log) = &self.log else {
            return;
        };
        let Some(target) = log.step(number).cloned() else {
            return;
        };
        let steps = log.steps.clone();
        self.editor.update(cx, |editor, cx| {
            for step in &steps {
                if step.has_lines() && step.header != target.header {
                    editor.fold_rows(step.header, step.last, cx);
                }
            }
            if target.has_lines() {
                // Revealing a line of the step opens the fold that hides it.
                let line = {
                    use glint_text::RopeExt as _;
                    editor
                        .document()
                        .read(cx)
                        .text()
                        .line_range(target.header + 1)
                };
                editor.reveal_range(line, cx);
            }
            editor.go_to(target.header + 1, 1, cx);
        });
        cx.notify();
    }

    fn fold(&mut self, cx: &mut Context<Self>) {
        let Some(log) = &self.log else {
            return;
        };
        let open = match self.step {
            Some(number) => log.step(number),
            None => log.first_failed(),
        }
        .map(|s| s.header);
        let steps = log.steps.clone();
        self.editor.update(cx, |editor, cx| {
            for step in &steps {
                if step.has_lines() && Some(step.header) != open {
                    editor.fold_rows(step.header, step.last, cx);
                }
            }
            if let Some(header) = open {
                editor.go_to(header + 1, 1, cx);
            }
        });
    }
}

/// An editor over `text` that cannot change it.
fn read_only_editor(text: &str, window: &mut Window, cx: &mut App) -> Entity<Editor> {
    let document = cx.new(|cx| {
        let mut document = Document::new(text, None, cx);
        document.set_read_only(true, cx);
        document
    });
    let mut options = crate::items::editor::editor_options(&glint_base::config::settings(cx));
    glint_base::word_wrap::apply(&mut options, cx);
    options.read_only = true;
    options.folding = true;
    options.problems_widget = false;
    cx.new(|cx| {
        let mut editor = Editor::new(document, window, cx);
        editor.set_options(options, cx);
        editor
    })
}

impl Focusable for LogItem {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.state {
            State::Ready => self.editor.read(cx).focus_handle(cx),
            _ => self.focus.clone(),
        }
    }
}

impl Render for LogItem {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let url = self.html_url.clone();
        let open_on_github = move || {
            let url = url.clone();
            Button::new("log-open-on-github")
                .outline()
                .label("Open on GitHub")
                .on_click(move |_, _, cx| cx.open_url(&url))
        };
        let message = |title: String, description: Option<String>, button: bool| {
            let mut empty = EmptyState::new(title).icon(IconName::ScrollText);
            if let Some(description) = description {
                empty = empty.description(description);
            }
            div()
                .size_full()
                .track_focus(&self.focus)
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(12.))
                .child(empty)
                .when_button(button, open_on_github())
        };
        match &self.state {
            State::Ready => div()
                .size_full()
                .bg(t.editor.background)
                .child(self.editor.clone())
                .into_any_element(),
            State::Loading => message("Reading the log…".into(), None, false).into_any_element(),
            State::Pending => message(
                "The log is ready when the job finishes".into(),
                Some("Its steps and their progress are on GitHub meanwhile.".into()),
                true,
            )
            .into_any_element(),
            State::Failed(error) => message(error.clone(), None, true).into_any_element(),
        }
    }
}

/// Adds `button` to a column when `show`.
trait WhenButton {
    fn when_button(self, show: bool, button: Button) -> Self;
}

impl WhenButton for gpui_kit::Div {
    fn when_button(self, show: bool, button: Button) -> Self {
        if show { self.child(button) } else { self }
    }
}

impl TabItem for LogItem {
    fn tab_title(&self, _: &App) -> SharedString {
        self.title.clone()
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::Lucide(IconName::ScrollText)
    }
}
