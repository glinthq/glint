//! The palette and the pickers that open over the window.

use glint_pickers::popup::PopupMode;
use gpui_kit::{App, px};

use crate::demo::Demo;
use crate::scene::{Scene, files, scene, step};

/// The scenes of this file drawn in the light theme too.
pub(crate) const LIGHT: &[&str] = &["popup-search", "popup-goto"];

/// The scenes of this file.
pub(crate) fn scenes(demo: &Demo) -> Vec<Scene> {
    let open_files = &demo.open_files;
    let mut scenes = vec![
        scene(
            "popup-all",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.toggle_popup(PopupMode::All, "", window, cx)),
            ],
        ),
        scene(
            "popup-all-query",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.toggle_popup(PopupMode::All, "editor", window, cx)),
            ],
        ),
        // Nothing found: the window is as high as with many rows.
        scene(
            "popup-all-none",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.toggle_popup(PopupMode::All, "qqzzqq", window, cx)),
            ],
        ),
        // In a VS Code theme whose popups are lighter than its editor.
        scene(
            "popup-all-imported",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    let colors = [
                        ("editor.background", "#181818"),
                        ("editor.foreground", "#e4e4e4"),
                        ("sideBar.background", "#1f1f1f"),
                        ("editorWidget.background", "#303030"),
                        ("quickInput.background", "#303030"),
                        ("input.background", "#404040"),
                        ("list.activeSelectionBackground", "#505050"),
                    ];
                    let imported = glint_theme::vscode::VsCodeTheme::from_text(
                        "Lighter popups",
                        Some(false),
                        colors,
                        [],
                        [],
                    );
                    let mut theme = glint_theme::vscode::theme(&imported);
                    theme.motion.animations = false;
                    glint_theme::set_theme(theme, cx);
                    ws.toggle_popup(PopupMode::All, "", window, cx)
                }),
            ],
        ),
        scene(
            "popup-goto",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.toggle_popup(PopupMode::GoTo, "", window, cx)),
            ],
        ),
        scene(
            "popup-goto-query",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.toggle_popup(PopupMode::GoTo, "edrs", window, cx)),
            ],
        ),
        scene(
            "popup-symbols",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.toggle_popup(PopupMode::GoTo, "@", window, cx)),
            ],
        ),
        scene(
            "popup-line",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.toggle_popup(PopupMode::GoTo, ":42:9", window, cx)),
            ],
        ),
        scene(
            "popup-actions",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.toggle_popup(PopupMode::Actions, "", window, cx)),
            ],
        ),
        scene(
            "popup-actions-query",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.toggle_popup(PopupMode::Actions, "term", window, cx)),
            ],
        ),
        scene(
            "popup-tools",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.toggle_popup(PopupMode::Tools, "", window, cx)),
            ],
        ),
        scene(
            "popup-search",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    ws.toggle_popup(PopupMode::Search, "visible_rows", window, cx)
                }),
            ],
        ),
        scene(
            "branches",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    ws.open_branch_picker(
                        glint_pickers::branches::BranchStart::Checkout,
                        window,
                        cx,
                    )
                }),
            ],
        ),
        scene(
            "language-picker",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.open_language_picker(window, cx)),
            ],
        ),
        // The info bar's other menus: a click on "4 spaces", "LF", "UTF-8".
        scene(
            "status-indent",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    ws.open_status_picker(
                        glint_pickers::status_picker::StatusMenu::Indentation,
                        window,
                        cx,
                    )
                }),
            ],
        ),
        scene(
            "status-eol",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    ws.open_status_picker(
                        glint_pickers::status_picker::StatusMenu::LineEnding,
                        window,
                        cx,
                    )
                }),
            ],
        ),
        scene(
            "status-encoding",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    ws.open_status_picker(
                        glint_pickers::status_picker::StatusMenu::Encoding,
                        window,
                        cx,
                    )
                }),
            ],
        ),
        // Reopen with Encoding: the list of encodings.
        scene(
            "status-encodings",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    ws.open_status_picker(
                        glint_pickers::status_picker::StatusMenu::Encoding,
                        window,
                        cx,
                    )
                }),
                step(|ws, window, cx| {
                    use glint_ui::picker::PickerDelegate as _;
                    if let Some(picker) = ws.status_picker().cloned() {
                        picker.update(cx, |picker, cx| picker.delegate.confirm(false, window, cx));
                    }
                }),
            ],
        ),
        // Snippets: the Rust ones of an extension and the user's, in Insert
        // Snippet with the body previewed.
        scene(
            "snippet-picker",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    demo_snippets(cx);
                    ws.open_snippet_picker(window, cx);
                }),
                step(|_, _, _| {}),
            ],
        ),
        // A snippet just inserted: its first placeholder selected, Tab next.
        scene(
            "snippet-inserted",
            vec![
                files(open_files),
                step(|ws, window, cx| {
                    demo_snippets(cx);
                    if let Some(item) = ws.active_editor(cx) {
                        let editor = item.read(cx).editor().clone();
                        editor.update(cx, |editor, cx| {
                            use glint_text::RopeExt as _;
                            let rope = editor.document().read(cx).text().clone();
                            let end = rope.line_end(9);
                            editor.set_selections(glint_text::SelectionSet::cursor(end), cx);
                        });
                    }
                    ws.insert_snippet(
                        "\n\nfn ${1:name}(${2:args}) -> ${3:Result<()>} {\n\t$0\n}",
                        window,
                        cx,
                    );
                }),
                step(|_, _, _| {}),
            ],
        ),
        // A tab that finds nothing points at the tabs that would.
        scene(
            "popup-elsewhere",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.toggle_popup(PopupMode::Tools, "split", window, cx)),
                step(|_, _, _| {}),
            ],
        ),
        // ⇧⌘P filtered to editor commands (key hints from the VS Code keymap).
        scene(
            "popup-actions-editor",
            vec![
                files(open_files),
                step(|ws, window, cx| ws.toggle_popup(PopupMode::Actions, "line", window, cx)),
            ],
        ),
    ];

    // The selected row of a popup under the pointer: one step brighter than
    // the selected row alone (`popup-actions` is the same list, the pointer
    // away).
    scenes.push(scene(
        "popup-actions-hover-selected",
        vec![
            files(open_files),
            step(|ws, window, cx| ws.toggle_popup(PopupMode::Actions, "", window, cx)),
            step(|_, window, cx| {
                use gpui_kit::{Modifiers, MouseMoveEvent, PlatformInput, point};
                // Over the first row: the one the popup opens selected.
                window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: point(px(600.), px(182.)),
                        pressed_button: None,
                        modifiers: Modifiers::default(),
                    }),
                    cx,
                );
            }),
            step(|_, _, _| {}),
        ],
    ));
    scenes
}

