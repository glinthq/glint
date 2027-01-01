//! The Markdown preview in a window: where ⇧⌘V and ⌘K V put it, that each file has its own, the one
//! that follows the Markdown editor in front, Show Source, links, and scrolling together with the editor.
//! What is drawn of a text is tested in `src/items/markdown_preview.rs`.

extern crate gpui_kit as gpui;

use glint_app::workspace::pane::DropTarget;
use glint_app::workspace::{IslandRef, Workspace};
use glint_base::item::{OpenMode, TabItem as _};
use glint_base::persistence::WorkspaceLayout;
use glint_base::tools::Dock;
use glint_editor::Editor;
use glint_tabs::items::markdown_preview::MarkdownPreview;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    Bounds, Entity, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point,
    ScrollDelta, ScrollEvent, TestAppContext, TouchPhase, VisualTestContext, point, px,
};

use crate::common::*;

/// A heading and sixty paragraphs. Paragraph `n` is block `n + 1` and stands in row `2 * n + 2`,
/// both counted from 0.
fn long(title: &str) -> String {
    let mut text = format!("# {title}\n\n");
    for n in 0..60 {
        text.push_str(&format!("Paragraph {n}.\n\n"));
    }
    text
}

fn project() -> Project {
    Project::new(&[
        ("README.md", &long("Demo")),
        (
            "docs/NOTES.md",
            &format!("{}## Second\n\nMore.\n", long("Notes")),
        ),
        ("CHANGELOG.md", "# Release notes\n\n- One.\n"),
        ("src/main.rs", "fn main() {\n    let x = 1;\n}\n"),
    ])
}

/// Opens a file of the project and gives its text view.
fn opened(
    path: &str,
    project: &Project,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Entity<Editor> {
    open(&project.path(path), OpenMode::Permanent, workspace, cx);
    active_text(workspace, cx)
}

/// README.md and its preview beside it.
fn side_by_side(
    project: &Project,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> (Entity<Editor>, Entity<MarkdownPreview>) {
    let editor = opened("README.md", project, workspace, cx);
    keys("cmd-k v", cx);
    laid_out(cx);
    (editor, only_preview(workspace, cx))
}

/// Lets the preview parse its text, lay it out and find its place.
fn laid_out(cx: &mut VisualTestContext) {
    for _ in 0..2 {
        settle(cx);
        frame(cx);
    }
    cx.run_until_parked();
}

/// The window's preview, when it has one.
fn only_preview(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Entity<MarkdownPreview> {
    let mut previews = cx.update(|_, cx| workspace.read(cx).markdown_previews(cx));
    assert_eq!(previews.len(), 1);
    previews.remove(0)
}

/// The preview with the keyboard.
fn preview_in_front(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Entity<MarkdownPreview> {
    let preview = cx.update(|_, cx| workspace.read(cx).active_markdown_preview(cx));
    preview.expect("a preview in front")
}

/// Lets the preview follow the Markdown editor in front.
fn unlocked(
    preview: &Entity<MarkdownPreview>,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) {
    let text = middle(preview, cx);
    cx.simulate_click(text, Modifiers::none());
    run("markdown.preview.toggleLock", workspace, cx);
    assert!(preview.read_with(cx, |preview, _| preview.follows()));
}

/// The tabs of each island, from left to right. The one with the keyboard has an arrow, another
/// one in front a star.
fn islands(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    laid_out(cx);
    cx.update(|window, cx| {
        let ws = workspace.read(cx);
        let panes = ws.center().panes().into_iter().filter_map(|id| ws.pane(id));
        let islands = panes.map(|pane| {
            let pane = pane.read(cx);
            let tabs = pane.tabs().iter().enumerate().map(|(ix, tab)| {
                let mark = if tab.item.focus_handle(cx).contains_focused(window, cx) {
                    ">"
                } else if ix == pane.active_index() {
                    "*"
                } else {
                    ""
                };
                format!("{mark}{}", tab.item.title(cx))
            });
            tabs.collect::<Vec<_>>().join(" | ")
        });
        islands.collect()
    })
}

/// Where a block of the preview is on the screen.
fn block(
    ix: usize,
    preview: &Entity<MarkdownPreview>,
    cx: &mut VisualTestContext,
) -> Bounds<Pixels> {
    frame(cx);
    let bounds = preview.read_with(cx, |preview, cx| {
        let list = preview.text_state().read(cx).list_state();
        list.bounds_for_item(ix)
    });
    bounds.expect("a block that is drawn")
}

/// Clicks the first word of a block of the preview, `times` in a row.
fn click_block(
    ix: usize,
    times: usize,
    preview: &Entity<MarkdownPreview>,
    cx: &mut VisualTestContext,
) {
    let position = block(ix, preview, cx).origin + point(px(20.), px(10.));
    let (button, modifiers) = (MouseButton::Left, Modifiers::none());
    for click_count in 1..=times {
        cx.simulate_event(MouseDownEvent {
            button,
            position,
            modifiers,
            click_count,
            first_mouse: false,
        });
        cx.simulate_event(MouseUpEvent {
            button,
            position,
            modifiers,
            click_count,
        });
    }
    laid_out(cx);
}

/// The middle of what is seen of the preview.
fn middle(preview: &Entity<MarkdownPreview>, cx: &mut VisualTestContext) -> Point<Pixels> {
    preview.read_with(cx, |preview, cx| {
        let list = preview.text_state().read(cx).list_state();
        list.viewport_bounds().center()
    })
}

/// Turns the wheel over the preview.
fn wheel(down: f32, preview: &Entity<MarkdownPreview>, cx: &mut VisualTestContext) {
    let position = middle(preview, cx);
    cx.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(0.), px(-down))),
        modifiers: Modifiers::none(),
        touch_phase: TouchPhase::Moved,
        source: Default::default(),
    });
    laid_out(cx);
}

