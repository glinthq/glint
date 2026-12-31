//! Every call of `glint_platform::remote::Machine` gives the same result over a link as over SSH.
//! The SSH machine is the stand-in `ssh` (a folder its commands run in with `/bin/sh`); the link
//! machine is a host on loopback, reached through the link helper as Glint reaches it.
#![cfg(unix)]

use crate::common;

use std::path::Path;
use std::sync::Arc;

use common::{Clock, address, dir, host};
use glint_link::{Identity, Me};
use glint_platform::Platform;
use glint_platform::remote::{self, Carrier, Command, Error, Machine, Shell};

/// What one machine gives for the same calls, with the folder it worked in written as
/// `<base>`, so that two machines working in two folders compare.
fn calls(machine: &Machine, base: &Path) -> Vec<String> {
    // The folder as the system names it: on macOS the temporary folder is `/var/…`, a link
    // to `/private/var/…`, and a host started in it prints the second as `pwd`.
    let base = base.canonicalize().unwrap_or_else(|_| base.to_path_buf());
    let base_text = base.display().to_string();
    let shown = |text: String| text.replace(&base_text, "<base>");
    let mut out = Vec::new();
    let mut said = |what: &str, result: String| out.push(format!("{what}: {}", shown(result)));
    let run = machine.run(
        &Command::new("sh")
            .args([
                "-c",
                "echo out; echo err >&2; printf '%s' \"$GLINT_X\"; pwd",
            ])
            .current_dir(base_text.clone())
            .env("GLINT_X", "a b"),
    );
    said(
        "run",
        format!(
            "{:?}",
            run.map(|output| (
                String::from_utf8_lossy(&output.stdout).into_owned(),
                String::from_utf8_lossy(&output.stderr).into_owned()
            ))
        ),
    );
    let failed = machine.run(&Command::new("sh").args(["-c", "echo why >&2; exit 5"]));
    said("failed", format!("{failed:?}"));
    let input = machine.run_with_input(&Command::new("cat"), b"bytes \x00\xff in");
    said("input", format!("{:?}", input.map(|output| output.stdout)));
    let file = machine.join(&base_text, &["a", "b c.txt"]);
    said(
        "write",
        format!("{:?}", machine.write_file(&file, b"one\ntwo\n")),
    );
    said("read", format!("{:?}", machine.read_file(&file)));
    said(
        "read missing",
        format!(
            "{:?}",
            machine.read_file(&machine.join(&base_text, &["none"]))
        ),
    );
    let folder = machine.join(&base_text, &["x", "y"]);
    said("mkdir", format!("{:?}", machine.make_dir(&folder)));
    said("isdir", format!("{:?}", machine.is_dir(&folder)));
    said(
        "write deep",
        format!(
            "{:?}",
            machine.write_file(&machine.join(&folder, &["z"]), b"z")
        ),
    );
    said("list", format!("{:?}", machine.list_files(&base_text)));
    said(
        "list missing",
        format!(
            "{:?}",
            machine.list_files(&machine.join(&base_text, &["none"]))
        ),
    );
    said(
        "rmdir",
        format!(
            "{:?}",
            machine.remove_dir(&machine.join(&base_text, &["x"]))
        ),
    );
    said("isdir gone", format!("{:?}", machine.is_dir(&folder)));
    said(
        "rmdir missing",
        format!(
            "{:?}",
            machine.remove_dir(&machine.join(&base_text, &["x"]))
        ),
    );
    let home = machine.home().expect("a home folder");
    let absolute = machine.absolute("projects/glint").expect("a path");
    said(
        "absolute",
        format!("{}", absolute == format!("{home}/projects/glint")),
    );
    out
}

#[test]
fn same_on_both() {
    // Over SSH.
    let ssh_root = dir("carrier-ssh");
    let ssh_home = ssh_root.join("home");
    let ssh = remote::stand_in_ssh(&ssh_root.join("bin"), &ssh_home).expect("a stand-in ssh");
    let over_ssh = Machine {
        ssh,
        target: "pc".into(),
        platform: Platform::Linux,
        shell: Shell::Posix,
        carrier: Carrier::Ssh,
    };
    let ssh_base = ssh_root.join("work");
    std::fs::create_dir_all(&ssh_base).expect("a folder");

    // Over a link.
    let clock = Clock::new();
    let host = host("carrier", &clock);
    let state = dir("carrier-state");
    let identity = Arc::new(Identity::load_or_create(&state).expect("a key"));
    let me = Me::new(identity, "Mac");
    let (code, _) = host.new_code().expect("a code");
    me.pair(address(&host), &code).expect("pairs");
    let over_link = Machine {
        ssh: env!("CARGO_BIN_EXE_glint-link").into(),
        target: host.key().to_hex(),
        platform: Platform::Linux,
        shell: Shell::Posix,
        carrier: Carrier::Link {
            state,
            addresses: vec![address(&host).to_string()],
        },
    };
    let link_base = dir("carrier-link-work");

    let by_ssh = calls(&over_ssh, &ssh_base);
    let by_link = calls(&over_link, &link_base);
    assert_eq!(by_link, by_ssh);
    // Only a Glint there says a file's time.
    let base = link_base.display().to_string();
    let files = over_link.stat_text(&base).expect("listed");
    let file: glint_link::wire::FileInfo =
        serde_json::from_str(files.lines().next().expect("a file")).expect("a file's line");
    assert_eq!((file.name.as_str(), file.len), ("a/b c.txt", 8));
    assert!(file.modified > 0);
    over_ssh
        .stat_text(&ssh_base.display().to_string())
        .unwrap_err();

    // A machine that does not answer is unreachable on both.
    std::fs::write(ssh_home.join(".unreachable"), "").expect("away");
    let ssh_away = over_ssh.run(&Command::new("true"));
    assert!(
        matches!(ssh_away, Err(Error::Unreachable(_))),
        "{ssh_away:?}"
    );
    host.stop();
    let link_away = over_link.run(&Command::new("true"));
    assert!(
        matches!(link_away, Err(Error::Unreachable(_))),
        "{link_away:?}"
    );
}
