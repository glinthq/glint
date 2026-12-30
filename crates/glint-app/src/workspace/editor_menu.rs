//! The editor's context menu: a right click in the text (a Control-click on
//! macOS) opens it at the pointer.
//!
//! What it offers, top to bottom: the selection (or the caret's line) for the
//! agent chat, in the chat in sight or a new one; the edits Glint has for the
//! file (Change All Occurrences; Go to Definition, Go to References and
//! Rename Symbol where a language server offers them; Format Document and
//! Format Document With… where the file has a formatter, and Format Selection
//! with a selection); Cut, Copy and Paste; the
//! Command Palette. Each row shows the key
//! the keymap gives its command, written the way the system writes keys.
//!
//! The menu is the kit's and has the keyboard while it is open: ↑ ↓ choose, Enter
//! runs, Esc closes and gives the editor its keys back.

use glint_kit::menu::PopupMenu;
use gpui_kit::{AnyElement, App, Context, EntityId, Pixels, Point, Window, px};

use super::Workspace;
use super::format::FormatChecks;
use super::quick_fix::QuickFixes;
use glint_base::open_menu::{Before, OpenMenu, room};
use glint_l10n::en;
use glint_ui::menu::{command_row, fit_menu};

/// What a row does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    /// Runs a command, as its key would.
    Command(&'static str),
    /// Puts the selection, or the caret's line, in the agent chat as a
    /// reference (`@src/main.rs#L10-24`): the chat in sight, or a new one.
    AddToChat {
        /// A new chat instead of the one in sight.
        new_chat: bool,
    },
}

impl Action {
    /// The command whose key the row shows.
    fn command(self) -> Option<&'static str> {
        match self {
            Action::Command(id) => Some(id),
            // ⌘L takes the selection to the chat in sight.
            Action::AddToChat { new_chat: false } => Some(CHAT),
            Action::AddToChat { new_chat: true } => None,
        }
    }
}

/// One row of the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    /// English, marked with `en!`; drawn in the interface's language.
    pub(crate) label: &'static str,
    pub(crate) action: Action,
}

/// ⌘L: the agent chat, with the editor's selection.
const CHAT: &str = "workbench.action.chat.open";

/// Format Selection: a row only while there is a selection.
const FORMAT_SELECTION: &str = "editor.action.formatSelection";

/// Edits that need what Glint does not have for every file (a language
/// server, a formatter): a row only while its command is there.
const EDITS: [(&str, &str); 8] = [
    (en!("Quick Fix…"), "editor.action.quickFix"),
    (en!("Change All Occurrences"), "editor.action.changeAll"),
    (en!("Go to Definition"), "editor.action.revealDefinition"),
    (en!("Go to References"), "editor.action.goToReferences"),
    (en!("Rename Symbol"), "editor.action.rename"),
    (en!("Format Document"), "editor.action.formatDocument"),
    (
        en!("Format Document With…"),
        "editor.action.formatDocument.multiple",
    ),
    (en!("Format Selection"), FORMAT_SELECTION),
];

/// [`entries`] for an editor of a Markdown file or not: a Markdown editor has
/// "Open Preview" and "Open Preview to the Side" after the chat rows.
pub(crate) fn entries_for(
    has_selection: bool,
    markdown: bool,
    available: impl Fn(&str) -> bool,
) -> Vec<Option<Entry>> {
    let mut rows = entries(has_selection, available);
    if markdown {
        let after_chat = rows.iter().position(Option::is_none).map_or(0, |ix| ix + 1);
        rows.splice(
            after_chat..after_chat,
            [
                Some(Entry {
                    label: en!("Open Preview"),
                    action: Action::Command("markdown.showPreview"),
                }),
                Some(Entry {
                    label: en!("Open Preview to the Side"),
                    action: Action::Command("markdown.showPreviewToSide"),
                }),
                None,
            ],
        );
    }
    rows
}

/// The rows, `None` for a separator. `has_selection`: the editor has selected
/// text, which the chat rows take; without it they take the caret's line.
/// `available` says which commands Glint has.
pub(crate) fn entries(has_selection: bool, available: impl Fn(&str) -> bool) -> Vec<Option<Entry>> {
    let (to_chat, to_new_chat) = if has_selection {
        (
            en!("Add Selection to Chat"),
            en!("Add Selection to New Chat"),
        )
    } else {
        (en!("Add Line to Chat"), en!("Add Line to New Chat"))
    };
    let mut rows = vec![
        Some(Entry {
            label: to_chat,
            action: Action::AddToChat { new_chat: false },
        }),
        Some(Entry {
            label: to_new_chat,
            action: Action::AddToChat { new_chat: true },
        }),
        None,
    ];
    let edits: Vec<_> = EDITS
        .into_iter()
        .filter(|(_, id)| available(id) && (has_selection || *id != FORMAT_SELECTION))
        .map(|(label, id)| {
            Some(Entry {
                label,
                action: Action::Command(id),
            })
        })
        .collect();
    if !edits.is_empty() {
        rows.extend(edits);
        rows.push(None);
    }
    for (label, id) in [
        (en!("Cut"), "editor.action.clipboardCutAction"),
        (en!("Copy"), "editor.action.clipboardCopyAction"),
        (en!("Paste"), "editor.action.clipboardPasteAction"),
    ] {
        rows.push(Some(Entry {
            label,
            action: Action::Command(id),
        }));
    }
    rows.push(None);
    rows.push(Some(Entry {
        label: en!("Command Palette…"),
        action: Action::Command("workbench.action.showCommands"),
    }));
    rows
}