fn scroll(editor: &Entity<Editor>, row: f32, cx: &mut VisualTestContext) {
    editor.update(cx, |editor, cx| editor.scroll_to_row(row, cx));
    laid_out(cx);
}

/// The rows of the file at the top of the editor and of the preview.
fn tops(
    editor: &Entity<Editor>,
    preview: &Entity<MarkdownPreview>,
    cx: &mut VisualTestContext,
) -> (f32, f32) {
    let shown = preview.read_with(cx, |preview, cx| preview.top_row(cx));
    let row = editor.read_with(cx, |editor, _| editor.top_row());
    (row, shown.expect("a text that is laid out"))
}

/// What the preview was handed to show.
fn shown(preview: &Entity<MarkdownPreview>, cx: &mut VisualTestContext) -> String {
    laid_out(cx);
    preview.read_with(cx, |preview, _| preview.prepared().text.clone())
}

/// 4 and 17.
#[gpui_kit::test]
fn a_preview_opens_beside_the_editor_or_in_its_island(cx: &mut TestAppContext) {
    let (source, side) = (
        "pane-action-markdown.showSource",
        "pane-action-markdown.showPreviewToSide",
    );
    let project = project();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    opened("src/main.rs", &project, &workspace, cx);
    keys("cmd-k v", cx);
    keys("shift-cmd-v", cx);
    run("markdown.showLockedPreviewToSide", &workspace, cx);
    assert_eq!(islands(&workspace, cx), [">main.rs"]);
    let icon = cx.update(|window, _| window.try_find(side).is_some());
    assert!(!icon, "only Markdown has a preview");

    opened("README.md", &project, &workspace, cx);
    for _ in 0..2 {
        keys("cmd-k v", cx);
        let beside = ["main.rs | >README.md", "*Preview README.md"];
        assert_eq!(islands(&workspace, cx), beside);
    }
    let preview = only_preview(&workspace, cx);
    typed("Unsaved. ", cx);
    assert!(shown(&preview, cx).starts_with("Unsaved. # Demo"));

    // From the other island first, then from its own.
    for _ in 0..2 {
        keys("shift-cmd-v", cx);
        let here = ["main.rs | README.md | >Preview README.md"];
        assert_eq!(islands(&workspace, cx), here);
        click(source, cx);
        let editor = ["main.rs | >README.md | Preview README.md"];
        assert_eq!(islands(&workspace, cx), editor);
    }
    click(side, cx);
    let beside = ["main.rs | >README.md", "*Preview README.md"];
    assert_eq!(islands(&workspace, cx), beside);
}

