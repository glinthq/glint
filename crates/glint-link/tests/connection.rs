//! The link itself.

use crate::common;

use common::{Clock, GUARD, address, dir, host, host_in, me, paired};
use glint_link::client::connect;
use glint_link::{Error, Event, HostEvent, Run};

#[test]
fn only_paired() {
    let clock = Clock::new();
    let host = host("only-paired", &clock);
    let events = host.subscribe();
    let stranger = me("Stranger");
    let refused = connect(&stranger, address(&host), host.key());
    assert!(
        matches!(refused, Err(Error::Refused(_))),
        "a key the host does not know is refused: {refused:?}"
    );
    let mac = paired(&host, "Mac");
    let session = connect(&mac, address(&host), host.key()).expect("a paired Glint gets in");
    assert_eq!(session.welcome().name, "only-paired");
    // No request of the stranger got as far as the host: the first Glint it heard from is
    // the paired one.
    loop {
        match events.recv_timeout(GUARD).expect("an event") {
            HostEvent::Connected(key) => {
                assert_eq!(
                    key,
                    mac.identity.public(),
                    "the host took the stranger's request"
                );
                break;
            }
            HostEvent::Paired(_) => {}
            other => panic!("unexpected: {other:?}"),
        }
    }

    // A host with another key at the address is not the paired host.
    let other = common::host("impostor", &clock);
    let wrong = connect(&mac, address(&other), host.key());
    assert!(
        matches!(wrong, Err(Error::Unreachable(_))),
        "another machine's key is not taken: {wrong:?}"
    );
}

#[test]
fn a_program_runs_there() {
    let clock = Clock::new();
    let host = host("runs", &clock);
    let mac = paired(&host, "Mac");
    let (program, args) = common::echo_program();
    let session = connect(&mac, address(&host), host.key()).expect("connects");
    let ran = session
        .run(Run {
            program,
            args,
            ..Run::default()
        })
        .expect("starts")
        .output(b"hello there")
        .expect("ends");
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "hello there");
    assert_eq!(String::from_utf8_lossy(&ran.stderr).trim(), "err");
    assert_eq!(ran.code, Some(7));

    // A folder and a variable reach it.
    let folder = dir("runs-cwd");
    let (program, args) = if cfg!(windows) {
        (
            "cmd".to_string(),
            vec!["/C".to_string(), "cd & echo %GLINT_TEST%".to_string()],
        )
    } else {
        (
            "sh".to_string(),
            vec!["-c".to_string(), "pwd; echo $GLINT_TEST".to_string()],
        )
    };
    let ran = connect(&mac, address(&host), host.key())
        .expect("connects")
        .run(Run {
            program,
            args,
            cwd: Some(folder.display().to_string()),
            env: vec![("GLINT_TEST".into(), "it came".into())],
        })
        .expect("starts")
        .output(b"")
        .expect("ends");
    let said = String::from_utf8_lossy(&ran.stdout);
    let first = said.lines().next().unwrap_or_default();
    assert_eq!(
        std::fs::canonicalize(first.trim()).expect("a folder"),
        std::fs::canonicalize(&folder).expect("a folder")
    );
    assert!(said.contains("it came"), "{said}");

    // A program that is not there fails as a shell says it.
    let ran = connect(&mac, address(&host), host.key())
        .expect("connects")
        .run(Run {
            program: "no-such-program-glint".into(),
            ..Run::default()
        })
        .expect("asked")
        .output(b"")
        .expect("answered");
    assert_eq!(ran.code, Some(127));
}

