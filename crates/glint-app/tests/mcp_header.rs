//! `<glint> --mcp-header <address>`: the header helper Claude Code and Codex run prints the
//! `Authorization` of Glint's sign-in and nothing else, or nothing and exit code 1; it opens no
//! window.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use glint_agent::mcp::oauth::{self, MemoryStore, Tokens};
use glint_base::mcp_oauth;
use glint_platform::process::Spawn as _;

fn signed_in(store: &MemoryStore, address: &str, expires_at: Option<u64>) {
    oauth::keep_tokens(
        store,
        address,
        &Tokens {
            access_token: "at-1".into(),
            refresh_token: Some("rt-1".into()),
            expires_at,
            obtained_at: None,
            scope: "read".into(),
            issuer: "https://auth.invalid".into(),
            client_id: "https://tryglint.dev/mcp/client.json".into(),
            token_endpoint: "https://auth.invalid/token".into(),
            revocation_endpoint: None,
            resource: address.into(),
        },
    )
    .expect("kept");
}

#[test]
fn prints_header_only() {
    let dir = glint_platform::temp::run_dir("mcp-header-prints");
    let store = MemoryStore::default();
    let now = oauth::now();
    signed_in(&store, "https://mcp.linear.app/mcp", Some(now + 3600));
    let mut out = Vec::new();
    // The address as an entry writes it: the helper finds the canonical one.
    let args = [
        mcp_oauth::HEADER_FLAG.to_owned(),
        "https://MCP.linear.app:443/mcp/".to_owned(),
    ];
    let code = mcp_oauth::header_with(&args, &store, Some(&dir), now, &mut out);
    assert_eq!(code, 0);
    assert_eq!(
        String::from_utf8(out).expect("text"),
        "{\"Authorization\":\"Bearer at-1\"}\n"
    );
    // A token without an expiry is given as it is.
    signed_in(&store, "https://mcp.notion.com/mcp", None);
    let mut out = Vec::new();
    let args = [
        mcp_oauth::HEADER_FLAG.to_owned(),
        "https://mcp.notion.com/mcp".to_owned(),
    ];
    assert_eq!(
        mcp_oauth::header_with(&args, &store, Some(&dir), now, &mut out),
        0
    );
    assert_eq!(out, b"{\"Authorization\":\"Bearer at-1\"}\n");
}

#[test]
fn no_sign_in_exits_1() {
    // In the library: nothing printed, 1.
    let dir = glint_platform::temp::run_dir("mcp-header-none");
    let mut out = Vec::new();
    let args = [
        mcp_oauth::HEADER_FLAG.to_owned(),
        "https://mcp.example.invalid/mcp".to_owned(),
    ];
    let code = mcp_oauth::header_with(
        &args,
        &MemoryStore::default(),
        Some(&dir),
        oauth::now(),
        &mut out,
    );
    assert_eq!((code, out.as_slice()), (1, b"".as_slice()));
    let mut out = Vec::new();
    let code = mcp_oauth::header_with(&args[..1], &MemoryStore::default(), Some(&dir), 0, &mut out);
    assert_eq!((code, out.is_empty()), (1, true), "no address");

    // The built program: it ends by itself (a window would not), with nothing on stdout.
    let mut child = Command::new(Path::new(env!("CARGO_BIN_EXE_Glint")))
        .args(&args)
        .env("GLINT_DATA_DIR", &dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn_alone()
        .expect("Glint");
    // A hang guard, not a time budget: a window would never end.
    let deadline = Instant::now() + Duration::from_secs(120);
    let status = loop {
        if let Some(status) = child.try_wait().expect("wait") {
            break status;
        }
        if Instant::now() > deadline {
            let _killed = child.kill();
            panic!("--mcp-header did not end: it must open no window");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let output = child.wait_with_output().expect("output");
    assert_eq!(status.code(), Some(1));
    assert!(
        output.stdout.is_empty(),
        "{:?}",
        String::from_utf8_lossy(&output.stdout)
    );
}
