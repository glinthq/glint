//! In a low window a long dialog scrolls its body, and the title and both buttons stay in sight. A
//! × closes a dialog as Cancel does, and a question that has to be answered has none.

extern crate gpui_kit as gpui;

use std::path::PathBuf;
use std::sync::Once;

use glint_app::workspace::github_run::RunWorkflowDialog;
use glint_app::workspace::{Workspace, WorkspaceOptions};
use glint_base::github::{LocalWorkflow, RunRequest};
use glint_github::{Dispatch, DispatchInput, InputKind, WorkflowId};
use glint_kit::button::Button;
use glint_tools::dialog::ConfirmDialog;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Bounds, Context, Entity, FocusHandle, Focusable as _, IntoElement,
    ParentElement as _, Pixels, Render, ScrollDelta, ScrollEvent, Styled as _, TestAppContext,
    VisualTestContext, Window, div, point, px, size,
};

static ENV: Once = Once::new();

/// Points config and data directories at a private temp dir (once per process).
fn init(cx: &mut TestAppContext) {
    ENV.call_once(|| {
        let dir = glint_platform::temp::run_dir("glint-app-dialogs-tests");
        std::fs::create_dir_all(dir.join("config")).ok();
        std::fs::create_dir_all(dir.join("data")).ok();
        // SAFETY: set once before any test reads them.
        unsafe {
            std::env::set_var("GLINT_CONFIG_DIR", dir.join("config"));
            std::env::set_var("GLINT_DATA_DIR", dir.join("data"));
        }
    });
    cx.update(|cx| {
        glint_base::config::init_static(cx);
        glint_app::app::init(cx);
    });
}

/// A window with nothing in it but the form.
struct OnlyForm(Entity<RunWorkflowDialog>);

impl Render for OnlyForm {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

/// Eight text inputs: more than a window 400 px high has room for.
fn long_request() -> RunRequest {
    let inputs = (1..=8)
        .map(|n| DispatchInput {
            id: format!("input-{n}"),
            description: None,
            required: false,
            default: None,
            kind: InputKind::String,
            options: Vec::new(),
        })
        .collect();
    RunRequest {
        workflow: LocalWorkflow {
            path: ".github/workflows/release.yml".into(),
            file: PathBuf::from("release.yml"),
            dispatch: Dispatch { name: None, inputs },
        },
        id: WorkflowId::File("release.yml".into()),
        name: "Release".into(),
    }
}

const LOW: Pixels = px(400.);

fn bounds(cx: &mut VisualTestContext, name: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(name)
        .unwrap_or_else(|| panic!("{name} is drawn"))
}

/// Checks one dialog by the names of its card, header, body and footer: the title and the
/// buttons are inside the window, and only the body between them scrolls.
fn keeps_its_buttons(cx: &mut VisualTestContext, [card, header, body, footer]: [&'static str; 4]) {
    cx.simulate_resize(size(px(800.), LOW));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let shown = [header, body, footer].map(|part| bounds(cx, part));
    let card_at = bounds(cx, card);
    assert!(
        card_at.top() >= px(0.) && card_at.bottom() <= LOW,
        "{card} is inside the window: {card_at:?}"
    );
    let [title, middle, buttons] = shown;
    assert!(title.top() >= card_at.top(), "{title:?} in {card_at:?}");
    assert!(
        buttons.bottom() <= card_at.bottom() && buttons.size.height >= px(24.),
        "{buttons:?} in {card_at:?}"
    );
    assert!(
        title.bottom() <= middle.top() + px(3.) && middle.bottom() <= buttons.top() + px(3.),
        "the body stands between them: {title:?} {middle:?} {buttons:?}"
    );
    let painted = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            window
                .painted_quads()
                .iter()
                .map(|quad| quad.bounds)
                .collect::<Vec<_>>()
        })
    };
    let before = painted(cx);
    cx.simulate_event(ScrollEvent {
        position: middle.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-60.))),
        ..Default::default()
    });
    let scrolled = before != painted(cx);
    assert!(scrolled, "the body of {card} scrolls");
    let after = [header, body, footer].map(|part| bounds(cx, part));
    assert_eq!(
        after, shown,
        "the title and the buttons stay where they are"
    );
}

/// A window with no folder open.
fn workspace(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    let options = WorkspaceOptions {
        watch: false,
        persist: false,
        fake_traffic_lights: false,
        chrome: None,
        animate: false,
        first_run: false,
    };
    cx.add_window_view(|window, cx| Workspace::new(None, options, window, cx))
}

