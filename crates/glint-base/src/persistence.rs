//! What Glint remembers between runs, outside the project:
//!
//! - `<data>/workspaces/<id>/layout.json` — panels (open, size, tabs), editor splits
//!   and their tabs, recent files, per workspace ([`WorkspaceLayout`]);
//! - `<data>/recent.json` — recent workspaces ([`RecentWorkspace`]);
//! - `<data>/state.json` — app flags such as the first-run onboarding ([`AppFlags`]);
//! - `<data>/agents-window.json` — whether the Agents window was open at quit, its column widths,
//!   its selection and its own chats ([`AgentsWindowState`]);
//! - `<data>/trusted.json` — folders whose git hooks and filters may run
//!   ([`TrustedFolders`]);
//! - `<data>/workspaces/<id>/comments.json` — a folder's comments on changed lines, until they are
//!   sent or discarded ([`CommentsKeeper`]);
//! - `<data>/workspaces/<id>/findings.json` — each chat's last Find Issues of a folder, its
//!   findings and what became of them ([`FindingsKeeper`]).
//!
//! `<data>` is `$GLINT_DATA_DIR` when set (tests, screenshots, portable installs),
//! otherwise the platform's folder for application state (`~/Library/Application
//! Support/Glint`, `~/.local/share/glint`, `%LOCALAPPDATA%\Glint`). Nothing is ever
//! written into the repository. Writes are atomic
//! (temporary file + rename); unreadable or corrupt files are treated as missing.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Current `layout.json` format version.
pub const LAYOUT_VERSION: u32 = 1;
/// Recent workspaces kept.
pub const MAX_RECENT: usize = 20;

/// The data directory: `$GLINT_DATA_DIR`, else the platform's (macOS
/// `~/Library/Application Support/Glint`, Linux `~/.local/share/glint`, Windows
/// `%LOCALAPPDATA%\Glint`; see `glint_settings::paths`).
pub fn data_dir() -> Option<PathBuf> {
    glint_settings::paths::data_dir()
}

/// A stable, file-system friendly id for a workspace root: the folder name plus a
/// 64-bit FNV-1a hash of the absolute path (`ide-1f3a…`).
pub fn workspace_id(root: &Path) -> String {
    let path = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
    let text = path.to_string_lossy();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let name: String = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "root".into())
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(32)
        .collect();
    format!("{name}-{hash:016x}")
}

/// What an extension page of an Open VSX extension keeps of its listing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedListing {
    /// Its publisher there.
    pub namespace: String,
    /// Its name there.
    pub name: String,
    /// The version listed.
    pub version: String,
    /// Its display name.
    pub display_name: String,
    /// One line about it.
    #[serde(default)]
    pub description: String,
    /// How many had downloaded it.
    #[serde(default)]
    pub downloads: u64,
}

impl From<&glint_extensions::openvsx::Listing> for SavedListing {
    fn from(listing: &glint_extensions::openvsx::Listing) -> Self {
        Self {
            namespace: listing.namespace.clone(),
            name: listing.name.clone(),
            version: listing.version.clone(),
            display_name: listing.display_name.clone(),
            description: listing.description.clone(),
            downloads: listing.downloads,
        }
    }
}

impl From<SavedListing> for glint_extensions::openvsx::Listing {
    fn from(saved: SavedListing) -> Self {
        Self {
            namespace: saved.namespace,
            name: saved.name,
            version: saved.version,
            display_name: saved.display_name,
            description: saved.description,
            downloads: saved.downloads,
        }
    }
}

