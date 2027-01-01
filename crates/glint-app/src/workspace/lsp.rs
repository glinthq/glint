//! Language servers in the workspace (`glint-lsp` runs them; this feeds them
//! the open documents and shows what they say).
//!
//! - **Which.** A file gets the server of its language that the project or the person has installed
//!   ([`glint_lsp::catalog`]): rust-analyzer, typescript-language-server, Pyright, gopls; or one a
//!   Glint extension brings, with the program it downloads on the server's first start (its
//!   progress in the title bar, a failure said once with Try Again). It starts with the first file
//!   of its languages and reads every open one.
//! - **When not.** Nothing runs with `glint.smartMode` or `glint.lsp.enabled`
//!   off, or in a folder that is not trusted: a server runs the project's
//!   code (build scripts, proc macros, a project's own `node_modules`).
//! - **Problems** a server reports go to the editor and to Problems beside
//!   the linters' (`lint.rs` shows both).
//! - **Completion** opens on a server's trigger characters and as a word is
//!   typed, and with ⌃Space; **hover** when the pointer rests on code and
//!   with ⌘K ⌘I; **go to definition** with ⌘-click and F12 (a list when
//!   there are several); **references** with ⇧F12, in a list by file;
//!   **rename** with F2: a box under the symbol, then the server's edits made
//!   in every file (open files in their editors, one undo step each, the
//!   others on disk, as VS Code's `files.refactoring.autoSave` does);
//!   **quick fixes** with ⌘. or the lightbulb: the server's code actions in a
//!   list under the caret, beside ESLint's (`quick_fix.rs` makes the list),
//!   their edits made the same way (resolved first when the server sends
//!   them without), their commands run by the server, which may ask for edits
//!   (`workspace/applyEdit`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use glint_editor::{CompletionItem, Completions, Editor, EditorEvent};
use glint_lsp::features::{self, CompletionKind};
use glint_lsp::{Launcher, ServerId};
use glint_platform::num::saturate;
use glint_text::{Rope, RopeExt};
use glint_ui::SymbolKind;
use gpui_kit::{App, AppContext as _, Context, Entity, EntityId, Task, Window};
use serde_json::Value;

use super::Workspace;
use super::extensions_window::ExtensionsWindow as _;
use super::quick_fix::QuickFixes as _;
use glint_base::config;
use glint_base::notifications::Notification;
use glint_pickers::locations_picker::LocationEntry;
use glint_project_host::project_host::lsp::WorkspaceEdits;
use glint_project_host::project_host::{HostEvent, ProjectHost};
use glint_tabs::items::editor::EditorItem;

/// How long a definition (or the code actions of ⌘.) may take before it is
/// given up on.
pub(super) const DEFINITION_TIMEOUT: Duration = Duration::from_secs(10);

/// How long references or a rename may take (a server may search the whole
/// project).
const SEARCH_TIMEOUT: Duration = Duration::from_secs(30);

/// A window's language-server state: what its editors asked the servers. The servers and
/// what they said are the folder's host's (`project_host/lsp.rs`).
#[derive(Default)]
pub(crate) struct LspState {
    /// Requests in flight: a newer one drops (and so cancels) the older.
    completion: Option<Task<()>>,
    resolve: Option<Task<()>>,
    hover: Option<Task<()>>,
    definition: Option<Task<()>>,
    references: Option<Task<()>>,
    rename: Option<Task<()>>,
    code_actions: Option<Task<()>>,
    /// The ⌘-hover definition request of links in code (`links.rs`).
    pub(super) link_symbol: Option<Task<()>>,
    /// A ⌘-click on a link being resolved (`links.rs`).
    pub(super) link_follow: Option<Task<()>>,
    /// The ⌘. list: being asked for, or on screen (`quick_fix.rs`).
    pub(super) quick_fixes: super::quick_fix::QuickFixState,
    /// The items of the list shown last, as the server sent them (resolve
    /// sends one back): the editor, the server, the items.
    items: Option<(EntityId, ServerId, Vec<Value>)>,
}

impl LspState {
    /// Forgets the completions shown: their server is gone.
    pub(crate) fn forget_items(&mut self) {
        self.items = None;
    }
}

fn symbol_kind(kind: CompletionKind) -> SymbolKind {
    use CompletionKind as C;
    match kind {
        C::Text => SymbolKind::Text,
        C::Method => SymbolKind::Method,
        C::Function | C::Operator => SymbolKind::Function,
        C::Constructor => SymbolKind::Constructor,
        C::Field | C::Event => SymbolKind::Field,
        C::Variable | C::Reference => SymbolKind::Variable,
        C::Class => SymbolKind::Class,
        C::Interface => SymbolKind::Interface,
        C::Module => SymbolKind::Module,
        C::Property => SymbolKind::Property,
        C::Unit | C::Value | C::Constant | C::Color => SymbolKind::Constant,
        C::Enum => SymbolKind::Enum,
        C::Keyword => SymbolKind::Keyword,
        C::Snippet => SymbolKind::Snippet,
        C::File | C::Folder => SymbolKind::File,
        C::EnumMember => SymbolKind::EnumMember,
        C::Struct => SymbolKind::Struct,
        C::TypeParameter => SymbolKind::TypeParameter,
    }
}

