//! The document is shared by its text editors and the extension's editing sessions.

use crate::common::{self, Project, run, until};
use glint_app::workspace::Workspace;
use glint_base::extensions;
use glint_base::item::OpenMode;
use glint_tabs::items::extension_view::ExtensionView;
use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use std::path::Path;

const BOARD: &str = r#"[{"x":10,"y":20,"width":100,"height":60,"text":"Tea"}]"#;

fn install(project: &Project, probe: bool, cx: &mut VisualTestContext) {
    let id = if probe { "probe" } else { "board" };
    let folder = project.path(id);
    let root = project.path("extensions");
    std::fs::create_dir_all(&folder).unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let fixtures = repo.join("crates/glint-extension-host/tests/fixtures");
    let (manifest, component) = if probe {
        let mut actions: Vec<_> = [
            "range", "inside", "overlap", "order", "trap", "change", "broken",
        ]
        .map(|id| serde_json::json!({"id": format!("probe.{id}"), "title": id}))
        .into();
        // One choice of a style, so that the toolbar has the menu of styles.
        actions.push(serde_json::json!({"id":"probe.style","title":"Style","group":"Style"}));
        actions.push(serde_json::json!({"id":"probe.append","title":"Add","key":"r","alternateKeys":["0","1","2","escape","ctrl+g"],"icon":"square","toolbar":true}));
        (serde_json::json!({
            "id": "probe", "name": "Probe", "version": "1.0.0", "publisher": "glint",
            "description": "Checks the file view.", "license": "MIT",
            "repository": "https://example.org/probe", "glint": ">=0.12.0",
            "code": {"wasm":"extension.wasm","api":"0.3"},
            "contributes":{"views":[{"id":"probe.canvas","title":"Canvas","files":["*.view"],"edits":true,"actions":actions}]}
        }).to_string(), "editing.wasm")
    } else {
        let example = repo.join("infra/extensions-registry/examples/board/glint-extension.json");
        (
            std::fs::read_to_string(example)
                .unwrap()
                .replace(">=0.13.0", ">=0.12.0"),
            "example-board.wasm",
        )
    };
    std::fs::write(folder.join("glint-extension.json"), manifest).unwrap();
    std::fs::copy(fixtures.join(component), folder.join("extension.wasm")).unwrap();
    glint_extensions::glint::link_folder(&folder, &root, &extensions::host()).unwrap();
    cx.update(|_, cx| extensions::set_glint_extensions_dir(root, cx));
    common::settle(cx);
}

fn open(path: &Path, ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<ExtensionView> {
    cx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.open_path(path, OpenMode::Permanent, None, window, cx)
        })
    });
    common::settle(cx);
    let view = cx
        .update(|_, cx| ws.read(cx).active_file_view(cx))
        .expect("a view");
    settled(&view, cx);
    view
}

fn settled(view: &Entity<ExtensionView>, cx: &mut VisualTestContext) {
    until(cx, "the extension answered", |cx| {
        view.read_with(cx, |view, _| view.is_settled())
    });
}

fn text(view: &Entity<ExtensionView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |view, cx| view.document().read(cx).text().to_string())
}

#[gpui_kit::test]
fn the_extension_cannot_edit_outside_a_character_or_overlap(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.view", "AéB")]);
    cx.executor().allow_parking();
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    install(&project, true, cx);
    let view = open(&project.path("a.view"), &ws, cx);
    for action in [
        "probe.range",
        "probe.inside",
        "probe.overlap",
        "probe.order",
    ] {
        run(action, &ws, cx);
        settled(&view, cx);
        assert_eq!(text(&view, cx), "AéB");
        assert!(
            view.read_with(cx, |view, _| view.trouble().is_some()),
            "{action}"
        );
    }
}

#[gpui_kit::test]
fn typing_in_the_drawing_then_save_and_undo(cx: &mut TestAppContext) {
    let project = Project::new(&[("one.board", BOARD)]);
    cx.executor().allow_parking();
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    install(&project, false, cx);
    let view = open(&project.path("one.board"), &ws, cx);
    assert_eq!(text(&view, cx), BOARD);
    drag(&view, 30., 30., cx);
    cx.simulate_keystrokes("enter");
    until(cx, "rename input", |cx| {
        view.read_with(cx, |v, _| v.field_input().is_some())
    });
    common::frame(cx);
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("Чай");
    cx.simulate_keystrokes("cmd-s");
    until(cx, "the finished rename is saved", |_| {
        std::fs::read_to_string(project.path("one.board")).is_ok_and(|s| s.contains("Чай"))
    });
    assert!(text(&view, cx).contains("Чай"));
    cx.simulate_keystrokes("cmd-z");
    settled(&view, cx);
    assert_eq!(text(&view, cx), BOARD);
}

