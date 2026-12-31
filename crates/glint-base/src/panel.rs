//! Values shared by the panel renderer and the window. A guest describes a
//! view. The only authority a row has is a reference to one of this call's
//! sources, resolved again by the window when the person clicks.

use glint_extensions::glint::manifest::{PanelAccess, PanelContribution};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashSet, VecDeque};
use std::fmt;
use std::path::{Path, PathBuf};

#[cfg(test)]
mod tests;

/// A signal for extensions which subscribe to task and window changes.
pub struct SourcesChanged;
impl gpui_kit::Global for SourcesChanged {}

/// Whether any installed extension is contributing panels.
pub fn active(cx: &gpui_kit::App) -> bool {
    cx.has_global::<SourcesChanged>()
}

/// Work can update without a change to the title bar's count. A panel
/// observes the signal and reads only after the update has settled.
pub fn sources_changed(cx: &mut gpui_kit::App) {
    if cx.has_global::<SourcesChanged>() {
        cx.set_global(SourcesChanged)
    }
}

/// The most JSON an extension can retain for one panel.
pub const STATE_BYTES: usize = 64 * 1024;

/// A semantic colour, resolved from the current Glint theme.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Tone {
    /// Plain secondary text.
    #[default]
    Neutral,
    /// Attention required.
    Warning,
    /// An error.
    Danger,
    /// A positive outcome.
    Success,
}

/// A short label on the status bar or a row.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Tag {
    /// The label, always plain text.
    pub text: String,
    /// How it stands out.
    #[serde(default)]
    pub tone: Tone,
    /// A longer explanation for the pointer.
    #[serde(default)]
    pub tooltip: String,
}

/// A choice in an action's menu.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    /// Sent to the panel with the id of its action.
    pub id: String,
    /// Text of the menu row.
    pub label: String,
}

/// A button or menu returning a user gesture to the same panel.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Action {
    /// An opaque name, never interpreted as a command in Glint.
    pub id: String,
    /// The text a person presses.
    pub label: String,
    /// Its shortcut while this panel has focus.
    #[serde(default)]
    pub key: Option<char>,
    /// If present, the menu the button opens.
    #[serde(default)]
    pub options: Vec<Choice>,
}

/// A facet the person can select.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Filter {
    /// Identifies the selection in the next event.
    pub id: String,
    /// The facet's text.
    pub label: String,
    /// The guest decides which facet is selected.
    #[serde(default)]
    pub selected: bool,
    /// Use a known source's mark, with the label as its accessible name.
    pub target: Option<String>,
}

/// Ask Glint to show the live question's controls. The extension cannot
/// supply the prompt, choices, reply or target request id.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Reply {
    /// Time allowed to undo a user-initiated send, up to one minute.
    #[serde(default)]
    pub undo_ms: u64,
}

/// A row of the panel. The optional target, details and actions open in place.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Row {
    /// Unique in this view, stable across updates.
    pub id: String,
    /// Its first line.
    pub title: String,
    /// Its second line.
    #[serde(default)]
    pub detail: String,
    /// A short word at the end of its first line.
    #[serde(default)]
    pub meta: String,
    /// A label beside the row.
    pub badge: Option<Tag>,
    /// A source id that Glint gave the extension for this update.
    pub target: Option<String>,
    /// Glint's own question form for that source.
    pub reply: Option<Reply>,
    /// More text when expanded. Plain text only.
    #[serde(default)]
    pub body: String,
    /// Additional folds shown on expanding this row.
    #[serde(default)]
    pub details: Vec<Detail>,
    /// The row's buttons and menus.
    #[serde(default)]
    pub actions: Vec<Action>,
}

/// A piece of longer text under a heading.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Detail {
    /// What the fold contains.
    pub title: String,
    /// Text revealed when the fold opens.
    pub text: String,
}

/// A collapsible group of rows. The guest owns order, filtering and paging.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Section {
    /// Its stable id.
    pub id: String,
    /// Its heading.
    pub title: String,
    /// The total before paging, if different from the number supplied.
    pub count: Option<u32>,
    /// Its initial fold state.
    #[serde(default)]
    pub collapsed: bool,
    /// Visible page of rows.
    #[serde(default)]
    pub rows: Vec<Row>,
    /// Buttons below the rows, for instance a next page.
    #[serde(default)]
    pub actions: Vec<Action>,
}