/// Rust snippets for the snippet scenes (an extension's and the user's).
fn demo_snippets(cx: &mut App) {
    let mut snippets = glint_editor::Snippets::default();
    let rust = ["rust".to_string()];
    for (name, prefix, body, description, source) in [
        (
            "Test function",
            "test",
            "#[test]\nfn ${1:name}() {\n\t$0\n}",
            "a #[test] function",
            "Rust Snippets",
        ),
        (
            "Function",
            "fn",
            "fn ${1:name}(${2:args}) {\n\t$0\n}",
            "a function",
            "Rust Snippets",
        ),
        (
            "For loop",
            "for",
            "for ${1:item} in ${2:items} {\n\t$0\n}",
            "a for loop",
            "Rust Snippets",
        ),
        (
            "Implementation",
            "impl",
            "impl ${1:Type} {\n\t$0\n}",
            "an impl block",
            "Rust Snippets",
        ),
        (
            "Debug print",
            "dbg",
            "dbg!(${1:$TM_SELECTED_TEXT});",
            "dbg! the selection",
            "User",
        ),
    ] {
        snippets.add(
            Some(&rust),
            glint_editor::Snippet {
                name: name.into(),
                prefixes: vec![prefix.into()],
                body: body.into(),
                description: description.into(),
                source: source.into(),
                extension: None,
            },
        );
    }
    glint_editor::set_snippets(snippets, cx);
}