/// The open menu.
pub(crate) struct EditorMenu {
    /// Where it opened, in window coordinates.
    position: Point<Pixels>,
    /// The editor tab it is for.
    item: EntityId,
    rows: Vec<Option<Entry>>,
    menu: OpenMenu,
}

/// The editor's context menu, in any window with editors: the rows, the keys and the
/// drawing are the same; each window says what its rows run.
pub(crate) trait EditorMenus: QuickFixes + FormatChecks {
    /// The open menu.
    fn menu(&mut self) -> &mut Option<EditorMenu>;
    /// The editor tab `item` of this window.
    fn menu_item_of(
        &self,
        item: EntityId,
        cx: &App,
    ) -> Option<gpui_kit::Entity<glint_tabs::items::editor::EditorItem>>;
    /// Whether a Markdown file's menu offers its previews here.
    fn menu_previews_markdown(&self) -> bool;
    /// Whether the command `id` can be run from the menu here.
    fn menu_available(&self, id: &str, cx: &App) -> bool;
    /// Closes what else floats over the window.
    fn close_overlays(&mut self, window: &mut Window, cx: &mut Context<Self>);
    /// Runs the command a row names, from the editor the menu was opened on.
    fn run_menu_command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>);
    /// Add Selection (or Line) to Chat, or to a new one.
    fn add_menu_reference(
        &mut self,
        item: EntityId,
        new_chat: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    );

    /// Opens the context menu of the editor tab `item` at `position` (window
    /// coordinates), as a right click in its text does.
    fn show_editor_menu(
        &mut self,
        item: EntityId,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.menu_item_of(item, cx) else {
            return;
        };
        let has_selection = editor
            .read(cx)
            .editor()
            .read(cx)
            .selections()
            .iter()
            .any(|selection| !selection.is_empty());
        // What a language server can answer: definitions, references,
        // renames.
        let (offers, formats, quick_fix) = {
            let editor = editor.read(cx).editor().clone();
            (
                self.lsp_offers(&editor, cx),
                self.format_offers(&editor, cx),
                self.quick_fix_offered(&editor, cx),
            )
        };
        let markdown = self.menu_previews_markdown()
            && glint_tabs::items::markdown_preview::is_markdown_document(
                &editor.read(cx).document(cx),
                cx,
            );
        let rows = entries_for(has_selection, markdown, |id| {
            self.menu_available(id, cx)
                && match id {
                    "editor.action.revealDefinition" => offers.definition,
                    "editor.action.goToReferences" => offers.references,
                    "editor.action.rename" => offers.rename,
                    // The server's code actions, or ESLint's quick fixes.
                    "editor.action.quickFix" => quick_fix,
                    // Hidden for a file with no formatter, as a command with
                    // no handler is.
                    "editor.action.formatDocument" | "editor.action.formatDocument.multiple" => {
                        formats.document
                    }
                    FORMAT_SELECTION => formats.selection,
                    _ => true,
                }
        });
        // Another right click: the keyboard goes back before the new menu notes where it was.
        self.close_editor_menu(window, cx);
        self.close_overlays(window, cx);
        let view = cx.entity().downgrade();
        let menu = OpenMenu::new(
            window,
            cx,
            |menu, before: &Before, window, cx: &mut Context<PopupMenu>| {
                let menu = fit_menu(menu.min_w(px(260.)), room(window));
                rows.iter().enumerate().fold(menu, |menu, (ix, row)| {
                    let Some(entry) = row else {
                        return menu.separator();
                    };
                    let label = glint_l10n::translate(glint_ui::locale(cx), entry.label);
                    menu.item(
                        command_row(("editor-menu-row", ix), label, entry.action.command(), cx)
                            .on_click(before.then(&view, move |this: &mut Self, window, cx| {
                                this.run_editor_menu_row(ix, window, cx)
                            })),
                    )
                })
            },
            |this, _| {
                this.menu().take();
            },
        );
        menu.take_keyboard(window, cx);
        *self.menu() = Some(EditorMenu {
            position,
            item,
            rows,
            menu,
        });
        cx.notify();
    }

    /// Closes the context menu and gives the editor its keys back, if the menu has them.
    fn close_editor_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self.menu().take() {
            open.menu.close(window, cx);
            cx.notify();
        }
    }

    /// Runs row `ix` of the menu, from the editor it was opened on.
    fn run_editor_menu_row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.menu().as_ref() else {
            return;
        };
        let item = menu.item;
        let Some(Some(entry)) = menu.rows.get(ix).cloned() else {
            return;
        };
        self.close_editor_menu(window, cx);
        match entry.action {
            Action::Command(id) => self.run_menu_command(id, window, cx),
            Action::AddToChat { new_chat } => self.add_menu_reference(item, new_chat, window, cx),
        }
    }
}

