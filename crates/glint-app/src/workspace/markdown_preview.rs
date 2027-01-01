//! The Markdown preview in the workspace: each file's own preview and where it opens, the one that
//! follows the Markdown editor active last, and the editor each preview scrolls with.

use std::path::{Path, PathBuf};

use glint_editor::Document;
use gpui_kit::{App, AppContext as _, Context, Entity, EntityId, Window};

use super::pane::{self, DropTarget};
use super::split::{Direction, Member, PaneId};
use super::{IslandRef, Workspace};
use glint_base::item::{ItemHandle, OpenMode};
use glint_tabs::items::editor::EditorItem;
use glint_tabs::items::markdown_preview::{MarkdownPreview, is_markdown_document};

/// Where `markdown.show*` puts the preview.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    /// ⇧⌘V: in the editor's own island.
    Here,
    /// ⌘K V: in the island to the right.
    ToSide,
    /// In the island to the right, and never the preview that follows.
    LockedToSide,
}

impl Workspace {
    /// Every Markdown preview of the window.
    pub fn markdown_previews(&self, cx: &App) -> Vec<Entity<MarkdownPreview>> {
        self.items_of::<MarkdownPreview>(cx)
    }

    /// The preview that follows the Markdown editors, if one was let to.
    fn following_preview(&self, cx: &App) -> Option<Entity<MarkdownPreview>> {
        self.markdown_previews(cx)
            .into_iter()
            .find(|p| p.read(cx).follows())
    }

    /// The preview of `document` that keeps it, if one is open.
    fn own_preview(
        &self,
        document: &Entity<Document>,
        cx: &App,
    ) -> Option<Entity<MarkdownPreview>> {
        // While a layout is restored its islands are made and not yet in their places, so they are
        // looked through here one by one.
        let docks = self.docks.iter().map(|dock| &dock.pane);
        self.panes
            .values()
            .chain(docks)
            .flat_map(|pane| pane.read(cx).tabs())
            .filter_map(|tab| tab.item.to_any_entity().downcast::<MarkdownPreview>().ok())
            .find(|p| {
                let p = p.read(cx);
                !p.follows() && p.document() == document
            })
    }

    /// The active item, when it is a Markdown editor.
    pub fn active_markdown_editor(&self, cx: &App) -> Option<Entity<EditorItem>> {
        let editor = self.active_editor(cx)?;
        is_markdown_document(&editor.read(cx).document(cx), cx).then_some(editor)
    }

    /// The active item, when it is a Markdown preview.
    pub fn active_markdown_preview(&self, cx: &App) -> Option<Entity<MarkdownPreview>> {
        self.active_pane()
            .read(cx)
            .active_item()?
            .to_any_entity()
            .downcast::<MarkdownPreview>()
            .ok()
    }

    /// The editor pane that holds `item`.
    pub(super) fn pane_of(&self, item: EntityId, cx: &App) -> Option<PaneId> {
        self.panes
            .iter()
            .find(|(_, pane)| pane.read(cx).index_of(item).is_some())
            .map(|(id, _)| *id)
    }