#[gpui_kit::test]
fn each_file_has_a_preview_of_its_own(cx: &mut TestAppContext) {
    let button = "pane-action-markdown.showPreviewToSide";
    let project = project();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    opened("README.md", &project, &workspace, cx);
    click(button, cx);
    opened("CHANGELOG.md", &project, &workspace, cx);
    let left = "README.md | >CHANGELOG.md";
    assert_eq!(islands(&workspace, cx), [left, "*Preview README.md"]);
    // However often, and by either name, it is asked for.
    for _ in 0..2 {
        click(button, cx);
        let right = "Preview README.md | *Preview CHANGELOG.md";
        assert_eq!(islands(&workspace, cx), [left, right]);
        run("markdown.showLockedPreviewToSide", &workspace, cx);
        assert_eq!(islands(&workspace, cx), [left, right]);
    }

    // In the editor's island, each right after its editor.
    keys("shift-cmd-v", cx);
    let left = "README.md | CHANGELOG.md | >Preview CHANGELOG.md";
    assert_eq!(islands(&workspace, cx), [left, "*Preview README.md"]);
    opened("README.md", &project, &workspace, cx);
    keys("shift-cmd-v", cx);
    let here = "README.md | >Preview README.md | CHANGELOG.md | Preview CHANGELOG.md";
    assert_eq!(islands(&workspace, cx), [here]);
    opened("docs/NOTES.md", &project, &workspace, cx);
    let here = "README.md | Preview README.md | >NOTES.md | CHANGELOG.md | Preview CHANGELOG.md";
    assert_eq!(islands(&workspace, cx), [here]);
}

/// A preview the person dragged into a panel is the file's preview too.
#[gpui_kit::test]
fn a_preview_in_a_panel_is_shown_there(cx: &mut TestAppContext) {
    let project = project();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let (_, preview) = side_by_side(&project, &workspace, cx);
    let (id, panel) = (preview.entity_id(), IslandRef::Dock(Dock::Right));
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            let from = ws.center().panes()[1];
            ws.move_item(id, from, panel, DropTarget::Center, window, cx);
            ws.toggle_dock(Dock::Right, window, cx);
        })
    });
    opened("README.md", &project, &workspace, cx);
    keys("cmd-k v", cx);
    assert_eq!(islands(&workspace, cx), [">README.md"]);
    only_preview(&workspace, cx);
    assert!(cx.update(|_, cx| workspace.read(cx).is_in_sight(id, cx)));
    keys("shift-cmd-v", cx);
    let here = "README.md | >Preview README.md";
    assert_eq!(islands(&workspace, cx), [here]);
    only_preview(&workspace, cx);
}

/// The preview beside goes with the editor the person comes to. One they picked by hand stays while
/// they stay with the same editor.
#[gpui_kit::test]
fn the_preview_beside_goes_with_the_editor(cx: &mut TestAppContext) {
    let project = project();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let readme = opened("README.md", &project, &workspace, cx);
    keys("cmd-k v", cx);
    opened("docs/NOTES.md", &project, &workspace, cx);
    keys("cmd-k v", cx);
    let of_readme = "*Preview README.md | Preview NOTES.md";
    let of_notes = "Preview README.md | *Preview NOTES.md";
    assert_eq!(islands(&workspace, cx), ["README.md | >NOTES.md", of_notes]);

    opened("README.md", &project, &workspace, cx);
    assert_eq!(
        islands(&workspace, cx),
        [">README.md | NOTES.md", of_readme]
    );
    let preview = cx.update(|_, cx| workspace.read(cx).markdown_previews(cx).remove(0));
    scroll(&readme, 42., cx);
    let (row, top) = tops(&readme, &preview, cx);
    assert!((row - 42.).abs() < 1. && (top - row).abs() < 1.);

    // Code, and a file with no preview.
    opened("src/main.rs", &project, &workspace, cx);
    let left = "README.md | >main.rs | NOTES.md";
    assert_eq!(islands(&workspace, cx), [left, of_readme]);
    opened("CHANGELOG.md", &project, &workspace, cx);
    let left = "README.md | main.rs | >CHANGELOG.md | NOTES.md";
    assert_eq!(islands(&workspace, cx), [left, of_readme]);
    opened("README.md", &project, &workspace, cx);

    // The other preview, picked by hand, stays beside the same editor, also while it is typed in.
    let text = middle(&preview, cx);
    cx.simulate_click(text, Modifiers::none());
    keys("ctrl-2", cx);
    opened("README.md", &project, &workspace, cx);
    typed("Words. ", cx);
    let left = ">README.md | main.rs | CHANGELOG.md | NOTES.md";
    assert_eq!(islands(&workspace, cx), [left, of_notes]);
    // And after a restart.
    keys("cmd-s", cx);
    let layout = cx.update(|_, cx| workspace.read(cx).serialize_layout(cx));
    let left = left.replace('>', "*");
    let after = restarted(&layout, &project, &workspace, cx);
    assert_eq!(after, [left.as_str(), of_notes]);
}

