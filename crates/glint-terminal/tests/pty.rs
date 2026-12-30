//! PTY smoke tests: real shells, real pseudo-terminals.
//!
//! The shells are Unix ones (`/bin/sh -c …`, a login shell that knows `printf`), so
//! the tests run on macOS and Linux.

#![cfg(unix)]

use std::time::{Duration, Instant};

use glint_platform::timing::HANG_GUARD;
use glint_terminal::{GridSize, Scroll, ShellCommand, SpawnOptions, Terminal, TerminalEvent};

/// Pumps events until `done` returns true or the timeout expires. Returns the visible text.
fn wait_until(term: &mut Terminal, mut done: impl FnMut(&mut Terminal, &str) -> bool) -> String {
    let started = Instant::now();
    loop {
        term.pump_events();
        let text = term.visible_text();
        if done(term, &text) {
            return text;
        }
        assert!(
            started.elapsed() < HANG_GUARD,
            "timed out; screen:\n{text}\n(exited: {})",
            term.has_exited()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn shell_command(script: &str) -> SpawnOptions {
    SpawnOptions {
        shell: Some(ShellCommand::new("/bin/sh", ["-c", script])),
        size: GridSize::new(80, 24),
        ..SpawnOptions::default()
    }
}

/// The user's real login shell (`shell: None`) runs a command typed into it.
#[test]
fn login_shell_runs_printf() {
    let mut term = Terminal::spawn(SpawnOptions {
        size: GridSize::new(100, 30),
        ..SpawnOptions::default()
    })
    .expect("spawn login shell");
    assert!(term.child_pid().is_some());
    // The echoed command line contains `glint-%s`, only the output contains `glint-ok`.
    term.input(&b"printf 'glint-%s\\n' ok\r"[..]);
    let text = wait_until(&mut term, |_, text| text.contains("glint-ok"));
    assert!(text.contains("glint-ok"));
    term.input(&b"exit\r"[..]);
    wait_until(&mut term, |t, _| t.has_exited());
}

/// What a program printed last is on the screen when its exit is reported, with its code, and a
/// program that is not there is an error that names it.
#[test]
fn a_program_prints_and_exits_or_says_why_it_did_not_start() {
    for (script, code) in [("printf glint-ok", 0), ("printf glint-ok; exit 3", 3)] {
        let mut term = Terminal::spawn(shell_command(script)).expect("spawn sh");
        let mut events = Vec::new();
        let started = Instant::now();
        while !term.has_exited() {
            assert!(started.elapsed() < HANG_GUARD, "timed out: {script}");
            events.extend(term.pump_events());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(term.visible_text(), "glint-ok", "{script}");
        assert_eq!(term.exit_code(), Some(code), "{script}");
        let exits = events
            .iter()
            .filter(|event| matches!(event, TerminalEvent::Exited(_)));
        assert!(exits.eq([&TerminalEvent::Exited(Some(code))]), "{events:?}");
        // Writing after exit is harmless.
        term.input(&b"ignored"[..]);
    }
    let none = Terminal::spawn(SpawnOptions {
        shell: Some(ShellCommand::new("/nonexistent/glint-shell", ["-l"])),
        ..SpawnOptions::default()
    });
    let error = none.expect_err("no such program").to_string();
    assert!(error.contains("/nonexistent/glint-shell"), "{error}");
}

/// The child sees the terminal's variables, those it is given over them, its folder and the
/// window's size, also after a change.
#[test]
fn the_child_gets_its_environment_folder_and_size() {
    let dir = std::env::temp_dir().canonicalize().expect("temp dir");
    let given = [
        ("GLINT_TEST_VAR", "from-glint"),
        ("TERM_PROGRAM", "override"),
    ];
    for (env, wanted) in [
        (&given[..0], "xterm-256color|truecolor|glint|"),
        (&given[..], "xterm-256color|truecolor|override|from-glint"),
    ] {
        let mut term = Terminal::spawn(SpawnOptions {
            cwd: Some(dir.clone()),
            env: env
                .iter()
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect(),
            size: GridSize::new(200, 24),
            ..shell_command(
                "echo \"$TERM|$COLORTERM|$TERM_PROGRAM|$GLINT_TEST_VAR\"; pwd -P; stty size; \
                 read line; stty size",
            )
        })
        .expect("spawn sh");
        let first = format!("{wanted}\n{}\n24 200", dir.display());
        wait_until(&mut term, |_, text| text.trim_end() == first);
        term.resize(GridSize::new(190, 20));
        term.input(&b"\r"[..]);
        let text = wait_until(&mut term, |term, _| term.has_exited());
        assert_eq!(text.lines().last(), Some("20 190"), "{text}");
    }
}

/// Ctrl-C reaches the foreground process (the PTY is spawned from a thread with a normal
/// signal mask).
#[test]
fn ctrl_c_interrupts_the_child() {
    let mut term = Terminal::spawn(shell_command("echo ready; sleep 30")).expect("spawn sh");
    wait_until(&mut term, |_, text| text.contains("ready"));
    let started = Instant::now();
    term.input(&b"\x03"[..]);
    wait_until(&mut term, |t, _| t.has_exited());
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn typed_unicode_is_echoed_back() {
    let mut term = Terminal::spawn(shell_command(
        "read line; printf 'got:%s\\n' \"$line\"; sleep 1",
    ))
    .expect("spawn");
    term.input("привет 日本\r".as_bytes().to_vec());
    wait_until(&mut term, |_, text| text.contains("got:привет 日本"));
}

/// Floods the PTY and measures end-to-end throughput; the history stays bounded.
#[test]
fn heavy_output_is_parsed_and_bounded() {
    let mut term = Terminal::spawn(SpawnOptions {
        scrollback: 1000,
        ..shell_command("seq 1 200000; echo done-marker")
    })
    .expect("spawn");
    let started = Instant::now();
    wait_until(&mut term, |_, text| text.contains("done-marker"));
    eprintln!("200k lines through the PTY in {:?}", started.elapsed());
    assert!(term.history_size() <= 1000);
    term.scroll(Scroll::Top);
    let top = term.visible_text();
    assert!(!top.starts_with("1\n"), "old lines were dropped: {top:?}");
}

/// Resizing many times in a row while output streams does not wedge or panic.
#[test]
fn resize_storm_while_streaming() {
    let mut term = Terminal::spawn(shell_command(
        "i=0; while [ $i -lt 300 ]; do echo line-$i; i=$((i+1)); done; echo finished; sleep 1",
    ))
    .expect("spawn");
    for i in 0..200u16 {
        term.resize(GridSize::new(20 + i % 60, 5 + i % 20));
        term.pump_events();
        term.sync();
    }
    term.resize(GridSize::new(80, 24));
    wait_until(&mut term, |_, text| text.contains("finished"));
}
