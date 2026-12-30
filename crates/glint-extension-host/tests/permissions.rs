//! Every host function refuses what the permissions do not allow (a file out of the project, a file
//! without the `files` permission, another extension's setting, a program not declared), and there
//! is no host function for the network. A component that imports the network itself does not run:
//! `versions.rs`.

use crate::common;

use std::path::Path;

use common::{App, Asked, args};
use glint_extension_host::{Extension, Level, TextEdit};

/// Runs `probe.call` with `parts` and returns what the probe wrote of it.
fn call(app: &App, probe: &Extension, parts: &[&str]) -> String {
    probe
        .run_command("probe.call", &args(parts))
        .wait()
        .expect("the probe calls");
    let prefix = format!("{} -> ", parts[0]);
    app.lines()
        .iter()
        .rev()
        .find_map(|line| line.strip_prefix(&prefix).map(str::to_string))
        .unwrap_or_else(|| panic!("the probe wrote nothing for {parts:?}: {:?}", app.lines()))
}

fn text(path: &Path) -> &str {
    path.to_str().expect("a UTF-8 path")
}

#[test]
fn refuses_what_is_not_allowed() {
    let folders = common::folders("refuses_what_is_not_allowed", "probe");
    let app = App::new();
    app.open_project(&folders.project);
    let inside = folders.project.join("inside.txt");
    std::fs::write(&inside, "in the project").expect("file");
    std::fs::create_dir(folders.project.join("folder")).expect("a folder");
    let outside = folders.root.join("outside.txt");
    std::fs::write(&outside, "out of it").expect("file");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, folders.project.join("link.txt")).expect("link");
    // A folder that is not open is no project.
    let elsewhere = folders.root.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).expect("a folder that is not open");
    std::fs::write(elsewhere.join("a.txt"), "not open").expect("file");
    app.set_setting("probe.style", "\"compact\"");
    app.set_setting("other.secret", "\"theirs\"");
    let server = common::program(&folders.root.join("bin").join("probe-server"));
    app.set_program("probe-server", &server);
    app.set_program("rm", Path::new("/bin/rm"));
    let host = common::host(&app, &folders);
    let probe = host.extension(common::probe(&folders));
    let project = text(&folders.project);
    let (inside, outside, elsewhere) = (text(&inside), text(&outside), text(&elsewhere));

    let allowed: &[(&[&str], &str)] = &[
        (&["read-file", project, "inside.txt"], "ok: in the project"),
        (
            &["read-file", project, "a/.././inside.txt"],
            "ok: in the project",
        ),
        (
            &["read-file", project, "folder"],
            "err: cannot read folder: it is not a file",
        ),
        (&["setting", "probe.style"], "some: \"compact\""),
        (
            &["which", project, "probe-server"],
            &format!("some: {}", common::guest(&server)),
        ),
        (&["open", inside], "ok"),
    ];
    for (asked, answer) in allowed {
        assert_eq!(call(&app, &probe, asked), *answer, "{asked:?}");
    }

    // The rest is refused, and the extension's log says so. Opening a file puts it in the
    // active document, which a command reads: so what may be opened is what may be read.
    let refused: &[(&[&str], &str)] = &[
        (
            &["read-file", project, "../outside.txt"],
            "read ../outside.txt",
        ),
        (&["read-file", project, outside], &format!("read {outside}")),
        (&["read-file", elsewhere, "a.txt"], "read a.txt"),
        #[cfg(unix)]
        (&["read-file", project, "link.txt"], "read link.txt"),
        (&["setting", "other.secret"], "setting other.secret"),
        (&["setting", "probe"], "setting probe"),
        (&["setting", "probex.style"], "setting probex.style"),
        (&["download", "other"], "download other"),
        (&["which", project, "rm"], "find rm"),
        (&["open", outside], &format!("open {outside}")),
        (&["open", "inside.txt"], "open inside.txt"),
    ];
    for (asked, refusal) in refused {
        assert_refused(&app, &probe, asked, refusal);
    }
    assert_eq!(
        app.asked(),
        [
            Asked::Setting("probe.style".into()),
            Asked::Which(folders.project.clone(), "probe-server".into()),
            Asked::Open(folders.project.join("inside.txt"), None),
        ],
        "the app was asked only for what is allowed"
    );

    // Without the `files` permission, no file at all.
    let mut info = common::probe(&folders);
    info.permissions.project_files = false;
    let without = host.extension(info);
    assert_refused(
        &app,
        &without,
        &["read-file", project, "inside.txt"],
        "read inside.txt",
    );
    assert_refused(&app, &without, &["open", inside], &format!("open {inside}"));
}

/// Fails unless `asked` gives the probe nothing and its log says "not permitted: `refusal`".
fn assert_refused(app: &App, probe: &Extension, asked: &[&str], refusal: &str) {
    let refusal = format!("not permitted: {refusal}");
    assert!(!app.has_line(Level::Warning, &refusal), "{refusal}");
    let answer = call(app, probe, asked);
    assert!(
        answer == "none" || answer == format!("err: {refusal}"),
        "{asked:?} gave {answer}"
    );
    assert!(
        app.has_line(Level::Warning, &refusal),
        "{refusal}: {:?}",
        app.lines()
    );
}