    /// The editor pane beside `from` in `direction`; a new one split off there when
    /// there is none.
    pub(super) fn pane_beside(
        &mut self,
        from: PaneId,
        direction: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> PaneId {
        if let Some(id) = self.center.beside(from, direction) {
            return id;
        }
        let new = self.new_editor_pane(window, cx);
        if !self.center.split(from, new, direction) {
            self.center = Member::Pane(new);
        }
        new
    }

    /// The editor of `document` that was active last, if one is open.
    fn editor_of(&self, document: &Entity<Document>, cx: &App) -> Option<Entity<EditorItem>> {
        let id = document.entity_id();
        let open: Vec<_> = self.items_of::<EditorItem>(cx);
        self.recents
            .markdown_editors
            .iter()
            .filter_map(|weak| weak.upgrade())
            .find(|e| e.read(cx).document(cx).entity_id() == id && open.contains(e))
            .or_else(|| {
                open.into_iter()
                    .find(|e| e.read(cx).document(cx).entity_id() == id)
            })
    }

    /// Notes `editor` as the Markdown editor active last.
    pub(super) fn note_markdown_editor(&mut self, editor: &Entity<EditorItem>) {
        let id = editor.entity_id();
        self.recents
            .markdown_editors
            .retain(|weak| weak.upgrade().is_some() && weak.entity_id() != id);
        self.recents.markdown_editors.insert(0, editor.downgrade());
    }

    /// The window's active item changed: a Markdown editor becomes what the
    /// following preview shows, and what every preview of its file scrolls with. When it is
    /// another one than before, its preview comes into sight.
    pub(super) fn markdown_follow(&mut self, cx: &mut Context<Self>) {
        let Some(editor_item) = self.active_markdown_editor(cx) else {
            return;
        };
        let last = self.recents.markdown_editors.first();
        let another = last.is_none_or(|last| last.entity_id() != editor_item.entity_id());
        self.note_markdown_editor(&editor_item);
        let document = editor_item.read(cx).document(cx);
        let editor = editor_item.read(cx).editor().clone();
        let gutter = editor_item.read(cx).gutter().cloned();
        for preview in self.markdown_previews(cx) {
            let follows = preview.read(cx).follows();
            let same = preview.read(cx).document().entity_id() == document.entity_id();
            if !follows && !same {
                continue;
            }
            let root = self.preview_root(&document, cx);
            preview.update(cx, |preview, cx| {
                preview.set_root(root, cx);
                preview.set_document(document.clone(), cx);
                // The preview may outlive the editor: an editor opened later
                // finds the document with its change bars.
                preview.hold(gutter.clone().map(|g| g.into_any()));
                preview.set_editor(Some(&editor), cx);
                if !same {
                    preview.scroll_to_editor(cx);
                }
            });
        }
        if another {
            self.raise_preview(&document, cx);
        }
    }

    /// Where another file's preview is in front beside the active editor, the preview of
    /// `document` takes its place. Any other tab in front stays there, and so does the
    /// editor's own island.
    fn raise_preview(&self, document: &Entity<Document>, cx: &mut Context<Self>) {
        let shown = |item: &dyn ItemHandle, cx: &App| {
            let preview = item.to_any_entity().downcast::<MarkdownPreview>().ok()?;
            Some(preview.read(cx).document().clone())
        };
        for (island, pane) in self.all_panes() {
            if island == IslandRef::Editor(self.active_pane) {
                continue;
            }
            let tabs = pane.read(cx);
            let front = tabs.active_item().and_then(|item| shown(item, cx));
            if front.is_none_or(|front| front == *document) {
                continue;
            }
            let behind = tabs
                .tabs()
                .iter()
                .position(|tab| shown(tab.item.as_ref(), cx).as_ref() == Some(document));
            if let Some(ix) = behind {
                pane.update(cx, |pane, cx| pane.activate(ix, cx));
            }
        }
    }

    /// `markdown.showPreview`, `showPreviewToSide`, `showLockedPreviewToSide`: the
    /// active Markdown editor's file in its own preview, opened when there is none. Nothing for
    /// any other item.
    pub fn show_markdown_preview(
        &mut self,
        placement: Placement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor_item) = self.active_markdown_editor(cx) else {
            return;
        };
        self.note_markdown_editor(&editor_item);
        let source = self.active_pane;
        let document = editor_item.read(cx).document(cx);
        let editor = editor_item.read(cx).editor().clone();
        let gutter = editor_item.read(cx).gutter().cloned().map(|g| g.into_any());
        let own = self.own_preview(&document, cx);
        let existing = match placement {
            Placement::LockedToSide => own,
            // The one that follows shows this file already.
            Placement::Here | Placement::ToSide => own.or_else(|| self.following_preview(cx)),
        };
        let preview = match existing {
            Some(preview) => preview,
            None => {
                let root = self.preview_root(&document, cx);
                let document = document.clone();
                cx.new(|cx| MarkdownPreview::new(document, root, cx))
            }
        };
        // Links and images resolve in the folder of the file shown: a guest's when it is of another
        // folder.
        let root = self.preview_root(&document, cx);
        preview.update(cx, |preview, cx| {
            preview.set_root(root, cx);
            preview.set_document(document.clone(), cx);
            preview.hold(gutter);
            preview.set_editor(Some(&editor), cx);
            preview.scroll_to_editor(cx);
        });
        let id = preview.entity_id();
        // A panel too, where the person may have dragged it.
        let at = self
            .all_panes()
            .into_iter()
            .map(|(_, pane)| pane.read(cx))
            .find(|pane| pane.index_of(id).is_some())
            .map(|pane| pane.id());
        match placement {
            Placement::Here => {
                let editor_ix = self.panes[&source]
                    .read(cx)
                    .index_of(editor_item.entity_id())
                    .unwrap_or(0);
                match at {
                    Some(from) if from == source => {
                        let pane = self.panes[&source].clone();
                        pane.update(cx, |pane, cx| {
                            let to = if pane.index_of(id).is_some_and(|ix| ix < editor_ix) {
                                editor_ix
                            } else {
                                editor_ix + 1
                            };
                            pane.move_tab(id, to, cx);
                            if let Some(ix) = pane.index_of(id) {
                                pane.activate(ix, cx);
                            }
                        });
                        pane::focus(&pane, window, cx);
                    }
                    Some(from) => self.move_item(
                        id,
                        from,
                        IslandRef::Editor(source),
                        DropTarget::Tab(editor_ix + 1),
                        window,
                        cx,
                    ),
                    None => {
                        let pane = self.panes[&source].clone();
                        let handle: Box<dyn ItemHandle> = Box::new(preview.clone());
                        pane.update(cx, |pane, cx| {
                            pane.add_item(handle, false, Some(editor_ix + 1), true, window, cx);
                        });
                        pane::focus(&pane, window, cx);
                    }
                }
            }
            Placement::ToSide | Placement::LockedToSide => {
                match at {
                    Some(from) if from != source => {
                        if let Some((island, pane)) = self.pane_by_id(from, cx) {
                            if let IslandRef::Dock(dock) = island {
                                self.docks[dock.index()].open = true;
                            }
                            pane.update(cx, |pane, cx| {
                                if let Some(ix) = pane.index_of(id) {
                                    pane.activate(ix, cx);
                                }
                            });
                        }
                    }
                    // In the editor's own island: it moves beside it.
                    Some(from) => {
                        let target = self.pane_beside(source, Direction::Right, window, cx);
                        self.move_item(
                            id,
                            from,
                            IslandRef::Editor(target),
                            DropTarget::Center,
                            window,
                            cx,
                        );
                    }
                    None => {
                        let target = self.pane_beside(source, Direction::Right, window, cx);
                        let pane = self.panes[&target].clone();
                        let handle: Box<dyn ItemHandle> = Box::new(preview.clone());
                        pane.update(cx, |pane, cx| {
                            pane.add_item(handle, false, None, true, window, cx);
                        });
                    }
                }
                self.uncover_item(id, cx);
                // The keyboard stays in the editor.
                self.active_pane = source;
                self.focus_item(editor_item.entity_id(), window, cx);
            }
        }
        self.schedule_save(cx);
        cx.notify();
    }