/// A server's item as the editor's list shows it.
fn completion_item(item: features::Completion) -> CompletionItem {
    CompletionItem {
        label: item.label.into(),
        label_detail: item.label_detail.map(Into::into),
        detail: item.detail.map(Into::into),
        documentation: item.documentation.map(Into::into),
        kind: item.kind.map(symbol_kind),
        filter_text: item.filter_text.into(),
        sort_text: item.sort_text.into(),
        preselect: item.preselect,
        deprecated: item.deprecated,
        replace: item.replace,
        insert: item.insert.into(),
        cursor: item.cursor,
        snippet: item.snippet.map(Into::into),
        additional_edits: item
            .additional_edits
            .into_iter()
            .map(|(range, text)| (range, text.into()))
            .collect(),
    }
}

impl Workspace {
    // ----- the folder's servers (its host runs them) -----

    /// Whether language servers may run here: smart mode and
    /// `glint.lsp.enabled` are on, a project is open and its folder is
    /// trusted.
    pub fn lsp_allowed(&mut self, cx: &mut Context<Self>) -> bool {
        self.folder.host.update(cx, |host, cx| host.lsp_allowed(cx))
    }

    /// Runs language servers in a workspace that keeps no state (tests,
    /// screenshots), started by `launcher` (a stand-in) when given.
    pub fn lsp_unattended(&mut self, launcher: Option<Arc<dyn Launcher>>, cx: &mut Context<Self>) {
        self.folder
            .host
            .update(cx, |host, cx| host.lsp_unattended(launcher, cx));
    }

    /// Stops every server of the folder and opens its documents again.
    pub(super) fn lsp_reset(&mut self, cx: &mut Context<Self>) {
        self.folder.host.update(cx, |host, cx| host.lsp_reset(cx));
    }

    /// Settings changed: the folder's servers follow, and the extensions' list.
    pub(super) fn lsp_settings_changed(&mut self, cx: &mut Context<Self>) {
        self.folder
            .host
            .update(cx, |host, cx| host.lsp_settings_changed(cx));
        self.extensions_list_changed(cx);
    }

    /// The Glint extensions or the ones turned off changed: the folder's servers follow. Returns
    /// whether they changed.
    pub(crate) fn lsp_extensions_changed(&mut self, cx: &mut Context<Self>) -> bool {
        self.folder
            .host
            .update(cx, |host, cx| host.lsp_extensions_changed(cx))
    }

    /// Restarts the servers of the extension `id` (its folder was read again).
    pub(crate) fn lsp_restart_extension(&mut self, id: &str, cx: &mut Context<Self>) {
        self.folder
            .host
            .update(cx, |host, cx| host.lsp_restart_extension(id, cx));
    }

    /// Try Again on a failed download of the extension `id`.
    pub(crate) fn lsp_retry_download(&mut self, id: &str, cx: &mut Context<Self>) {
        self.folder
            .host
            .update(cx, |host, cx| host.lsp_retry_download(id, cx));
    }

    /// "Restart Language Servers".
    pub fn lsp_restart(&mut self, cx: &mut Context<Self>) {
        self.folder.host.update(cx, |host, cx| host.lsp_restart(cx));
    }

    /// Closes in their servers the documents no tab shows any more.
    pub(super) fn lsp_prune(&mut self, cx: &mut Context<Self>) {
        for host in std::iter::once(self.folder.host.clone()).chain(self.guest_hosts()) {
            host.update(cx, |host, cx| host.lsp_prune(cx));
        }
    }

    /// What an install from the store is doing, for the title bar
    /// ("TypeScript · Downloading 4.1 of 9.3 MB"), or nothing.
    pub(super) fn lsp_set_store_activity(
        &mut self,
        activity: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.folder
            .host
            .update(cx, |host, _| host.lsp_set_store_activity(activity));
    }

    /// The extension `id` was offered for the folder.
    pub(super) fn lsp_mark_offered(&mut self, id: &str, cx: &mut Context<Self>) {
        self.folder
            .host
            .update(cx, |host, _| host.lsp_mark_offered(id));
    }

    /// What the title bar says of the folder's servers: a download, or what one does while it
    /// loads the project ("rust-analyzer · Indexing 45%").
    pub fn lsp_activity(&self) -> Option<String> {
        self.tooling.readout.borrow().activity.clone()
    }

    /// The lightbulb of every editor here ([`super::quick_fix::QuickFixes`]).
    pub(super) fn lsp_refresh_offers(&mut self, cx: &mut Context<Self>) {
        super::quick_fix::QuickFixes::refresh_offers(self, cx)
    }

