//! The language-server hooks give a command, options and a configuration; a command naming a
//! program that is not one of the extension's downloads or declared names is refused, in words that
//! say so.

use crate::common;

use glint_extension_host::{CallError, Level, ServerCommand};
use serde_json::{Value, json};

#[test]
fn hooks_answer() {
    let folders = common::folders("hooks_answer", "probe");
    let app = common::App::new();
    // Glint asks a server's hooks for a project it has open.
    app.open_project(&folders.project);
    let server = common::program(&folders.root.join("bin").join("probe-server"));
    app.set_program("probe-server", &server);
    let host = common::host(&app, &folders);
    let probe = host.extension(common::probe(&folders));
    // The project as the extension gets it.
    let project = common::guest(&folders.project);

    let command = probe
        .language_server_command("probe", &folders.project)
        .wait()
        .expect("the command hook answers");
    assert_eq!(
        command,
        ServerCommand {
            program: server.clone(),
            args: vec!["--stdio".into()],
            env: vec![("PROBE_PROJECT".into(), project.clone())],
        }
    );

    // A bare name the extension declares is found for it.
    let named = probe
        .language_server_command("named", &folders.project)
        .wait()
        .expect("a declared name");
    assert_eq!(named.program, server);

    let options = probe
        .initialization_options("probe", &folders.project)
        .wait()
        .expect("the options hook answers");
    assert_eq!(options, Some(json!({ "probe": { "project": project } })));

    let configuration = probe
        .workspace_configuration("probe", &folders.project)
        .wait()
        .expect("the configuration hook answers");
    assert_eq!(configuration, Some(json!({ "probe": { "enabled": true } })));

    // A server that gives none gets none.
    let none = probe
        .workspace_configuration("named", &folders.project)
        .wait()
        .expect("no configuration");
    assert_eq!(none, None);

    // Options that are not JSON are the extension's failure.
    let bad = probe
        .initialization_options("bad-json", &folders.project)
        .wait()
        .expect_err("not JSON");
    // What Glint cannot use is said in a whole sentence of its own.
    assert!(
        matches!(&bad, CallError::Unusable(message) if message.starts_with("The Bad JSON Server hook gave initialization options that are not JSON")),
        "{bad:?}"
    );
    assert!(
        bad.sentence("Probe")
            .starts_with("The Bad JSON Server hook gave")
    );
}

/// A `command` hook may run what its manifest declares and what is in the extension's own
/// downloads, as it is; and only declared hooks and commands are called at all.
#[test]
fn nothing_undeclared_is_called_or_run() {
    let folders = common::folders("nothing_undeclared", "probe");
    let app = common::App::new();
    app.set_program(
        "probe-server",
        &common::program(&folders.root.join("bin").join("probe-server")),
    );
    let downloads = folders.root.join("downloads");
    let download = downloads.join("server");
    let downloaded = common::program(&download.join("bin").join("probe-server"));
    common::program(&downloads.join("outside").join("probe-server"));
    #[cfg(unix)]
    std::os::unix::fs::symlink("/bin/sh", download.join("bin").join("link-out")).expect("link");
    app.set_download("server", &download);
    let host = common::host(&app, &folders);
    let probe = host.extension(common::probe(&folders));

    let allowed = probe
        .language_server_command("download", &folders.project)
        .wait()
        .expect("a program in its download");
    assert_eq!(allowed.program, downloaded);

    // The download's folder as the extension gets it, which it adds to with `/`.
    let given = common::guest(&download);
    let may_not_run = |hook: &str, program: &str| {
        format!("The {hook} hook asked to run {program}, which the extension may not run.")
    };
    for (server, sentence) in [
        ("sh", may_not_run("Shell Server", "/bin/sh")),
        ("undeclared", may_not_run("Undeclared Server", "rm")),
        (
            "relative",
            may_not_run("Relative Server", "bin/probe-server"),
        ),
        (
            "escape",
            may_not_run("Escape Server", &format!("{given}/../outside/probe-server")),
        ),
        #[cfg(unix)]
        (
            "link",
            may_not_run("Link Server", &format!("{given}/bin/link-out")),
        ),
        // A declared program runs as itself, never with other code loaded into it.
        (
            "preload",
            "The Preload Server hook asked to run probe-server with ld_preload set, which the \
             extension may not do."
                .into(),
        ),
    ] {
        assert!(!app.has_line(Level::Warning, &sentence));
        assert_eq!(
            probe
                .language_server_command(server, &folders.project)
                .wait(),
            Err(CallError::Refused(sentence.clone()))
        );
        assert!(
            app.has_line(Level::Warning, &sentence),
            "the extension's log says so: {:?}",
            app.lines()
        );
    }

    // What the manifest does not list is not asked at all: nothing is loaded for it.
    let mut info = common::probe(&folders);
    info.servers.retain(|server| server.id != "sh");
    let without = host.extension(info);
    assert_eq!(
        without
            .language_server_command("sh", &folders.project)
            .wait(),
        Err(CallError::Refused(
            "The Probe extension has no command hook for the server sh.".into()
        ))
    );
    assert_eq!(
        without.run_command("other.thing", &Value::Null).wait(),
        Err(CallError::Refused(
            "The Probe extension has no command other.thing.".into()
        ))
    );
    assert_eq!(without.origin(), None);
}