impl EditorMenus for Workspace {
    fn menu(&mut self) -> &mut Option<EditorMenu> {
        &mut self.popups.editor_menu
    }

    fn menu_item_of(
        &self,
        item: EntityId,
        cx: &App,
    ) -> Option<gpui_kit::Entity<glint_tabs::items::editor::EditorItem>> {
        self.editor_item(item, cx)
    }

    fn menu_previews_markdown(&self) -> bool {
        true
    }

    fn menu_available(&self, id: &str, cx: &App) -> bool {
        cx.global::<glint_base::command_hub::CommandHub>()
            .is_available(id)
    }

    fn close_overlays(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_overlay(window, cx);
    }

    fn run_menu_command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.run_command(id, window, cx);
    }

    fn add_menu_reference(
        &mut self,
        item: EntityId,
        new_chat: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reference = self.editor_reference(item, true, cx);
        self.add_reference_to_chat(reference, new_chat, window, cx);
    }
}

impl Workspace {
    /// The open context menu, over everything at the pointer.
    pub(super) fn render_editor_menu(&self) -> Option<AnyElement> {
        let open = self.popups.editor_menu.as_ref()?;
        Some(open.menu.at(open.position))
    }

    /// Opens the context menu of the editor tab `item` at `position`, as a right click in
    /// its text does.
    pub fn open_editor_menu(
        &mut self,
        item: EntityId,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        EditorMenus::show_editor_menu(self, item, position, window, cx)
    }

    /// Whether the editor's context menu is open (tests).
    pub fn editor_menu_rows(&self) -> Option<Vec<Option<&'static str>>> {
        let menu = self.popups.editor_menu.as_ref()?;
        Some(
            menu.rows
                .iter()
                .map(|row| row.as_ref().map(|entry| entry.label))
                .collect(),
        )
    }

    fn editor_item(
        &self,
        item: EntityId,
        cx: &App,
    ) -> Option<gpui_kit::Entity<glint_tabs::items::editor::EditorItem>> {
        self.items_of::<glint_tabs::items::editor::EditorItem>(cx)
            .into_iter()
            .find(|editor| editor.entity_id() == item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows of the editor's menu: what goes to the chat, a Markdown file's previews, the edits
    /// Glint has for the file, the clipboard and the palette. All of them have their Russian.
    #[test]
    fn the_editor_menu_lists_what_acts_here() {
        use glint_l10n::{Locale, translate};

        type Has = fn(&str) -> bool;
        let nothing: Has = |_| false;
        let occurrences: Has = |id| id == "editor.action.changeAll";
        let formatter: Has = |id| id.starts_with("editor.action.format");
        let everything: Has = |_| true;
        const LINE: &str = "Add Line to Chat, Add Line to New Chat";
        const SELECTION: &str = "Add Selection to Chat, Add Selection to New Chat";
        const PREVIEWS: &str = "Open Preview, Open Preview to the Side";
        const EDITS: &str = "Quick Fix…, Change All Occurrences, Go to Definition, Go to References, \
                             Rename Symbol, Format Document, Format Document With…, Format Selection";
        // A selection, a Markdown file, what Glint has, and the groups between the chat's and the
        // clipboard's.
        for (selection, markdown, has, groups) in [
            (false, false, nothing, &[][..]),
            (true, false, occurrences, &["Change All Occurrences"]),
            (
                false,
                false,
                formatter,
                &["Format Document, Format Document With…"],
            ),
            (true, true, everything, &[PREVIEWS, EDITS]),
            (false, true, nothing, &[PREVIEWS]),
        ] {
            let rows = entries_for(selection, markdown, has);
            let shown = rows.split(Option::is_none).map(|group| {
                let labels = group.iter().flatten().map(|entry| entry.label);
                labels.collect::<Vec<_>>().join(", ")
            });
            let chat = if selection { SELECTION } else { LINE };
            let last = ["Cut, Copy, Paste", "Command Palette…"];
            let expected = [&[chat], groups, &last].concat();
            assert_eq!(shown.collect::<Vec<_>>(), expected);
            for entry in rows.iter().flatten() {
                assert_ne!(translate(Locale::Ru, entry.label), entry.label);
            }
            // ⌘L stands beside the chat in sight, not beside a new one.
            let keys = [0, 1].map(|ix| rows[ix].as_ref().and_then(|row| row.action.command()));
            assert_eq!(keys, [Some(CHAT), None], "{chat}, {groups:?}");
        }
    }
}
