//! From the extension folder to the status bar and a tab, using the SDK sample.
use crate::common::{self, Project, click, run, settings, until};
use glint_app::workspace::Workspace;
use glint_base::{command_hub::CommandHub, extensions};
use glint_tabs::items::extension_panel::PanelItem;
use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use std::path::PathBuf;

#[cfg(unix)]
mod live;

struct Installed(PathBuf);

impl Installed {
    fn new(name: &str) -> Self {
        Self(glint_platform::temp::run_dir("extension-panels").join(name))
    }
    fn root(&self) -> PathBuf {
        self.0.join("installed")
    }
    fn add(&self, id: &str) {
        self.add_command(id, &format!("{id}.show"));
    }
    fn add_command(&self, id: &str, command: &str) {
        let source = self.0.join(id);
        std::fs::create_dir_all(&source).expect("a source folder");
        let example = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../infra/extensions-registry/examples/panel");
        let mut manifest: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(example.join("glint-extension.json"))
                .expect("the example manifest"),
        )
        .expect("json");
        manifest["id"] = id.into();
        manifest["contributes"]["panels"][0]["id"] = command.into();
        // The checkout carries the preceding release's version up to release day.
        manifest["glint"] = concat!(">=", env!("CARGO_PKG_VERSION")).into();
        std::fs::write(source.join("glint-extension.json"), manifest.to_string())
            .expect("manifest");
        let module = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../glint-extension-host/tests/fixtures/example-panel.wasm");
        std::fs::copy(module, source.join("extension.wasm")).expect("the sample component");
        glint_extensions::glint::link_folder(&source, &self.root(), &extensions::host())
            .expect("a verified component");
    }
    fn read(&self, cx: &mut VisualTestContext) {
        cx.update(|_, cx| extensions::set_glint_extensions_dir(self.root(), cx));
        common::settle(cx);
    }
    fn add_clock(&self) {
        self.add_probe(&["chats"]);
    }
    fn add_probe(&self, sources: &[&str]) {
        let source = self.0.join("probe");
        std::fs::create_dir_all(&source).expect("a source folder");
        let manifest = serde_json::json!({
            "id":"probe","name":"Timers","version":"0.1.0",
            "publisher":"glint","license":"Apache-2.0","description":"A clock.",
            "repository":"https://github.com/glinthq/extensions","glint":">=0.5.0",
            "code":{"api":"0.2","wasm":"extension.wasm"},
            "contributes":{"panels":[
                {"id":"probe.clock","title":"Clock","access":["storage","notifications"]},
                {"id":"probe.error","title":"Failure"},
                {"id":"probe.sources","title":"Sources","access":sources},
                {"id":"probe.counter","title":"Counter","statusBar":true},
                {"id":"probe.crash","title":"Trap"},
                {"id":"probe.answers","title":"Questions","access":["chats","reply"]},
                {"id":"probe.inbox","title":"Inbox","access":["chats","reply"]}
            ]}
        });
        std::fs::write(source.join("glint-extension.json"), manifest.to_string())
            .expect("manifest");
        let module = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../glint-extension-host/tests/fixtures/panel.wasm");
        std::fs::copy(module, source.join("extension.wasm")).expect("the clock component");
        glint_extensions::glint::link_folder(&source, &self.root(), &extensions::host())
            .expect("a verified component");
    }
}
impl Drop for Installed {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn tabs(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<Entity<PanelItem>> {
    ws.read_with(cx, |ws, cx| ws.items_of::<PanelItem>(cx))
}
fn command(id: &str, cx: &mut VisualTestContext) -> bool {
    cx.update(|_, cx| {
        cx.global::<CommandHub>()
            .extension_commands()
            .iter()
            .any(|cmd| cmd.id == id)
    })
}
fn wait_for_view(tab: &Entity<PanelItem>, cx: &mut VisualTestContext) {
    until(cx, "the example draws", |cx| {
        tab.read_with(cx, |tab, cx| {
            assert_eq!(tab.error(cx), None);
            tab.view(cx).is_some()
        })
    });
}

#[gpui_kit::test]
fn panel_controls_are_commands_and_the_grant_identifies_the_recipient(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let project = Project::new(&[]);
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    let installed = Installed::new("recipient");
    installed.add("meters");
    installed.add("activity");
    installed.read(cx);
    common::trust(&ws, cx);
    run("meters.show", &ws, cx);
    common::frame(cx);
    assert!(cx.debug_bounds("extension-panel-source-meters").is_some());
    assert!(cx.debug_bounds("extension-panel-source-activity").is_none());
    for id in [
        "glint.extensions.refreshPanel",
        "glint.extensions.undoPanelReply",
    ] {
        assert!(
            cx.update(|_, cx| cx.global::<CommandHub>().action(id).is_some()),
            "{id}"
        );
    }
}

#[gpui_kit::test]
fn failed_updates_withdraw_the_count_and_notify_once(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let project = Project::new(&[]);
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    let installed = Installed::new("status");
    installed.add_clock();
    installed.read(cx);
    common::trust(&ws, cx);
    run("probe.counter", &ws, cx);
    let tab = tabs(&ws, cx).remove(0);
    wait_for_view(&tab, cx);
    let count = |cx: &mut VisualTestContext| {
        tab.read_with(cx, |t, cx| t.view(cx).is_some_and(|v| v.status.is_some()))
    };
    assert!(count(cx));
    click("extension-panel-refresh", cx);
    until(cx, "an invalid response", |cx| {
        tab.read_with(cx, |t, cx| t.error(cx).is_some())
    });
    assert!(!count(cx), "do not keep a stale zero in the status bar");
    let notices = |cx: &mut VisualTestContext| {
        ws.read_with(cx, |w, _| {
            w.notifications()
                .entries()
                .iter()
                .filter(|n| n.notification.title.contains("Timers"))
                .count()
        })
    };
    assert_eq!(notices(cx), 1);
    click("extension-panel-refresh", cx);
    run("probe.counter", &ws, cx);
    until(cx, "a valid update again", |cx| count(cx));
    assert_eq!(notices(cx), 1);
}

#[gpui_kit::test]
fn escape_closes_a_panel_menu_and_only_a_choice_reaches_the_guest(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let project = Project::new(&[]);
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    let installed = Installed::new("menu");
    installed.add_clock();
    installed.read(cx);
    common::trust(&ws, cx);
    run("probe.sources", &ws, cx);
    click("extension-panel-grant", cx);
    let tab = tabs(&ws, cx).remove(0);
    wait_for_view(&tab, cx);
    let event = |cx: &mut VisualTestContext| {
        tab.read_with(cx, |it, cx| {
            it.view(cx).expect("loaded").memory["event"].clone()
        })
    };
    let show = |cx: &mut VisualTestContext| {
        click("extension-action--order", cx);
        common::frame(cx);
        assert!(
            cx.debug_bounds("menu-content 0").is_some(),
            "the panel menu opens"
        );
    };
    show(cx);
    common::keys("escape", cx);
    common::frame(cx);
    assert!(cx.debug_bounds("menu-content 0").is_none());
    assert_ne!(event(cx)["type"], "action");
    show(cx);
    let row = cx.debug_bounds("menu-content 0").expect("the option");
    cx.simulate_click(row.center(), gpui_kit::Modifiers::none());
    until(cx, "the chosen option", |cx| event(cx)["type"] == "action");
    assert_eq!(
        event(cx),
        serde_json::json!({"type":"action","owner":"","id":"order","option":"recent"})
    );
}

#[gpui_kit::test]
fn installed_panels_coexist_and_disappear_with_their_extension(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let project = Project::new(&[]);
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    let installed = Installed::new("coexist");
    assert!(!command("meters.show", cx));
    installed.add("meters");
    installed.add("activity");
    installed.read(cx);
    assert!(command("meters.show", cx));
    assert!(
        tabs(&ws, cx).is_empty(),
        "an install never takes the keyboard"
    );
    run("meters.show", &ws, cx);
    assert!(tabs(&ws, cx).is_empty(), "trust comes first");
    common::trust(&ws, cx);
    run("meters.show", &ws, cx);
    let first = tabs(&ws, cx).remove(0);
    assert!(
        first.read_with(cx, |t, cx| t.view(cx).is_none()),
        "data needs a grant"
    );
    click("extension-panel-grant", cx);
    wait_for_view(&first, cx);
    run("meters.show", &ws, cx);
    assert_eq!(tabs(&ws, cx), [first]);
    run("activity.show", &ws, cx);
    assert_eq!(tabs(&ws, cx).len(), 2);
    settings(r#"{"glint.extensions.disabled":["meters"]}"#, cx);
    assert!(!command("meters.show", cx));
    let active = tabs(&ws, cx);
    assert_eq!(active.len(), 1);
    assert_eq!(
        active[0].read_with(cx, |tab, _| tab.id().to_owned()),
        "activity.show"
    );
    glint_extensions::glint::uninstall("activity", &installed.root()).expect("uninstall");
    installed.read(cx);
    assert!(tabs(&ws, cx).is_empty());
    assert!(!command("activity.show", cx));
}

#[gpui_kit::test]
fn a_reserved_command_never_gets_a_panel_status_button(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let project = Project::new(&[]);
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    let installed = Installed::new("collision");
    installed.add_command("glint", "glint.agent.newChat");
    installed.read(cx);
    common::trust(&ws, cx);
    assert!(!command("glint.agent.newChat", cx));
    common::frame(cx);
    assert!(
        cx.debug_bounds("extension-status-glint.agent.newChat")
            .is_none(),
        "a status item must never dispatch a built-in action"
    );
}

#[gpui_kit::test]
fn a_panel_cannot_replace_state_it_failed_to_read(cx: &mut TestAppContext) {
    use glint_base::panel::StateFile;
    cx.executor().allow_parking();
    let project = Project::new(&[]);
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    let installed = Installed::new("failed-state");
    installed.add_clock();
    let file = StateFile::new(&installed.0, "probe", "probe.clock").expect("the clock's data");
    file.save(&serde_json::json!({"count":42}))
        .expect("an initial state");
    let path = installed
        .0
        .join("panel-state")
        .join("probe")
        .read_dir()
        .expect("a folder")
        .next()
        .expect("a panel path")
        .expect("path")
        .path()
        .join("state.json");
    std::fs::write(&path, br#"{"count":42"#).expect("partial data");
    installed.read(cx);
    common::trust(&ws, cx);
    run("probe.clock", &ws, cx);
    click("extension-panel-grant", cx);
    let tab = tabs(&ws, cx).remove(0);
    until(cx, "the failure is visible", |cx| {
        tab.read_with(cx, |t, cx| t.error(cx).is_some() || t.view(cx).is_some())
    });
    assert!(tab.read_with(cx, |t, cx| t.error(cx).is_some() && t.view(cx).is_none()));
    assert_eq!(
        std::fs::read_to_string(&path).expect("kept"),
        r#"{"count":42"#
    );
    file.save(&serde_json::json!({"count":42}))
        .expect("repaired");
    run("probe.clock", &ws, cx);
    until(cx, "the restored value", |cx| {
        tab.read_with(cx, |t, cx| {
            t.error(cx).is_none() && t.view(cx).is_some_and(|v| v.title == "Count 42")
        })
    });
}

#[gpui_kit::test]
fn smart_mode_off_withdraws_access_and_the_tab(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let project = Project::new(&[]);
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    let installed = Installed::new("smart");
    installed.add("activity");
    installed.read(cx);
    common::trust(&ws, cx);
    run("activity.show", &ws, cx);
    click("extension-panel-grant", cx);
    let tab = tabs(&ws, cx).remove(0);
    wait_for_view(&tab, cx);
    settings(r#"{"glint.smartMode":false}"#, cx);
    assert!(tabs(&ws, cx).is_empty());
    run("activity.show", &ws, cx);
    assert!(tabs(&ws, cx).is_empty());
}

#[gpui_kit::test]
fn a_timer_updates_only_its_panel_and_reopens_from_the_last_save(cx: &mut TestAppContext) {
    use glint_base::panel::StateFile;
    use std::time::Duration;
    cx.executor().allow_parking();
    let project = Project::new(&[]);
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    let installed = Installed::new("timer");
    installed.add_clock();
    installed.read(cx);
    common::trust(&ws, cx);
    run("probe.clock", &ws, cx);
    click("extension-panel-grant", cx);
    let tab = tabs(&ws, cx).remove(0);
    wait_for_view(&tab, cx);
    click("extension-action--start", cx);
    until(cx, "the clock has a timer", |cx| {
        tab.read_with(cx, |tab, cx| {
            tab.view(cx).is_some_and(|v| v.wake_at.is_some())
        })
    });
    run("probe.error", &ws, cx);
    let failed = tabs(&ws, cx)
        .into_iter()
        .find(|other| other != &tab)
        .expect("an independent tab");
    until(cx, "only the second panel failed", |cx| {
        failed.read_with(cx, |item, cx| {
            item.view(cx).is_none()
                && item
                    .error(cx)
                    .is_some_and(|s| s.contains("different data source"))
        })
    });
    cx.executor().advance_clock(Duration::from_secs(70));
    let saved = StateFile::new(&installed.0, "probe", "probe.clock").expect("clock state");
    until(cx, "the timer fired and saved its result", |_| {
        saved.read().is_ok_and(|s| s["count"] == 1)
    });
    assert!(tab.read_with(cx, |t, cx| {
        t.error(cx).is_none()
            && t.view(cx)
                .is_some_and(|v| v.title == "Count 1" && v.wake_at.is_none())
    }));
    let notice = common::notification("Timers", &ws, cx);
    assert_eq!(notice.message.as_deref(), Some("Timer fired"));
    settings(r#"{"glint.extensions.disabled":["probe"]}"#, cx);
    assert!(tabs(&ws, cx).is_empty());
    settings("{}", cx);
    run("probe.clock", &ws, cx);
    let back = tabs(&ws, cx).remove(0);
    assert_ne!(back, tab);
    assert!(back.read_with(cx, |it, cx| it.view(cx).is_none()));
    click("extension-panel-grant", cx);
    wait_for_view(&back, cx);
    assert!(back.read_with(cx, |it, cx| {
        it.view(cx).is_some_and(|v| v.title == "Count 1")
    }));
}

#[gpui_kit::test]
fn project_disable_withdraws_the_tab_when_another_project_owns_settings(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let project = Project::new(&[]);
    let other = Project::new(&[]);
    let (ws, cx) = common::window(Some(project.root()), common::options(), cx);
    let installed = Installed::new("project-disable");
    installed.add("meters");
    installed.read(cx);
    common::trust(&ws, cx);
    run("meters.show", &ws, cx);
    click("extension-panel-grant", cx);
    let tab = tabs(&ws, cx).remove(0);
    wait_for_view(&tab, cx);
    cx.update(|_, cx| {
        glint_base::config::set_project_root(Some(other.root()), cx);
        glint_base::config::write_project_setting(
            project.root(),
            "glint.extensions.disabled",
            serde_json::json!(["meters"]),
            cx,
        )
        .expect("only this project");
        extensions::disabled_changed(cx);
    });
    common::settle(cx);
    assert!(
        tabs(&ws, cx).is_empty(),
        "a project switch must not lose a local disable"
    );
    assert!(command("meters.show", cx), "still enabled elsewhere");
}
