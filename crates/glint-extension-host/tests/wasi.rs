//! A `wasm32-wasip2` guest that prints loads and its lines are in the extension's log; its
//! environment and arguments are empty, there are no folders, and the clocks and random are real.
//! One that imports sockets is in `versions.rs`.

use crate::common;

use glint_extension_host::Level;
use serde_json::Value;

#[test]
fn a_component_gets_a_log_and_clocks_and_nothing_else() {
    let folders = common::folders("a_component_gets_a_log_and_clocks", "probe");
    let app = common::App::new();
    let host = common::host(&app, &folders);
    let probe = host.extension(common::probe(&folders));
    for command in ["probe.print", "probe.wasi"] {
        probe
            .run_command(command, &Value::Null)
            .wait()
            .expect(command);
    }
    for (level, line) in [
        // What it prints, and what it prints as an error.
        (Level::Info, "hello from the extension"),
        (Level::Warning, "a warning from the extension"),
        // The host gives no working folder (`initial-cwd` is none); wasi-libc then says
        // `/`, where there is still nothing to open.
        (
            Level::Info,
            "env 0 args 0 cwd true file refused clock true slept true map 1",
        ),
    ] {
        assert!(app.has_line(level, line), "{line}: {:?}", app.lines());
    }
}