/// A complete response from the panel export.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct View {
    /// Heading inside the tool. The tab keeps its manifest name.
    pub title: String,
    /// Additional context, under the heading.
    pub description: String,
    /// Text for an empty list.
    pub empty: String,
    /// Its contribution to the status bar.
    pub status: Option<Tag>,
    /// The choices above the list.
    pub filters: Vec<Filter>,
    /// Actions above the sections.
    pub actions: Vec<Action>,
    /// Its sections in display order.
    pub sections: Vec<Section>,
    /// Local JSON to carry into the next update, when storage was granted.
    pub state: Value,
    /// Ephemeral data carried between calls while active.
    pub memory: Value,
    /// Time of the next update in Unix milliseconds.
    pub wake_at: Option<u64>,
    /// A request to notify the person locally.
    pub notify: Option<String>,
}

/// An unusable answer from a particular panel.
#[derive(Debug)]
pub struct Invalid {
    panel: String,
    reason: &'static str,
    source: Option<serde_json::Error>,
}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Panel {}: {}", self.panel, self.reason)?;
        if let Some(reason) = &self.source {
            write!(f, ": {reason}")?;
        }
        Ok(())
    }
}
impl std::error::Error for Invalid {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source.as_ref().map(|err| err as _)
    }
}

fn plain(text: &str, bytes: usize) -> bool {
    text.len() <= bytes && !text.chars().any(char::is_control)
}
fn label(text: &str) -> bool {
    !text.trim().is_empty() && plain(text, 512)
}
fn id(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
}
fn tag(tag: &Tag) -> bool {
    label(&tag.text) && tag.text.len() <= 120 && plain(&tag.tooltip, 512)
}
fn actions(items: &[Action]) -> bool {
    let mut ids = HashSet::new();
    let mut keys = HashSet::new();
    items.len() <= 12
        && items.iter().all(|a| {
            let mut choices = HashSet::new();
            id(&a.id)
                && ids.insert(&a.id)
                && label(&a.label)
                && a.options.len() <= 24
                && a.key.is_none_or(|k| {
                    a.options.is_empty()
                        && (k.is_ascii_alphabetic() || k == '?')
                        && !matches!(k.to_ascii_lowercase(), 'j' | 'k')
                        && keys.insert(k.to_ascii_lowercase())
                })
                && a.options
                    .iter()
                    .all(|c| id(&c.id) && choices.insert(&c.id) && label(&c.label))
        })
}
impl View {
    /// Checks the response as a whole before any state, timer or control is
    /// accepted. A source is absent, navigable, or an answerable question.
    pub fn read(
        value: Value,
        panel: &PanelContribution,
        source: impl Fn(&str) -> Option<bool>,
    ) -> Result<Self, Invalid> {
        let bad = |reason| Invalid {
            panel: panel.id.clone(),
            reason,
            source: None,
        };
        let view: Self = serde_json::from_value(value).map_err(|source| Invalid {
            source: Some(source),
            ..bad("invalid view")
        })?;
        if !plain(&view.title, 512)
            || !plain(&view.description, 1024)
            || !plain(&view.empty, 1024)
            || !actions(&view.actions)
            || view.sections.len() > 32
            || view.filters.len() > 64
        {
            return Err(bad("invalid heading, actions or section count"));
        }
        if let Some(status) = &view.status
            && (!panel.status_bar || !tag(status))
        {
            return Err(bad("unexpected or invalid status item"));
        }
        if let Some(text) = &view.notify
            && (!panel.access.contains(&PanelAccess::Notifications) || !label(text))
        {
            return Err(bad("unexpected or invalid notification"));
        }
        if !view.state.is_null()
            && (!panel.access.contains(&PanelAccess::Storage)
                || view.state.to_string().len() > STATE_BYTES)
        {
            return Err(bad("unexpected or oversized saved state"));
        }
        if view.memory.to_string().len() > STATE_BYTES {
            return Err(bad("oversized temporary state"));
        }
        let mut filters = HashSet::new();
        if view.filters.iter().filter(|f| f.selected).count() > 1
            || !view.filters.iter().all(|f| {
                id(&f.id)
                    && filters.insert(&f.id)
                    && label(&f.label)
                    && f.target.as_deref().is_none_or(|t| source(t).is_some())
            })
        {
            return Err(bad("invalid filters"));
        }
        let mut rows = HashSet::new();
        let mut groups = HashSet::new();
        for s in &view.sections {
            if !id(&s.id)
                || !groups.insert(&s.id)
                || rows.contains(&s.id)
                || !label(&s.title)
                || !actions(&s.actions)
                || s.actions.iter().any(|action| action.key.is_some())
                || s.count
                    .is_some_and(|n| u64::from(n) < u64::try_from(s.rows.len()).unwrap_or(u64::MAX))
            {
                return Err(bad("invalid section"));
            }
            for r in &s.rows {
                if !id(&r.id)
                    || !rows.insert(&r.id)
                    || groups.contains(&r.id)
                    || rows.len() > 256
                    || !label(&r.title)
                    || !plain(&r.detail, 2048)
                    || !plain(&r.meta, 120)
                    || r.body.len() > 16384
                    || r.badge.as_ref().is_some_and(|b| !tag(b))
                    || !actions(&r.actions)
                    || r.details.len() > 8
                    || !r
                        .details
                        .iter()
                        .all(|d| label(&d.title) && d.text.len() <= 16384)
                {
                    return Err(bad("invalid row"));
                }
                let live = r.target.as_deref().and_then(&source);
                if r.target.is_some() && live.is_none() {
                    return Err(bad("unknown row target"));
                }
                if let Some(reply) = &r.reply
                    && (live != Some(true)
                        || reply.undo_ms > 60_000
                        || !panel.access.contains(&PanelAccess::Reply))
                {
                    return Err(bad("a reply needs a current question and permission"));
                }
            }
        }
        Ok(view)
    }
}