/// One tab, serialized.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SerializedItem {
    /// A file view; `path` is root-relative when inside the root.
    File {
        /// Path (root-relative or absolute).
        path: String,
        /// Italic preview tab.
        #[serde(default)]
        preview: bool,
        /// 0-based cursor line.
        #[serde(default)]
        line: u32,
        /// 0-based cursor column (bytes within the line).
        #[serde(default)]
        column: u32,
    },
    /// A tool instance (`"files"`, `"terminal"`…).
    Tool {
        /// Tool id.
        tool: String,
        /// What the tool keeps across restarts, as it writes it (an agent
        /// chat: its conversation and how it runs).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        state: Option<serde_json::Value>,
    },
    /// The welcome tab.
    Welcome,
    /// The first-run onboarding tab.
    Onboarding,
    /// The settings editor.
    Settings,
    /// The former Extensions tab, now a side panel: a saved layout that has it still reads, and
    /// loads without it.
    Extensions {
        /// The section it showed.
        #[serde(default)]
        section: String,
    },
    /// An extension's page.
    ExtensionPage {
        /// `"glint"`, `"openVsx"`, or the editor it is installed in
        /// ("Cursor").
        from: String,
        /// The extension's id.
        id: String,
        /// Open VSX's listing, for the page of one that is not installed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        listing: Option<SavedListing>,
    },
    /// The board of the project's tasks; its view and filter are the project's, in
    /// [`WorkspaceLayout::board`].
    WorkBoard,
    /// A Markdown preview; `path` is root-relative when inside the root.
    MarkdownPreview {
        /// Path (root-relative or absolute).
        path: String,
        /// It follows the active Markdown editor rather than keeping its file. Up to 0.13 every
        /// preview followed unless it was `locked`; nobody had chosen that, so it is not read.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        follows: bool,
    },
}

/// A tab strip.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SerializedPane {
    /// Tabs in order.
    #[serde(default)]
    pub tabs: Vec<SerializedItem>,
    /// Active tab index.
    #[serde(default)]
    pub active: usize,
}

/// The editor area: panes and splits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SerializedMember {
    /// One editor island.
    Pane(SerializedPane),
    /// Islands side by side (`horizontal`) or stacked (`vertical`).
    Split {
        /// `"horizontal"` or `"vertical"`.
        axis: String,
        /// Relative sizes.
        flexes: Vec<f32>,
        /// Children.
        members: Vec<SerializedMember>,
    },
}

impl Default for SerializedMember {
    fn default() -> Self {
        SerializedMember::Pane(SerializedPane::default())
    }
}

/// A side or bottom panel.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SerializedPanel {
    /// Visible.
    #[serde(default)]
    pub open: bool,
    /// Width (left/right) or height (bottom) in logical pixels.
    #[serde(default)]
    pub size: f32,
    /// Tool tabs.
    #[serde(default)]
    pub pane: SerializedPane,
}

/// `layout.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceLayout {
    /// Format version.
    #[serde(default)]
    pub version: u32,
    /// Left panel.
    #[serde(default)]
    pub left: SerializedPanel,
    /// Bottom panel.
    #[serde(default)]
    pub bottom: SerializedPanel,
    /// Right panel.
    #[serde(default)]
    pub right: SerializedPanel,
    /// Editor area.
    #[serde(default)]
    pub center: SerializedMember,
    /// Index of the active editor pane (depth-first order).
    #[serde(default)]
    pub active_pane: usize,
    /// Recently opened files, most recent first (root-relative).
    #[serde(default)]
    pub recent_files: Vec<String>,
    /// Ids of the tools that were added to this saved layout once, when Glint gained them. A tool
    /// named here is not added again, so a person who closed it keeps it closed; the field is
    /// optional so the version stays.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub offered: Vec<String>,
    /// The board's view and filter, kept per project like the islands, so they come back with the
    /// tab and when it is opened again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<SavedBoard>,
}

/// What the board keeps per project.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedBoard {
    /// `list` or `board`.
    #[serde(default)]
    pub view: String,
    /// The filter's words.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub filter: String,
    /// The filter's agent, by id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The filter's stage ("N more" in Done).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    /// The header's "Waiting for you" filter is on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub waiting: bool,
    /// How the List groups its rows: `turn` (the default) or `stage`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group_by: String,
    /// The stage New Task last made a task in, from its own menu (not a column's "+").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_task_stage: Option<String>,
}

/// Tools added once to a layout saved before Glint had them, each with the panel it joins at the
/// end (Chats).
pub const OFFERED_TOOLS: [(&str, &str); 3] =
    [("work", "left"), ("task", "right"), ("chats", "left")];

fn layout_path(root: &Path) -> Option<PathBuf> {
    Some(
        data_dir()?
            .join("workspaces")
            .join(workspace_id(root))
            .join("layout.json"),
    )
}

/// Loads the saved layout of `root` (`None` when missing, unreadable or newer).
pub fn load_layout(root: &Path) -> Option<WorkspaceLayout> {
    let text = std::fs::read_to_string(layout_path(root)?).ok()?;
    let layout: WorkspaceLayout = serde_json::from_str(&text).ok()?;
    (layout.version <= LAYOUT_VERSION).then_some(layout)
}

