//! Files that an extension shows as something else (`contributes.views`): which tab a file opens
//! in, the way to its text and back, and the offer of the extension that shows it.

use std::collections::HashSet;
use std::path::Path;

use glint_editor::Document;
use glint_extensions_ui::extensions_store as shop;
use glint_project_host::file_views::{self, FileView};
use glint_tabs::items::editor::{EditorItem, document_of};
use glint_tabs::items::extension_view::ExtensionView;
use glint_tabs::items::media::{self, MediaItem};
use gpui_kit::{App, AppContext as _, Context, Entity, EntityId, SharedString, Window};

use super::{IslandRef, Workspace, pane};
use glint_base::config;
use glint_base::extensions;
use glint_base::item::{ItemHandle, TabItem as _};
use glint_pickers::popup::CommandEntry;

/// "Open as Text": a tab that shows its file as something else becomes the text editor.
const TEXT_COMMAND: &str = "workbench.action.reopenTextEditor";
/// "Toggle Editor Type": the text of such a file becomes what it was, and back.
const TOGGLE_COMMAND: &str = "workbench.action.toggleEditorType";

/// The tabs here that may still turn into a view by themselves.
#[derive(Default)]
pub(super) struct FileViews {
    /// Opened before the installed extensions were read: which view each file has is not known yet.
    undecided: HashSet<EntityId>,
    /// The extensions this window offered for a file: once one is on, its files' tabs show it.
    offered: HashSet<String>,
}