/// Coalesces repeated source changes while a panel is busy. Every gesture
/// carries a fresh snapshot too, so a queued gesture subsumes a refresh.
#[derive(Default)]
pub struct Mailbox {
    changed: bool,
    pending: VecDeque<Value>,
}

impl Mailbox {
    /// Whether a completed call has a successor to run.
    pub fn has_work(&self) -> bool {
        self.changed || !self.pending.is_empty()
    }

    /// Request the latest source snapshot.
    pub fn changed(&mut self) {
        self.changed = true;
    }
    /// Queues a gesture. A full queue gives backpressure to the caller.
    pub fn push(&mut self, event: Value) -> bool {
        if self.pending.len() >= 32 {
            return false;
        }
        self.pending.push_back(event);
        true
    }
    /// Takes one event to run, if there is work.
    pub fn take(&mut self) -> Option<Value> {
        let needs = std::mem::take(&mut self.changed);
        self.pending
            .pop_front()
            .or_else(|| needs.then(|| json!({"type":"sync"})))
    }
}

/// The panel's data lives outside both the project and the installed extension.
/// Construct paths from validated ids only, including on linked installs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateFile(PathBuf);

impl StateFile {
    /// The store for this extension and panel under the application's data root.
    pub fn new(root: &Path, extension: &str, panel: &str) -> Option<Self> {
        if !glint_extensions::glint::manifest::is_id(extension)
            || !id(panel)
            || !panel.starts_with(&format!("{extension}."))
            || panel.contains(':')
        {
            return None;
        }
        // Encoding distinguishes two command names that differ only in case
        // even on a case-insensitive volume.
        use std::fmt::Write as _;
        let mut dir = root.join("panel-state").join(extension);
        for part in panel.as_bytes().chunks(48) {
            let mut encoded = String::with_capacity(part.len() * 2);
            for byte in part {
                write!(&mut encoded, "{byte:02x}").ok()?;
            }
            dir.push(encoded);
        }
        Some(Self(dir.join("state.json")))
    }

    /// Reads the saved JSON on a background thread, with a hard size bound.
    pub fn read(&self) -> Result<Value, StateError> {
        use std::io::Read as _;
        let file = match std::fs::File::open(&self.0) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Value::Null),
            Err(e) => return Err(self.error(e)),
        };
        let mut bytes = Vec::new();
        file.take(u64::try_from(STATE_BYTES + 1).unwrap_or(u64::MAX))
            .read_to_end(&mut bytes)
            .map_err(|e| self.error(e))?;
        self.check(bytes.len())?;
        serde_json::from_slice(&bytes).map_err(|e| self.error(std::io::Error::other(e)))
    }

    /// Atomically replaces this panel's JSON, off the UI thread.
    pub fn save(&self, value: &Value) -> Result<(), StateError> {
        let text = value.to_string();
        self.check(text.len())?;
        glint_settings::edit::write_atomic(&self.0, &text).map_err(|e| self.error(e))
    }

    fn check(&self, len: usize) -> Result<(), StateError> {
        if len <= STATE_BYTES {
            return Ok(());
        }
        Err(self.error(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "panel data exceeds 64 KB",
        )))
    }

    fn error(&self, source: std::io::Error) -> StateError {
        StateError {
            path: self.0.clone(),
            source,
        }
    }
}

/// A panel's local data could not be read or written.
#[derive(Debug)]
pub struct StateError {
    path: PathBuf,
    source: std::io::Error,
}
impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path.display(), self.source)
    }
}
impl std::error::Error for StateError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}