#[gpui_kit::test]
fn a_label_keeps_its_lines_and_enter_starts_a_new_one(cx: &mut TestAppContext) {
    let board = BOARD.replace("Tea", r"Tea\nwith milk");
    let project = Project::new(&[("one.board", &board)]);
    cx.executor().allow_parking();
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    install(&project, false, cx);
    let view = open(&project.path("one.board"), &ws, cx);
    drag(&view, 30., 30., cx);
    let rename = |cx: &mut VisualTestContext| {
        cx.simulate_keystrokes("enter");
        until(cx, "rename input", |cx| {
            view.read_with(cx, |v, _| v.field_input().is_some())
        });
        common::frame(cx);
        view.read_with(cx, |v, _| v.field_input()).unwrap()
    };
    // Looking at a label and leaving it changes nothing.
    let input = rename(cx);
    assert_eq!(
        input.read_with(cx, |input, _| input.value()),
        "Tea\nwith milk"
    );
    cx.simulate_keystrokes("escape");
    settled(&view, cx);
    assert_eq!(text(&view, cx), board);
    assert!(!view.read_with(cx, |v, cx| v.document().read(cx).is_dirty()));

    let input = rename(cx);
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("one");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("two");
    cx.simulate_keystrokes("shift-enter");
    cx.simulate_input("a much longer third line");
    settled(&view, cx);
    common::frame(cx);
    input.read_with(cx, |input, _| {
        let line = input.line_height().unwrap();
        // All lines are in sight, and none is scrolled aside.
        assert!(input.input_bounds().size.height >= line * 3. - gpui_kit::px(1.));
        assert_eq!(input.scroll_offset(), Default::default());
    });
    cx.simulate_keystrokes("secondary-enter");
    settled(&view, cx);
    assert!(view.read_with(cx, |v, _| v.field_input().is_none()));
    let now = text(&view, cx);
    assert!(
        now.contains(r#""text":"one\ntwo\na much longer third line""#),
        "{now}"
    );
    cx.simulate_keystrokes("cmd-z");
    settled(&view, cx);
    assert_eq!(text(&view, cx), board);
}

/// Lines from a program on Windows, Tab, and the zoom keys act in an open label as they do in
/// Excalidraw. A press beside it finishes it.
#[gpui_kit::test]
fn a_label_takes_lines_tabs_and_the_zoom_keys(cx: &mut TestAppContext) {
    let project = Project::new(&[("one.board", BOARD)]);
    cx.executor().allow_parking();
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    install(&project, false, cx);
    let view = open(&project.path("one.board"), &ws, cx);
    drag(&view, 30., 30., cx);
    cx.simulate_keystrokes("enter");
    until(cx, "rename input", |cx| {
        view.read_with(cx, |v, _| v.field_input().is_some())
    });
    common::frame(cx);
    cx.update(|_, cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("one\r\ntwo".into()))
    });
    cx.simulate_keystrokes("cmd-a cmd-v");
    let written = |text: &str, cx: &mut VisualTestContext| {
        settled(&view, cx);
        common::frame(cx);
        let layer = view.read_with(cx, |v, _| v.field_text());
        assert_eq!(layer.as_deref(), Some(text));
    };
    written("one\ntwo", cx);
    cx.simulate_keystrokes("tab");
    written("one\n    two", cx);
    cx.simulate_keystrokes("shift-up tab");
    written("    one\n        two", cx);
    cx.simulate_keystrokes("shift-tab");
    written("one\n    two", cx);

    let scale = |cx: &mut VisualTestContext| {
        common::frame(cx);
        view.read_with(cx, |view, _| view.camera()).unwrap().2
    };
    let before = scale(cx);
    cx.simulate_keystrokes("cmd-=");
    assert!(scale(cx) > before);
    written("one\n    two", cx);

    let beside = view
        .read_with(cx, |view, _| view.canvas_place())
        .bottom_right()
        - gpui_kit::point(gpui_kit::px(20.), gpui_kit::px(20.));
    cx.simulate_mouse_down(beside, gpui_kit::MouseButton::Left, Default::default());
    cx.simulate_mouse_up(beside, gpui_kit::MouseButton::Left, Default::default());
    settled(&view, cx);
    assert!(view.read_with(cx, |v, _| v.field_input().is_none()));
    let now = text(&view, cx);
    assert!(now.contains(r#""text":"one\n    two""#), "{now}");
}

/// Shift+2 shows what is selected, and Shift+3 brings it as close as the canvas allows.
#[gpui_kit::test]
fn the_camera_finds_what_is_selected(cx: &mut TestAppContext) {
    let project = Project::new(&[("one.board", BOARD)]);
    cx.executor().allow_parking();
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    install(&project, false, cx);
    let view = open(&project.path("one.board"), &ws, cx);
    drag(&view, 30., 30., cx);
    // Where the middle of the box is, from the middle of the canvas, and the scale.
    let look = |cx: &mut VisualTestContext| {
        common::frame(cx);
        let (x, y, scale) = view.read_with(cx, |view, _| view.camera()).unwrap();
        let size = view.read_with(cx, |view, _| view.canvas_place()).size / 2.;
        (
            x + 60. * scale - f64::from(size.width),
            y + 50. * scale - f64::from(size.height),
            scale,
        )
    };
    cx.simulate_keystrokes("pagedown");
    assert!(look(cx).1 < -100.);
    cx.simulate_keystrokes("shift-2");
    let (x, y, scale) = look(cx);
    assert!(x.abs() < 1. && y.abs() < 1., "{x} {y}");
    assert_eq!(scale, 1.);
    cx.simulate_keystrokes("pageup shift-3");
    let (x, y, scale) = look(cx);
    assert!(x.abs() < 1. && y.abs() < 1., "{x} {y}");
    assert!(scale > 2., "{scale}");
    settled(&view, cx);
    assert_eq!(text(&view, cx), BOARD);
}

use glint_extension_host::{Button, Event, Phase, Pointer};

fn pointer(view: &Entity<ExtensionView>, phase: Phase, x: f64, y: f64, cx: &mut VisualTestContext) {
    view.update(cx, |view, cx| {
        view.test_event(
            Event::Pointer(Pointer {
                phase,
                x,
                y,
                button: Button::Left,
                clicks: 1,
                units_per_pixel: 1.,
                shift: false,
                control: false,
                alt: false,
                command: false,
            }),
            cx,
        )
    });
}

fn drag(view: &Entity<ExtensionView>, x: f64, to: f64, cx: &mut VisualTestContext) {
    pointer(view, Phase::Down, x, 40., cx);
    pointer(view, Phase::Move, to, 40., cx);
    pointer(view, Phase::Up, to, 40., cx);
    settled(view, cx);
}

fn x(view: &Entity<ExtensionView>, cx: &mut VisualTestContext) -> f64 {
    view.read_with(cx, |view, _| view.layer_position("0").unwrap().0)
}

#[gpui_kit::test]
fn gestures_share_the_text_editors_document_and_history(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.board", BOARD), ("b.board", BOARD)]);
    cx.executor().allow_parking();
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    install(&project, false, cx);
    // Simulate each character of the whole JSON, including its closing delimiters.
    common::settings(
        r#"{"editor.autoClosingBrackets":"never","editor.autoClosingQuotes":"never","editor.autoSurround":"never"}"#,
        cx,
    );
    let other = open(&project.path("b.board"), &ws, cx);
    let view = open(&project.path("a.board"), &ws, cx);
    drag(&view, 30., 80., cx);
    assert_eq!(x(&view, cx), 60.);
    assert_eq!(x(&other, cx), 10.);
    assert_eq!(text(&other, cx), BOARD);
    let moved = text(&view, cx);
    assert_ne!(moved, BOARD);
    cx.simulate_keystrokes("cmd-z");
    settled(&view, cx);
    assert_eq!(text(&view, cx), BOARD);
    assert_eq!(x(&view, cx), 10.);
    cx.simulate_keystrokes("cmd-shift-z");
    settled(&view, cx);
    assert_eq!(text(&view, cx), moved);
    assert_eq!(x(&view, cx), 60.);
    run("workbench.action.splitEditor", &ws, cx);
    run("workbench.action.reopenTextEditor", &ws, cx);
    let editor = common::active_editor(&ws, cx);
    let doc = common::document(&editor, cx);
    assert_eq!(doc, view.read_with(cx, |v, _| v.document().clone()));
    pointer(&view, Phase::Down, 80., 40., cx);
    pointer(&view, Phase::Move, 150., 40., cx);
    settled(&view, cx);
    assert_eq!(x(&view, cx), 130.);
    assert_eq!(text(&view, cx), moved);
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input(BOARD);
    settled(&view, cx);
    pointer(&view, Phase::Up, 150., 40., cx);
    settled(&view, cx);
    assert_eq!(text(&view, cx), BOARD);
    assert_eq!(x(&view, cx), 10.);
    let external = BOARD.replace("10,", "72,");
    doc.update(cx, |doc, cx| doc.set_text(&external, cx));
    settled(&view, cx);
    assert_eq!(x(&view, cx), 72.);
    project.write("a.board", BOARD);
    doc.update(cx, |doc, cx| doc.reload(cx));
    until(cx, "the drawing follows a checkout", |cx| {
        x(&view, cx) == 10.
    });
}

#[gpui_kit::test]
fn slow_moves_old_replies_and_a_trap(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.view", "AéB")]);
    cx.executor().allow_parking();
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    install(&project, true, cx);
    let view = open(&project.path("a.view"), &ws, cx);
    let sent = std::time::Instant::now();
    pointer(&view, Phase::Down, 0., 0., cx);
    for i in 1..=200 {
        pointer(&view, Phase::Move, f64::from(i), 0., cx);
    }
    pointer(&view, Phase::Up, 201., 0., cx);
    assert_eq!(text(&view, cx), "AéB");
    println!(
        "Queued a press, 200 moves and a release in {:?}",
        sent.elapsed()
    );
    assert!(view.read_with(cx, |v, _| !v.is_settled()));
    settled(&view, cx);
    assert_eq!(text(&view, cx), "AéB down:0 move:200 up:201");
    run("probe.change", &ws, cx);
    let doc = view.read_with(cx, |v, _| v.document().clone());
    doc.update(cx, |doc, cx| doc.set_text("outside", cx));
    settled(&view, cx);
    assert_eq!(text(&view, cx), "outside");
    assert!(view.read_with(cx, |v, _| v.trouble().is_some()));
    pointer(&view, Phase::Down, 3., 0., cx);
    run("probe.trap", &ws, cx);
    settled(&view, cx);
    assert!(view.read_with(cx, |v, _| v.is_stopped()));
    assert_eq!(text(&view, cx), "outside");
    view.update(cx, |v, cx| v.try_again(cx));
    settled(&view, cx);
    assert!(view.read_with(cx, |v, _| v.trouble().is_none()));
    drag(&view, 1., 5., cx);
    assert!(text(&view, cx).starts_with("outside down:1"));
}

#[gpui_kit::test(iterations = 20)]
fn random_gestures_history_and_outside_changes(cx: &mut TestAppContext) {
    let mut rng = glint_platform::seeds::Rng::new(cx.executor().rng().random::<u64>());
    let project = Project::new(&[("a.board", BOARD)]);
    cx.executor().allow_parking();
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    install(&project, false, cx);
    let view = open(&project.path("a.board"), &ws, cx);
    let doc = view.read_with(cx, |v, _| v.document().clone());
    let mut history = vec![(10., BOARD.to_string())];
    let mut at = 0;
    let mut steps = vec![];
    for _ in 0..16 {
        let op = rng.below(5);
        let start = history[at].0;
        steps.push((op, start));
        match op {
            0 if at > 0 => {
                doc.update(cx, |doc, cx| assert!(doc.undo(cx)));
                at -= 1;
            }
            1 if at + 1 < history.len() => {
                doc.update(cx, |doc, cx| assert!(doc.redo(cx)));
                at += 1;
            }
            2 => {
                pointer(&view, Phase::Down, start + 5., 40., cx);
                pointer(&view, Phase::Move, start + 10., 40., cx);
                view.update(cx, |view, cx| view.test_event(Event::Cancelled, cx));
            }
            _ => {
                let next = start + f64::from(u32::try_from(rng.below(30)).unwrap()) + 1.;
                let expected = if op == 3 {
                    let outside = BOARD.replace("10,", &format!("{next},"));
                    doc.update(cx, |doc, cx| assert!(doc.set_text(&outside, cx)));
                    outside
                } else {
                    drag(&view, start + 5., next + 5., cx);
                    let mut plain: serde_json::Value =
                        serde_json::from_str(&history[at].1).unwrap();
                    plain[0]["x"] = next.into();
                    plain[0]["y"] = 20.0.into();
                    plain.to_string()
                };
                at += 1;
                history.truncate(at);
                history.push((next, expected));
            }
        }
        settled(&view, cx);
        assert_eq!(text(&view, cx), history[at].1, "{steps:?}");
        assert_eq!(x(&view, cx), history[at].0, "{steps:?}");
    }
}

#[gpui_kit::test]
fn closing_finishes_the_field_before_asking_to_save(cx: &mut TestAppContext) {
    let project = Project::new(&[("one.board", BOARD)]);
    cx.executor().allow_parking();
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    install(&project, false, cx);
    let view = open(&project.path("one.board"), &ws, cx);
    drag(&view, 30., 30., cx);
    run("board.rename", &ws, cx);
    settled(&view, cx);
    common::frame(cx);
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("Завтрак");
    run("workbench.action.closeActiveEditor", &ws, cx);
    until(cx, "unsaved changes prompt", |cx| cx.has_pending_prompt());
    assert!(text(&view, cx).contains("Завтрак"));
    cx.simulate_prompt_answer("Save");
    until(cx, "save before close", |cx| {
        ws.read_with(cx, |ws, cx| ws.active_file_view(cx).is_none())
    });
    assert!(project.read("one.board").contains("Завтрак"));
}

#[gpui_kit::test]
fn a_read_only_document_keeps_the_old_viewer(cx: &mut TestAppContext) {
    let project = Project::new(&[("one.board", BOARD)]);
    cx.executor().allow_parking();
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    install(&project, false, cx);
    let view = open(&project.path("one.board"), &ws, cx);
    let doc = view.read_with(cx, |v, _| v.document().clone());
    doc.update(cx, |doc, cx| doc.set_read_only(true, cx));
    until(cx, "the plain picture", |cx| {
        view.read_with(cx, |v, _| v.image().is_some())
    });
    assert!(view.read_with(cx, |v, _| v.layer_position("0").is_none()));
    run("board.delete", &ws, cx);
    assert_eq!(text(&view, cx), BOARD);
}

#[gpui_kit::test]
fn a_rebound_action_belongs_to_the_view(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.board", BOARD), ("b.txt", "")]);
    cx.executor().allow_parking();
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    install(&project, false, cx);
    let view = open(&project.path("a.board"), &ws, cx);
    drag(&view, 30., 30., cx);
    cx.update(|_, cx| {
        glint_base::config::set_keymap_text(
            r#"[{"command":"board.delete","key":"ctrl+alt+d"}]"#,
            cx,
        )
    });
    common::keys("backspace", cx);
    settled(&view, cx);
    assert_eq!(text(&view, cx), BOARD);
    common::keys("ctrl-alt-d", cx);
    settled(&view, cx);
    assert_eq!(text(&view, cx), "[]");
    common::keys("cmd-z", cx);
    settled(&view, cx);
    drag(&view, 30., 30., cx);
    common::open(&project.path("b.txt"), OpenMode::Permanent, &ws, cx);
    common::keys("ctrl-alt-d", cx);
    assert_eq!(text(&view, cx), BOARD);
}

#[gpui_kit::test]
fn a_failed_parse_revokes_the_old_selection_and_a_new_press_reopens_a_lost_session(
    cx: &mut TestAppContext,
) {
    let project = Project::new(&[("one.board", BOARD)]);
    cx.executor().allow_parking();
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    install(&project, false, cx);
    let view = open(&project.path("one.board"), &ws, cx);
    drag(&view, 30., 30., cx);
    let doc = view.read_with(cx, |v, _| v.document().clone());
    let broken = format!("{BOARD}?");
    doc.update(cx, |doc, cx| doc.set_text(&broken, cx));
    settled(&view, cx);
    assert!(view.read_with(cx, |v, _| v.trouble().is_some()));
    run("board.delete", &ws, cx);
    settled(&view, cx);
    assert_eq!(text(&view, cx), broken);
    doc.update(cx, |doc, cx| doc.undo(cx));
    settled(&view, cx);
    cx.update(|_, cx| glint_project_host::extension_host::set_options(Default::default(), cx));
    drag(&view, 30., 50., cx);
    assert_eq!(x(&view, cx), 30.);
}

#[gpui_kit::test]
fn a_changed_instance_never_acknowledges_a_lost_rename(cx: &mut TestAppContext) {
    let project = Project::new(&[("one.board", BOARD)]);
    cx.executor().allow_parking();
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    install(&project, false, cx);
    let view = open(&project.path("one.board"), &ws, cx);
    drag(&view, 30., 30., cx);
    run("board.rename", &ws, cx);
    settled(&view, cx);
    common::frame(cx);
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("Черника");
    settled(&view, cx);
    cx.update(|_, cx| glint_project_host::extension_host::set_options(Default::default(), cx));
    run("workbench.action.closeActiveEditor", &ws, cx);
    settled(&view, cx);
    assert!(ws.read_with(cx, |ws, cx| ws.active_file_view(cx).is_some()));
    assert!(view.read_with(cx, |v, _| {
        v.trouble().is_some_and(|s| s.contains("Черника"))
    }));
    assert_eq!(project.read("one.board"), BOARD);
}

#[gpui_kit::test]
fn permissions_on_disk_and_associations_may_only_show_the_file(cx: &mut TestAppContext) {
    let project = Project::new(&[("one.board", BOARD), ("other.json", BOARD)]);
    let path = project.path("one.board");
    let original = std::fs::metadata(&path).unwrap().permissions();
    let mut readonly = original.clone();
    readonly.set_readonly(true);
    std::fs::set_permissions(&path, readonly).unwrap();
    cx.executor().allow_parking();
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    install(&project, false, cx);
    let view = open(&path, &ws, cx);
    std::fs::set_permissions(&path, original).unwrap();
    assert!(view.read_with(cx, |v, _| v.image().is_some()));
    cx.update(|_, cx| {
        glint_base::config::set_user_settings_text(
            r#"{"workbench.editorAssociations":{"*.json":"board.canvas"}}"#,
            cx,
        )
    });
    let view = open(&project.path("other.json"), &ws, cx);
    assert!(view.read_with(cx, |v, _| v.image().is_some()));
}

#[gpui_kit::test]
fn a_preview_with_pending_text_survives_another_preview_and_save_all(cx: &mut TestAppContext) {
    let project = Project::new(&[("one.board", BOARD), ("notes.txt", "")]);
    cx.executor().allow_parking();
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    install(&project, false, cx);
    cx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.open_path(
                &project.path("one.board"),
                OpenMode::Preview,
                None,
                window,
                cx,
            )
        })
    });
    common::settle(cx);
    let view = ws.read_with(cx, |ws, cx| ws.active_file_view(cx).unwrap());
    settled(&view, cx);
    drag(&view, 30., 30., cx);
    run("board.rename", &ws, cx);
    settled(&view, cx);
    common::frame(cx);
    cx.simulate_input("Чай");
    run("workbench.action.files.saveAll", &ws, cx);
    common::open(&project.path("notes.txt"), OpenMode::Preview, &ws, cx);
    assert!(ws.read_with(cx, |ws, cx| {
        ws.items_of::<ExtensionView>(cx).contains(&view)
    }));
    // The view is behind the other tab now, and a tab that is not in sight draws nothing. When the
    // extension answers only here, the picture waits until the tab is shown, but the save does not.
    until(cx, "the text was saved", |_| {
        project.read("one.board").contains("Чай")
    });
    assert!(open(&project.path("one.board"), &ws, cx) == view);
}

