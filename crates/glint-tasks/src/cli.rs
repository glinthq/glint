//! `Glint task …`: what an agent runs to read and change its task. The folder is `GLINT_TASK`, else
//! the task of the worktree it is run in; who runs it is `GLINT_AGENT` and `GLINT_ROLE`.

use std::io::Write as _;
use std::path::PathBuf;

use crate::{Result, guest, json};

/// Runs the command `args`, the words after `task`, and gives the exit code: 2 for a refusal, whose
/// reason is on stderr.
pub fn main(args: impl Iterator<Item = String>) -> i32 {
    let args = args.collect::<Vec<_>>();
    let said = run(&args).and_then(|text| {
        if !text.is_empty() {
            writeln!(std::io::stdout(), "{text}")?;
        }
        Ok(())
    });
    match said {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("{error}");
            2
        }
    }
}

fn run(args: &[String]) -> Result<String> {
    let dir = match std::env::var_os("GLINT_TASK") {
        Some(path) => PathBuf::from(path),
        None => json::locate(&std::env::current_dir()?)?,
    };
    // Not for an agent: another machine's Glint sends the task this way.
    if args == ["receive"] {
        let bundle = guest::read_bundle(&mut std::io::stdin().lock())?;
        return guest::receive(&dir, &bundle);
    }
    let actor = match (std::env::var("GLINT_AGENT"), std::env::var("GLINT_ROLE")) {
        (Ok(agent), Ok(role)) => format!("{agent} {role}"),
        _ => "you".into(),
    };
    guest::command(&dir, args, &actor)
}
