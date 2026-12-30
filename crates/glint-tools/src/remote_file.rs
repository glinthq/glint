//! A file a chat on another machine names, opened read-only: its text is read over SSH from that
//! machine, and a bar above it says where it is ("On Home PC · read-only"). Files there are not
//! edited from here: the agent there owns them.

use std::path::{Path, PathBuf};

use glint_editor::{Document, Editor, EditorOptions};
use glint_platform::remote::Machine;
use glint_ui::{IconName, icon};
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Task, Window, div, px,
};

/// A read-only view of a file on another machine.
pub struct RemoteFileView {
    /// The machine's name ("Home PC").
    machine: String,
    /// The file there, as that machine writes it.
    path: String,
    /// The file's path here, under the chat's folder: what the tab shows.
    shown: PathBuf,
    editor: Entity<Editor>,
    /// The 1-based line to show once the text came.
    line: Option<u32>,
    /// The text came: reading it is over.
    loaded: bool,
    /// It could not be read there: why.
    error: Option<SharedString>,
    _load: Task<()>,
}

impl RemoteFileView {
    /// Reads `path` on `machine` (named `name`) in the background and shows it read-only;
    /// `shown` is its path under the chat's folder here.
    pub fn new(
        machine: Machine,
        name: String,
        path: String,
        shown: PathBuf,
        options: EditorOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let language = glint_syntax::detect(&shown);
        let document = cx.new(|cx| {
            let mut document = Document::new("", language, cx);
            document.set_read_only(true, cx);
            document
        });
        let options = EditorOptions {
            read_only: true,
            ..options
        };
        let editor = cx.new(|cx| {
            let mut editor = Editor::new(document, window, cx);
            editor.set_options(options, cx);
            editor
        });
        let read = cx.background_spawn({
            let path = path.clone();
            async move { machine.read_file(&path) }
        });
        let load = cx.spawn(async move |this, cx| {
            let read = read.await;
            this.update(cx, |this, cx| {
                let locale = glint_ui::locale(cx);
                match read {
                    Ok(Some(bytes)) => {
                        let text = String::from_utf8_lossy(&bytes).into_owned();
                        let document = this.editor.read(cx).document().clone();
                        document.update(cx, |d, cx| {
                            d.set_read_only(false, cx);
                            d.set_text(&text, cx);
                            d.set_read_only(true, cx);
                        });
                        if let Some(line) = this.line {
                            this.editor
                                .update(cx, |editor, cx| editor.go_to(line as usize, 1, cx));
                        }
                    }
                    Ok(None) => {
                        this.error = Some(
                            glint_l10n::tr!(
                                locale,
                                "{path} is not on {machine}.",
                                path = this.path,
                                machine = this.machine
                            )
                            .into(),
                        );
                    }
                    Err(error) => this.error = Some(error.to_string().into()),
                }
                this.loaded = true;
                cx.notify();
            })
            .ok();
        });
        Self {
            machine: name,
            path,
            shown,
            editor,
            line: None,
            loaded: false,
            error: None,
            _load: load,
        }
    }

    /// Shows the 1-based `line`: now, or once the text came.
    pub fn go_to_line(&mut self, line: u32, cx: &mut Context<Self>) {
        self.line = Some(line);
        if self.loaded {
            self.editor
                .update(cx, |editor, cx| editor.go_to(line as usize, 1, cx));
        }
    }

    /// The machine's name.
    pub fn machine(&self) -> &str {
        &self.machine
    }

    /// The file there.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The file's path here, under the chat's folder.
    pub fn shown(&self) -> &Path {
        &self.shown
    }

    /// Whether reading it is over (it came, or it could not be read).
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// Why it could not be read, if it could not.
    pub fn error(&self) -> Option<&str> {
        self.error.as_ref().map(SharedString::as_ref)
    }

    /// The text shown.
    pub fn text(&self, cx: &App) -> String {
        self.editor.read(cx).document().read(cx).text().to_string()
    }

    /// Whether the text can be changed here: never.
    pub fn is_editable(&self, cx: &App) -> bool {
        self.editor.read(cx).document().read(cx).is_editable()
    }

    /// The bar's words: "On Home PC · read-only".
    pub fn bar(&self, cx: &App) -> String {
        glint_l10n::tr!(
            glint_ui::locale(cx),
            "On {machine} · read-only",
            machine = self.machine
        )
    }

    /// The editor that shows the text.
    pub fn editor(&self) -> &Entity<Editor> {
        &self.editor
    }
}

impl Focusable for RemoteFileView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.read(cx).focus_handle(cx)
    }
}

impl Render for RemoteFileView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = glint_theme::theme(cx).clone();
        let bar = div()
            .id("remote-file-bar")
            .debug_selector(|| "remote-file-bar".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .px(px(12.))
            .h(px(28.))
            .border_b_1()
            .border_color(t.border.subtle)
            .bg(t.surface.panel)
            .text_size(t.font.ui_size_sm)
            .text_color(t.text.muted)
            .child(icon(IconName::Server, px(13.), t.text.muted))
            .child(SharedString::from(self.bar(cx)))
            .child(div().flex_1())
            .child(
                div()
                    .text_color(t.text.faint)
                    .truncate()
                    .child(SharedString::from(self.path.clone())),
            );
        let body = match &self.error {
            Some(error) => div()
                .flex_1()
                .p(px(16.))
                .text_color(t.text.muted)
                .child(error.clone())
                .into_any_element(),
            None => div()
                .flex_1()
                .min_h_0()
                .child(self.editor.clone())
                .into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.editor.background)
            .child(bar)
            .child(body)
    }
}
