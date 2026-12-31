//! A component for API 0.2 draws a file; one for 0.1 runs beside it as before. A drawing past its
//! time, its memory or the largest picture is stopped, and the next one works. While it draws an
//! extension gets nothing but the file's text.

use crate::common;

use std::time::Duration;

use common::{App, view_file};
use glint_extension_host::{
    Api, CallError, Extension, Host, HostOptions, Level, Limits, Picture, Stop,
};
use glint_platform::timing::HANG_GUARD;
use serde_json::Value;

/// The drawing of a file with `text`.
fn draw(extension: &Extension, text: &str) -> Result<Picture, CallError> {
    extension
        .draw("probe.picture", view_file(text))
        .wait_for(HANG_GUARD)
        .expect("the extension answers, or is stopped, before the hang guard")
}

#[test]
fn each_api_runs() {
    let app = App::new();
    let newer = common::folders("each_api_runs_0_2", "views");
    let host = common::host(&app, &newer);
    let wasm = std::fs::read(common::fixture("views")).expect("component");
    assert_eq!(host.check(&wasm, "0.2"), Ok(Api::V0_2));
    host.check(&wasm, "0.1")
        .expect_err("a manifest that says another API than the component's");

    let views = host.extension(common::views(&newer));
    let picture = draw(&views, "fill red").expect("a picture");
    assert!(
        picture.svg.starts_with("<svg") && picture.svg.contains(r#"fill="red""#),
        "{picture:?}"
    );
    assert!(app.has_line(Level::Info, "draw probe.picture a.view dark true: fill red"));
    let failed = draw(&views, "half a dra").expect_err("not a drawing");
    assert_eq!(
        failed,
        CallError::Failed("This is not a drawing: half a dra".into())
    );
    views
        .run_command("probe.print", &Value::Null)
        .wait()
        .expect("0.2 has the calls of 0.1");
    assert!(app.has_line(Level::Info, "ran probe.print"));
    let unknown = views.draw("probe.other", view_file("fill red")).wait();
    assert_eq!(
        unknown,
        Err(CallError::Refused(
            "The Views extension has no view probe.other.".into()
        ))
    );

    // One built for 0.1, in the same Glint.
    let older = common::folders("each_api_runs_0_1", "probe");
    let host: Host = common::host(&app, &older);
    let mut info = common::probe(&older);
    info.views = vec!["probe.picture".into()];
    let probe = host.extension(info);
    probe
        .run_command("probe.print", &Value::Null)
        .wait()
        .expect("the probe runs as before");
    assert!(app.has_line(Level::Info, "hello from the extension"));
    assert_eq!(
        draw(&probe, "fill red"),
        Err(CallError::Refused(
            "The Probe extension has no view probe.picture.".into()
        ))
    );
}

#[test]
fn limits_hold() {
    let glints = Limits::default();
    assert_eq!(glints.draw, Duration::from_secs(10));
    assert_eq!(glints.memory, 256 * 1024 * 1024);

    let folders = common::folders("view_limits_hold", "views");
    let app = App::new();
    // The limit is what this test is about, so it is short; the others stay, which shows that a
    // drawing has one of its own.
    let host = common::host_with(
        &app,
        &folders,
        HostOptions {
            limits: Limits {
                draw: Duration::from_millis(300),
                stops: 10,
                ..glints
            },
            ..HostOptions::default()
        },
    );
    let views = host.extension(common::views(&folders));
    let works = |after: &str| {
        draw(&views, "fill red").unwrap_or_else(|error| panic!("after {after}: {error}"));
    };
    let stopped = |stop| Err(CallError::Stopped { stop, off: false });
    assert_eq!(draw(&views, "loop"), stopped(Stop::Time));
    works("a loop");
    assert_eq!(
        draw(&views, "alloc 300"),
        stopped(Stop::Memory {
            limit: 256 * 1024 * 1024
        })
    );
    works("an allocation");
    assert!(matches!(
        draw(&views, "trap"),
        Err(CallError::Stopped {
            stop: Stop::Trap { .. },
            ..
        })
    ));
    works("a crash");
}

#[test]
fn a_picture_has_a_largest_size() {
    let folders = common::folders("a_picture_has_a_largest_size", "views");
    let host = common::host(&App::new(), &folders);
    let views = host.extension(common::views(&folders));
    draw(&views, "large 31").expect("31 MB is under the limit");
    assert_eq!(
        draw(&views, "large 32"),
        Err(CallError::Unusable(
            "The Views extension gave a picture larger than 32 MB, the most Glint shows.".into()
        ))
    );
    assert!(!views.is_off());
    draw(&views, "fill red").expect("the next one works");
}

#[test]
fn a_drawing_gets_only_the_text() {
    let folders = common::folders("a_drawing_gets_only_the_text", "views");
    let app = App::new();
    app.open_project(&folders.project);
    app.set_download("server", &folders.root);
    let host = common::host(&app, &folders);
    let views = host.extension(common::views(&folders));
    // Also when it asks as it starts, which its first drawing makes it do.
    for when in ["asked-at-start", "asks"] {
        let Err(CallError::Failed(said)) = draw(&views, when) else {
            panic!("it says what it was refused");
        };
        assert_eq!(
            said,
            "not permitted: read a.txt while drawing; \
             not permitted: download server while drawing; none; none; \
             not permitted: edits outside a command; none; none; \
             not permitted: opening a file outside a command",
            "{when}"
        );
    }
    assert_eq!(app.asked(), Vec::new(), "the app is asked for nothing");
}