/// Saves the layout of `root`.
pub fn save_layout(root: &Path, layout: &WorkspaceLayout) -> std::io::Result<()> {
    let path = layout_path(root).ok_or_else(no_data_dir)?;
    let mut layout = layout.clone();
    layout.version = LAYOUT_VERSION;
    write_json(&path, &layout)
}

/// Where a window with no folder of its own keeps its layout: its tabs, chats and islands, while it
/// is open at quit.
fn no_folder_layout_path() -> Option<PathBuf> {
    Some(data_dir()?.join("no-folder-window.json"))
}

/// The layout of the window with no folder of its own that was open at the last quit.
pub fn load_no_folder_layout() -> Option<WorkspaceLayout> {
    let text = std::fs::read_to_string(no_folder_layout_path()?).ok()?;
    let layout: WorkspaceLayout = serde_json::from_str(&text).ok()?;
    (layout.version <= LAYOUT_VERSION).then_some(layout)
}

/// Saves the layout of a window with no folder of its own: it comes back at the next start.
pub fn save_no_folder_layout(layout: &WorkspaceLayout) -> std::io::Result<()> {
    let path = no_folder_layout_path().ok_or_else(no_data_dir)?;
    let mut layout = layout.clone();
    layout.version = LAYOUT_VERSION;
    write_json(&path, &layout)
}

/// Forgets the window with no folder of its own: it was closed, or holds nothing.
pub fn forget_no_folder_layout() {
    let Some(path) = no_folder_layout_path() else {
        return;
    };
    if let Err(error) = std::fs::remove_file(&path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("no-folder-window.json: {error}");
    }
}

/// A recently opened workspace.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RecentWorkspace {
    /// Absolute root path.
    pub path: PathBuf,
    /// Display name (folder name).
    pub name: String,
    /// Branch when it was last open.
    #[serde(default)]
    pub branch: Option<String>,
    /// Unix seconds.
    #[serde(default)]
    pub opened_at: u64,
}

/// Recent workspaces, most recent first.
pub fn load_recent() -> Vec<RecentWorkspace> {
    let Some(path) = data_dir().map(|d| d.join("recent.json")) else {
        return Vec::new();
    };
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Moves `root` to the front of the recent list and saves it.
pub fn touch_recent(root: &Path, branch: Option<String>) -> std::io::Result<Vec<RecentWorkspace>> {
    let mut recent = load_recent();
    let root = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
    recent.retain(|r| r.path != root);
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.display().to_string());
    recent.insert(
        0,
        RecentWorkspace {
            path: root,
            name,
            branch,
            opened_at: now_secs(),
        },
    );
    recent.truncate(MAX_RECENT);
    let path = data_dir().ok_or_else(no_data_dir)?.join("recent.json");
    write_json(&path, &recent)?;
    Ok(recent)
}

/// App-wide flags (`state.json`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AppFlags {
    /// The first-run onboarding was shown.
    #[serde(default)]
    pub onboarding_done: bool,
    /// The version that ran last (an update shows as a change here).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_version: Option<String>,
    /// The page about an installed update: (version, https URL).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_notes: Option<(String, String)>,
    /// The version that ran before `last_version`, when that one came as an
    /// update (the Release Notes tab marks what the update brought).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_from: Option<String>,
    /// Folders whose windows to open again after "Restart to Update" (taken at
    /// the next start).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reopen: Vec<PathBuf>,
    /// The folder the last clone went into, offered for the next one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clone_folder: Option<PathBuf>,
}

/// Changes `state.json` in place (load, edit, save), so one writer never drops
/// what another keeps there.
pub fn update_flags(edit: impl FnOnce(&mut AppFlags)) -> std::io::Result<AppFlags> {
    let mut flags = load_flags();
    let before = flags.clone();
    edit(&mut flags);
    if flags != before {
        save_flags(&flags)?;
    }
    Ok(flags)
}

