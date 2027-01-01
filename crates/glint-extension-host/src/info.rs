//! What the host is told about an extension and what passes between it and Glint, as values. The
//! host reads no manifest: the app fills [`ExtensionInfo`] from `glint-extension.json`.

use std::path::PathBuf;

/// One extension with code, as its manifest describes it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExtensionInfo {
    /// Its id (`lua-tools`): the name of its log, and the prefix of its commands and of
    /// its settings keys.
    pub id: String,
    /// Its name as people read it (`Lua Tools`), for what Glint says about it.
    pub name: String,
    /// Its folder, as its archive or its author left it. The host only reads it.
    pub dir: PathBuf,
    /// Its component, relative to `dir` (`code.wasm`: `extension.wasm`).
    pub wasm: PathBuf,
    /// The API version its manifest says it was built for (`code.api`: `0.2`).
    pub api: String,
    /// What it may do.
    pub permissions: Permissions,
    /// The names of the downloads its manifest declares.
    pub downloads: Vec<String>,
    /// Its language servers that ask it through hooks.
    pub servers: Vec<ServerHooks>,
    /// The ids of its commands (`contributes.commands`), each its id and a dot first.
    pub commands: Vec<String>,
    /// The ids of its views (`contributes.views`), each its id and a dot first.
    pub views: Vec<String>,
    /// The ids among `views` whose manifest grants them edits of their own file.
    pub editable_views: Vec<String>,
    /// The declared panels. Only these ids may call the extra panel export.
    pub panels: Vec<String>,
}

/// What an extension may do beyond running in the sandbox (`permissions`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Permissions {
    /// The programs it may find and have Glint run (`programs`), beside its downloads.
    pub programs: Vec<String>,
    /// It may read the project's files (`files: ["project"]`).
    pub project_files: bool,
}

/// A language server of the extension that asks it through hooks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerHooks {
    /// The server's id (`lua`).
    pub id: String,
    /// Its name as people read it (`Lua Language Server`).
    pub name: String,
    /// The hooks its manifest lists.
    pub hooks: Vec<Hook>,
}

/// A question a language server asks its extension instead of the manifest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hook {
    /// Which program, arguments and environment.
    Command,
    /// Its initialization options.
    InitializationOptions,
    /// Its workspace configuration.
    WorkspaceConfiguration,
}

impl Hook {
    /// The hook as a manifest names it: `command`, `initializationOptions`,
    /// `workspaceConfiguration`.
    pub fn name(self) -> &'static str {
        match self {
            Hook::Command => "command",
            Hook::InitializationOptions => "initializationOptions",
            Hook::WorkspaceConfiguration => "workspaceConfiguration",
        }
    }
}

/// How serious a log line or a notification is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Level {
    /// Information.
    Info,
    /// A warning.
    Warning,
    /// An error.
    Error,
}

/// An open document, as a command sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    /// Its file.
    pub path: PathBuf,
    /// Its language id (`lua`).
    pub language: String,
    /// Its text.
    pub text: String,
    /// Its selections as byte ranges, anchor then head.
    pub selections: Vec<(u64, u64)>,
}

/// A replacement of the bytes `start..end` of a document's UTF-8 text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEdit {
    /// The first byte replaced.
    pub start: u64,
    /// The byte after the last one replaced.
    pub end: u64,
    /// What replaces them.
    pub text: String,
}

/// One row of a pick list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickItem {
    /// What the row says.
    pub label: String,
    /// The dimmer text beside it.
    pub detail: Option<String>,
}

/// A language server's program, as a `command` hook gave it and Glint checked it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerCommand {
    /// The program, as a full path: in one of the extension's downloads, or where
    /// [`Services::which`](crate::Services::which) found a program it may run.
    pub program: PathBuf,
    /// Its arguments.
    pub args: Vec<String>,
    /// Environment variables added to Glint's own.
    pub env: Vec<(String, String)>,
}

/// A file as one of the extension's views gets it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewFile {
    /// Its name, without its folder.
    pub name: String,
    /// Its text as the editor has it, saved or not.
    pub text: String,
    /// Whether Glint's theme is dark.
    pub dark: bool,
}

/// What a view drew.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    /// The picture as an SVG, as the extension wrote it: nothing in it is checked.
    pub svg: String,
}

/// Where an extension's compiled code came from on its first call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// It was compiled (and cached in Glint's folder for compiled code, if it has one).
    Compiled,
    /// It was read from Glint's folder for compiled code.
    Cache,
}
