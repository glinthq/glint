//! Links in code, the workspace's side: what the paths and addresses in an open file name, found
//! without a language server, and what ⌘-click, F12 and Open Link do with them.
//!
//! - **Finding.** When a document opens, 500 ms after typing stops and when files
//!   appear or go in the project, its link spans (`glint-syntax`) are resolved on disk
//!   (`glint_lsp::links`) in the background, and every editor of the document gets the
//!   ones that name a file that exists, and the web addresses. Nothing runs, so links
//!   work in a folder that is not trusted and with no server.
//! - **Following.** ⌘-click on a link ([`EditorEvent::FollowLink`]), F12 or Open Link at
//!   the caret opens its file in a tab (at its top, or at the line a Markdown link names),
//!   a heading of the same Markdown file, or a web address in the browser. Glint's own
//!   link answers first, with or without a server: what the card names is what opens.
//! - **No link.** ⌘-click or F12 on a path that named no file when the links were found
//!   resolves it again, then asks the file's server; when neither finds a file that
//!   exists, "Cannot find `./nope`". On a symbol, the server's definition, as before.
//! - **Symbols.** ⌘ held over a word asks the file's server for its definition once per
//!   word; an answer in a file that exists makes the word a link while ⌘ is held.

use std::ops::Range;
use std::path::Path;
use std::time::Duration;

use glint_editor::{Document, Editor, EditorEvent, EditorLink};
use glint_lsp::links::Resolver;
use glint_platform::num::saturate;
use glint_syntax::LinkKind;
use glint_text::{Rope, RopeExt};
use gpui_kit::{AppContext as _, Context, Entity, EntityId, Window};

use super::Workspace;
use super::lsp::EditorRequests;
use glint_base::notifications::Notification;
use glint_project_host::project_host::links::{LinkPlace, links_enabled, resolve};
use glint_tabs::items::editor::EditorItem;

/// How long a server may take to say where a definition is.
const DEFINITION_TIMEOUT: Duration = Duration::from_secs(10);

/// A window's links: what its editors ask. The links found and where they lead are the
/// folder's host's (`project_host/links.rs`).
pub(super) struct LinksState {
    /// Where each link handed to an editor leads, by its id: the host's.
    places: glint_project_host::project_host::links::LinkPlaces,
}

impl LinksState {
    /// The links of a window whose folder's host keeps their places in `places`.
    pub(super) fn new(places: glint_project_host::project_host::links::LinkPlaces) -> Self {
        Self { places }
    }
}

impl Workspace {
    /// Files appeared or went in the project: the host finds its documents' links again.
    pub(super) fn links_files_changed(&mut self, cx: &mut Context<Self>) {
        self.folder
            .host
            .update(cx, |host, cx| host.links_files_changed(cx));
    }

    /// The settings changed: the host finds the links of a document whose `editor.links`
    /// turned on.
    pub(super) fn links_settings_changed(&mut self, cx: &mut Context<Self>) {
        self.folder
            .host
            .update(cx, |host, cx| host.links_settings_changed(cx));
    }

    /// The host found `document`'s links of its text of `version`: this window's editors
    /// of it get them.
    pub(super) fn links_found(
        &mut self,
        document: &Entity<Document>,
        version: u64,
        links: &[EditorLink],
        cx: &mut Context<Self>,
    ) {
        for editor in self.editors_of(document, cx) {
            let links = links.to_vec();
            editor.update(cx, |e, cx| e.set_links(links, version, cx));
        }
    }

    /// A new view of a document (a split, a second pane, an editor after the preview):
    /// the links its other views have, moved with the edits since; a pass when no view
    /// has them.
    pub(super) fn links_new_view(&mut self, item: &Entity<EditorItem>, cx: &mut Context<Self>) {
        let (editor, document) = {
            let item = item.read(cx);
            (item.editor().clone(), item.document(cx))
        };
        let sibling = self
            .editors_of(&document, cx)
            .into_iter()
            .find(|other| *other != editor && !other.read(cx).links().is_empty());
        match sibling {
            Some(other) => {
                let links = other.read(cx).links().to_vec();
                let version = document.read(cx).version();
                editor.update(cx, |e, cx| e.set_links(links, version, cx));
            }
            None => self.folder.host.update(cx, |host, cx| {
                host.links_schedule(&document, Duration::ZERO, cx)
            }),
        }
    }