/// Loads `state.json`.
pub fn load_flags() -> AppFlags {
    data_dir()
        .and_then(|d| std::fs::read_to_string(d.join("state.json")).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Saves `state.json`.
pub fn save_flags(flags: &AppFlags) -> std::io::Result<()> {
    let path = data_dir().ok_or_else(no_data_dir)?.join("state.json");
    write_json(&path, flags)
}

/// What the Agents window keeps between runs (`<data>/agents-window.json`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentsWindowState {
    /// It was open when Glint quit: it comes back at the next start, and only then.
    #[serde(default)]
    pub open: bool,
    /// How wide the list of chats was, in pixels (`0`: as at first).
    #[serde(default)]
    pub list_width: f32,
    /// How wide the right column was, in pixels (`0`: as at first).
    #[serde(default)]
    pub right_width: f32,
    /// The chat selected last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<KeptChat>,
    /// The folders of chats started in the Agents window: they stay known projects.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub projects: Vec<PathBuf>,
    /// The chats open in the Agents window and in no project window, each as it keeps
    /// itself: they come back with the window.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chats: Vec<KeptChat>,
    /// The middle column's islands, their splits and their chats' tabs (amendment of 2026-12-02).
    /// `None`: as an older Glint kept it, `chats` alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub middle: Option<KeptMember>,
    /// The island in focus, by its place among `middle`'s islands (depth first).
    #[serde(default)]
    pub middle_active: usize,
    /// The left island (`None`: as at first, the Chats tool).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left: Option<KeptSide>,
    /// The right island (`None`: as at first, Changes and Files).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right: Option<KeptSide>,
    /// The bottom panel, under the middle column (amendment of 2026-12-08). `None`: as at first,
    /// the Terminal, closed; or a layout kept by 0.7.x, whose Terminal on the right then moves
    /// here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom: Option<KeptSide>,
    /// How tall the bottom panel was, in pixels (`0`: as at first).
    #[serde(default)]
    pub bottom_height: f32,
}

/// A tab of the Agents window, as it is kept.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum KeptTab {
    /// A tool's tab: `chats`, `changes`, `files`, `terminal`, `git`, `search`, `problems`
    /// or `structure`.
    Tool {
        /// The tool.
        tool: String,
    },
    /// A Markdown preview's tab. Before [`KeptTab::Chat`], as every tab with a field of its own.
    Preview {
        /// The file it shows.
        preview: PathBuf,
        /// The folder whose host it opens on (`None`: the window's own).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<PathBuf>,
    },
    /// A file's tab. Before [`KeptTab::Chat`]: a kept chat's fields are all optional, so it would
    /// read any tab.
    File {
        /// The file.
        file: PathBuf,
        /// The folder whose host it opens on (`None`: the window's own).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<PathBuf>,
    },
    /// A chat's tab.
    Chat(KeptChat),
}

/// A panel island of the Agents window (left, right or bottom), as it is kept.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct KeptSide {
    /// Drawn (an island with no tab closes).
    #[serde(default)]
    pub open: bool,
    /// Its tabs, in order.
    #[serde(default)]
    pub tabs: Vec<KeptTab>,
    /// The tab in front.
    #[serde(default)]
    pub active: usize,
}

/// The Agents window's middle column, as it is kept: islands in splits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum KeptMember {
    /// One island: its tabs in order, and the one in front.
    Island {
        /// The chats, each as it keeps itself, and the tools.
        #[serde(default)]
        tabs: Vec<KeptTab>,
        /// The tab in front.
        #[serde(default)]
        active: usize,
    },
    /// Islands side by side (`horizontal`) or stacked (`vertical`).
    Split {
        /// `"horizontal"` or `"vertical"`.
        axis: String,
        /// Relative sizes.
        flexes: Vec<f32>,
        /// Children.
        members: Vec<KeptMember>,
    },
}

/// A chat the Agents window keeps: its project and what the chat keeps of itself (an
/// agent chat's saved state: its agent, session, mode, model, worktree).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct KeptChat {
    /// The project's folder (`None`: a chat with no folder, in the home folder).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<PathBuf>,
    /// The chat's own state.
    #[serde(default)]
    pub state: serde_json::Value,
}

impl KeptChat {
    /// The chat's agent and session id, when it has a conversation.
    pub fn session(&self) -> Option<(&str, &str)> {
        let text = |key: &str| self.state.get(key).and_then(serde_json::Value::as_str);
        Some((text("agent")?, text("session")?))
    }
}