/// The layout as a new window, or this one on its folder again, brings it back.
fn restarted(
    layout: &WorkspaceLayout,
    project: &Project,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Vec<String> {
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.open_project(project.root(), window, cx);
            ws.apply_layout(layout, project.root(), window, cx);
        });
    });
    islands(workspace, cx)
}

/// A click into another island comes to its editor too.
#[gpui_kit::test]
fn an_unlocked_preview_follows_a_click_into_another_island(cx: &mut TestAppContext) {
    let project = project();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let readme = opened("README.md", &project, &workspace, cx);
    run("workbench.action.splitEditor", &workspace, cx);
    opened("CHANGELOG.md", &project, &workspace, cx);
    keys("shift-cmd-v", cx);
    run("markdown.preview.toggleLock", &workspace, cx);
    let right = "README.md | CHANGELOG.md | >Preview CHANGELOG.md";
    assert_eq!(islands(&workspace, cx), ["*README.md", right]);
    let text = readme.read_with(cx, |editor, cx| editor.position_for_offset(0, cx));
    let text = text.expect("the first line is in sight") + point(px(2.), px(5.));
    cx.simulate_click(text, Modifiers::none());
    let right = "README.md | CHANGELOG.md | *Preview README.md";
    assert_eq!(islands(&workspace, cx), [">README.md", right]);
}

#[gpui_kit::test]
fn an_unlocked_preview_follows_the_markdown_editor(cx: &mut TestAppContext) {
    let project = project();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let (_, preview) = side_by_side(&project, &workspace, cx);
    let icon = |preview: &Entity<MarkdownPreview>, cx: &mut VisualTestContext| {
        preview.read_with(cx, |preview, cx| preview.tab_icon(cx))
    };
    let book = icon(&preview, cx);
    unlocked(&preview, &workspace, cx);
    assert_ne!(icon(&preview, cx), book);

    // Another Markdown file, its own scroll too, then code and the terminal.
    opened("README.md", &project, &workspace, cx);
    let notes = opened("docs/NOTES.md", &project, &workspace, cx);
    let right = "*Preview NOTES.md";
    assert_eq!(islands(&workspace, cx), ["README.md | >NOTES.md", right]);
    scroll(&notes, 42., cx);
    let (row, top) = tops(&notes, &preview, cx);
    assert!((row - 42.).abs() < 1. && (top - row).abs() < 1.);
    opened("src/main.rs", &project, &workspace, cx);
    let left = "README.md | NOTES.md | >main.rs";
    assert_eq!(islands(&workspace, cx), [left, right]);
    keys("ctrl-`", cx);
    let left = "README.md | NOTES.md | *main.rs";
    assert_eq!(islands(&workspace, cx), [left, right]);
    keys("ctrl-`", cx);

    // It is the preview of the file it shows. The file gets one of its own when that is asked for.
    opened("README.md", &project, &workspace, cx);
    keys("cmd-k v", cx);
    let left = ">README.md | NOTES.md | main.rs";
    assert_eq!(islands(&workspace, cx), [left, "*Preview README.md"]);
    run("markdown.showLockedPreviewToSide", &workspace, cx);
    let right = "Preview README.md | *Preview README.md";
    assert_eq!(islands(&workspace, cx), [left, right]);
    opened("docs/NOTES.md", &project, &workspace, cx);
    let left = "README.md | >NOTES.md | main.rs";
    let right = "*Preview NOTES.md | Preview README.md";
    assert_eq!(islands(&workspace, cx), [left, right]);

    // Another one follows: the first goes. Locked again, it keeps its file.
    let own = cx.update(|_, cx| workspace.read(cx).markdown_previews(cx).remove(1));
    opened("README.md", &project, &workspace, cx);
    run("markdown.showLockedPreviewToSide", &workspace, cx);
    unlocked(&own, &workspace, cx);
    let left = "*README.md | NOTES.md | main.rs";
    assert_eq!(islands(&workspace, cx), [left, ">Preview README.md"]);
    run("markdown.preview.toggleLock", &workspace, cx);
    assert_eq!(icon(&own, cx), book);
    opened("docs/NOTES.md", &project, &workspace, cx);
    let left = "README.md | >NOTES.md | main.rs";
    assert_eq!(islands(&workspace, cx), [left, "*Preview README.md"]);

    // One that is locked on a file with a preview of its own takes its place.
    keys("cmd-k v", cx);
    let notes = cx.update(|_, cx| workspace.read(cx).markdown_previews(cx).remove(1));
    laid_out(cx);
    unlocked(&notes, &workspace, cx);
    opened("README.md", &project, &workspace, cx);
    let left = ">README.md | NOTES.md | main.rs";
    let right = "Preview README.md | *Preview README.md";
    assert_eq!(islands(&workspace, cx), [left, right]);
    let text = middle(&notes, cx);
    cx.simulate_click(text, Modifiers::none());
    run("markdown.preview.toggleLock", &workspace, cx);
    let left = "*README.md | NOTES.md | main.rs";
    assert_eq!(islands(&workspace, cx), [left, ">Preview README.md"]);
    assert_eq!(only_preview(&workspace, cx), notes);
}

