//! Add Machine over SSH: the hosts of `~/.ssh/config`, the entry Glint writes itself, and one line
//! per problem. The machine is a folder of the test's reached through a stand-in `ssh`
//! ([`glint_platform::remote::stand_in_ssh`]).
#![cfg(unix)]

use std::path::{Path, PathBuf};

use glint_l10n::Locale;
use glint_pickers::add_machine::{self, Problem};
use glint_platform::Platform;

fn dir(name: &str) -> PathBuf {
    let dir = glint_platform::temp::run_dir(&format!("glint-app-add-machine-{name}"));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).expect("the test's folder");
    dir
}

/// Writes a program: a shell script.
fn program(path: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::write(path, format!("#!/bin/sh\n{script}\n")).expect("the program");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("mode");
}

#[test]
fn ssh_config_hosts() {
    let config = "\
# my machines
Host home-pc
    HostName 192.168.1.20
    User anna

Host *.internal !bastion
Host build build-2 home-pc
host=laptop
Host *
    ServerAliveInterval 30
";
    assert_eq!(
        add_machine::ssh_config_hosts(config),
        ["home-pc", "build", "build-2", "laptop"]
    );

    // The entry Glint writes for a target: kind ssh, its folder, no settings.json opened.
    let tried = add_machine::Tried {
        settings: glint_settings::settings::MachineSettings {
            id: "home-pc".into(),
            name: "home-pc".into(),
            ssh: "anna@home-pc".into(),
            folder: "~/GlintWork".into(),
            max_agents: 2,
            ..Default::default()
        },
        platform: None,
        problems: Vec::new(),
    };
    let written = glint_base::link::with_entry(
        Some(&serde_json::json!([{ "id": "pc", "kind": "link", "key": "ab" }])),
        add_machine::entry(&tried),
    );
    assert_eq!(
        written,
        serde_json::json!([
            { "id": "pc", "kind": "link", "key": "ab" },
            {
                "id": "home-pc",
                "name": "home-pc",
                "kind": "ssh",
                "ssh": "anna@home-pc",
                "folder": "~/GlintWork",
                "maxAgents": 2
            }
        ])
    );
}

/// Each way `ssh` fails is one line with what to do, and what Copy gives. A machine that
/// answers says which programs it lacks: git, and an agent, of which either is enough.
#[test]
fn each_reason_ssh_gives_is_one_line_with_what_to_do() {
    let data = dir("data");
    let ssh = data.join("ssh");
    for (why, line, copy) in [
        (
            "ssh: connect to host home-pc port 22: Connection refused",
            "home-pc doesn't answer on SSH. On Windows: Settings → Optional features → OpenSSH Server, then start it.",
            None,
        ),
        (
            "anna@home-pc: Permission denied (publickey,password).",
            "home-pc wants a password. Copy your key: ssh-copy-id anna@home-pc (on Windows, add it to administrators_authorized_keys).",
            Some("ssh-copy-id anna@home-pc"),
        ),
        (
            "Host key verification failed.",
            "home-pc's host key is not trusted here yet. Connect once in a terminal and check it: ssh anna@home-pc",
            Some("ssh anna@home-pc"),
        ),
    ] {
        program(&ssh, &format!("echo '{why}' >&2\nexit 255"));
        let target = "anna@home-pc";
        let tried = add_machine::try_target(target, &ssh, &data, &["home-pc".into()]);
        assert_eq!(tried.settings.id, "home-pc-2");
        let [problem] = &tried.problems[..] else {
            panic!("{why}: {:?}", tried.problems);
        };
        let name = &tried.settings.name;
        assert_eq!(problem.line(name, target, Locale::En), line);
        assert_eq!(problem.copy_text(target).as_deref(), copy, "{why}");
    }

    for (programs, missing) in [
        (&["git"][..], &["Claude Code", "Codex"][..]),
        (&["git", "codex"], &[]),
        (&["claude"], &["git"]),
    ] {
        // Its PATH has these programs only, whatever this computer has.
        let machine = dir("machine");
        let bin = machine.join("bin");
        let stand_in = glint_platform::remote::stand_in_ssh(&dir("bin"), &machine).expect("ssh");
        std::fs::create_dir_all(&bin).expect("bin");
        program(&bin.join("uname"), "echo Linux");
        program(&bin.join("true"), "");
        for name in programs {
            program(&bin.join(name), "echo 1.0");
        }
        let path = bin.display();
        let stand_in = stand_in.display();
        program(&ssh, &format!("PATH='{path}' exec '{stand_in}' \"$@\""));
        let tried = add_machine::try_target("pc", &ssh, &data, &[]);
        assert_eq!(tried.platform, Some(Platform::Linux));
        let missing: Vec<_> = missing.iter().map(|name| Problem::Missing(name)).collect();
        assert_eq!(tried.problems, missing, "{programs:?}");
    }
    assert_eq!(
        Problem::Missing("Codex").line("pc", "pc", Locale::En),
        "Codex isn't on pc's PATH. Install it there, or set its path."
    );
}