fn run(workspace: &Entity<Workspace>, cx: &mut VisualTestContext, command: &str) {
    cx.update(|window, cx| workspace.update(cx, |ws, cx| ws.run_command(command, window, cx)));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

#[gpui_kit::test]
fn a_low_window_keeps_the_buttons(cx: &mut TestAppContext) {
    init(cx);
    let (_, form) = cx.add_window_view(|window, cx| {
        OnlyForm(cx.new(|cx| RunWorkflowDialog::new(long_request(), "main".into(), window, cx)))
    });
    keeps_its_buttons(
        form,
        [
            "github-run",
            "github-run-header",
            "github-run-body",
            "github-run-footer",
        ],
    );

    let (workspace, window) = workspace(cx);
    run(&workspace, window, "glint.mcp.addServer");
    keeps_its_buttons(
        window,
        [
            "mcp-dialog",
            "mcp-dialog-header",
            "mcp-dialog-body",
            "mcp-dialog-footer",
        ],
    );
}

/// The × stands in the card's top right corner, and pressing it leaves what Cancel leaves: no
/// dialog.
#[gpui_kit::test]
fn the_cross_cancels(cx: &mut TestAppContext) {
    init(cx);
    let (workspace, cx) = workspace(cx);
    cx.simulate_resize(size(px(1000.), px(700.)));
    for (command, name, cancel) in [
        ("glint.mcp.addServer", "mcp-dialog", "mcp-dialog-cancel"),
        (
            "glint.github.signIn",
            "github-sign-in",
            "github-sign-in-cancel",
        ),
    ] {
        for way in ["dialog-close", cancel] {
            run(&workspace, cx, command);
            let card = bounds(cx, name);
            let cross = bounds(cx, "dialog-close");
            assert!(
                card.right() - cross.right() <= px(12.) && cross.top() - card.top() <= px(12.),
                "{cross:?} in the corner of {card:?}"
            );
            cx.update(|window, cx| window.click(way, cx));
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            assert!(cx.debug_bounds(name).is_none(), "{way} closes {name}");
        }
    }
}

/// A window with nothing in it but a question.
struct OnlyQuestion(FocusHandle);

impl Render for OnlyQuestion {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .child(ConfirmDialog::new(&self.0, "Delete 'a.rs'?", "Delete").detail("Gone for good."))
    }
}

/// A question is answered by one of its buttons.
#[gpui_kit::test]
fn a_confirmation_has_no_cross(cx: &mut TestAppContext) {
    init(cx);
    let (_, cx) = cx.add_window_view(|_, cx| OnlyQuestion(cx.focus_handle()));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    bounds(cx, "glint-confirm");
    bounds(cx, "glint-confirm-footer");
    assert!(cx.debug_bounds("dialog-close").is_none());
}

/// A form over a window that has buttons of its own.
struct FormOverButtons(Entity<RunWorkflowDialog>);

impl Render for FormOverButtons {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .child(Button::new("under-1").label("Under"))
            .child(self.0.clone())
            .child(Button::new("under-2").label("Under"))
    }
}

/// Presses `key` through a whole round of `dialog` and once more. Every stop is in it, and there
/// are as many as `stops`.
fn goes_round(key: &str, dialog: &FocusHandle, stops: usize, cx: &mut VisualTestContext) {
    let mut seen: Vec<FocusHandle> = Vec::new();
    for press in 0..stops * 2 {
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|window, cx| {
            assert!(dialog.contains_focused(window, cx), "{key} no. {press}");
            seen.extend(window.focused(cx).filter(|stop| !seen.contains(stop)));
        });
    }
    assert_eq!(seen.len(), stops, "{key}");
}

/// Tab and Shift-Tab go through everything a dialog has, also a list, a tick box and the buttons,
/// and never to the window under it.
#[gpui_kit::test]
fn tab_goes_round_in_a_dialog(cx: &mut TestAppContext) {
    init(cx);
    let mut request = long_request();
    let inputs = &mut request.workflow.dispatch.inputs;
    inputs.truncate(3);
    inputs[1].kind = InputKind::Boolean;
    inputs[2].kind = InputKind::Choice;
    inputs[2].options = vec!["one".into(), "two".into()];
    let mut form = None;
    let (_, window) = cx.add_window_view(|window, cx| {
        let dialog = cx.new(|cx| RunWorkflowDialog::new(request, "main".into(), window, cx));
        form = Some(dialog.clone());
        let view = cx.new(|_| FormOverButtons(dialog));
        Root::new(view, window, cx)
    });
    let form = form.expect("the form");
    window.update(|window, cx| {
        window.draw(cx).clear(cx);
        form.update(cx, |form, cx| form.take_focus(window, cx));
        window.draw(cx).clear(cx);
    });
    let dialog = window.update(|_, cx| form.focus_handle(cx));
    // The branch, a text, a tick box, a list, Cancel, Run workflow and the cross.
    goes_round("tab", &dialog, 7, window);
    goes_round("shift-tab", &dialog, 7, window);
}
