//! A file on another machine, opened from a chat that runs there: its text read over SSH,
//! read-only, under the bar "On Home PC · read-only". Not restored after a restart.

use std::path::{Path, PathBuf};

use glint_editor::EditorOptions;
use glint_platform::remote::Machine;
use glint_tools::remote_file::RemoteFileView;
use glint_ui::IconName;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    Render, SharedString, Window,
};

use glint_base::item::{ItemEvent, TabIcon, TabItem};

/// The tab of a file on another machine.
pub struct RemoteFileItem {
    view: Entity<RemoteFileView>,
}

impl RemoteFileItem {
    /// The file at `path` on `machine` (named `name`), shown as `shown` here.
    pub fn new(
        machine: Machine,
        name: String,
        path: String,
        shown: PathBuf,
        options: EditorOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let view =
            cx.new(|cx| RemoteFileView::new(machine, name, path, shown, options, window, cx));
        Self { view }
    }

    /// The view: the bar and the editor.
    pub fn view(&self) -> &Entity<RemoteFileView> {
        &self.view
    }

    /// Whether this tab is the file `path` on the machine `name`.
    pub fn is_file(&self, name: &str, path: &str, cx: &App) -> bool {
        let view = self.view.read(cx);
        view.machine() == name && view.path() == path
    }
}

impl EventEmitter<ItemEvent> for RemoteFileItem {}

impl Focusable for RemoteFileItem {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.view.read(cx).focus_handle(cx)
    }
}

impl Render for RemoteFileItem {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.view.clone()
    }
}

impl TabItem for RemoteFileItem {
    fn tab_title(&self, cx: &App) -> SharedString {
        let shown: &Path = self.view.read(cx).shown();
        shown
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.view.read(cx).path().to_owned())
            .into()
    }

    fn tab_icon(&self, _: &App) -> TabIcon {
        TabIcon::Lucide(IconName::FileCode)
    }

    fn tab_tooltip(&self, cx: &App) -> Option<SharedString> {
        let view = self.view.read(cx);
        Some(format!("{} · {}", view.path(), view.machine()).into())
    }
}
