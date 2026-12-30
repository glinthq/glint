//! A live check that two Claude Code profiles keep two accounts apart: the real `claude`, the real
//! Keychain on a Mac.
//!
//! ```text
//! cargo run -p glint-app --example profiles_live [-- <folder A> <folder B>]
//! ```
//!
//! The folders default to `~/.glint-profiles-live/a` and `.../b`. Sign each in to its own
//! account first, once:
//!
//! ```text
//! CLAUDE_CONFIG_DIR=~/.glint-profiles-live/a claude auth login
//! CLAUDE_CONFIG_DIR=~/.glint-profiles-live/b claude auth login
//! ```
//!
//! It asks `claude auth status` in each folder as Glint does, prints the account each says,
//! and on macOS whether the Keychain holds the item Glint expects for each folder (only that
//! the item exists: no secret is read). It ends with `PASS` when the two folders report two
//! different signed-in accounts, else `FAIL` and why.

use std::path::PathBuf;

use glint_agent::{Agent, Profile};

fn main() {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let mut args = std::env::args().skip(1);
    let a = args
        .next()
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".glint-profiles-live/a"));
    let b = args
        .next()
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".glint-profiles-live/b"));
    let program = std::env::var("GLINT_CLAUDE").unwrap_or_default();

    let mut accounts = Vec::new();
    for (id, folder) in [("live-a", a), ("live-b", b)] {
        let profile = Profile {
            id: id.into(),
            name: id.into(),
            agent: Agent::Claude,
            folder: folder.clone(),
            model: None,
        };
        let status = glint_agent::auth::status_as(&program, Some(&profile));
        let service = glint_agent::profile::keychain_service(Some(&folder));
        println!("{id}: {}", folder.display());
        match &status {
            None => println!("  claude auth status: no answer (is `claude` on the PATH?)"),
            Some(status) => println!(
                "  claude auth status: logged in {} by {}, {} {}",
                status.logged_in,
                status.method,
                status.email.as_deref().unwrap_or("(no email)"),
                status.subscription.as_deref().unwrap_or("")
            ),
        }
        println!(
            "  Keychain item Glint expects: \"{service}\"{}",
            keychain(&service)
        );
        accounts.push(
            status
                .filter(|status| status.logged_in)
                .and_then(|s| s.email),
        );
    }
    let default_service = glint_agent::profile::keychain_service(None);
    println!(
        "default profile's item: \"{default_service}\"{}",
        keychain(&default_service)
    );

    match (&accounts[0], &accounts[1]) {
        (Some(a), Some(b)) if a != b => println!("PASS: two accounts, {a} and {b}"),
        (Some(a), Some(b)) => {
            println!("FAIL: both folders report {a} ({b}): the profiles share one account")
        }
        _ => println!(
            "FAIL: sign each folder in first (see the top of this file); unset ANTHROPIC_API_KEY if it is set"
        ),
    }
}

/// Whether the login Keychain has a generic password `service`, on a Mac (" — found" or
/// " — not found"); nothing elsewhere. Only its presence is asked, never its secret.
fn keychain(service: &str) -> &'static str {
    if !cfg!(target_os = "macos") {
        return "";
    }
    use glint_platform::process::Spawn as _;
    let found = glint_platform::command("security")
        .args(["find-generic-password", "-s", service])
        .output_alone()
        .is_ok_and(|output| output.status.success());
    if found {
        " — found"
    } else {
        " — not found"
    }
}