/// Loads `agents-window.json`.
pub fn load_agents_window() -> AgentsWindowState {
    data_dir()
        .and_then(|d| std::fs::read_to_string(d.join("agents-window.json")).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// What `agents-window.json` kept, when the Agents window was open at the last quit; `None`
/// otherwise. A file that has nothing to bring back is deleted now; one that has stays until
/// [`forget_agents_window`], once its window is open, so a window that could not open loses
/// nothing.
pub fn saved_agents_window() -> Option<AgentsWindowState> {
    let path = data_dir()?.join("agents-window.json");
    if !path.exists() {
        return None;
    }
    let state = load_agents_window();
    if !state.open {
        forget_agents_window();
        return None;
    }
    Some(state)
}

/// Deletes `agents-window.json`: the Agents window came back once, as a window, and never
/// does again.
pub fn forget_agents_window() {
    let Some(path) = data_dir().map(|dir| dir.join("agents-window.json")) else {
        return;
    };
    if let Err(error) = std::fs::remove_file(&path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("agents-window.json: {error}");
    }
}

/// The Agents window's islands as a window's layout: its left, right and bottom islands become the
/// window's panels, its middle column the editor islands, each tab as it was. A chat keeps its
/// folder in its state, so it comes back in it; a file and a preview keep their absolute paths.
pub fn agents_window_layout(state: &AgentsWindowState) -> WorkspaceLayout {
    fn item(tab: &KeptTab) -> Option<SerializedItem> {
        Some(match tab {
            KeptTab::Tool { tool } => SerializedItem::Tool {
                tool: tool.clone(),
                state: None,
            },
            KeptTab::Preview { preview, .. } => SerializedItem::MarkdownPreview {
                path: preview.display().to_string(),
                follows: false,
            },
            KeptTab::File { file, .. } => SerializedItem::File {
                path: file.display().to_string(),
                preview: false,
                line: 0,
                column: 0,
            },
            KeptTab::Chat(chat) => SerializedItem::Tool {
                tool: "agent".into(),
                state: Some(chat_state(chat)),
            },
        })
    }
    fn chat_state(chat: &KeptChat) -> serde_json::Value {
        let mut state = chat.state.clone();
        if !state.is_object() {
            state = serde_json::json!({});
        }
        if let (Some(project), Some(map)) = (&chat.project, state.as_object_mut()) {
            map.insert(
                "project".into(),
                serde_json::Value::String(project.display().to_string()),
            );
        }
        state
    }
    fn pane(tabs: &[KeptTab], active: usize) -> SerializedPane {
        // A tab that cannot be kept shifts the ones after it, as a window's restore does.
        let mut out = Vec::new();
        let mut front = 0;
        for (ix, tab) in tabs.iter().enumerate() {
            if let Some(item) = item(tab) {
                if ix == active {
                    front = out.len();
                }
                out.push(item);
            }
        }
        SerializedPane {
            tabs: out,
            active: front,
        }
    }
    fn member(kept: &KeptMember) -> SerializedMember {
        match kept {
            KeptMember::Island { tabs, active } => SerializedMember::Pane(pane(tabs, *active)),
            KeptMember::Split {
                axis,
                flexes,
                members,
            } => SerializedMember::Split {
                axis: axis.clone(),
                flexes: flexes.clone(),
                members: members.iter().map(member).collect(),
            },
        }
    }
    fn panel(side: Option<&KeptSide>, first: &[&str], open: bool, size: f32) -> SerializedPanel {
        match side {
            Some(side) => SerializedPanel {
                open: side.open,
                size,
                pane: pane(&side.tabs, side.active),
            },
            // As the Agents window had it at first.
            None => SerializedPanel {
                open,
                size,
                pane: SerializedPane {
                    tabs: first
                        .iter()
                        .map(|tool| SerializedItem::Tool {
                            tool: (*tool).into(),
                            state: None,
                        })
                        .collect(),
                    active: 0,
                },
            },
        }
    }
    let center = match &state.middle {
        Some(middle) => member(middle),
        // As an older Glint kept it: the chats alone, in one island.
        None => SerializedMember::Pane(SerializedPane {
            tabs: state
                .chats
                .iter()
                .map(|chat| SerializedItem::Tool {
                    tool: "agent".into(),
                    state: Some(chat_state(chat)),
                })
                .collect(),
            active: 0,
        }),
    };
    WorkspaceLayout {
        version: LAYOUT_VERSION,
        left: panel(state.left.as_ref(), &["chats"], true, state.list_width),
        right: panel(
            state.right.as_ref(),
            &["changes", "files"],
            true,
            state.right_width,
        ),
        bottom: panel(
            state.bottom.as_ref(),
            &["terminal"],
            false,
            state.bottom_height,
        ),
        center,
        active_pane: state.middle_active,
        recent_files: Vec::new(),
        // Its islands are kept as they were: no tool is added to them.
        offered: OFFERED_TOOLS
            .iter()
            .map(|(tool, _)| (*tool).to_string())
            .collect(),
        board: None,
    }
}

/// Folders whose repositories may run their own programs (`<data>/trusted.json`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TrustedFolders {
    /// Absolute folder paths; a folder inside one of them is trusted too.
    #[serde(default)]
    pub folders: Vec<PathBuf>,
}

fn trusted_path() -> Option<PathBuf> {
    data_dir().map(|d| d.join("trusted.json"))
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path)
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_path_buf())
}

