//! Unsaved changes when a window closes, the app quits or the folder is replaced.
//!
//! Every path that drops editor tabs in bulk (⇧⌘W, the red traffic light, ⌘Q, opening
//! another folder in the window) goes through [`Workspace::prepare_to_close`]: one
//! question for all dirty documents (splits of one file count once), "Save" saves them
//! first (Save As for untitled files) and keeps the window when a save fails or is
//! cancelled.

use std::collections::HashSet;

use gpui_kit::{App, Context, EntityId, PromptLevel, Task, Window};

use super::Workspace;
use glint_base::item::ItemHandle;
use glint_base::notifications::Notification;
use glint_tabs::items::editor::EditorItem;
use glint_tabs::working_agents::Leaving;

impl Workspace {
    /// Unsaved tabs of this window, one per document (splits of a file share one).
    pub fn dirty_items(&self, cx: &App) -> Vec<Box<dyn ItemHandle>> {
        let mut seen: HashSet<EntityId> = HashSet::new();
        let mut out = Vec::new();
        for (_, pane) in self.all_panes() {
            for tab in pane.read(cx).tabs() {
                if !tab.item.is_dirty(cx) {
                    continue;
                }
                // A file shown by an editor and its diff is one unsaved file.
                let key = glint_tabs::items::editor::document_of(tab.item.as_ref(), cx)
                    .map(|document| document.entity_id())
                    .unwrap_or_else(|| tab.item.item_id());
                if seen.insert(key) {
                    out.push(tab.item.boxed_clone());
                }
            }
        }
        out
    }

    /// The unsaved tabs whose documents no other window shows (the Agents window): what closing
    /// this window, or replacing its tabs, would lose.
    fn dirty_items_here_only(&self, cx: &App) -> Vec<Box<dyn ItemHandle>> {
        let here: std::collections::HashSet<_> = self
            .items_of::<EditorItem>(cx)
            .iter()
            .map(|item| item.entity_id())
            .chain(
                self.items_of::<glint_tabs::items::extension_view::ExtensionView>(cx)
                    .iter()
                    .map(|item| item.entity_id()),
            )
            .chain(
                self.items_of::<glint_tabs::items::tools::DiffItem>(cx)
                    .iter()
                    .map(|item| item.entity_id()),
            )
            .collect();
        self.dirty_items(cx)
            .into_iter()
            .filter(|item| {
                let Some(document) = glint_tabs::items::editor::document_of(item.as_ref(), cx)
                else {
                    return true;
                };
                crate::workspace::pane::tabs_showing(&document, cx)
                    .iter()
                    .all(|id| here.contains(id))
            })
            .collect()
    }

    /// Collect the futures before waiting. Every field finishes in its
    /// own session even when two views share a document.
    pub(crate) fn finish_view_inputs(&self, cx: &mut App) -> Vec<Task<anyhow::Result<()>>> {
        self.items_of::<glint_tabs::items::extension_view::ExtensionView>(cx)
            .into_iter()
            .filter_map(|tab| {
                if !tab.read(cx).has_pending_input() {
                    return None;
                }
                Some(tab.update(cx, |tab, cx| tab.finish_input(cx)))
            })
            .collect()
    }

