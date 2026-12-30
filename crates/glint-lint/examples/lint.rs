//! Lints one file with the linters its project uses, the way Glint does:
//!
//! ```text
//! cargo run -p glint-lint --example lint -- <project-root> <file> [--fix]
//! ```
//!
//! Prints which linters apply, then each finding as
//! `line:column severity [linter rule] message` (1-based line, byte column).
//! With `--fix`, prints the text with the safe fixes applied instead.

use std::path::PathBuf;

use glint_lint::{Cancel, Places, Scope};

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(root), Some(file)) = (args.next(), args.next()) else {
        eprintln!("usage: lint <project-root> <file> [--fix]");
        std::process::exit(2);
    };
    let fix = args.next().as_deref() == Some("--fix");
    let root = std::fs::canonicalize(root).expect("the project root");
    let file = std::fs::canonicalize(PathBuf::from(file)).expect("the file");
    let text = std::fs::read_to_string(&file).expect("the file's text");
    let found = glint_lint::linters(&file, &root, &Places::default()).found;
    if found.is_empty() {
        println!("no linter applies to {}", file.display());
    }
    let cancel = Cancel::default();
    for linter in found {
        println!(
            "{} · {} · in {}",
            linter.linter.name(),
            linter.program.display(),
            linter.root.display()
        );
        if fix {
            match linter.fix(&file, &text, &cancel) {
                Ok(Some(fixed)) => print!("{fixed}"),
                Ok(None) => println!("  nothing to fix"),
                Err(error) => println!("  failed: {error}"),
            }
            continue;
        }
        let started = std::time::Instant::now();
        let unsaved = (linter.linter.scope() == Scope::File).then_some(text.as_str());
        match linter.lint(&file, unsaved, &cancel) {
            Ok(findings) => {
                for finding in &findings {
                    println!(
                        "  {}:{} {:?} [{} {}] {}",
                        finding.start.line + 1,
                        finding.start.column,
                        finding.severity,
                        finding.linter.id(),
                        finding.code.as_deref().unwrap_or("-"),
                        finding.message.lines().next().unwrap_or_default()
                    );
                }
                println!("  {} findings in {:?}", findings.len(), started.elapsed());
            }
            Err(error) => println!("  failed: {error}"),
        }
    }
}