/// A program installed while the host runs is found by name without a restart, and the programs
/// started later have its folder on their `PATH`.
#[test]
#[cfg(unix)]
fn a_program_installed_since_the_start_is_found() {
    use std::os::unix::fs::PermissionsExt as _;
    let new = dir("installed-later");
    let base = std::env::var_os("PATH").expect("a PATH");
    let wider =
        std::env::join_paths(std::env::split_paths(&base).chain([new.clone()])).expect("joins");
    let clock = Clock::new();
    let host = common::host_with(
        dir("host-installs"),
        "installs",
        glint_link::VERSION,
        &clock,
        |config| {
            config.path = Some(base);
            config.path_again = Some(std::sync::Arc::new(move || wider.clone()));
        },
    );
    let mac = paired(&host, "Mac");
    let run = |program: &str, args: &[&str]| {
        connect(&mac, address(&host), host.key())
            .expect("connects")
            .run(Run {
                program: program.into(),
                args: args.iter().map(ToString::to_string).collect(),
                ..Run::default()
            })
            .expect("asked")
            .output(b"")
            .expect("answered")
    };
    assert_eq!(run("glint-new-agent", &[]).code, Some(127), "not there yet");
    let program = new.join("glint-new-agent");
    std::fs::write(&program, "#!/bin/sh\necho 2.1.0\n").expect("installed");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).expect("runs");
    let ran = run("glint-new-agent", &[]);
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "2.1.0\n");
    let ran = run("sh", &["-c", "glint-new-agent"]);
    assert_eq!(ran.code, Some(0), "on the PATH of the others too");
}

/// A task's agent there gets that machine's own Glint, whatever the asking one says, and the asking
/// one can run it without knowing where it is.
#[test]
#[cfg(unix)]
fn a_task_there_has_that_machines_glint() {
    use std::os::unix::fs::PermissionsExt as _;
    let own = dir("own-glint").join("glint");
    std::fs::write(&own, "#!/bin/sh\necho \"own $GLINT $*\"\n").unwrap();
    std::fs::set_permissions(&own, std::fs::Permissions::from_mode(0o755)).unwrap();
    let clock = Clock::new();
    let host = common::host_with(
        dir("own-glint-host"),
        "own",
        glint_link::VERSION,
        &clock,
        |c| {
            c.glint = own.clone();
        },
    );
    let mac = paired(&host, "Mac");
    let said = |program: &str, args: &[&str], env: &[(&str, &str)]| {
        let ran = connect(&mac, address(&host), host.key())
            .expect("connects")
            .run(Run {
                program: program.into(),
                args: args.iter().map(|a| (*a).to_owned()).collect(),
                cwd: None,
                env: env
                    .iter()
                    .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
                    .collect(),
            })
            .expect("starts")
            .output(b"")
            .expect("ends");
        String::from_utf8_lossy(&ran.stdout).trim().to_owned()
    };
    let own = own.display().to_string();
    let print = ["-c", "echo \"$GLINT\""];
    let theirs = ("GLINT", "/theirs");
    assert_eq!(said("sh", &print, &[theirs, ("GLINT_TASK", "/x")]), own);
    assert_eq!(said("sh", &print, &[theirs]), "/theirs");
    assert_eq!(
        said(glint_link::host::OWN_GLINT, &["task", "show"], &[]),
        format!("own {own} task show")
    );
}

/// Neither side of a link waits for the other one to read what it sends.
#[test]
fn a_program_takes_and_gives_a_lot_at_once() {
    const PIECE: usize = 1 << 20;
    const PIECES: u8 = 64;
    let clock = Clock::new();
    let host = host("copies", &clock);
    let mac = paired(&host, "Mac");
    let (program, args) = common::copying_program();
    let running = connect(&mac, address(&host), host.key())
        .expect("connects")
        .run(Run {
            program,
            args,
            ..Run::default()
        })
        .expect("starts");
    let input = running.input();
    for n in 0..PIECES {
        input.write(&vec![n; PIECE]);
    }
    input.close();
    let mut came = Vec::new();
    loop {
        match running.events().recv_timeout(GUARD).expect("an event") {
            Event::Stdout(bytes) => came.extend(bytes),
            Event::Exited(code) => {
                assert_eq!(code, Some(0));
                break;
            }
            other => panic!("unexpected: {other:?}"),
        }
    }
    assert_eq!(came.len(), PIECE * usize::from(PIECES));
    for (piece, n) in came.chunks(PIECE).zip(0..PIECES) {
        assert!(piece == vec![n; PIECE], "piece {n} came back as it was");
    }
}