    pub(super) fn save_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pending = self.finish_view_inputs(cx);
        if pending.is_empty() {
            self.save_dirty(window, cx);
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            for input in pending {
                if input.await.is_err() {
                    return;
                }
            }
            this.update_in(cx, Self::save_dirty).ok();
        })
        .detach();
    }

    fn save_dirty(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // One save per document, however many splits show it.
        for item in self.dirty_items(cx) {
            item.save(window, cx).detach();
        }
    }

    /// Asks about unsaved changes before the window closes or its tabs are replaced:
    /// Save (all) / Don't Save / Cancel. Resolves to whether the caller may go on;
    /// `false` after Cancel, a failed save or a cancelled Save As dialog.
    pub fn prepare_to_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Task<bool> {
        let pending = self.finish_view_inputs(cx);
        if !pending.is_empty() {
            return cx.spawn_in(window, async move |this, cx| {
                for input in pending {
                    if input.await.is_err() {
                        return false;
                    }
                }
                match this.update_in(cx, |this, window, cx| this.prepare_to_close(window, cx)) {
                    Ok(answer) => answer.await,
                    Err(_) => false,
                }
            });
        }
        let dirty = self.dirty_items_here_only(cx);
        if dirty.is_empty() {
            return Task::ready(true);
        }
        if self.closing.asking {
            // A question is already on screen; this request waits for the user there.
            return Task::ready(false);
        }
        let names: Vec<String> = dirty.iter().map(|i| i.title(cx).to_string()).collect();
        let (message, detail, save) = match names.as_slice() {
            [name] => (
                format!("Do you want to save the changes you made to {name}?"),
                "Your changes will be lost if you don't save them.".to_string(),
                "Save",
            ),
            _ => (
                format!(
                    "Do you want to save the changes to the following {} files?",
                    names.len()
                ),
                format!(
                    "{}\n\nYour changes will be lost if you don't save them.",
                    names.join("\n")
                ),
                "Save All",
            ),
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            &message,
            Some(&detail),
            &[save, "Don't Save", "Cancel"],
            cx,
        );
        self.closing.asking = true;
        cx.spawn_in(window, async move |this, cx| {
            let choice = answer.await;
            this.update(cx, |this, _| this.closing.asking = false).ok();
            match choice {
                Ok(0) => {}
                Ok(1) => {
                    cx.update(|_, cx| discard_edits(&dirty, cx)).ok();
                    return true;
                }
                _ => return false,
            }
            // One at a time: an untitled file asks for its path, a conflict asks
            // whether to overwrite.
            for item in dirty {
                let Ok(save) = cx.update(|window, cx| item.save(window, cx)) else {
                    return false;
                };
                if let Err(error) = save.await {
                    let cancelled = error.to_string() == "cancelled";
                    this.update(cx, |this, cx| {
                        if !cancelled {
                            let title = item.title(cx);
                            this.notify(
                                Notification::error(format!("Cannot save {title}"))
                                    .message(error.to_string()),
                                cx,
                            );
                        }
                    })
                    .ok();
                    return false;
                }
            }
            true
        })
    }

    /// ⇧⌘W, the red traffic light: closes the window once its unsaved changes are
    /// saved or discarded. Glint quits with its last window, so closing that one asks about
    /// the agents at work first, as ⌘Q does.
    pub fn close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing.task.is_some() {
            return;
        }
        let agents = quits_with_a_window(cx)
            .then(|| glint_tabs::working_agents::question(Leaving::Quit, cx))
            .flatten();
        // Agents first, as on ⌘Q. With none to ask about, the unsaved question comes at once.
        let asked = agents.is_some();
        let first = match agents {
            Some(question) => question.show(window, cx),
            None => self.prepare_to_close(window, cx),
        };
        self.closing.task = Some(cx.spawn_in(window, async move |this, cx| {
            let mut proceed = first.await;
            if proceed {
                let then = this.update_in(cx, |this, window, cx| {
                    if asked {
                        this.prepare_to_close(window, cx)
                    } else if quits_with_a_window(cx) {
                        // The other windows may have closed, or a turn begun, while the
                        // unsaved question was up.
                        glint_tabs::working_agents::ask_in(Leaving::Quit, window, cx)
                    } else {
                        Task::ready(true)
                    }
                });
                proceed = match then {
                    Ok(then) => then.await,
                    Err(_) => false,
                };
            }
            this.update_in(cx, |this, window, cx| {
                this.closing.task = None;
                if proceed {
                    this.on_close(cx);
                    window.remove_window();
                }
            })
            .ok();
        }));
    }

    /// The platform asks whether the window may close (red traffic light): yes right
    /// away without unsaved changes, and in the last window without agents at work;
    /// otherwise ask first and close from there.
    pub fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let stops_agents = quits_with_a_window(cx)
            && glint_tabs::working_agents::question(Leaving::Quit, cx).is_some();
        let writing = self
            .items_of::<glint_tabs::items::extension_view::ExtensionView>(cx)
            .iter()
            .any(|view| view.read(cx).has_pending_input());
        if !stops_agents && !writing && self.dirty_items_here_only(cx).is_empty() {
            self.on_close(cx);
            return true;
        }
        self.close_window(window, cx);
        false
    }
}

/// Whether closing one more window leaves none, and with that quits Glint.
fn quits_with_a_window(cx: &App) -> bool {
    cx.windows().len() <= 1
}

/// Don't Save: the documents of `items` go back to what is on disk. A Markdown preview, here or in
/// another window, may still hold one, and it must not keep, or later save, text that was thrown
/// away.
pub(crate) fn discard_edits(items: &[Box<dyn ItemHandle>], cx: &mut App) {
    for item in items {
        if let Some(document) = glint_tabs::items::editor::document_of(item.as_ref(), cx)
            && document.read(cx).is_dirty()
            && document.read(cx).path().is_some()
        {
            document.update(cx, |document, cx| document.reload(cx));
        }
    }
}