#[gpui_kit::test]
fn save_as_waits_for_the_last_character(cx: &mut TestAppContext) {
    let project = Project::new(&[("one.board", BOARD)]);
    cx.executor().allow_parking();
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    install(&project, false, cx);
    let view = open(&project.path("one.board"), &ws, cx);
    drag(&view, 30., 30., cx);
    run("board.rename", &ws, cx);
    settled(&view, cx);
    common::frame(cx);
    cx.simulate_input("Мята");
    run("workbench.action.files.saveAs", &ws, cx);
    settled(&view, cx);
    common::settle(cx);
    let copy = project.path("copy.board");
    cx.simulate_new_path_selection(move |_| Some(copy));
    until(cx, "the copy", |_| project.path("copy.board").exists());
    assert!(project.read("copy.board").contains("Мята"));
    assert_eq!(project.read("one.board"), BOARD);
}

#[gpui_kit::test]
fn a_theme_change_cannot_restore_actions_for_an_old_text(cx: &mut TestAppContext) {
    let project = Project::new(&[("one.board", BOARD)]);
    cx.executor().allow_parking();
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    install(&project, false, cx);
    let view = open(&project.path("one.board"), &ws, cx);
    drag(&view, 30., 30., cx);
    let doc = view.read_with(cx, |v, _| v.document().clone());
    let broken = format!("{BOARD}?");
    doc.update(cx, |doc, cx| doc.set_text(&broken, cx));
    settled(&view, cx);
    common::settings(r#"{"workbench.colorTheme":"Nova Emerald Light"}"#, cx);
    settled(&view, cx);
    run("board.delete", &ws, cx);
    settled(&view, cx);
    assert_eq!(text(&view, cx), broken);
    assert!(view.read_with(cx, |v, _| v.trouble().is_some()));
}

#[gpui_kit::test]
fn a_rebinding_leaves_the_files_island_alone(cx: &mut TestAppContext) {
    let project = Project::new(&[("one.board", BOARD)]);
    cx.executor().allow_parking();
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    install(&project, false, cx);
    let view = open(&project.path("one.board"), &ws, cx);
    drag(&view, 30., 30., cx);
    assert!(
        ws.update(cx, |ws, cx| ws.palette_commands(cx))
            .iter()
            .any(|id| id == "board.delete")
    );
    cx.update(|_, cx| {
        glint_base::config::set_keymap_text(
            r#"[{"command":"board.delete","key":"ctrl+alt+d"}]"#,
            cx,
        )
    });
    run("workbench.view.explorer", &ws, cx);
    common::keys("ctrl-alt-d", cx);
    settled(&view, cx);
    assert_eq!(text(&view, cx), BOARD);
}

#[gpui_kit::test]
fn a_malformed_layer_cannot_commit_an_otherwise_valid_edit(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.view", "AéB")]);
    cx.executor().allow_parking();
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    install(&project, true, cx);
    let view = open(&project.path("a.view"), &ws, cx);
    run("probe.broken", &ws, cx);
    settled(&view, cx);
    assert!(view.read_with(cx, |v, _| v.trouble().is_some()));
    assert_eq!(text(&view, cx), "AéB");
}

/// Select All is a workspace command even when there is no text editor.
/// Only the focused canvas can take it from the workspace's fallback.
#[gpui_kit::test]
fn select_all_reaches_the_view_but_leaves_native_inputs_alone(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.view", "AéB")]);
    cx.executor().allow_parking();
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    let folder = project.path("canvas");
    let root = project.path("extensions");
    std::fs::create_dir_all(&folder).unwrap();
    let manifest = serde_json::json!({
        "id":"probe","name":"Probe","version":"1.0.0","publisher":"glint",
        "description":"Checks the canvas.","license":"MIT","repository":"https://example.org/probe",
        "glint":">=0.12.0","code":{"wasm":"extension.wasm","api":"0.3"},
        "contributes":{"views":[{"id":"probe.canvas","title":"Canvas","files":["*.view"],"edits":true,
            "actions":[{"id":"probe.append","title":"Select All","key":"cmd+a"}]}]}
    });
    std::fs::write(folder.join("glint-extension.json"), manifest.to_string()).unwrap();
    let wasm = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../glint-extension-host/tests/fixtures/editing.wasm");
    std::fs::copy(wasm, folder.join("extension.wasm")).unwrap();
    glint_extensions::glint::link_folder(&folder, &root, &extensions::host()).unwrap();
    cx.update(|_, cx| extensions::set_glint_extensions_dir(root, cx));
    common::settle(cx);
    let view = open(&project.path("a.view"), &ws, cx);
    common::keys("cmd-a", cx);
    settled(&view, cx);
    assert_eq!(text(&view, cx), "AéB!");
    run("workbench.action.reopenTextEditor", &ws, cx);
    let editor = common::active_editor(&ws, cx);
    common::focus(&editor, cx);
    common::keys("cmd-a", cx);
    common::typed("replaced", cx);
    assert_eq!(text(&view, cx), "replaced");
}

#[gpui_kit::test]
fn the_focused_view_handles_clipboard_commands_and_tool_aliases(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.view", "Page")]);
    cx.executor().allow_parking();
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    install(&project, true, cx);
    let view = open(&project.path("a.view"), &ws, cx);
    common::frame(cx);
    cx.update(|_, cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("old".into())));
    cx.simulate_keystrokes("cmd-c");
    settled(&view, cx);
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some("selection"));
    cx.simulate_keystrokes("cmd-v");
    settled(&view, cx);
    assert_eq!(text(&view, cx), "Pageselection");
    cx.simulate_keystrokes("cmd-x");
    settled(&view, cx);
    assert_eq!(text(&view, cx), "Pageselection!");
    cx.simulate_keystrokes("cmd-z");
    settled(&view, cx);
    assert_eq!(text(&view, cx), "Pageselection");
    for key in ["r", "0", "1", "2"] {
        cx.simulate_keystrokes(key);
        settled(&view, cx);
    }
    assert_eq!(text(&view, cx), "Pageselection!!!!");
}