#[test]
fn a_hook_gets_no_document_and_makes_no_edits() {
    let folders = common::folders("a_hook_gets_no_document", "probe");
    let app = App::new();
    let server = common::program(&folders.root.join("bin").join("probe-server"));
    app.set_program("probe-server", &server);
    app.set_document(glint_extension_host::Document {
        path: folders.project.join("a.txt"),
        language: "plaintext".into(),
        text: "secret".into(),
        selections: vec![(0, 0)],
    });
    let host = common::host(&app, &folders);
    let probe = host.extension(common::probe(&folders));
    probe
        .language_server_command("active-document", &folders.project)
        .wait()
        .expect("the hook answers");
    assert!(
        app.lines()
            .contains(&"active-document -> false".to_string())
    );
    assert!(
        app.lines().contains(
            &"apply-edits -> Err(\"not permitted: edits outside a command\")".to_string()
        )
    );
    assert!(app.lines().contains(&"pick -> None".to_string()));
    assert!(app.has_line(
        Level::Warning,
        "not permitted: a pick list outside a command"
    ));
    let asked = app.asked();
    assert!(!asked.contains(&Asked::ActiveDocument));
    assert!(!asked.iter().any(|asked| matches!(asked, Asked::Pick(..))));
}

/// A command edits what it was given or read, and nothing else; what the command before it
/// had is not its own.
#[test]
fn only_what_a_command_has_is_edited() {
    let folders = common::folders("only_what_a_command_has", "probe");
    let app = App::new();
    app.open_project(&folders.project);
    let file = folders.project.join("a.txt");
    std::fs::write(&file, "one\r\ntwo\r\n").expect("file");
    let host = common::host(&app, &folders);
    let probe = host.extension(common::probe(&folders));
    let project = text(&folders.project);
    let refused = format!("err: not permitted: edit {}", text(&file));

    assert_eq!(
        call(&app, &probe, &["edit", text(&file), "0", "3", "ONE"]),
        refused
    );
    assert!(app.asked().is_empty(), "the app is not asked");

    // Read, it may be edited: first with the text it read, then as the edit left it.
    assert_eq!(
        call(
            &app,
            &probe,
            &["read-edit", project, "./a.txt", "one", "two"]
        ),
        "ok"
    );
    let edit = |start, end, text: &str| {
        vec![TextEdit {
            start,
            end,
            text: text.into(),
        }]
    };
    assert_eq!(
        app.asked(),
        [
            Asked::ApplyEdits(
                file.clone(),
                Some("one\r\ntwo\r\n".into()),
                edit(0, 3, "ONE")
            ),
            Asked::ApplyEdits(file.clone(), None, edit(5, 8, "TWO")),
        ],
        "spelled as the project is"
    );

    // Another command starts with nothing.
    assert_eq!(
        call(&app, &probe, &["edit", text(&file), "0", "3", "ONE"]),
        refused
    );
}

/// The app knows its files by the project's folder as it opened it: a project reached
/// through a link keeps that spelling.
#[cfg(unix)]
#[test]
fn a_file_is_opened_as_the_project_is_spelled() {
    let folders = common::folders("opened_as_spelled", "probe");
    let app = App::new();
    std::fs::write(folders.project.join("a.txt"), "one").expect("file");
    std::os::unix::fs::symlink("a.txt", folders.project.join("link.txt")).expect("link");
    let linked = folders.root.join("linked");
    std::os::unix::fs::symlink(&folders.project, &linked).expect("link");
    app.open_project(&linked);
    let host = common::host(&app, &folders);
    let probe = host.extension(common::probe(&folders));
    let real = folders.project.canonicalize().expect("real");
    for asked in [linked.join("link.txt"), real.join("link.txt")] {
        assert_eq!(call(&app, &probe, &["open", text(&asked)]), "ok");
        let opened = app.asked().pop();
        assert_eq!(opened, Some(Asked::Open(linked.join("link.txt"), None)));
    }
}

/// A new host function is a new power: it is put on this list together with the permission that
/// guards it, and none reaches the network.
#[test]
fn there_is_no_host_function_for_the_network() {
    let wit = Path::new(env!("CARGO_MANIFEST_DIR")).join("wit/v0.1/extension.wit");
    let wit = std::fs::read_to_string(wit).expect("the world");
    let (_, host) = wit.split_once("interface host {").expect("interface host");
    let (host, _) = host.split_once("\n}").expect("its end");
    let lines = host.lines().map(str::trim);
    let functions: Vec<&str> = lines
        .filter(|line| !line.starts_with("//"))
        .filter_map(|line| Some(line.split_once(": func(")?.0))
        .collect();
    assert_eq!(
        functions,
        [
            "platform",
            "log",
            "setting",
            "download",
            "which",
            "read-file",
            "active-document",
            "apply-edits",
            "notify",
            "pick",
            "open",
        ]
    );
}