impl Workspace {
    /// The tab `path` opens in: an extension's view, the viewer of a picture or a sound, or the
    /// text editor. `workbench.editorAssociations` decides first. Opening and restoring a session
    /// both go through here.
    pub(super) fn new_file_item(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Box<dyn ItemHandle> {
        let root = self.root(cx);
        if let Some(view) = file_views::opens_in(path, root.as_deref(), cx) {
            return Box::new(self.new_file_view(path, view, window, cx));
        }
        if let Some(kind) = media::media_kind(path)
            && !file_views::opens_as_text(path, cx)
        {
            let path = path.to_path_buf();
            let item = cx.new(|cx| MediaItem::new(path, kind, root, cx));
            if extensions::glint_extensions_pending(cx) {
                self.tooling.file_views.undecided.insert(item.entity_id());
            }
            return Box::new(item);
        }
        let editor = self.new_editor(path, window, cx);
        if extensions::glint_extensions_pending(cx) {
            self.tooling.file_views.undecided.insert(editor.entity_id());
        } else {
            self.offer_view(path, cx);
        }
        Box::new(editor)
    }

    /// A tab that shows `path` in `view`, over the document its other tabs have.
    fn new_file_view(
        &mut self,
        path: &Path,
        view: FileView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ExtensionView> {
        let (document, gutter, _) = self.take_document(path, window, cx);
        let root = self.root(cx);
        let worktree = self.worktree_of(path, cx);
        let held = gutter.map(|gutter| gutter.into_any());
        let item = cx.new(|cx| ExtensionView::new(document, held, view, root, cx));
        if let Some((folder, branch)) = worktree {
            item.update(cx, |item, _| item.set_worktree(folder, branch.into()));
            self.follow_worktree_files(cx);
        }
        item
    }

    /// A second tab of what `original` shows (a split).
    pub(super) fn clone_file_view(
        &mut self,
        original: &Entity<ExtensionView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<ExtensionView>> {
        let view = original.read(cx).view().clone();
        let path = original.read(cx).document().read(cx).path()?.to_path_buf();
        Some(self.new_file_view(&path, view, window, cx))
    }

    /// The tab in front of the active editor island.
    fn item_in_front(&self, cx: &App) -> Option<Box<dyn ItemHandle>> {
        let pane = self.active_pane().read(cx);
        pane.active_item().map(|item| item.boxed_clone())
    }

    /// The view of an extension in front, if one is.
    pub fn active_file_view(&self, cx: &App) -> Option<Entity<ExtensionView>> {
        self.item_in_front(cx)?
            .to_any_entity()
            .downcast::<ExtensionView>()
            .ok()
    }

    /// The document of the tab in front, if it is a file's text or a view of it.
    pub(super) fn document_in_front(&self, cx: &App) -> Option<Entity<Document>> {
        self.active_editor(cx)
            .map(|editor| editor.read(cx).document(cx))
            .or_else(|| {
                let view = self.active_file_view(cx)?;
                Some(view.read(cx).document().clone())
            })
    }

    /// A tab of this window that shows `document` and saves it: an editor, or a view.
    pub(super) fn file_tab_of(
        &self,
        document: &Entity<Document>,
        cx: &App,
    ) -> Option<Box<dyn ItemHandle>> {
        let editor = self
            .items_of::<EditorItem>(cx)
            .into_iter()
            .find(|editor| editor.read(cx).document(cx) == *document);
        if let Some(editor) = editor {
            return Some(Box::new(editor));
        }
        let view = self
            .items_of::<ExtensionView>(cx)
            .into_iter()
            .find(|view| view.read(cx).document() == document)?;
        Some(Box::new(view))
    }

    /// `workbench.action.reopenTextEditor`: the text of the view or the picture in front.
    pub(super) fn reopen_text_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.item_in_front(cx).filter(|item| shows_no_text(&**item)) else {
            return;
        };
        if let Some(path) = item.project_path(cx) {
            self.open_as_text(Some(item.item_id()), &path, window, cx);
        }
    }

    /// `workbench.action.toggleEditorType`: the text in front becomes the view its file has, a view
    /// becomes the text.
    pub(super) fn toggle_editor_type(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor(cx) else {
            return self.reopen_text_editor(window, cx);
        };
        let Some(view) = editor.read(cx).file_view(cx) else {
            return;
        };
        if let Some(path) = editor.read(cx).project_path(cx) {
            self.tab_becomes(editor.entity_id(), &path, view, window, cx);
        }
    }

    /// `glint.extensions.retryView`: the view in front draws again after its extension was stopped.
    pub(super) fn retry_file_view(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.active_file_view(cx) {
            view.update(cx, |view, cx| view.try_again(cx));
        }
    }

    /// Puts `view` in the place of the tab `item`, which shows `path`, over the document the file's
    /// tabs share: what is not saved stays.
    fn tab_becomes(
        &mut self,
        item: EntityId,
        path: &Path,
        view: FileView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = self.new_file_view(path, view, window, cx);
        self.replace_tab(item, Box::new(view), window, cx);
    }

    /// The island with the tab `item`, and the tab's place in it.
    pub(super) fn island_of(
        &self,
        item: EntityId,
        cx: &App,
    ) -> Option<(IslandRef, Entity<pane::Pane>, usize)> {
        self.all_panes().into_iter().find_map(|(island, pane)| {
            let index = pane.read(cx).index_of(item)?;
            Some((island, pane, index))
        })
    }

    /// Puts `item` in the place of the tab `old`, if the window has that. A tab in front stays in
    /// front, one behind stays behind, and the keyboard goes to the new one only if the old one had
    /// it.
    pub(super) fn replace_tab(
        &mut self,
        old: EntityId,
        item: Box<dyn ItemHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((island, pane, index)) = self.island_of(old, cx) else {
            return;
        };
        // The island last worked in, with the keyboard still in it: not a menu or a dialog above it.
        let had_keyboard = pane.read(cx).active_index() == index
            && self.last_island == island
            && pane.read(cx).focus_target(cx).contains_focused(window, cx);
        pane.update(cx, |pane, cx| pane.replace_item(index, item, window, cx));
        if had_keyboard {
            pane::focus(&pane, window, cx);
        }
        self.schedule_save(cx);
        cx.notify();
    }

    /// The extensions changed, or were read at last. A tab opened before they were known becomes the
    /// view its file has, and so does an editor whose extension this window offered, once: when that
    /// is first on. Every other editor stays text: the person may have chosen it.
    pub(super) fn file_views_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if extensions::glint_extensions_pending(cx) {
            return;
        }
        let undecided = std::mem::take(&mut self.tooling.file_views.undecided);
        if undecided.is_empty() && self.tooling.file_views.offered.is_empty() {
            return;
        }
        let root = self.root(cx);
        for picture in self.items_of::<MediaItem>(cx) {
            if undecided.contains(&picture.entity_id())
                && let Some(path) = picture.read(cx).project_path(cx)
                && let Some(view) = file_views::opens_in(&path, root.as_deref(), cx)
            {
                self.tab_becomes(picture.entity_id(), &path, view, window, cx);
            }
        }
        for editor in self.items_of::<EditorItem>(cx) {
            let Some(path) = editor.read(cx).project_path(cx) else {
                continue;
            };
            let waited = undecided.contains(&editor.entity_id());
            match file_views::opens_in(&path, root.as_deref(), cx) {
                Some(view)
                    if waited || self.tooling.file_views.offered.contains(&view.extension) =>
                {
                    self.tab_becomes(editor.entity_id(), &path, view, window, cx);
                }
                None if waited => self.offer_view(&path, cx),
                _ => {}
            }
        }
        let listed = extensions::glint_extensions(cx);
        for extension in extensions::switched_on(&listed, cx) {
            let offered = &mut self.tooling.file_views.offered;
            offered.remove(&extension.manifest.id);
        }
    }

    /// Offers the extension that shows files like `path`, which opened as text, by the rules of
    /// every offer. Nothing is offered where its code would not run, in a folder that is not
    /// trusted, or for files the person wants as text.
    fn offer_view(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(id) = shop::offered_for_file(path) else {
            return;
        };
        if !config::settings(cx).glint.smart_mode
            || file_views::opens_as_text(path, cx)
            || !self.folder.host.read(cx).folder_trusted()
            || !self.may_offer(id, cx)
        {
            return;
        }
        self.tooling.file_views.offered.insert(id.to_string());
        self.offer_extension(id, cx);
    }

    /// The folder was trusted: the files open as text are offered their extension now.
    pub(super) fn offer_views_of_open_files(&mut self, cx: &mut Context<Self>) {
        for editor in self.items_of::<EditorItem>(cx) {
            if let Some(path) = editor.read(cx).project_path(cx) {
                self.offer_view(&path, cx);
            }
        }
    }

    /// Leaves in ⇧⌘P only those of the two commands that do something for the tab in front, the
    /// second with the name of what it opens: "Open as Drawing".
    pub(super) fn keep_view_commands(&self, commands: &mut Vec<CommandEntry>, cx: &App) {
        let front = self.item_in_front(cx);
        let text_offered = front.as_ref().is_some_and(|item| shows_no_text(&**item));
        // As the tab's own button says: only an SVG among the pictures and sounds is text.
        let binary = front
            .and_then(|item| item.to_any_entity().downcast::<MediaItem>().ok())
            .is_some_and(|item| item.read(cx).kind() != media::MediaKind::Svg);
        let locale = glint_ui::locale(cx);
        let rename = |entry: &mut CommandEntry, what: &dyn Fn(glint_l10n::Locale) -> String| {
            let named = |locale| {
                let category = glint_l10n::category_name(locale, "View");
                SharedString::from(format!("{category}: {}", what(locale)))
            };
            let english = named(glint_l10n::Locale::En);
            entry.label = named(locale);
            entry.alias = (entry.label != english).then_some(english);
        };
        let view = self
            .active_editor(cx)
            .and_then(|editor| editor.read(cx).file_view(cx));
        let active = self.active_file_view(cx);
        let hub = cx.global::<glint_base::command_hub::CommandHub>();
        commands.retain_mut(|entry| {
            let Some(id) = hub
                .extension_commands()
                .iter()
                .find(|command| command.id == entry.id.as_ref())
                .and_then(|command| command.view.as_deref())
            else {
                return true;
            };
            let Some(tab) = active.as_ref().map(|tab| tab.read(cx)) else {
                return false;
            };
            if tab.view().id != id || !tab.action_enabled(&entry.id, cx) {
                return false;
            }
            if entry.key.is_none() {
                entry.key = tab
                    .view()
                    .actions
                    .iter()
                    .flatten()
                    .find(|action| action.id == entry.id.as_ref())
                    .and_then(|action| action.key.as_deref())
                    .and_then(|key| glint_settings::KeySequence::parse(key).ok())
                    .map(|key| {
                        if !glint_theme::platform(cx).is_mac() && key.to_vscode() == "cmd+a" {
                            "ctrl-a".into()
                        } else {
                            key.to_gpui().into()
                        }
                    });
            }
            true
        });
        commands.retain_mut(|entry| match entry.id.as_ref() {
            TEXT_COMMAND => {
                if binary {
                    rename(entry, &|locale| {
                        glint_l10n::tr!(locale, "Open as Binary").to_string()
                    });
                }
                text_offered
            }
            TOGGLE_COMMAND => {
                let Some(view) = &view else { return false };
                rename(entry, &|locale| {
                    glint_l10n::tr!(locale, "Open as {view}", view = view.title(locale))
                });
                true
            }
            _ => true,
        });
    }

    /// Pending input must reach the document before the last tab goes.
    pub(super) fn finish_view_input(
        &self,
        item: EntityId,
        cx: &mut App,
    ) -> Option<gpui_kit::Task<anyhow::Result<()>>> {
        let tab = self
            .items_of::<ExtensionView>(cx)
            .into_iter()
            .find(|v| v.entity_id() == item)?;
        tab.read(cx)
            .has_pending_input()
            .then(|| tab.update(cx, |tab, cx| tab.finish_input(cx)))
    }

    /// Whether `item` shows `document`, as text or as a view of it (its diff is another tab).
    pub(super) fn is_file_tab_of(item: &dyn ItemHandle, document: EntityId, cx: &App) -> bool {
        item.to_any_entity().downcast::<super::DiffItem>().is_err()
            && document_of(item, cx).is_some_and(|shown| shown.entity_id() == document)
    }

    /// Whether `item` is a view of an extension.
    pub(super) fn is_file_view(&self, item: EntityId, cx: &App) -> bool {
        self.items_of::<ExtensionView>(cx)
            .iter()
            .any(|view| view.entity_id() == item)
    }
}

/// Whether `item` shows a file as something else than its text.
pub(super) fn shows_no_text(item: &dyn ItemHandle) -> bool {
    let item = item.to_any_entity();
    item.clone().downcast::<ExtensionView>().is_ok() || item.downcast::<MediaItem>().is_ok()
}