    /// `markdown.preview.toggleLock` on the active preview: one that keeps its file
    /// follows, and the previous following one closes; the following one locks to its
    /// file, and an earlier preview of that file closes.
    pub fn toggle_markdown_preview_lock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(preview) = self.active_markdown_preview(cx) else {
            return;
        };
        let follows = preview.read(cx).follows();
        let previous = if follows {
            let document = preview.read(cx).document().clone();
            self.own_preview(&document, cx)
        } else {
            self.following_preview(cx)
        };
        if let Some(previous) = previous {
            self.close_item(previous.entity_id(), window, cx);
        }
        preview.update(cx, |p, cx| p.set_follows(!follows, cx));
        self.schedule_save(cx);
        cx.notify();
    }

    /// `markdown.showSource` on the active preview.
    pub fn show_markdown_source(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(preview) = self.active_markdown_preview(cx) {
            self.markdown_source(&preview, None, window, cx);
        }
    }

    /// The editor of `preview`'s file, focused (opened in the island to the left
    /// when none is open), with the caret at 0-based `line` when given.
    pub(super) fn markdown_source(
        &mut self,
        preview: &Entity<MarkdownPreview>,
        line: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let document = preview.read(cx).document().clone();
        let editor = match self.editor_of(&document, cx) {
            Some(editor) => {
                self.focus_item(editor.entity_id(), window, cx);
                editor
            }
            None => {
                let Some(path) = preview.read(cx).path(cx) else {
                    return;
                };
                let from = self
                    .pane_of(preview.entity_id(), cx)
                    .unwrap_or(self.active_pane);
                let target = self.center.beside(from, Direction::Left).unwrap_or(from);
                self.active_pane = target;
                self.open_path(&path, OpenMode::Permanent, None, window, cx);
                let Some(editor) = self.active_editor(cx) else {
                    return;
                };
                editor
            }
        };
        if let Some(line) = line {
            editor.update(cx, |item, cx| item.select((line, 0), (line, 0), cx));
        }
        let view = editor.read(cx).editor().clone();
        preview.update(cx, |p, cx| p.set_editor(Some(&view), cx));
        self.note_markdown_editor(&editor);
    }

    /// A preview's link to another Markdown file: shown in that file's own preview (in the
    /// same one, when it follows), or in an editor, as `markdown.preview.openMarkdownLinks` says.
    pub(super) fn open_markdown_link(
        &mut self,
        item: Option<EntityId>,
        path: &Path,
        anchor: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use glint_settings::settings::OpenMarkdownLinks;
        let preview = item.and_then(|id| {
            self.markdown_previews(cx)
                .into_iter()
                .find(|p| p.entity_id() == id)
        });
        let Some(preview) = preview else {
            return;
        };
        match glint_base::config::settings(cx)
            .markdown
            .open_markdown_links
        {
            OpenMarkdownLinks::InPreview => {
                let (document, gutter) = self.markdown_document(path, window, cx);
                let view = self
                    .editor_of(&document, cx)
                    .map(|e| e.read(cx).editor().clone());
                let root = self.preview_root(&document, cx);
                let target = if preview.read(cx).follows() {
                    preview
                } else if let Some(own) = self.own_preview(&document, cx) {
                    own
                } else {
                    let (document, root) = (document.clone(), root.clone());
                    let own = cx.new(|cx| MarkdownPreview::new(document, root, cx));
                    self.add_beside(preview.entity_id(), Box::new(own.clone()), window, cx);
                    own
                };
                target.update(cx, |p, cx| {
                    p.set_root(root, cx);
                    p.set_document(document, cx);
                    p.hold(gutter);
                    p.set_editor(view.as_ref(), cx);
                    if let Some(anchor) = &anchor {
                        p.reveal_anchor(anchor, cx);
                    }
                });
                self.focus_item(target.entity_id(), window, cx);
                self.uncover_item(target.entity_id(), cx);
            }
            OpenMarkdownLinks::InEditor => {
                let from = self
                    .pane_of(preview.entity_id(), cx)
                    .unwrap_or(self.active_pane);
                let target = self.center.beside(from, Direction::Left).unwrap_or(from);
                self.active_pane = target;
                self.open_path(path, OpenMode::Permanent, None, window, cx);
            }
        }
    }

    /// Adds `item` right after the tab of `beside`, in its island.
    fn add_beside(
        &self,
        beside: EntityId,
        item: Box<dyn ItemHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for (_, pane) in self.all_panes() {
            if let Some(ix) = pane.read(cx).index_of(beside) {
                pane.update(cx, |pane, cx| {
                    pane.add_item(item, false, Some(ix + 1), true, window, cx);
                });
                return;
            }
        }
    }

    /// The document of `path`, the one its editors share when one is open.
    pub(super) fn markdown_document(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<Document>, Option<gpui_kit::AnyEntity>) {
        self.join_holder(path, window, cx);
        let repo = self.repository_for(path, cx);
        // With its gutter, as an editor would open it: an editor that opens the
        // file later finds this document and its change bars.
        let gutter = glint_project_host::documents::gutter_enabled(cx);
        let (document, gutter, _) = self.folder.documents.open(path, repo, gutter, cx);
        self.subscribe_document(&document, window, cx);
        (document, gutter.map(|g| g.into_any()))
    }

    /// A preview restored after a restart; `None` when its file is gone, or has its preview
    /// already: up to 0.13 a file could have two, one of them following.
    // One stat of the file a restored tab shows, when a window opens: it decides whether the tab
    // comes back.
    #[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
    pub(super) fn restore_markdown_preview(
        &mut self,
        path: &Path,
        follows: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Box<dyn ItemHandle>> {
        if !path.is_file() {
            return None;
        }
        let (document, gutter) = self.markdown_document(path, window, cx);
        if !follows && self.own_preview(&document, cx).is_some() {
            return None;
        }
        let root = self.preview_root(&document, cx);
        let preview = cx.new(|cx| MarkdownPreview::new(document, root, cx));
        preview.update(cx, |p, cx| {
            p.set_follows(follows, cx);
            p.hold(gutter);
        });
        Some(Box::new(preview))
    }
}

impl Workspace {
    /// The folder a preview of `document` resolves "/" links in: the folder its file is in
    /// here (the window's own, or a guest's).
    fn preview_root(&self, document: &Entity<Document>, cx: &App) -> Option<PathBuf> {
        match document.read(cx).path() {
            Some(path) => self.folder_of_path(path, cx),
            None => self.root(cx),
        }
    }
}
