//! The version that edits files still draws and runs commands. An editing
//! session belongs to one view in one instance, with only drawing permissions.

use std::time::Duration;

use glint_extension_host::{
    Answer, Api, Button, CallError, EditFile, Event, Extension, ExtensionInfo, HostOptions, Limits,
    Phase, Pointer, Stop,
};
use glint_platform::timing::HANG_GUARD;

use crate::common::{self, App, Folders};

const VIEW: &str = "probe.canvas";

fn editing(folders: &Folders) -> ExtensionInfo {
    ExtensionInfo {
        api: "0.3".into(),
        views: vec![VIEW.into(), "probe.picture".into()],
        editable_views: vec![VIEW.into()],
        ..common::probe(folders)
    }
}

fn open(text: &str) -> Event {
    Event::Opened(EditFile {
        name: "a.view".into(),
        text: text.into(),
        dark: true,
    })
}

fn edit(extension: &Extension, session: u64, event: Event) -> Result<Answer, CallError> {
    extension
        .edit(VIEW, session, event)
        .wait_for(HANG_GUARD)
        .expect("the extension answers before the hang guard")
}

fn pointer(phase: Phase) -> Event {
    Event::Pointer(Pointer {
        phase,
        x: 10.,
        y: 10.,
        button: Button::Left,
        shift: false,
        alt: false,
        control: false,
        command: false,
        clicks: 1,
        units_per_pixel: 1.,
    })
}

fn action(name: &str) -> Event {
    Event::Action(format!("probe.{name}"))
}

#[test]
fn the_new_world_still_draws_but_only_declared_views_can_edit() {
    let app = App::new();
    let folders = common::folders("new_world", "editing");
    let host = common::host(&app, &folders);
    let component = std::fs::read(common::fixture("editing")).unwrap();
    assert_eq!(host.check(&component, "0.3"), Ok(Api::V0_3));
    host.check(&component, "0.2").expect_err("wrong world");
    let extension = host.extension(editing(&folders));
    extension
        .run_command("probe.print", &serde_json::Value::Null)
        .wait()
        .unwrap();
    let picture = extension
        .draw("probe.picture", common::view_file("plain"))
        .wait()
        .unwrap();
    assert!(picture.svg.contains("<svg"));
    for view in ["probe.picture", "probe.unknown"] {
        assert!(matches!(
            extension.edit(view, 1, open("A")).wait(),
            Err(CallError::Refused(_))
        ));
    }
    let answer = edit(&extension, 1, open("A")).unwrap();
    assert_eq!(answer.bounds.width, 200.0);
    assert_eq!(answer.changed.len(), 1);
}

#[test]
fn an_edit_is_as_restricted_as_a_drawing_even_at_start() {
    let app = App::new();
    let folders = common::folders("edit_permissions", "editing");
    app.open_project(&folders.project);
    app.set_download("server", &folders.root);
    let extension = common::host(&app, &folders).extension(editing(&folders));
    let refused = "not permitted: read a.txt while drawing; \
                   not permitted: download server while drawing; none; none; \
                   not permitted: edits outside a command; none; none; \
                   not permitted: opening a file outside a command";
    for event in [open("asked-at-start"), open("asks"), action("asks")] {
        assert_eq!(
            edit(&extension, 1, event).unwrap_err(),
            CallError::Failed(refused.into())
        );
    }
    assert!(app.asked().is_empty());
}

#[test]
fn sessions_end_individually_on_close_and_together_on_a_trap() {
    let app = App::new();
    let folders = common::folders("edit_sessions", "editing");
    let extension = common::host(&app, &folders).extension(editing(&folders));
    let lost = |session| {
        assert_eq!(
            edit(&extension, session, Event::Cancelled).unwrap_err(),
            CallError::SessionLost
        )
    };
    lost(1);
    edit(&extension, 1, open("a")).unwrap();
    edit(&extension, 2, open("ab")).unwrap();
    assert_eq!(
        edit(&extension, 1, action("append")).unwrap().edits[0].start,
        1
    );
    edit(&extension, 1, Event::Closed).unwrap();
    lost(1);
    assert_eq!(
        edit(&extension, 2, action("append")).unwrap().edits[0].start,
        2
    );
    edit(&extension, 1, open("abc")).unwrap();
    assert!(matches!(
        edit(&extension, 1, action("trap")),
        Err(CallError::Stopped {
            stop: Stop::Trap { .. },
            off: false
        })
    ));
    lost(1);
    edit(&extension, 1, open("abc")).unwrap();
    lost(2);
    assert_eq!(
        edit(&extension, 1, action("append")).unwrap().edits[0].start,
        3
    );
}

#[test]
fn a_move_has_less_time_than_an_edit() {
    let defaults = Limits::default();
    assert_eq!(defaults.draw, Duration::from_secs(10));
    assert_eq!(defaults.hook, Duration::from_secs(2));
    let folders = common::folders("edit_limits", "editing");
    let app = App::new();
    let host = common::host_with(
        &app,
        &folders,
        HostOptions {
            limits: Limits {
                hook: Duration::from_millis(50),
                draw: Duration::from_millis(450),
                stops: 10,
                ..defaults
            },
            ..HostOptions::default()
        },
    );
    let extension = host.extension(editing(&folders));
    let limited = |event, stop| {
        assert_eq!(
            edit(&extension, 1, event).unwrap_err(),
            CallError::Stopped { stop, off: false }
        )
    };
    limited(open("loop"), Stop::Time);
    edit(&extension, 1, open("slow")).unwrap();
    // The whole drawing may have to be drawn again after an edit.
    edit(&extension, 1, action("slow")).unwrap();
    edit(&extension, 1, pointer(Phase::Down)).unwrap();
    limited(pointer(Phase::Move), Stop::Time);
    edit(&extension, 1, open("abc")).unwrap();
    limited(action("loop"), Stop::Time);
    edit(&extension, 1, open("abc")).unwrap();
    limited(
        action("memory"),
        Stop::Memory {
            limit: defaults.memory,
        },
    );
}

