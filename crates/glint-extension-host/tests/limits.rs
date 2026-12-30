//! A loop is stopped at its time and an allocation beyond 256 MB is stopped; waiting for the person
//! and a download inside a hook are not counted, and the deadline is set afresh after them; the
//! third stop in ten minutes leaves the extension off.

use crate::common;

use std::time::{Duration, Instant};

use common::App;
use glint_extension_host::{CallError, Extension, HostOptions, Limits, Reply, Stop};
use glint_platform::timing::HANG_GUARD;
use serde_json::{Value, json};

/// The answer, or a failure when none comes within the hang guard.
fn answer<T>(mut reply: Reply<T>) -> Result<T, CallError> {
    reply
        .wait_for(HANG_GUARD)
        .expect("the extension answers, or is stopped, before the hang guard")
}

/// Glint's options with `limit` for a hook and a command. The limit is what these tests
/// are about, so it is short; it is not a hang guard.
fn limited(limit: Duration) -> HostOptions {
    HostOptions {
        limits: Limits {
            hook: limit,
            command: limit,
            ..Limits::default()
        },
        ..HostOptions::default()
    }
}

/// What the probe's endless loop ends with.
fn looped(probe: &Extension) -> CallError {
    answer(probe.run_command("probe.loop", &Value::Null)).expect_err("a loop is stopped")
}

/// A stop at the time limit, which leaves the extension off or not.
fn out_of_time(off: bool) -> CallError {
    CallError::Stopped {
        stop: Stop::Time,
        off,
    }
}

#[test]
fn three_stops_in_ten_minutes_leave_it_off() {
    let folders = common::folders("three_stops_in_ten_minutes", "probe");
    let app = App::new();
    let mut options = limited(Duration::from_millis(100));
    let host = common::host_with(&app, &folders, options.clone());
    let probe = host.extension(common::probe(&folders));
    let first = looped(&probe);
    assert_eq!(first, out_of_time(false));
    assert_eq!(
        first.sentence("Lua Tools"),
        "The Lua Tools extension stopped: it ran past its time."
    );
    answer(probe.run_command("probe.print", &Value::Null)).expect("it starts again");
    assert_eq!(looped(&probe), out_of_time(false));
    let third = looped(&probe);
    assert_eq!(third, out_of_time(true));
    assert_eq!(
        third.sentence("Lua Tools"),
        "The Lua Tools extension stopped: it ran past its time. It stopped three times in ten \
         minutes and stays off until Glint restarts."
    );

    // Every call is refused then, and nothing runs for it.
    assert!(probe.is_off());
    let off = answer(probe.run_command("probe.print", &Value::Null)).expect_err("off");
    assert_eq!(off, CallError::Off);
    assert_eq!(
        off.sentence("Probe"),
        "The Probe extension is off until Glint restarts: it stopped three times in ten minutes."
    );
    assert_eq!(
        answer(probe.workspace_configuration("probe", &folders.project)),
        Err(CallError::Off)
    );

    // Older stops do not count: every one is out of a window of no length.
    options.limits.stop_window = Duration::ZERO;
    let host = common::host_with(&app, &folders, options);
    let probe = host.extension(common::probe(&folders));
    for _ in 0..4 {
        assert_eq!(looped(&probe), out_of_time(false));
    }
    assert!(!probe.is_off());
}

#[test]
fn an_allocation_beyond_256_mb_is_stopped() {
    let folders = common::folders("an_allocation_beyond_256_mb_is_stopped", "probe");
    let app = App::new();
    let host = common::host(&app, &folders);
    let probe = host.extension(common::probe(&folders));
    answer(probe.run_command("probe.alloc", &json!(["200"]))).expect("200 MB is under the limit");
    let error =
        answer(probe.run_command("probe.alloc", &json!(["300"]))).expect_err("300 MB is over it");
    assert_eq!(
        error,
        CallError::Stopped {
            stop: Stop::Memory {
                limit: 256 * 1024 * 1024
            },
            off: false
        }
    );
    assert_eq!(
        error.sentence("Probe"),
        "The Probe extension stopped: it used more than 256 MB of memory."
    );
}

/// Time passes here only when the test moves it, and whenever the extension waits for the
/// person or a download the app moves it a minute on, as if they took their time.
#[test]
fn a_wait_is_not_counted_and_the_deadline_starts_afresh() {
    let folders = common::folders("a_wait_is_not_counted", "probe");
    let app = App::new();
    let server = common::program(&folders.root.join("bin").join("probe-server"));
    app.set_program("probe-server", &server);
    app.set_download("server", &folders.root.join("downloads"));
    // 50 ticks of 10 ms.
    let limit = Duration::from_millis(500);
    let host = common::host_with(
        &app,
        &folders,
        HostOptions {
            manual_clock: true,
            ..limited(limit)
        },
    );
    let clock = host.manual_clock().expect("a manual clock");
    let hand = clock.clone();
    app.while_waiting(move || hand.advance(Duration::from_secs(60)));
    let probe = host.extension(common::probe(&folders));

    for (hook, said) in [("wait", "waited"), ("download-wait", "downloaded")] {
        let command = answer(probe.language_server_command(hook, &folders.project))
            .expect("a minute of waiting is not the hook's time");
        assert_eq!(command.program, server);
        assert!(app.lines().contains(&said.to_string()), "{said}");
    }

    let mut reply = probe.run_command("probe.notify-then-loop", &Value::Null);
    let waits = |app: &App| app.lines().iter().filter(|line| *line == "waited").count();
    let started = Instant::now();
    while waits(&app) < 2 {
        if let Some(answer) = reply.try_take() {
            panic!("the call ended before the probe went on after its wait: {answer:?}");
        }
        assert!(started.elapsed() < HANG_GUARD, "the probe never waited");
        std::thread::yield_now();
    }
    // The wait moved the clock a minute on. Had it counted, the loop after it would stop
    // at once; it runs its whole time instead.
    let mut moved = 0u32;
    let error = loop {
        if let Some(answer) = reply.try_take() {
            break answer.expect_err("the loop is stopped");
        }
        assert!(started.elapsed() < HANG_GUARD, "the loop was never stopped");
        clock.advance(Duration::from_millis(10));
        moved += 1;
        std::thread::yield_now();
    };
    assert_eq!(error, out_of_time(false));
    assert!(
        moved >= 50,
        "stopped after {moved} ticks of its own running; it has 50"
    );
}