    /// What a host says, done in this window: a notification, an extension offered, the
    /// servers' problems drawn in editors and Problems, the lightbulb asked again, diffs
    /// read again.
    pub(super) fn host_event(
        &mut self,
        host: &Entity<ProjectHost>,
        event: &HostEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            // The person is in another window that shows this folder: it says these there.
            HostEvent::Notify(_) | HostEvent::OfferExtension(_)
                if self
                    .other_in_front(cx)
                    .is_some_and(|other| other.read(cx).hears(host)) => {}
            HostEvent::Notify(notification) => self.notify_about(notification.clone(), host, cx),
            HostEvent::OfferExtension(id) => self.offer_extension(id, cx),
            HostEvent::Diagnostics(_) => self.show_problems(cx),
            HostEvent::Linted(path) => self.quick_fix_linted(path, cx),
            HostEvent::ToolsChanged => self.format_settings_changed(),
            HostEvent::Fixed(document) => self.save_fixed(document, window, cx),
            // A project window moves its documents itself (`on_document_event`).
            HostEvent::Gutter(..) => {}
            HostEvent::ServersChanged => self.lsp_refresh_offers(cx),
            HostEvent::ServersReset => self.tooling.lsp.forget_items(),
            HostEvent::Written(paths) => {
                for path in paths {
                    self.refresh_diffs(Some(path), cx);
                }
            }
            HostEvent::Links {
                document,
                version,
                links,
            } => self.links_found(document, *version, links, cx),
        }
    }

    /// The language server of the active file and what it is doing, for the
    /// ⚡ button's tooltip.
    pub fn active_language_server(&self, cx: &Context<Self>) -> Option<String> {
        let path = self.active_item(cx)?.project_path(cx)?;
        let document = self
            .active_editor(cx)?
            .read(cx)
            .editor()
            .read(cx)
            .document()
            .clone();
        let host = self.host_of_document(&document, cx);
        let status = host.read(cx).lsp.manager.as_ref()?.status_for(&path)?;
        let state = match status.state {
            glint_lsp::StatusState::Starting => "starting",
            glint_lsp::StatusState::Downloading(..) => "downloading",
            glint_lsp::StatusState::Running => "running",
            glint_lsp::StatusState::Restarting => "restarting",
            glint_lsp::StatusState::Down(_) => "not running",
            glint_lsp::StatusState::Off => "off",
        };
        Some(format!("{} ({state})", status.spec.name))
    }

    /// The ⚡ tooltip's line for the active file's language server: the server, the program that
    /// runs and where it comes from, and its state — "TypeScript · tsc 7.0.2 (TypeScript extension)
    /// · Running", "rust-analyzer · … · Running · Indexing 45%", "TypeScript · waits for Trust
    /// Folder".
    pub fn language_server_line(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let editor = self.active_editor(cx)?;
        let document = editor.read(cx).editor().read(cx).document().clone();
        self.host_of_document(&document, cx)
            .update(cx, |host, cx| host.language_server_line(&document, cx))
    }
}

impl Workspace {
    // ----- editor requests -----

    /// What an editor asks for: completion, hover, a definition, the ⌘. list.
    pub(super) fn lsp_editor_event(
        &mut self,
        item: EntityId,
        event: EditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self
            .items_of::<EditorItem>(cx)
            .into_iter()
            .find(|e| e.entity_id() == item)
            .map(|e| e.read(cx).editor().clone())
        else {
            return;
        };
        match event {
            EditorEvent::CodeActionsRequested { range } => {
                self.quick_fixes_requested(&editor, range, window, cx)
            }
            EditorEvent::CodeActionChosen { index } => {
                self.quick_fix_chosen(&editor, index, window, cx)
            }
            event => self.lsp_request(&editor, event, window, cx),
        }
    }
}

impl EditorRequests for Workspace {
    fn requests(&mut self) -> &mut LspState {
        &mut self.tooling.lsp
    }

    fn host_of_editor(&self, editor: EntityId, cx: &App) -> Option<Entity<ProjectHost>> {
        // An editor is on the host of its file's folder: the window's own, or a guest's.
        let document = self
            .items_of::<EditorItem>(cx)
            .into_iter()
            .map(|item| item.read(cx).editor().clone())
            .find(|e| e.entity_id() == editor)
            .map(|e| e.read(cx).document().clone());
        Some(match document {
            Some(document) => self.host_of_document(&document, cx),
            None => self.folder.host.clone(),
        })
    }

    fn say(&mut self, notification: Notification, cx: &mut Context<Self>) {
        self.notify(notification, cx)
    }

    fn open_range(
        &mut self,
        _: EntityId,
        path: PathBuf,
        start: (u32, u32),
        end: (u32, u32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.on_request(
            None,
            glint_base::item::Request::OpenRange {
                path,
                start,
                end,
                preview: false,
            },
            window,
            cx,
        );
    }

    fn open_locations(
        &mut self,
        _: EntityId,
        title: &str,
        symbol: &str,
        entries: Vec<LocationEntry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_locations_picker(title, symbol, entries, window, cx)
    }
}

/// A window whose editors ask their file's language server (completion, hover, definitions,
/// references, rename) and follow links in code (`links.rs`): a project window, the Agents
/// window. The requests are the same in both; each window says where an answer goes. An
/// editor is named by the id of its [`Editor`].
pub(crate) trait EditorRequests: Sized + 'static {
    /// What this window's editors asked: the requests in flight, the completions shown.
    fn requests(&mut self) -> &mut LspState;

    /// The host of the folder the editor `editor`'s file is open on here.
    fn host_of_editor(&self, editor: EntityId, cx: &App) -> Option<Entity<ProjectHost>>;

    /// Says `notification` in this window.
    fn say(&mut self, notification: Notification, cx: &mut Context<Self>);

    /// Opens `path` in this window with `start..end` (0-based line and byte column)
    /// selected; `from` is the editor that asked.
    fn open_range(
        &mut self,
        from: EntityId,
        path: PathBuf,
        start: (u32, u32),
        end: (u32, u32),
        window: &mut Window,
        cx: &mut Context<Self>,
    );

