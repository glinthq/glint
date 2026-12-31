//! A panel update is an untrusted description of a view. Check the whole
//! document before the window shows it or accepts state, timers or messages.

use super::manifest::{PanelAccess, PanelContribution};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;
use std::fmt;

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

/// How the panel response failed validation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvalidKind {
    /// The response or a control has the wrong shape.
    Structure,
    /// The panel has no access to this capability.
    Access,
    /// The host did not supply this target for this update.
    Target,
    /// A state value exceeds the per-panel budget.
    StateSize,
}

/// An unusable answer from a particular panel.
#[derive(Debug)]
pub struct Invalid {
    /// Which panel supplied the response.
    pub panel: String,
    /// What went wrong, independent of the displayed text.
    pub kind: InvalidKind,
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
// Serde also accepts a struct as a positional array, even an empty one
// for a defaulted struct. The protocol has named objects only. State and
// memory are opaque JSON and may themselves contain arrays.
fn named_objects(value: &Value) -> bool {
    value.as_object().is_some_and(|fields| {
        fields.iter().all(|(name, value)| match name.as_str() {
            "status" | "badge" | "reply" => value.is_null() || value.is_object(),
            "sections" | "rows" | "actions" | "options" | "details" | "filters" => value
                .as_array()
                .is_some_and(|items| items.iter().all(named_objects)),
            _ => true,
        })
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
        let invalid = |kind, reason| Invalid {
            panel: panel.id.clone(),
            kind,
            reason,
            source: None,
        };
        let bad = |reason| invalid(InvalidKind::Structure, reason);
        if !named_objects(&value) {
            return Err(bad("the view and its controls must be JSON objects"));
        }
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
        if view.status.is_some() && !panel.status_bar {
            return Err(invalid(InvalidKind::Access, "unexpected status item"));
        }
        if view.notify.is_some() && !panel.access.contains(&PanelAccess::Notifications) {
            return Err(invalid(InvalidKind::Access, "unexpected notification"));
        }
        if view.status.as_ref().is_some_and(|s| !tag(s))
            || view.notify.as_deref().is_some_and(|s| !label(s))
        {
            return Err(bad("invalid status or notification"));
        }
        if !view.state.is_null() && !panel.access.contains(&PanelAccess::Storage) {
            return Err(invalid(InvalidKind::Access, "unexpected saved state"));
        }
        if view.memory.to_string().len() > STATE_BYTES || view.state.to_string().len() > STATE_BYTES
        {
            return Err(invalid(InvalidKind::StateSize, "oversized panel state"));
        }
        let mut filters = HashSet::new();
        if view.filters.iter().filter(|f| f.selected).count() > 1
            || !view
                .filters
                .iter()
                .all(|f| id(&f.id) && filters.insert(&f.id) && label(&f.label))
        {
            return Err(bad("invalid filters"));
        }
        if view
            .filters
            .iter()
            .filter_map(|f| f.target.as_deref())
            .any(|id| source(id).is_none())
        {
            return Err(invalid(InvalidKind::Target, "unknown filter target"));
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
                    return Err(invalid(InvalidKind::Target, "unknown row target"));
                }
                if let Some(reply) = &r.reply {
                    if !panel.access.contains(&PanelAccess::Reply) {
                        return Err(invalid(InvalidKind::Access, "a reply needs permission"));
                    }
                    if live != Some(true) {
                        return Err(invalid(
                            InvalidKind::Target,
                            "a reply needs a current question",
                        ));
                    }
                    if reply.undo_ms > 60_000 {
                        return Err(bad("the undo interval exceeds one minute"));
                    }
                }
            }
        }
        Ok(view)
    }
}