/// The keys and the hand of the canvas move its camera. The text and the window's zoom stay.
#[gpui_kit::test]
fn the_canvas_has_keys_of_its_own(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.view", "hand")]);
    cx.executor().allow_parking();
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    install(&project, true, cx);
    let view = open(&project.path("a.view"), &ws, cx);
    common::frame(cx);
    let camera = |cx: &mut VisualTestContext| {
        common::frame(cx);
        view.read_with(cx, |view, _| view.camera()).unwrap()
    };
    let rem = cx.update(|window, _| window.rem_size());
    let (_, _, fitted) = camera(cx);
    cx.simulate_keystrokes("cmd-0");
    assert_eq!(camera(cx).2, 1.);
    cx.simulate_keystrokes("cmd-=");
    let (x, y, near) = camera(cx);
    assert!(near > 1.);
    assert_eq!(cx.update(|window, _| window.rem_size()), rem);

    // Under the hand a drag with the left button moves the camera.
    let at = view.read_with(cx, |view, _| view.canvas_place()).center();
    let by = gpui_kit::point(gpui_kit::px(40.), gpui_kit::px(-30.));
    cx.simulate_mouse_down(at, gpui_kit::MouseButton::Left, Default::default());
    cx.simulate_mouse_move(at + by, gpui_kit::MouseButton::Left, Default::default());
    cx.simulate_mouse_up(at + by, gpui_kit::MouseButton::Left, Default::default());
    let moved = camera(cx);
    assert!((moved.0 - x - 40.).abs() < 0.5 && (moved.1 - y + 30.).abs() < 0.5);

    cx.simulate_keystrokes("pagedown");
    assert!(camera(cx).1 < moved.1 - 100.);
    cx.simulate_keystrokes("shift-pageup");
    assert!(camera(cx).0 > moved.0 + 100.);
    cx.simulate_keystrokes("shift-1");
    assert_eq!(camera(cx).2, fitted);
    settled(&view, cx);
    assert_eq!(text(&view, cx), "hand");

    // S and G open the menu of styles, and the same key closes it.
    let styles = |cx: &mut VisualTestContext| {
        common::frame(cx);
        cx.debug_bounds("view-style-choices").is_some()
    };
    for key in ["s", "g"] {
        assert!(!styles(cx));
        cx.simulate_keystrokes(key);
        assert!(styles(cx), "{key}");
        cx.simulate_keystrokes(key);
    }
    assert!(!styles(cx));

    // Go to Line has this key, except in a view with an action on it.
    cx.simulate_keystrokes("ctrl-g");
    settled(&view, cx);
    assert_eq!(text(&view, cx), "hand!");
}

