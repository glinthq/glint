//! What the embedding app does for extensions: the parts of the host's functions that
//! need Glint's UI, its settings, its downloads and its projects.

use std::path::{Path, PathBuf};

use crate::{Document, Level, PickItem, TextEdit};

/// Why the app did not do what an extension asked: its own error, whole. The extension gets
/// its text.
pub type ServiceError = Box<dyn std::error::Error + Send + Sync>;

/// What the app does for the host.
///
/// The host checks every call against the extension's permissions first: a method here
/// is only called for what the extension may do. Each method runs on the calling
/// extension's own thread, never the UI thread, and may block: [`Services::notify`] and
/// [`Services::pick`] wait for the person, [`Services::download`] for the network.
pub trait Services: Send + Sync + 'static {
    /// Writes a line to the extension's log, which is in Glint's log under its id.
    fn log(&self, extension: &str, level: Level, message: &str);

    /// The repeated-stop limit was reached. Other contributions from the
    /// same extension may still have deferred work to cancel.
    fn stopped(&self, _extension: &str) {}

    /// The value of the settings key `key` as JSON text: the person's, else the
    /// default its extension declares. `key` is one of `extension`'s own.
    fn setting(&self, extension: &str, key: &str) -> Option<String>;

    /// An application-wide panel has no current project. A service that
    /// cannot separate user settings from project overrides must decline.
    fn panel_setting(&self, _extension: &str, _key: &str) -> Option<String> {
        None
    }

    /// The folder of `extension`'s download `name`, fetched first if it is missing, with its
    /// progress in the title bar (within the limits of a download). `name` is declared in its
    /// manifest.
    fn download(&self, extension: &str, name: &str) -> Result<PathBuf, ServiceError>;

    /// Where the program `name` is for `project`: the project's own copy, then `PATH`,
    /// as Glint finds a language server's program. `name` is one the extension
    /// declares, and `project` is open.
    fn which(&self, project: &Path, name: &str) -> Option<PathBuf>;

    /// The folders open in Glint, which an extension may read with its `files`
    /// permission and name as a project.
    fn projects(&self) -> Vec<PathBuf>;

    /// The active document, for a command of `extension`: of the window it was run in.
    fn active_document(&self, extension: &str) -> Option<Document>;

    /// Applies `edits` to the open document `path` as one step of its undo history,
    /// for a command. An error when it is not open, or an edit is out of its text. A path
    /// [`Services::active_document`] gave comes back spelled as it gave it, and another one
    /// with the folder of [`Services::projects`] it is in.
    ///
    /// The offsets are of the text `extension` has: with `read`, that is the file's whole
    /// text as it read it from the disk, line ends and byte order mark included; without, the
    /// text [`Services::active_document`] gave, or what the edits before these made of either.
    /// An error when the document is not that text any more.
    fn apply_edits(
        &self,
        extension: &str,
        path: &Path,
        read: Option<&str>,
        edits: &[TextEdit],
    ) -> Result<(), ServiceError>;

    /// Shows a notification from `extension`. With `buttons`, waits for the person: the
    /// index of the button pressed, or `None` when it was closed. Without, returns at once.
    fn notify(
        &self,
        extension: &str,
        level: Level,
        message: &str,
        buttons: &[String],
    ) -> Option<u32>;

    /// Shows a pick list from `extension` and waits for the person: the index of the
    /// item picked, or `None` when it was closed.
    fn pick(&self, extension: &str, title: &str, items: &[PickItem]) -> Option<u32>;

    /// Opens `path`, a file of an open project, in Glint, at the byte `offset` if given,
    /// for a command of an extension with the `files` permission. The path is spelled as in
    /// [`Services::apply_edits`].
    fn open(&self, extension: &str, path: &Path, offset: Option<u64>) -> Result<(), ServiceError>;
}