/// Loads `trusted.json`.
pub fn load_trusted() -> TrustedFolders {
    trusted_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Whether the user trusted `root` (or a folder containing it). A linked worktree of a
/// trusted project is trusted as that project is, wherever it is (a chat's worktree outside
/// its project, `glint.agent.worktreeFolder`, opened in a window of its own), so its git,
/// linters, servers, `gh` and agents follow one rule. Which project it
/// belongs to is read from git's own records, both ways, so a folder whose `.git` only
/// claims one is not trusted for it. Reads files; starts no git.
pub fn is_trusted(root: &Path) -> bool {
    let trusted = load_trusted();
    let listed = |folder: &Path| {
        let folder = canonical(folder);
        trusted
            .folders
            .iter()
            .any(|trusted| folder.starts_with(trusted))
    };
    listed(root)
        || glint_project::git::worktree::project_of(root).is_some_and(|project| listed(&project))
}

/// Remembers that the user trusts `root`.
pub fn trust_folder(root: &Path) -> std::io::Result<()> {
    // Read, add, write as one step: two windows trusting folders at once
    // (or two tests) would otherwise lose one of them.
    static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _writing = WRITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = canonical(root);
    let mut trusted = load_trusted();
    if !trusted.folders.iter().any(|f| root.starts_with(f)) {
        trusted.folders.push(root);
    }
    let path = trusted_path().ok_or_else(no_data_dir)?;
    write_json(&path, &trusted)
}

/// Seconds since the Unix epoch.
pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// "now", "5 min", "yesterday", "3 days": the age of a notice, in the interface's language.
pub fn relative_time(then: u64, now: u64, locale: glint_l10n::Locale) -> String {
    use glint_l10n::{tr, trn};
    let delta = now.saturating_sub(then);
    match delta {
        0..60 => tr!(locale, "now", in "age").into(),
        60..3600 => trn!(locale, delta / 60, "{n} min", "{n} min"),
        3600..86_400 => trn!(locale, delta / 3600, "{n} h", "{n} h"),
        86_400..172_800 => tr!(locale, "yesterday").into(),
        _ => trn!(locale, delta / 86_400, "{n} day", "{n} days"),
    }
}

/// The comments on changed lines kept for a folder.
#[derive(Debug, Default, Serialize, Deserialize)]
struct KeptComments {
    /// The folder, as asked (the file's name keeps only its hash).
    folder: PathBuf,
    comments: Vec<glint_git_ui::diff::comments::LineComment>,
}

fn comments_path(folder: &Path) -> Option<PathBuf> {
    Some(
        data_dir()?
            .join("workspaces")
            .join(workspace_id(folder))
            .join("comments.json"),
    )
}

/// The comments on changed lines kept for `folder` (none when missing or unreadable).
pub fn load_comments(folder: &Path) -> Vec<glint_git_ui::diff::comments::LineComment> {
    comments_path(folder)
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str::<KeptComments>(&text).ok())
        .map(|kept| kept.comments)
        .unwrap_or_default()
}

/// Keeps `comments` for `folder`; none removes the file.
pub fn save_comments(
    folder: &Path,
    comments: &[glint_git_ui::diff::comments::LineComment],
) -> std::io::Result<()> {
    let path = comments_path(folder).ok_or_else(no_data_dir)?;
    if comments.is_empty() {
        return match std::fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    }
    write_json(
        &path,
        &KeptComments {
            folder: folder.to_path_buf(),
            comments: comments.to_vec(),
        },
    )
}