#[gpui_kit::test]
fn show_source_finds_the_files_editor_or_opens_it(cx: &mut TestAppContext) {
    let project = project();
    project.write("README.md", "[The notes](docs/NOTES.md)\n\nWords.\n");
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    opened("src/main.rs", &project, &workspace, cx);
    let (_, preview) = side_by_side(&project, &workspace, cx);
    let source = |cx: &mut VisualTestContext| {
        click_block(1, 1, &preview, cx);
        run("markdown.showSource", &workspace, cx);
        islands(&workspace, cx)
    };
    let beside = ["main.rs | >README.md", "*Preview README.md"];
    assert_eq!(source(cx), beside);

    // Its editor closed, the preview stays, and the file opens beside it again. What still holds
    // the closed one does not bring it back.
    let _closed = active_editor(&workspace, cx);
    keys("cmd-w", cx);
    let alone = [">main.rs", "*Preview README.md"];
    assert_eq!(islands(&workspace, cx), alone);
    assert_eq!(source(cx), beside);

    // A file that a preview's link opened first has git's change bars in its editor too.
    click_block(0, 1, &preview, cx);
    let preview = preview_in_front(&workspace, cx);
    run("markdown.showSource", &workspace, cx);
    let left = "main.rs | README.md | >NOTES.md";
    let right = "Preview README.md | *Preview NOTES.md";
    assert_eq!(islands(&workspace, cx), [left, right]);
    let editor = active_editor(&workspace, cx);
    assert!(editor.read_with(cx, |item, _| item.gutter().is_some()));
    typed("Unsaved. ", cx);
    assert!(shown(&preview, cx).starts_with("Unsaved. "));
}