    /// Shows `entries` (references, several definitions) in a list titled `title` in this
    /// window, a single one opened at once; `from` is the editor that asked.
    fn open_locations(
        &mut self,
        from: EntityId,
        title: &str,
        symbol: &str,
        entries: Vec<LocationEntry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    );

    /// What `editor` asks of its file's server: completion, hover, a definition (⌘-click
    /// and F12), references, rename. Other events are not the server's.
    fn lsp_request(
        &mut self,
        editor: &Entity<Editor>,
        event: EditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            EditorEvent::Typed { text } => self.lsp_typed(editor, &text, cx),
            EditorEvent::CompletionRequested => self.lsp_complete(editor, None, cx),
            EditorEvent::CompletionSelected { index } => self.lsp_resolve(editor, index, cx),
            EditorEvent::HoverRequested { offset } => self.lsp_hover(editor, offset, cx),
            EditorEvent::DefinitionRequested { offset } => {
                self.lsp_definition(editor, offset, false, window, cx)
            }
            // A ⌘-click with nothing to go to says nothing, as in VS Code.
            EditorEvent::CmdClick { offset } => {
                self.lsp_definition(editor, offset, true, window, cx)
            }
            EditorEvent::ReferencesRequested { offset } => {
                self.lsp_references(editor, offset, window, cx)
            }
            EditorEvent::RenameRequested { offset } => {
                self.lsp_prepare_rename(editor, offset, window, cx)
            }
            EditorEvent::RenameConfirmed { offset, new_name } => {
                self.lsp_rename(editor, offset, new_name, window, cx)
            }
            _ => {}
        }
    }

    /// What the running server of `editor`'s file answers (nothing without
    /// one).
    fn lsp_offers(&self, editor: &Entity<Editor>, cx: &App) -> LspOffers {
        self.lsp_server_of(editor, cx)
            .and_then(|(server, _)| server.capabilities())
            .map_or_else(LspOffers::default, |caps| LspOffers {
                definition: caps.definition,
                references: caps.references,
                rename: caps.rename,
                code_actions: caps.code_actions,
            })
    }

    /// The server of `editor`'s file, if one runs, with the file.
    fn lsp_server_of(
        &self,
        editor: &Entity<Editor>,
        cx: &App,
    ) -> Option<(glint_lsp::Server, PathBuf)> {
        let document = editor.read(cx).document().clone();
        let host = self.host_of_editor(editor.entity_id(), cx)?;
        let host = host.read(cx);
        let path = host.lsp.docs.get(&document.entity_id())?.clone();
        let server = host.lsp.manager.as_ref()?.server_for(&path)?;
        Some((server, path))
    }

    /// The texts the editors of `editor`'s folder have, by file: positions are placed in
    /// them, not in the disk's.
    fn open_texts(&self, editor: EntityId, cx: &App) -> HashMap<PathBuf, Rope> {
        let Some(host) = self.host_of_editor(editor, cx) else {
            return HashMap::new();
        };
        host.read(cx)
            .documents()
            .all()
            .into_iter()
            .map(|(path, document)| (path, document.read(cx).text().clone()))
            .collect()
    }

    /// The folder of `editor`'s file, as its project has it (paths in lists are shown
    /// from it).
    fn requests_root(&self, editor: EntityId, cx: &App) -> Option<PathBuf> {
        let host = self.host_of_editor(editor, cx)?;
        let host = host.read(cx);
        match host.project() {
            Some(project) => Some(project.read(cx).root().to_path_buf()),
            None => host.root().map(Path::to_path_buf),
        }
    }

    /// Text was typed: a trigger character or a word asks for completions.
    fn lsp_typed(&mut self, editor: &Entity<Editor>, text: &str, cx: &mut Context<Self>) {
        let Some((server, _)) = self.lsp_server_of(editor, cx) else {
            return;
        };
        let Some(completion) = server
            .capabilities()
            .and_then(|caps| caps.completion.clone())
        else {
            return;
        };
        let Some(ch) = text.chars().last() else {
            return;
        };
        let trigger = ch.to_string();
        if completion.trigger_characters.contains(&trigger) {
            if config::settings(cx).editor.suggest_on_trigger_characters {
                self.lsp_complete(editor, Some(trigger), cx);
            }
            return;
        }
        if !features::is_word_char(ch) {
            return;
        }
        let (open, incomplete) = {
            let e = editor.read(cx);
            (e.is_completion_open(), e.completion_incomplete())
        };
        // An open list filters itself, unless the server said it is not all.
        if !open || incomplete {
            self.lsp_complete(editor, None, cx);
        }
    }

    /// Asks for completions at `editor`'s caret.
    fn lsp_complete(
        &mut self,
        editor: &Entity<Editor>,
        trigger: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some((server, path)) = self.lsp_server_of(editor, cx) else {
            return;
        };
        let (text, offset, incomplete) = {
            let e = editor.read(cx);
            if e.selection_count() != 1 {
                return;
            }
            (
                e.document().read(cx).text().clone(),
                e.selections().primary().head,
                e.is_completion_open() && e.completion_incomplete(),
            )
        };
        let Ok((answer, encoding)) =
            server.completion(&path, &text, offset, trigger.as_deref(), incomplete)
        else {
            return;
        };
        let server_id = server.id();
        let editor = editor.downgrade();
        self.requests().completion = Some(cx.spawn(async move |this, cx| {
            let value = match answer.await {
                Ok(value) => value,
                Err(error) => {
                    if !error.is_benign() {
                        log::debug!("completion: {error}");
                    }
                    return;
                }
            };
            let asked = text.clone();
            let list = cx
                .background_spawn(
                    async move { features::completions(value, &asked, encoding, offset) },
                )
                .await;
            this.update(cx, |this, cx| {
                let Some(editor) = editor.upgrade() else {
                    return;
                };
                let raw: Vec<Value> = list.items.iter().map(|item| item.item.clone()).collect();
                let items = list.items.into_iter().map(completion_item).collect();
                let shown = editor.update(cx, |e, cx| {
                    e.show_completions(
                        Completions {
                            items,
                            incomplete: list.incomplete,
                            text,
                            offset,
                        },
                        cx,
                    )
                });
                if shown {
                    this.requests().items = Some((editor.entity_id(), server_id, raw));
                }
            })
            .ok();
        }));
    }

    /// The selected item's documentation, if the server fills it lazily.
    fn lsp_resolve(&mut self, editor: &Entity<Editor>, index: usize, cx: &mut Context<Self>) {
        let Some((editor_id, server_id, items)) = &self.requests().items else {
            return;
        };
        if *editor_id != editor.entity_id() {
            return;
        }
        let server_id = *server_id;
        let Some(item) = items.get(index).cloned() else {
            return;
        };
        if item.get("documentation").is_some_and(|d| !d.is_null()) {
            return;
        }
        let Some((server, _)) = self.lsp_server_of(editor, cx) else {
            return;
        };
        if server.id() != server_id {
            return;
        }
        let Ok(answer) = server.resolve_completion(item) else {
            return;
        };
        let editor = editor.downgrade();
        self.requests().resolve = Some(cx.spawn(async move |_, cx| {
            // A short pause: moving through the list resolves only where it stops.
            cx.background_executor()
                .timer(Duration::from_millis(60))
                .await;
            let Ok(value) = answer.await else {
                return;
            };
            let (documentation, detail) = features::resolved(&value);
            if let Some(editor) = editor.upgrade() {
                editor.update(cx, |e, cx| {
                    e.resolve_completion(
                        index,
                        detail.map(Into::into),
                        documentation.map(Into::into),
                        cx,
                    )
                });
            }
        }));
    }

    /// What the server says about the code at `offset`.
    fn lsp_hover(&mut self, editor: &Entity<Editor>, offset: usize, cx: &mut Context<Self>) {
        let Some((server, path)) = self.lsp_server_of(editor, cx) else {
            return;
        };
        let text = editor.read(cx).document().read(cx).text().clone();
        let Ok((answer, encoding)) = server.hover(&path, &text, offset) else {
            return;
        };
        let editor = editor.downgrade();
        self.requests().hover = Some(cx.spawn(async move |_, cx| {
            let Ok(value) = answer.await else {
                return;
            };
            let Some(hover) = features::hover(value, &text, encoding) else {
                return;
            };
            if let Some(editor) = editor.upgrade() {
                editor.update(cx, |e, cx| {
                    e.show_hover(offset, hover.range, hover.markdown.into(), cx)
                });
            }
        }));
    }

    /// Goes to the definition of the symbol at `offset` (the first, when
    /// there are several). `quiet` (a ⌘-click) says nothing when there is none.
    fn lsp_definition(
        &mut self,
        editor: &Entity<Editor>,
        offset: usize,
        quiet: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((server, path)) = self.lsp_server_of(editor, cx) else {
            return;
        };
        let text = editor.read(cx).document().read(cx).text().clone();
        let answer = match server.definition(&path, &text, offset) {
            Ok(answer) => answer,
            Err(glint_lsp::Error::Unsupported) => {
                if !quiet {
                    self.say(
                        Notification::info(format!("{} does not go to definitions", server.name())),
                        cx,
                    );
                }
                return;
            }
            Err(_) => return,
        };
        let (answer, encoding) = answer;
        let from = editor.entity_id();
        let open = self.open_texts(from, cx);
        let symbol = word_at(&text, offset);
        let executor = cx.background_executor().clone();
        self.requests().definition = Some(cx.spawn_in(window, async move |this, cx| {
            let Some(Ok(value)) =
                glint_lsp::within(answer, executor.timer(DEFINITION_TIMEOUT)).await
            else {
                return;
            };
            let locations = cx
                .background_spawn(async move {
                    let text_of = |path: &Path| {
                        open.get(path)
                            .cloned()
                            .or_else(|| glint_lsp::read_text(path))
                    };
                    // A place in a file that is not there (TypeScript's guess for an import it
                    // cannot resolve) opens nothing.
                    let mut found = features::locations(value, encoding, &text_of);
                    found.retain(|location| location.path.is_file());
                    found
                })
                .await;
            this.update_in(cx, |this, window, cx| {
                let Some(target) = locations.first() else {
                    if !quiet {
                        this.say(Notification::info("No definition found"), cx);
                    }
                    return;
                };
                if locations.len() > 1 {
                    this.show_locations(from, "Definitions", &symbol, locations, window, cx);
                    return;
                }
                let start = (
                    saturate::<u32>(target.range.start.row),
                    saturate::<u32>(target.range.start.column),
                );
                let end = (
                    saturate::<u32>(target.range.end.row),
                    saturate::<u32>(target.range.end.column),
                );
                this.open_range(from, target.path.clone(), start, end, window, cx);
            })
            .ok();
        }));
    }

    /// Shows `locations` in a list titled `title` (several definitions, the
    /// references), their lines read off the main thread; `from` is the editor that asked.
    fn show_locations(
        &mut self,
        from: EntityId,
        title: &'static str,
        symbol: &str,
        locations: Vec<features::Location>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self.open_texts(from, cx);
        let root = self.requests_root(from, cx);
        let symbol = symbol.to_string();
        let task =
            cx.background_spawn(async move { location_entries(locations, &open, root.as_deref()) });
        self.requests().references = Some(cx.spawn_in(window, async move |this, cx| {
            let entries = task.await;
            this.update_in(cx, |this, window, cx| {
                this.open_locations(from, title, &symbol, entries, window, cx)
            })
            .ok();
        }));
    }

    /// Finds the references to the symbol at `offset` (⇧F12): one opens
    /// it, several a list.
    fn lsp_references(
        &mut self,
        editor: &Entity<Editor>,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((server, path)) = self.lsp_server_of(editor, cx) else {
            self.say(
                Notification::info("No language server for this file")
                    .message("References come from the file's language server."),
                cx,
            );
            return;
        };
        let text = editor.read(cx).document().read(cx).text().clone();
        let (answer, encoding) = match server.references(&path, &text, offset) {
            Ok(answer) => answer,
            Err(glint_lsp::Error::Unsupported) => {
                self.say(
                    Notification::info(format!("{} does not find references", server.name())),
                    cx,
                );
                return;
            }
            Err(_) => return,
        };
        let from = editor.entity_id();
        let open = self.open_texts(from, cx);
        let symbol = word_at(&text, offset);
        let executor = cx.background_executor().clone();
        self.requests().references = Some(cx.spawn_in(window, async move |this, cx| {
            let Some(answer) = glint_lsp::within(answer, executor.timer(SEARCH_TIMEOUT)).await
            else {
                return;
            };
            let value = match answer {
                Ok(value) => value,
                Err(error) => {
                    this.update(cx, |this, cx| {
                        this.say(
                            Notification::error("References failed").message(error.to_string()),
                            cx,
                        )
                    })
                    .ok();
                    return;
                }
            };
            let locations = cx
                .background_spawn(async move {
                    let text_of = |path: &Path| {
                        open.get(path)
                            .cloned()
                            .or_else(|| glint_lsp::read_text(path))
                    };
                    features::locations(value, encoding, &text_of)
                })
                .await;
            this.update_in(cx, |this, window, cx| match locations.len() {
                0 => this.say(Notification::info(format!("No references to {symbol}")), cx),
                _ => this.show_locations(from, "References", &symbol, locations, window, cx),
            })
            .ok();
        }));
    }

    /// F2: asks the server what would be renamed, then opens the rename box
    /// on it (the word at the caret when the server does not say).
    fn lsp_prepare_rename(
        &mut self,
        editor: &Entity<Editor>,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((server, path)) = self.lsp_server_of(editor, cx) else {
            self.say(
                Notification::info("No language server for this file")
                    .message("Renaming a symbol everywhere takes the file's language server."),
                cx,
            );
            return;
        };
        let renames = server.capabilities().is_some_and(|caps| caps.rename);
        if !renames {
            self.say(
                Notification::info(format!("{} does not rename", server.name())),
                cx,
            );
            return;
        }
        let text = editor.read(cx).document().read(cx).text().clone();
        let editor = editor.downgrade();
        let answer = match server.prepare_rename(&path, &text, offset) {
            Ok(answer) => Some(answer),
            // The server does not say beforehand: the word at the caret.
            Err(glint_lsp::Error::Unsupported) => None,
            Err(_) => return,
        };
        let executor = cx.background_executor().clone();
        self.requests().rename = Some(cx.spawn_in(window, async move |this, cx| {
            let target = match answer {
                None => features::rename_target(
                    serde_json::json!({ "defaultBehavior": true }),
                    &text,
                    glint_lsp::Encoding::Utf8,
                    offset,
                ),
                Some((answer, encoding)) => {
                    match glint_lsp::within(answer, executor.timer(DEFINITION_TIMEOUT)).await {
                        Some(Ok(value)) => features::rename_target(value, &text, encoding, offset),
                        Some(Err(error)) => {
                            let message = error.to_string();
                            this.update(cx, |this, cx| {
                                this.say(
                                    Notification::info("This cannot be renamed").message(message),
                                    cx,
                                )
                            })
                            .ok();
                            return;
                        }
                        None => return,
                    }
                }
            };
            this.update_in(cx, |this, window, cx| {
                let Some(target) = target else {
                    this.say(Notification::info("Nothing to rename here"), cx);
                    return;
                };
                let Some(editor) = editor.upgrade() else {
                    return;
                };
                // The text changed meanwhile: the range may not be the symbol.
                if *editor.read(cx).document().read(cx).text() != text {
                    return;
                }
                editor.update(cx, |editor, cx| {
                    editor.show_rename(target.range, &target.placeholder, window, cx)
                });
            })
            .ok();
        }));
    }

    /// The rename box was confirmed: asks the server for the edits, then
    /// makes them.
    fn lsp_rename(
        &mut self,
        editor: &Entity<Editor>,
        offset: usize,
        new_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((server, path)) = self.lsp_server_of(editor, cx) else {
            return;
        };
        let text = editor.read(cx).document().read(cx).text().clone();
        let old_name = word_at(&text, offset);
        let (answer, encoding) = match server.rename(&path, &text, offset, &new_name) {
            Ok(answer) => answer,
            Err(_) => return,
        };
        let open = self.open_texts(editor.entity_id(), cx);
        // The edits are made on the folder the file was renamed in.
        let Some(host) = self
            .host_of_editor(editor.entity_id(), cx)
            .map(|host| host.downgrade())
        else {
            return;
        };
        let executor = cx.background_executor().clone();
        self.requests().rename = Some(cx.spawn_in(window, async move |this, cx| {
            let Some(answer) = glint_lsp::within(answer, executor.timer(SEARCH_TIMEOUT)).await
            else {
                this.update(cx, |this, cx| {
                    this.say(Notification::error("Rename took too long"), cx)
                })
                .ok();
                return;
            };
            let value = match answer {
                Ok(value) => value,
                Err(error) => {
                    let message = error.to_string();
                    this.update(cx, |this, cx| {
                        this.say(Notification::error("Cannot rename").message(message), cx)
                    })
                    .ok();
                    return;
                }
            };
            let snapshot = open.clone();
            let edits = cx
                .background_spawn(async move { WorkspaceEdits::read(value, encoding, &open) })
                .await;
            this.update(cx, |this, cx| {
                let Some(host) = host.upgrade() else {
                    return;
                };
                let summary = match edits {
                    Ok(edits) => host.update(cx, |host, cx| {
                        host.apply_workspace_edits(edits, &snapshot, cx)
                    }),
                    Err(error) => Err(error.into()),
                };
                let notification = match summary {
                    Ok((places, files, unsaved)) => {
                        let mut message = format!(
                            "{places} {} in {files} {}",
                            if places == 1 { "place" } else { "places" },
                            if files == 1 { "file" } else { "files" }
                        );
                        if unsaved > 0 {
                            message.push_str(&format!(
                                "; {unsaved} open {} not saved yet",
                                if unsaved == 1 { "file is" } else { "files are" }
                            ));
                        }
                        Notification::success(format!("Renamed {old_name} to {new_name}"))
                            .message(message)
                    }
                    Err(error) => Notification::error("Cannot rename").message(error.to_string()),
                };
                this.say(notification, cx);
            })
            .ok();
        }));
    }

    /// ⌘. or the lightbulb: asks the file's server for the code actions of
    /// `range`, with the problems it reported on those lines, as it sent them.
    /// The answer is waited for and listed by `quick_fix.rs`.
    fn lsp_ask_code_actions(
        &mut self,
        editor: &Entity<Editor>,
        range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) -> Result<ServerAsk, NotAsked> {
        let Some((server, path)) = self.lsp_server_of(editor, cx) else {
            return Err(NotAsked::NoServer);
        };
        let text = editor.read(cx).document().read(cx).text().clone();
        let rows = text.row_of(range.start)..=text.row_of(range.end);
        let Some(host) = self.host_of_editor(editor.entity_id(), cx) else {
            return Err(NotAsked::Failed);
        };
        let diagnostics: Vec<Value> = host
            .read(cx)
            .lsp
            .diagnostics
            .get(&(server.id(), path.clone()))
            .into_iter()
            .flatten()
            .filter(|d| d.range.start.row <= *rows.end() && d.range.end.row >= *rows.start())
            .map(|d| d.raw.clone())
            .collect();
        let (answer, _) = match server.code_actions(&path, &text, range, diagnostics) {
            Ok(answer) => answer,
            Err(glint_lsp::Error::Unsupported) => {
                return Err(NotAsked::NoQuickFixes(server.name().to_string()));
            }
            Err(_) => return Err(NotAsked::Failed),
        };
        Ok(ServerAsk {
            server: server.id(),
            texts: self.open_texts(editor.entity_id(), cx),
            answer,
        })
    }

    /// A server's code action was picked from the ⌘. list: its edit
    /// (resolved first when the server sent it without), then its command.
    /// `texts` are the open texts it was asked against.
    fn lsp_run_code_action(
        &mut self,
        host: Entity<ProjectHost>,
        server: ServerId,
        texts: HashMap<PathBuf, Rope>,
        action: features::CodeAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(server) = host
            .read(cx)
            .lsp
            .manager
            .as_ref()
            .and_then(|m| m.server(server))
        else {
            return;
        };
        let encoding = server.encoding();
        let resolve = if action.needs_resolve() {
            server.resolve_code_action(action.raw.clone()).ok()
        } else {
            None
        };
        let executor = cx.background_executor().clone();
        let host = host.downgrade();
        self.requests().code_actions = Some(cx.spawn_in(window, async move |this, cx| {
            let mut action = action;
            if let Some(answer) = resolve {
                match glint_lsp::within(answer, executor.timer(DEFINITION_TIMEOUT)).await {
                    Some(Ok(value)) => {
                        if let Some(resolved) = features::code_actions(Value::Array(vec![value]))
                            .into_iter()
                            .next()
                        {
                            action.edit = resolved.edit;
                            action.command = resolved.command.or(action.command);
                        }
                    }
                    Some(Err(error)) => {
                        let message = error.to_string();
                        this.update(cx, |this, cx| {
                            this.say(
                                Notification::error(format!("Cannot {}", action.title))
                                    .message(message),
                                cx,
                            )
                        })
                        .ok();
                        return;
                    }
                    None => return,
                }
            }
            if let Some(edit) = action.edit.clone() {
                let open = texts.clone();
                let edits = cx
                    .background_spawn(async move { WorkspaceEdits::read(edit, encoding, &open) })
                    .await;
                let applied = this
                    .update(cx, |this, cx| {
                        let result = match edits {
                            Ok(edits) => match host.upgrade() {
                                Some(host) => host.update(cx, |host, cx| {
                                    host.apply_workspace_edits(edits, &texts, cx)
                                }),
                                None => Err(anyhow::anyhow!("The folder closed")),
                            },
                            Err(error) => Err(error.into()),
                        };
                        if let Err(error) = &result {
                            this.say(
                                Notification::error(format!("Cannot {}", action.title))
                                    .message(error.to_string()),
                                cx,
                            );
                        }
                        result.is_ok()
                    })
                    .unwrap_or(false);
                if !applied {
                    return;
                }
            }
            if let Some(command) = &action.command {
                // The server runs it; it may ask for edits meanwhile.
                if let Ok(answer) = server.execute_command(command)
                    && let Some(Err(error)) =
                        glint_lsp::within(answer, executor.timer(SEARCH_TIMEOUT)).await
                {
                    let message = error.to_string();
                    this.update(cx, |this, cx| {
                        this.say(
                            Notification::error(format!("Cannot {}", action.title))
                                .message(message),
                            cx,
                        )
                    })
                    .ok();
                }
            }
        }));
    }
}