/// Keeps every folder's comments on changed lines in the data folder, across a restart
/// (`glint_git_ui::diff::comments::set_keeper`).
pub struct CommentsKeeper;

impl glint_git_ui::diff::comments::Keeper for CommentsKeeper {
    fn load(&self, folder: &Path) -> Vec<glint_git_ui::diff::comments::LineComment> {
        load_comments(folder)
    }

    fn save(&self, folder: &Path, comments: &[glint_git_ui::diff::comments::LineComment]) {
        if let Err(error) = save_comments(folder, comments) {
            log::warn!("comments of {}: {error}", folder.display());
        }
    }
}

/// The findings kept for a folder: each chat's last review of it.
#[derive(Debug, Default, Serialize, Deserialize)]
struct KeptFindings {
    /// The folder, as asked (the file's name keeps only its hash).
    folder: PathBuf,
    reviews: Vec<glint_git_ui::diff::findings::Review>,
}

fn findings_path(folder: &Path) -> Option<PathBuf> {
    Some(
        data_dir()?
            .join("workspaces")
            .join(workspace_id(folder))
            .join("findings.json"),
    )
}

/// The reviews kept for `folder` (none when missing or unreadable).
pub fn load_findings(folder: &Path) -> Vec<glint_git_ui::diff::findings::Review> {
    findings_path(folder)
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str::<KeptFindings>(&text).ok())
        .map(|kept| kept.reviews)
        .unwrap_or_default()
}

/// Keeps `reviews` for `folder`; none removes the file.
pub fn save_findings(
    folder: &Path,
    reviews: &[glint_git_ui::diff::findings::Review],
) -> std::io::Result<()> {
    let path = findings_path(folder).ok_or_else(no_data_dir)?;
    if reviews.is_empty() {
        return match std::fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    }
    write_json(
        &path,
        &KeptFindings {
            folder: folder.to_path_buf(),
            reviews: reviews.to_vec(),
        },
    )
}

/// Keeps every folder's findings in the data folder, across a restart
/// (`glint_git_ui::diff::findings::set_keeper`).
pub struct FindingsKeeper;

impl glint_git_ui::diff::findings::Keeper for FindingsKeeper {
    fn load(&self, folder: &Path) -> Vec<glint_git_ui::diff::findings::Review> {
        load_findings(folder)
    }

    fn save(&self, folder: &Path, reviews: &[glint_git_ui::diff::findings::Review]) {
        if let Err(error) = save_findings(folder, reviews) {
            log::warn!("findings of {}: {error}", folder.display());
        }
    }
}