    /// How many links the folder's host keeps a place for (tests).
    pub fn links_kept(&self) -> usize {
        self.tooling.links.places.borrow().len()
    }

    /// The modifiers changed, wherever the focus is: every editor's link follows ⌘ (the
    /// editor itself hears it only while it has the focus).
    pub(super) fn links_modifiers(
        &mut self,
        modifiers: &gpui_kit::Modifiers,
        cx: &mut Context<Self>,
    ) {
        for item in self.items_of::<EditorItem>(cx) {
            let editor = item.read(cx).editor().clone();
            editor.update(cx, |e, cx| e.modifiers_changed(modifiers, cx));
        }
    }

    /// The editors that show `document`.
    fn editors_of(&self, document: &Entity<Document>, cx: &Context<Self>) -> Vec<Entity<Editor>> {
        self.items_of::<EditorItem>(cx)
            .into_iter()
            .filter(|item| item.read(cx).document(cx) == *document)
            .map(|item| item.read(cx).editor().clone())
            .collect()
    }

    /// What the links side does with an editor's event; `true` when it took it (else
    /// the language servers' side gets it).
    pub(super) fn links_editor_event(
        &mut self,
        item: EntityId,
        event: &EditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(editor) = self
            .items_of::<EditorItem>(cx)
            .into_iter()
            .find(|e| e.entity_id() == item)
            .map(|e| e.read(cx).editor().clone())
        else {
            return false;
        };
        self.links_request(&editor, event, window, cx)
    }
}

/// Links in code followed from an editor (⌘-click, F12, Open Link, ⌘ held over a word),
/// in any window whose editors ask their language server ([`EditorRequests`]).
pub(crate) trait LinkRequests: EditorRequests {
    /// What the links side does with `editor`'s event; `true` when it took it (else the
    /// language servers' side gets it).
    fn links_request(
        &mut self,
        editor: &Entity<Editor>,
        event: &EditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let enabled = links_enabled(editor.read(cx).document(), cx);
        match event {
            EditorEvent::FollowLink { id } => {
                self.follow_link(editor, *id, window, cx);
                true
            }
            EditorEvent::DefinitionLinkRequested { offset } => {
                self.symbol_link(editor, *offset, cx);
                true
            }
            EditorEvent::CmdClick { offset } if enabled => {
                self.follow_unresolved(editor, *offset, window, cx)
            }
            EditorEvent::DefinitionRequested { offset } if enabled => {
                let link = editor.read(cx).link_at(*offset).map(|link| link.id);
                match link {
                    Some(id) => {
                        self.follow_link(editor, id, window, cx);
                        true
                    }
                    None => self.follow_unresolved(editor, *offset, window, cx),
                }
            }
            _ => false,
        }
    }

    /// Opens what link `id` of `editor` leads to (its folder's host knows).
    fn follow_link(
        &mut self,
        editor: &Entity<Editor>,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let from = editor.entity_id();
        let Some(host) = self.host_of_editor(from, cx) else {
            return;
        };
        let Some(place) = host.read(cx).links.places.borrow().get(&id).cloned() else {
            return;
        };
        match place {
            LinkPlace::Web(address) => cx.open_url(&address),
            LinkPlace::File { path, line } => {
                let line = line.unwrap_or(0);
                self.open_range(from, path, (line, 0), (line, 0), window, cx)
            }
        }
    }