/// What a file's language server answers.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct LspOffers {
    pub definition: bool,
    pub references: bool,
    pub rename: bool,
    pub code_actions: bool,
}

/// The file's server asked for the code actions of ⌘.
pub(crate) struct ServerAsk {
    /// The server.
    pub server: ServerId,
    /// The open texts when they were asked for (their edits are placed in
    /// them).
    pub texts: HashMap<PathBuf, Rope>,
    /// Its answer, to wait for (within [`DEFINITION_TIMEOUT`]).
    pub answer: glint_lsp::Response<Value>,
}

/// Why the file's server was not asked for code actions.
pub(crate) enum NotAsked {
    /// The file has no running server.
    NoServer,
    /// Its server (named) has no code actions.
    NoQuickFixes(String),
    /// The request could not be sent.
    Failed,
}

/// The word at `offset` of `text` (the symbol a request is about).
fn word_at(text: &Rope, offset: usize) -> String {
    let start = features::word_start(text, offset);
    let mut end = offset;
    while let Some(ch) = text.char_at(end).filter(|ch| features::is_word_char(*ch)) {
        end += ch.len_utf8();
    }
    text.text_in(start..end)
}

/// The list entries of `locations`, their lines from the open texts or the
/// disk, sorted by file and place.
fn location_entries(
    locations: Vec<features::Location>,
    open: &HashMap<PathBuf, Rope>,
    root: Option<&Path>,
) -> Vec<LocationEntry> {
    use glint_pickers::locations_picker::{MAX_LOCATIONS, shown_path};
    let mut texts: HashMap<PathBuf, Option<String>> = HashMap::new();
    let mut entries: Vec<LocationEntry> = locations
        .into_iter()
        .take(MAX_LOCATIONS)
        .filter_map(|location| {
            let text = texts
                .entry(location.path.clone())
                .or_insert_with(|| {
                    open.get(&location.path)
                        .map(|rope| rope.to_string())
                        .or_else(|| glint_lsp::read_text(&location.path).map(|r| r.to_string()))
                })
                .as_ref()?;
            let lines: Vec<&str> = text.lines().collect();
            let row = location.range.start.row;
            let end = if location.range.end.row == row {
                location.range.end.column
            } else {
                lines.get(row).map_or(0, |line| line.len())
            };
            Some(LocationEntry::new(
                location.path.clone(),
                shown_path(&location.path, root),
                &lines,
                row,
                location.range.start.column..end,
            ))
        })
        .collect();
    entries.sort_by(|a, b| {
        (a.shown.as_str(), a.row, a.columns.start).cmp(&(b.shown.as_str(), b.row, b.columns.start))
    });
    entries.dedup();
    entries
}

/// The row of a code action in the editor's list.
pub(super) fn code_action_item(action: &features::CodeAction) -> glint_editor::CodeActionItem {
    use features::ActionKind;
    use glint_editor::CodeActionKind;
    glint_editor::CodeActionItem {
        title: action.title.clone().into(),
        kind: match action.kind {
            ActionKind::QuickFix => CodeActionKind::QuickFix,
            ActionKind::Refactor => CodeActionKind::Refactor,
            ActionKind::Source => CodeActionKind::Source,
            ActionKind::Other => CodeActionKind::Other,
        },
        preferred: action.preferred,
        disabled: action.disabled.clone().map(Into::into),
    }
}