#[gpui_kit::test]
fn a_quick_paste_after_cut_uses_the_answer_to_cut(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.view", "Page")]);
    cx.executor().allow_parking();
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    install(&project, true, cx);
    let view = open(&project.path("a.view"), &ws, cx);
    common::frame(cx);
    cx.update(|_, cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("previous".into()))
    });
    run("probe.change", &ws, cx);
    cx.simulate_keystrokes("cmd-x cmd-v");
    settled(&view, cx);
    assert_eq!(text(&view, cx), "Page!!selection");
}

#[gpui_kit::test]
fn a_view_may_finish_a_series_of_clicks_on_escape(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.view", "Page")]);
    cx.executor().allow_parking();
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    install(&project, true, cx);
    let view = open(&project.path("a.view"), &ws, cx);
    common::frame(cx);
    cx.simulate_keystrokes("escape");
    settled(&view, cx);
    assert_eq!(text(&view, cx), "Page!");
}

#[gpui_kit::test]
fn copy_without_an_element_payload_copies_the_picture(cx: &mut TestAppContext) {
    let project = Project::new(&[("a.view", "")]);
    cx.executor().allow_parking();
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    install(&project, true, cx);
    let view = open(&project.path("a.view"), &ws, cx);
    common::frame(cx);
    cx.simulate_keystrokes("cmd-c");
    settled(&view, cx);
    until(cx, "a picture on the clipboard", |cx| {
        cx.read_from_clipboard()
            .is_some_and(|item| matches!(item.entries(), [gpui_kit::ClipboardEntry::Image(_)]))
    });
}

