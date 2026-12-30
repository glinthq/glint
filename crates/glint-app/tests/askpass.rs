//! Git and ssh ask through Glint's own executable (`askpass`): real git and
//! ssh-keygen, run with the environment Glint gives git, get their answers
//! from a listener in this test, as the app's dialog would give them.

#![cfg(unix)]

use std::path::Path;
use std::process::{Command, Stdio};

use glint_base::askpass::{Kind, Server};
use glint_platform::process::Spawn as _;

/// The Glint executable cargo built for these tests: git runs it to ask.
fn helper() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_Glint"))
}

/// An HTTPS remote's user name and password, asked by git itself (`git
/// credential fill` asks as a fetch or a push would, with no network).
#[test]
fn git_asks_for_a_user_name_and_a_password() {
    let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let server = Server::start({
        let asked = asked.clone();
        move |request| {
            asked
                .lock()
                .unwrap()
                .push((request.kind, request.prompt.clone()));
            let answer = match request.kind {
                Kind::Text => "me",
                _ => "s3cret",
            };
            request.answer(Some(answer.to_string()));
        }
    })
    .expect("listen");
    let mut git = Command::new("git");
    git.args(["-c", "credential.helper=", "credential", "fill"])
        .envs(server.git_env(helper()))
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", std::env::temp_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = git.spawn_alone().expect("git");
    use std::io::Write as _;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"protocol=https\nhost=example.com\n\n")
        .unwrap();
    let output = child.wait_with_output().expect("git ran");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout.contains("username=me\n"), "{stdout}");
    assert!(stdout.contains("password=s3cret\n"), "{stdout}");
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert_eq!(asked[0].0, Kind::Text);
    assert!(asked[0].1.starts_with("Username for 'https://example.com'"));
    assert_eq!(asked[1].0, Kind::Secret);
}

/// An SSH key's passphrase, asked by ssh's own tools; the wrong one fails,
/// and so does a question the person cancels.
#[test]
fn ssh_asks_for_a_keys_passphrase() {
    let dir = glint_platform::temp::run_dir("glint-askpass");
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    let key = dir.join("id_ed25519");
    let made = Command::new("ssh-keygen")
        .args([
            "-q",
            "-t",
            "ed25519",
            "-N",
            "open sesame",
            "-C",
            "glint-test",
            "-f",
        ])
        .arg(&key)
        .status_alone()
        .expect("ssh-keygen runs (on Linux it comes with openssh-client)");
    assert!(made.success());
    let public = |answer: Option<&'static str>| {
        let server = Server::start(move |request| {
            assert_eq!(request.kind, Kind::Secret);
            assert!(request.prompt.contains("passphrase"), "{}", request.prompt);
            request.answer(answer.map(str::to_string));
        })
        .expect("listen");
        // As git runs ssh: no terminal to fall back to.
        Command::new("ssh-keygen")
            .arg("-y")
            .arg("-f")
            .arg(&key)
            .envs(server.git_env(helper()))
            .env_remove("DISPLAY")
            .stdin(Stdio::null())
            .output_alone()
            .expect("ssh-keygen ran")
    };
    let right = public(Some("open sesame"));
    assert!(
        right.status.success(),
        "{}",
        String::from_utf8_lossy(&right.stderr)
    );
    assert!(String::from_utf8_lossy(&right.stdout).starts_with("ssh-ed25519 "));
    assert!(!public(Some("wrong")).status.success());
    assert!(!public(None).status.success(), "cancelled");
    std::fs::remove_dir_all(&dir).ok();
}