    /// ⌘-click or F12 at `offset` with no link there: a path that named no file when the
    /// links were found (or was typed since) is resolved again, then asked of the server,
    /// else "Cannot find". `false` when there is no path there (a symbol: the language
    /// servers' business).
    fn follow_unresolved(
        &mut self,
        editor: &Entity<Editor>,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let document = editor.read(cx).document().clone();
        let (span, text, file) = {
            let doc = document.read(cx);
            let Some(tree) = doc.syntax_tree() else {
                return false;
            };
            let text = doc.text().clone();
            let row = text.row_of(offset.min(text.len()));
            let line = text.line_range(row);
            let span = tree
                .links(&text, line.start..line.end)
                .into_iter()
                .find(|span| {
                    span.kind != LinkKind::Web
                        && span.range.start.saturating_sub(1) <= offset
                        && offset <= span.range.end + 1
                });
            (span, text, doc.path().map(Path::to_path_buf))
        };
        let Some(span) = span else {
            return false;
        };
        let from = editor.entity_id();
        let root = self.requests_root(from, cx);
        let server = self.lsp_server_of(editor, cx);
        let asked = server.and_then(|(server, path)| {
            server
                .definition(
                    &path,
                    &text,
                    offset.clamp(
                        span.range.start,
                        span.range.end.max(span.range.start + 1) - 1,
                    ),
                )
                .ok()
        });
        let open = self.open_texts(from, cx);
        let executor = cx.background_executor().clone();
        let resolved = {
            let span = span.clone();
            let own = text.to_string();
            cx.background_spawn(async move {
                let mut resolver = Resolver::new(root.as_deref());
                resolve(&mut resolver, &span, file.as_deref(), root.as_deref(), &own)
            })
        };
        let name = span.target;
        self.requests().link_follow = Some(cx.spawn_in(window, async move |this, cx| {
            let mut place = resolved.await.map(|(place, _)| place);
            if place.is_none()
                && let Some((answer, encoding)) = asked
                && let Some(Ok(value)) =
                    glint_lsp::within(answer, executor.timer(DEFINITION_TIMEOUT)).await
            {
                let found = cx
                    .background_spawn(async move {
                        let text_of = |path: &Path| {
                            open.get(path)
                                .cloned()
                                .or_else(|| glint_lsp::read_text(path))
                        };
                        glint_lsp::features::locations(value, encoding, &text_of)
                            .into_iter()
                            .find(|location| location.path.is_file())
                    })
                    .await;
                place = found.map(|location| LinkPlace::File {
                    path: location.path,
                    line: Some(saturate::<u32>(location.range.start.row)),
                });
            }
            this.update_in(cx, |this, window, cx| match place {
                Some(LinkPlace::File { path, line }) => {
                    let line = line.unwrap_or(0);
                    this.open_range(from, path, (line, 0), (line, 0), window, cx)
                }
                Some(LinkPlace::Web(address)) => cx.open_url(&address),
                None => this.say(Notification::info(format!("Cannot find `{name}`")), cx),
            })
            .ok();
        }));
        true
    }

    /// ⌘ held over the word at `offset`: the server's definition, if it has one in a
    /// file that exists, makes it a link.
    fn symbol_link(&mut self, editor: &Entity<Editor>, offset: usize, cx: &mut Context<Self>) {
        self.requests().link_symbol = None;
        if !self.lsp_offers(editor, cx).definition {
            return;
        }
        let Some((server, path)) = self.lsp_server_of(editor, cx) else {
            return;
        };
        let text = editor.read(cx).document().read(cx).text().clone();
        let Ok((answer, encoding)) = server.definition(&path, &text, offset) else {
            return;
        };
        let open = self.open_texts(editor.entity_id(), cx);
        let executor = cx.background_executor().clone();
        let weak = editor.downgrade();
        self.requests().link_symbol = Some(cx.spawn(async move |_, cx| {
            let Some(Ok(value)) =
                glint_lsp::within(answer, executor.timer(DEFINITION_TIMEOUT)).await
            else {
                return;
            };
            let asked = text.clone();
            let origin = cx
                .background_spawn(async move {
                    let text_of = |path: &Path| {
                        open.get(path)
                            .cloned()
                            .or_else(|| glint_lsp::read_text(path))
                    };
                    glint_lsp::features::definition_links(value, &asked, encoding, &text_of)
                        .into_iter()
                        .find(|link| link.target.path.is_file())
                        .map(|link| link.origin)
                })
                .await;
            let Some(origin) = origin else {
                return;
            };
            let range = origin
                .filter(|range| range.start <= offset && offset <= range.end)
                .unwrap_or_else(|| word_at(&text, offset));
            if let Some(editor) = weak.upgrade() {
                editor.update(cx, |e, cx| e.show_symbol_link(offset, range, cx));
            }
        }));
    }
}

impl<T: EditorRequests> LinkRequests for T {}

/// The word of identifier characters starting at `offset`.
fn word_at(text: &Rope, offset: usize) -> Range<usize> {
    let mut end = offset;
    while let Some(ch) = text.char_at(end) {
        if !(ch.is_alphanumeric() || ch == '_' || ch == '$') {
            break;
        }
        end += ch.len_utf8();
    }
    offset..end.max(offset + 1).min(text.len())
}