#[test]
fn files_there() {
    let clock = Clock::new();
    let host = host("files", &clock);
    let mac = paired(&host, "Mac");
    let root = dir("files-there");
    let base = root.display().to_string();
    let mut session = connect(&mac, address(&host), host.key()).expect("connects");
    let file = root.join("a").join("b c.txt").display().to_string();
    // TLS holds 64 KB at a time: a longer file goes in parts.
    for size in [5 << 20, 64 << 10, 256] {
        let bytes: Vec<u8> = (0..=u8::MAX).cycle().take(size).collect();
        session.write_file(&file, &bytes).expect("written");
        let there = std::fs::read(&file).expect("the file");
        assert!(there == bytes, "{size} bytes are written as they are");
        let read = session.read_file(&file).expect("read");
        assert!(read == Some(bytes), "{size} bytes are read as they are");
    }
    assert_eq!(
        session
            .read_file(&root.join("none").display().to_string())
            .expect("asked"),
        None
    );
    session
        .make_dir(&root.join("x").join("y").display().to_string())
        .expect("made");
    assert!(
        session
            .is_dir(&root.join("x").join("y").display().to_string())
            .expect("asked")
    );
    session
        .write_file(
            &root.join("x").join("y").join("z").display().to_string(),
            b"z",
        )
        .expect("written");
    assert_eq!(
        session.list_files(&base).expect("listed"),
        vec!["a/b c.txt".to_string(), "x/y/z".to_string()]
    );
    // With sizes and times, and one file alone.
    let files = session.stat_files(&base).expect("listed");
    assert_eq!(files[1].name, "x/y/z");
    assert_eq!(files[1].len, 1);
    let written = root.join("x/y/z").metadata().unwrap().modified().unwrap();
    let since = written.duration_since(std::time::UNIX_EPOCH).unwrap();
    assert_eq!(u128::from(files[1].modified), since.as_nanos());
    let one = root.join("x").join("y").join("z").display().to_string();
    let one = session.stat_files(&one).expect("listed");
    assert_eq!(one.len(), 1);
    assert_eq!(one[0].name, "z");
    session
        .remove_dir(&root.join("x").display().to_string())
        .expect("removed");
    assert!(
        !session
            .is_dir(&root.join("x").display().to_string())
            .expect("asked")
    );
    session
        .remove_dir(&root.join("x").display().to_string())
        .expect("a missing folder is no error");
    assert_eq!(
        session
            .list_files(&root.join("none").display().to_string())
            .expect("listed"),
        Vec::<String>::new()
    );
}

#[test]
fn versions_differ() {
    let clock = Clock::new();
    let host = host_in(dir("versions"), "versions", "9.9.9", &clock);
    let events = host.subscribe();
    let mac = paired(&host, "Mac");
    assert_eq!(
        connect(&mac, address(&host), host.key()).map(|_| ()),
        Err(Error::VersionsDiffer("9.9.9".into())),
        "the Mac hears the host's version"
    );
    let mut heard = false;
    while let Ok(event) = events.recv_timeout(GUARD) {
        if let HostEvent::VersionsDiffer { key, theirs } = event {
            assert_eq!(key, mac.identity.public());
            assert_eq!(theirs, glint_link::VERSION);
            heard = true;
            break;
        }
    }
    assert!(heard, "the host hears the Mac's version");
}

#[test]
fn a_local_glint_stops_the_host_with_its_secret() {
    let clock = Clock::new();
    let mut config = glint_link::HostConfig::new(dir("stop"), "stop", "~/GlintWork");
    config.bind = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
    config.port = 0;
    config.announce = false;
    config.stop_token = Some("secret".into());
    let wait = clock;
    config.clock = std::sync::Arc::new(move || wait.now());
    let host = glint_link::Host::start(config).expect("starts");
    let events = host.subscribe();
    assert!(!glint_link::host::ask_to_stop(host.port(), "wrong"));
    assert!(!host.is_stopped());
    assert!(glint_link::host::ask_to_stop(host.port(), "secret"));
    assert_eq!(events.recv_timeout(GUARD), Ok(HostEvent::Stopped));
    assert!(host.is_stopped());
}