#[gpui_kit::test]
fn a_resize_reply_has_its_pixels_before_the_next_paint(cx: &mut TestAppContext) {
    let project = Project::new(&[("plan.board", BOARD)]);
    cx.executor().allow_parking();
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    install(&project, false, cx);
    let view = open(&project.path("plan.board"), &ws, cx);
    drag(&view, 30., 30., cx);
    pointer(&view, Phase::Down, 110., 80., cx);
    settled(&view, cx);
    let image =
        |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.layer_image("0").unwrap().clone());
    // Draining the executor also runs the next render and can hide the
    // intermediate state. Look at every update seen by the window.
    let subscription = cx.update(|_, cx| {
        cx.observe(&view, |view, cx| {
            let v = view.read(cx);
            if !v.has_pending_input() {
                assert!(v.is_settled(), "the new frame still has old pixels");
            }
        })
    });
    let mut last = image(cx);
    for edge in [130., 155., 190., 215.] {
        pointer(&view, Phase::Move, edge, 95., cx);
        // A second paint must not be needed to bring the box up to
        // date with the selection frame that this reply just supplied.
        until(cx, "resize reply", |cx| {
            view.read_with(cx, |v, _| !v.has_pending_input())
        });
        let current = image(cx);
        assert!(current.size(0).width > last.size(0).width);
        assert_eq!(text(&view, cx), BOARD);
        last = current;
    }
    drop(subscription);
    pointer(&view, Phase::Up, 215., 95., cx);
    settled(&view, cx);
    assert_ne!(text(&view, cx), BOARD);
    cx.simulate_keystrokes("cmd-z");
    settled(&view, cx);
    assert_eq!(text(&view, cx), BOARD);
}