fn no_data_dir() -> std::io::Error {
    std::io::Error::other("no data directory")
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(value).map_err(std::io::Error::other)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("json.tmp{}", std::process::id()));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        if let Err(error) = std::fs::remove_file(&tmp)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("could not remove {:?}: {error}", tmp);
        }
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Serializes tests that change `GLINT_DATA_DIR`.
    pub(crate) static ENV_LOCK: Mutex<()> = Mutex::new(());

    pub(crate) fn temp_data_dir(name: &str) -> PathBuf {
        let dir = glint_platform::temp::run_dir(&format!("glint-app-{name}"));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    /// The id names the files that keep a folder's layout, its comments and its main chat: with
    /// another id for the same folder they would all be lost.
    #[test]
    fn workspace_ids_are_stable_and_safe() {
        let unix = ("/Users/me/my project", "my_project-9fe543883a10efa5");
        let windows = (r"C:\Users\me\my project", "my_project-3b910248bc68d2bd");
        let (folder, id) = glint_platform::Platform::native().pick3(unix, windows, unix);
        assert_eq!(workspace_id(Path::new(folder)), id);
        assert!(workspace_id(Path::new("/")).starts_with("root-"));
    }

    /// A folder's layout reads back as it was saved. A broken file and one of a newer Glint are no
    /// layout. One with a tab that Glint has no more is: the window leaves the tab out.
    #[test]
    fn a_saved_layout_reads_back_and_a_bad_file_does_not() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = temp_data_dir("layout");
        // SAFETY: tests touching the variable hold ENV_LOCK.
        unsafe { std::env::set_var("GLINT_DATA_DIR", &dir) };
        let root = dir.join("proj");
        assert!(load_layout(&root).is_none());
        let file = SerializedItem::File {
            path: "src/lib.rs".into(),
            preview: true,
            line: 4,
            column: 2,
        };
        let files = SerializedItem::Tool {
            tool: "files".into(),
            state: None,
        };
        let pane = |tab| SerializedPane {
            tabs: vec![tab],
            active: 0,
        };
        let layout = WorkspaceLayout {
            version: LAYOUT_VERSION,
            left: SerializedPanel {
                open: true,
                size: 280.,
                pane: pane(files),
            },
            center: SerializedMember::Split {
                axis: "horizontal".into(),
                flexes: vec![1., 1.],
                members: vec![
                    SerializedMember::Pane(pane(file)),
                    SerializedMember::Pane(SerializedPane::default()),
                ],
            },
            active_pane: 1,
            recent_files: vec!["src/lib.rs".into()],
            ..Default::default()
        };
        save_layout(&root, &layout).expect("save");
        assert_eq!(load_layout(&root), Some(layout));

        let read = |text: &str| {
            std::fs::write(layout_path(&root).expect("a path"), text).expect("write");
            load_layout(&root)
        };
        assert_eq!(read("{ not json"), None);
        assert_eq!(read(r#"{ "version": 2 }"#), None);
        let old = read(
            r#"{ "version": 1, "extensions_section": "glint", "center": { "kind": "pane", "active": 1,
                "tabs": [{ "kind": "extensions", "section": "openVsx" }, { "kind": "settings" }] } }"#,
        );
        let Some(SerializedMember::Pane(pane)) = old.map(|layout| layout.center) else {
            panic!("a pane");
        };
        assert!(matches!(
            pane.tabs[..],
            [SerializedItem::Extensions { .. }, SerializedItem::Settings]
        ));
        // SAFETY: sound under nextest, which runs each test in a process of its own; ENV_LOCK
        // orders the tests of this module that set the variable.
        unsafe { std::env::remove_var("GLINT_DATA_DIR") };
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn recent_list_moves_to_front_and_caps() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = temp_data_dir("recent");
        // SAFETY: sound under nextest, which runs each test in a process of its own; ENV_LOCK
        // orders the tests of this module that set the variable.
        unsafe { std::env::set_var("GLINT_DATA_DIR", &dir) };
        for i in 0..(MAX_RECENT + 3) {
            touch_recent(&dir.join(format!("p{i}")), None).expect("touch");
        }
        let recent = touch_recent(&dir.join("p3"), Some("main".into())).expect("touch");
        assert_eq!(recent.len(), MAX_RECENT);
        assert_eq!(recent[0].name, "p3");
        assert_eq!(recent[0].branch.as_deref(), Some("main"));
        assert_eq!(load_recent(), recent);
        assert!(!load_flags().onboarding_done);
        save_flags(&AppFlags {
            onboarding_done: true,
            ..AppFlags::default()
        })
        .expect("flags");
        assert!(load_flags().onboarding_done);
        // An edit keeps what the others wrote.
        let flags = update_flags(|flags| {
            flags.last_version = Some("0.2.0".into());
            flags.reopen = vec![dir.join("p1")];
        })
        .expect("flags");
        assert!(flags.onboarding_done);
        assert_eq!(load_flags(), flags);
        let flags = update_flags(|flags| flags.reopen.clear()).expect("flags");
        assert_eq!(flags.last_version.as_deref(), Some("0.2.0"));
        assert!(load_flags().reopen.is_empty());
        // SAFETY: sound under nextest, which runs each test in a process of its own; ENV_LOCK
        // orders the tests of this module that set the variable.
        unsafe { std::env::remove_var("GLINT_DATA_DIR") };
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn relative_times() {
        use glint_l10n::Locale;
        assert_eq!(relative_time(100, 110, Locale::En), "now");
        assert_eq!(relative_time(0, 300, Locale::En), "5 min");
        assert_eq!(relative_time(0, 7200, Locale::En), "2 h");
        assert_eq!(relative_time(0, 90_000, Locale::En), "yesterday");
        assert_eq!(relative_time(0, 3 * 86_400, Locale::En), "3 days");
        assert_eq!(relative_time(10, 0, Locale::En), "now");
        for (age, shown) in [
            (10, "сейчас"),
            (300, "5 мин"),
            (7200, "2 ч"),
            (90_000, "вчера"),
            (3 * 86_400, "3 дня"),
        ] {
            assert_eq!(relative_time(0, age, Locale::Ru), shown);
        }
    }
}