#[gpui_kit::test]
fn the_editor_and_its_preview_scroll_together(cx: &mut TestAppContext) {
    let project = project();
    // The first paragraph has forty lines: the preview can stop inside it.
    let tall = "Many words that stand in one long line of a tall paragraph.\n".repeat(40);
    let text = long("Demo").replacen("Paragraph 0.\n", &tall, 1);
    project.write("README.md", text);
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let (editor, preview) = side_by_side(&project, &workspace, cx);
    let close = |a: f32, b: f32| (a - b).abs() < 1.;
    assert_eq!(tops(&editor, &preview, cx), (0., 0.));

    scroll(&editor, 20.5, cx);
    let (_, top) = tops(&editor, &preview, cx);
    assert!(close(top, 20.5), "the preview is at row {top}");
    wheel(200., &preview, cx);
    let (row, top) = tops(&editor, &preview, cx);
    assert!(top > 22. && close(row, top), "{row} and {top}");
    // And there both stay.
    laid_out(cx);
    assert_eq!(tops(&editor, &preview, cx), (row, top));

    // Each way has its setting.
    for (off, preview_follows, editor_follows) in [
        ("scrollPreviewWithEditor", false, true),
        ("scrollEditorWithPreview", true, false),
    ] {
        settings(&format!(r#"{{"markdown.preview.{off}": false}}"#), cx);
        let (_, before) = tops(&editor, &preview, cx);
        scroll(&editor, 60., cx);
        let (_, top) = tops(&editor, &preview, cx);
        let expected = if preview_follows { 60. } else { before };
        assert!(close(top, expected), "{off}: the preview is at row {top}");
        wheel(200., &preview, cx);
        let (row, top) = tops(&editor, &preview, cx);
        let expected = if editor_follows { top } else { 60. };
        assert!(close(row, expected), "{off}: the editor is at row {row}");
    }
}

#[gpui_kit::test]
fn a_preview_opens_its_links(cx: &mut TestAppContext) {
    let project = project();
    project.write(
        "README.md",
        "[Not there](missing.md)\n\n[Mail](mailto:hello@tryglint.dev)\n\n\
         [Not safe](http://tryglint.dev)\n\n[The site](https://tryglint.dev)\n\n\
         [The notes](docs/NOTES.md)\n\n[By name][notes]\n\n[The code](src/main.rs#L2)\n\n\
         [notes]: docs/NOTES.md\n",
    );
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let (_, preview) = side_by_side(&project, &workspace, cx);
    let same = ["*README.md", ">Preview README.md"];
    // The notes' own preview, the same one the second time.
    let notes = ["*README.md", "Preview README.md | >Preview NOTES.md"];
    let code = "Preview README.md | >main.rs | Preview NOTES.md";
    let site = Some("https://tryglint.dev");
    for (link, after, web) in [
        (0, same, None),
        (1, same, None),
        (2, same, None),
        (3, same, site),
        (4, notes, site),
        (5, notes, site),
        (6, ["*README.md", code], site),
    ] {
        opened("README.md", &project, &workspace, cx);
        keys("cmd-k v", cx);
        laid_out(cx);
        click_block(link, 1, &preview, cx);
        assert_eq!(islands(&workspace, cx), after, "link {link}");
        assert_eq!(cx.opened_url().as_deref(), web, "link {link}");
    }
    let code = active_text(&workspace, cx);
    let line = code.read_with(cx, |editor, cx| editor.cursor_position(cx).0);
    assert_eq!(line, 2);

    // One that follows shows the notes itself.
    opened("README.md", &project, &workspace, cx);
    keys("cmd-k v", cx);
    laid_out(cx);
    unlocked(&preview, &workspace, cx);
    click_block(4, 1, &preview, cx);
    let after = [
        "*README.md",
        ">Preview NOTES.md | main.rs | Preview NOTES.md",
    ];
    assert_eq!(islands(&workspace, cx), after);

    settings(r#"{"markdown.preview.openMarkdownLinks": "inEditor"}"#, cx);
    opened("README.md", &project, &workspace, cx);
    laid_out(cx);
    click_block(4, 1, &preview, cx);
    let after = [
        "README.md | >NOTES.md",
        "*Preview NOTES.md | main.rs | Preview NOTES.md",
    ];
    assert_eq!(islands(&workspace, cx), after);
}

/// The heading is far below what the preview shows first, and comes to its top.
#[gpui_kit::test]
fn a_link_to_a_heading_shows_it_in_a_file_open_or_not(cx: &mut TestAppContext) {
    let project = project();
    let links = "[There](docs/NOTES.md#second)\n\n[Here](#later)\n\n";
    let text = format!("{links}{}## Later\n\n{}", long("Demo"), long("More"));
    project.write("README.md", text);
    let notes = format!("{}## Second\n\n{}", long("Notes"), long("More"));
    project.write("docs/NOTES.md", notes);
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let (_, readme) = side_by_side(&project, &workspace, cx);
    let at_the_top = |heading: usize, cx: &mut VisualTestContext| {
        let preview = preview_in_front(&workspace, cx);
        let bounds = block(heading, &preview, cx);
        let view = preview.read_with(cx, |preview, cx| {
            let list = preview.text_state().read(cx).list_state();
            list.viewport_bounds()
        });
        bounds.top() == view.top()
    };
    // The notes' preview is opened by the link, is there already, and has its file open too.
    for time in 0..3 {
        if time == 2 {
            opened("docs/NOTES.md", &project, &workspace, cx);
            opened("README.md", &project, &workspace, cx);
        }
        keys("cmd-k v", cx);
        laid_out(cx);
        click_block(0, 1, &readme, cx);
        assert!(at_the_top(61, cx), "Second, time {time}");
        opened("README.md", &project, &workspace, cx);
    }
    keys("cmd-k v", cx);
    laid_out(cx);
    click_block(1, 1, &readme, cx);
    assert!(at_the_top(63, cx), "Later");
}

/// Each time the preview lays out a text, it looks for its place. The editor stays in its own.
#[gpui_kit::test]
fn a_new_text_in_the_preview_never_moves_the_editor(cx: &mut TestAppContext) {
    let project = project();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let readme = opened("README.md", &project, &workspace, cx);
    let close = |a: f32, b: f32| (a - b).abs() < 2.;
    // It opens where the editor is.
    scroll(&readme, 42., cx);
    keys("cmd-k v", cx);
    laid_out(cx);
    let preview = only_preview(&workspace, cx);
    let (row, top) = tops(&readme, &preview, cx);
    assert!(
        close(row, 42.) && close(top, 42.),
        "opened: {row} and {top}"
    );
    // One paragraph becomes two.
    caret_in("Paragraph 22.", &readme, cx);
    keys("enter enter", cx);
    laid_out(cx);
    let (row, top) = tops(&readme, &preview, cx);
    assert!(close(row, 42.) && close(top, 42.), "typed: {row} and {top}");
    // The preview cannot scroll as far as an editor does: it shows its end.
    scroll(&readme, 110., cx);
    let (row, top) = tops(&readme, &preview, cx);
    assert!(close(row, 110.) && top > 60., "at the end: {row} and {top}");
    // Another file, and back, in a preview that follows.
    unlocked(&preview, &workspace, cx);
    opened("README.md", &project, &workspace, cx);
    let notes = opened("docs/NOTES.md", &project, &workspace, cx);
    scroll(&notes, 100., cx);
    opened("README.md", &project, &workspace, cx);
    laid_out(cx);
    let (row, top) = tops(&readme, &preview, cx);
    assert!(close(row, 110.) && top > 60., "README.md: {row} and {top}");
    opened("docs/NOTES.md", &project, &workspace, cx);
    laid_out(cx);
    let (row, top) = tops(&notes, &preview, cx);
    assert!(close(row, 100.) && top > 60., "NOTES.md: {row} and {top}");
}

#[gpui_kit::test]
fn caret_block_marker(cx: &mut TestAppContext) {
    let project = project();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let (editor, preview) = side_by_side(&project, &workspace, cx);
    let marked = |cx: &mut VisualTestContext| {
        laid_out(cx);
        preview.read_with(cx, |preview, cx| preview.marked_block(cx))
    };
    for n in [2, 3] {
        caret_in(&format!("Paragraph {n}."), &editor, cx);
        assert_eq!(marked(cx), Some(n + 1));
    }
    settings(r#"{"markdown.preview.markEditorSelection": false}"#, cx);
    assert_eq!(marked(cx), None);
}

#[gpui_kit::test]
fn double_click_goes_to_source(cx: &mut TestAppContext) {
    let project = project();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let (editor, preview) = side_by_side(&project, &workspace, cx);
    let line = |cx: &mut VisualTestContext| {
        editor.read_with(cx, |editor, cx| editor.cursor_position(cx).0)
    };
    // Paragraph 4 is in line 11, counted from 1.
    click_block(5, 2, &preview, cx);
    let source = [">README.md", "*Preview README.md"];
    assert_eq!(islands(&workspace, cx), source);
    assert_eq!(line(cx), 11);
    settings(
        r#"{"markdown.preview.doubleClickToSwitchToEditor": false}"#,
        cx,
    );
    click_block(4, 2, &preview, cx);
    let stays = ["*README.md", ">Preview README.md"];
    assert_eq!(islands(&workspace, cx), stays);
    assert_eq!(line(cx), 11);
}

#[gpui_kit::test]
fn previews_survive_a_restart(cx: &mut TestAppContext) {
    let project = project();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    let (_, preview) = side_by_side(&project, &workspace, cx);
    unlocked(&preview, &workspace, cx);
    opened("README.md", &project, &workspace, cx);
    run("markdown.showLockedPreviewToSide", &workspace, cx);
    opened("CHANGELOG.md", &project, &workspace, cx);
    let layout = cx.update(|_, cx| workspace.read(cx).serialize_layout(cx));
    let restart = |layout: &WorkspaceLayout, cx: &mut VisualTestContext| {
        restarted(layout, &project, &workspace, cx)
    };
    let left = "README.md | >CHANGELOG.md";
    let right = "*Preview CHANGELOG.md | Preview README.md";
    assert_eq!(islands(&workspace, cx), [left, right]);
    // Nothing gave the keyboard to a tab yet.
    let left = "README.md | *CHANGELOG.md";
    assert_eq!(restart(&layout, cx), [left, right]);
    // The first one follows still, the other keeps its file.
    opened("docs/NOTES.md", &project, &workspace, cx);
    let left = "README.md | CHANGELOG.md | >NOTES.md";
    let right = "*Preview NOTES.md | Preview README.md";
    assert_eq!(islands(&workspace, cx), [left, right]);
    std::fs::remove_file(project.path("CHANGELOG.md")).expect("the file goes");
    let gone = ["*README.md", "*Preview README.md"];
    assert_eq!(restart(&layout, cx), gone);

    // Up to 0.13 every preview followed, unless it was locked: what such a version kept belongs to
    // its file now.
    let text = serde_json::to_string(&layout).expect("a layout");
    assert_eq!(text.matches(r#""follows":true"#).count(), 1);
    let text = text.replace(r#""follows":true"#, r#""locked":false"#);
    // One that followed on a file that had a locked one is the same preview twice.
    let twice = text.replace("CHANGELOG.md", "README.md");
    let layout = serde_json::from_str(&twice).expect("a layout");
    restart(&layout, cx);
    only_preview(&workspace, cx);
    let text = text.replace("CHANGELOG.md", "docs/NOTES.md");
    let layout = serde_json::from_str(&text).expect("a layout");
    let right = "*Preview NOTES.md | Preview README.md";
    assert_eq!(restart(&layout, cx), ["README.md | *NOTES.md", right]);
    opened("src/main.rs", &project, &workspace, cx);
    opened("README.md", &project, &workspace, cx);
    let left = ">README.md | NOTES.md | main.rs";
    let right = "Preview NOTES.md | *Preview README.md";
    assert_eq!(islands(&workspace, cx), [left, right]);
}

/// Edit's Select All and Copy act on the preview in front.
#[gpui_kit::test]
fn select_all_and_copy(cx: &mut TestAppContext) {
    let project = project();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    opened("CHANGELOG.md", &project, &workspace, cx);
    keys("shift-cmd-v", cx);
    laid_out(cx);
    keys("cmd-a", cx);
    keys("cmd-c", cx);
    let copied = cx.update(|_, cx| cx.read_from_clipboard());
    let copied = copied.and_then(|item| item.text());
    // On a Mac the kit takes ⌘C itself, and leaves out the last line break.
    let copied = copied.as_deref().map(str::trim_end);
    assert_eq!(copied, Some("Release notes\nOne."));
}

/// The preview holds the file's document when its editor closes.
#[gpui_kit::test]
fn dont_save_discards_edits_a_preview_shows(cx: &mut TestAppContext) {
    let project = project();
    project.commit();
    let (workspace, cx) = window(Some(project.root()), options(), cx);
    opened("CHANGELOG.md", &project, &workspace, cx);
    keys("cmd-k v", cx);
    let preview = only_preview(&workspace, cx);
    typed("Unsaved. ", cx);
    assert!(shown(&preview, cx).starts_with("Unsaved. "));
    keys("cmd-w", cx);
    cx.simulate_prompt_answer("Don't Save");
    assert_eq!(shown(&preview, cx), project.read("CHANGELOG.md"));
    let document = preview.read_with(cx, |preview, _| preview.document().clone());
    assert!(!document.read_with(cx, |document, _| document.is_dirty()));

    // The right side of a comparison edits the file too.
    let changelog = project.path("CHANGELOG.md");
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.open_diff(&changelog, false, OpenMode::Permanent, window, cx)
        })
    });
    document.update(cx, |document, cx| document.set_text("Unsaved.", cx));
    settle(cx);
    assert_eq!(shown(&preview, cx), "Unsaved.");
    keys("cmd-w", cx);
    cx.simulate_prompt_answer("Don't Save");
    settle(cx);
    assert_eq!(shown(&preview, cx), project.read("CHANGELOG.md"));
    assert!(!document.read_with(cx, |document, _| document.is_dirty()));
}