#[test]
fn invalid_geometry_does_not_reach_the_canvas() {
    let app = App::new();
    let folders = common::folders("edit_geometry", "editing");
    let extension = common::host(&app, &folders).extension(editing(&folders));
    let mut answer = edit(&extension, 1, open("A")).unwrap();
    assert!(answer.is_drawable());
    answer.changed[0].x = f64::INFINITY;
    assert!(!answer.is_drawable());
    answer.changed[0].x = 0.;
    answer.bounds.width = -1.;
    assert!(!answer.is_drawable());
    answer.bounds.width = 10.;
    answer.marks.push(glint_extension_host::Mark::Handle(
        glint_extension_host::Point { x: f64::NAN, y: 0. },
    ));
    assert!(!answer.is_drawable());
}

#[test]
fn random_tabs_queue_events_against_their_own_text() {
    use glint_platform::seeds;

    let folders = common::folders("random_edit_sessions", "editing");
    let app = App::new();
    let host = common::host(&app, &folders);
    seeds::run(
        env!("CARGO_PKG_NAME"),
        "random_tabs_queue_events_against_their_own_text",
        seeds::DEFAULT_ITERATIONS,
        |rng| {
            let extension = host.extension(editing(&folders));
            let mut tabs: [Option<String>; 3] = [None, None, None];
            let mut pending = Vec::new();
            let mut steps = Vec::new();
            for _ in 0..30 {
                let index = rng.below(tabs.len());
                let tab = &mut tabs[index];
                let text = "é".repeat(rng.below(8));
                let (event, expected) = match (rng.below(5), tab.as_mut()) {
                    (0, _) | (_, None) => {
                        *tab = Some(text.clone());
                        (open(&text), None)
                    }
                    (1, Some(_)) => {
                        *tab = None;
                        (Event::Closed, None)
                    }
                    (2, Some(old)) => {
                        old.clone_from(&text);
                        (Event::TextChanged(text), None)
                    }
                    (_, Some(old)) => {
                        let start = u64::try_from(old.len()).unwrap();
                        old.push('!');
                        (action("append"), Some(start))
                    }
                };
                steps.push((index, event.clone()));
                let reply = extension.edit(VIEW, u64::try_from(index).unwrap(), event);
                pending.push((reply, expected));
            }
            // Queue all the input before awaiting any output. Every answer must
            // apply to its own place in that sequence, even when a tab reopens.
            for (mut reply, expected) in pending {
                let answer = reply.wait_for(HANG_GUARD).unwrap().unwrap();
                assert_eq!(
                    answer.edits.first().map(|edit| edit.start),
                    expected,
                    "{steps:?}"
                );
            }
        },
    );
}

#[test]
fn a_revoked_tab_cannot_deliver_its_document() {
    let app = App::new();
    let folders = common::folders("revoked_view", "editing");
    let host = common::host(&app, &folders);
    let extension = host.extension(editing(&folders));
    let refused = extension
        .edit_while(VIEW, 1, open("private"), || false)
        .wait();
    assert!(matches!(refused, Err(CallError::Refused(_))));
    assert!(matches!(
        edit(&extension, 1, action("append")),
        Err(CallError::SessionLost)
    ));
}

#[test]
fn a_tab_revoked_during_compilation_keeps_its_text() {
    let app = App::new();
    let folders = common::folders("revoked_during_start", "editing");
    let host = common::host(&app, &folders);
    let extension = host.extension(editing(&folders));
    let first = std::sync::atomic::AtomicBool::new(true);
    let refused = extension
        .edit_while(VIEW, 1, open("private"), move || {
            first.swap(false, std::sync::atomic::Ordering::SeqCst)
        })
        .wait();
    assert!(matches!(refused, Err(CallError::Refused(_))));
    assert!(matches!(
        edit(&extension, 1, action("append")),
        Err(CallError::SessionLost)
    ));
}

#[test]
fn only_a_clipboard_gesture_can_write_the_clipboard() {
    let app = App::new();
    let folders = common::folders("clipboard", "editing");
    let host = common::host(&app, &folders);
    let extension = host.extension(editing(&folders));
    edit(&extension, 1, open("A")).unwrap();
    for event in [Event::Copy, Event::Cut] {
        let reply = edit(&extension, 1, event).unwrap();
        assert_eq!(reply.clipboard.as_deref(), Some("selection"));
    }
    let paste = glint_extension_host::Paste {
        text: "abc".into(),
        at: glint_extension_host::Point { x: 20., y: 34. },
    };
    let reply = edit(&extension, 1, Event::Paste(paste)).unwrap();
    assert_eq!(reply.edits[0].text, "abc");
    assert!(matches!(
        edit(&extension, 1, action("steal")),
        Err(CallError::Unusable(_))
    ));
}
