//! "Let agents use this PC" in a window: a real host of this process, told by one switch.

extern crate gpui_kit as gpui;

use glint_app::hosting;
use glint_app::workspace::Workspace;
use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

use super::common::{self, Project, click, keys, options, run, until};

/// The code the page shows.
fn code(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, cx| {
        let page = workspace.read(cx).host_page().expect("the page");
        let code = page.read(cx).hosting().code.clone();
        code.map(|(code, _)| code)
    })
}

/// What the settings say of hosting, and of going on after Glint is closed.
fn written(cx: &mut VisualTestContext) -> [Option<Value>; 2] {
    let user = glint_settings::settings::LayerKind::User;
    ["glint.host.enabled", "glint.host.background"]
        .map(|key| cx.update(|_, cx| glint_base::config::layer_value(user, key, cx)))
}

/// The switch turns on the host and running after Glint is closed, and shows a code with no other
/// press. Off, it ends all three.
#[gpui_kit::test]
fn one_switch_does_it(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let project = Project::rust();
    let (workspace, cx) = common::window(Some(project.root()), options(), cx);
    let folder = project.path("projects");
    let settings = json!({"glint.host.port": 0, "glint.host.folder": folder});
    common::settings(&settings.to_string(), cx);
    cx.update(|_, cx| hosting::use_alone(cx));
    run("glint.host.toggle", &workspace, cx);
    assert_eq!(code(&workspace, cx), None);
    assert!(glint_base::link::host().is_none());

    click("host-switch", cx);
    assert_eq!(written(cx), [Some(json!(true)), Some(json!(true))]);
    until(cx, "the code", |cx| code(&workspace, cx).is_some());
    let shown = code(&workspace, cx).expect("the code");
    assert_eq!(shown.len(), 6);
    let host = glint_base::link::host().expect("the host");
    assert_eq!(host.code().map(|(code, _)| code), Some(shown));
    drop(host);

    click("host-switch", cx);
    assert_eq!(written(cx), [Some(json!(false)), Some(json!(false))]);
    until(cx, "the host stopped", |cx| {
        cx.run_until_parked();
        glint_base::link::host().is_none() && code(&workspace, cx).is_none()
    });
    keys("escape", cx);
    assert!(cx.update(|_, cx| workspace.read(cx).host_page().is_none()));
}
