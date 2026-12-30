//! Clippy: `cargo clippy --message-format=json` over the whole workspace, as
//! it is on the disk.

use std::path::{Path, PathBuf};
use std::time::Duration;

use glint_platform::num::saturate;
use serde_json::Value;

use crate::process::{self, Cancel};
use crate::text::{char_column, explain};
use crate::{Error, Finding, Found, Linter, Position, Severity};

/// A first build of a large workspace takes minutes.
const LIMIT: Duration = Duration::from_secs(20 * 60);

pub(crate) fn lint(found: &Found, cancel: &Cancel) -> Result<Vec<Finding>, Error> {
    let args = process::args(&[
        "clippy",
        "--workspace",
        "--all-targets",
        "--message-format=json",
    ]);
    let output = process::run(&found.program, &args, &found.root, None, LIMIT, cancel)?;
    let (findings, messages) = findings(&output.stdout, &found.root);
    // No compiler message at all and a failure: cargo could not start the
    // build (no clippy component, a broken manifest).
    if messages == 0 && output.code != Some(0) {
        return Err(Error::Failed(format!(
            "Clippy: {}",
            explain(&output.stderr)
        )));
    }
    Ok(findings)
}

/// The findings in cargo's JSON lines (rustc's and Clippy's messages with a
/// place in a file of the workspace at `root`), and how many compiler
/// messages there were. A message repeated for another target (a library
/// and its tests) is given once.
fn findings(output: &str, root: &Path) -> (Vec<Finding>, usize) {
    let mut out: Vec<Finding> = Vec::new();
    let mut messages = 0;
    for line in output.lines() {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if value.get("reason").and_then(Value::as_str) != Some("compiler-message") {
            continue;
        }
        messages += 1;
        let Some(message) = value.get("message") else {
            continue;
        };
        let severity = match message.get("level").and_then(Value::as_str) {
            Some("error" | "error: internal compiler error") => Severity::Error,
            Some("warning") => Severity::Warning,
            Some("note") => Severity::Info,
            Some("help") => Severity::Hint,
            _ => continue,
        };
        let Some(span) = message
            .get("spans")
            .and_then(Value::as_array)
            .and_then(|spans| {
                spans
                    .iter()
                    .find(|span| span.get("is_primary").and_then(Value::as_bool) == Some(true))
            })
        else {
            continue;
        };
        let Some(path) = file(span, root) else {
            continue;
        };
        let (start, end) = range(span);
        let mut said = message
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        // What to do about it, when the compiler says so in words.
        for child in message
            .get("children")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if child.get("level").and_then(Value::as_str) == Some("help")
                && let Some(help) = child.get("message").and_then(Value::as_str)
            {
                said.push_str("\nhelp: ");
                said.push_str(help);
                break;
            }
        }
        let finding = Finding {
            path,
            start,
            end,
            severity,
            message: said,
            linter: Linter::Clippy,
            code: message
                .get("code")
                .and_then(|code| code.get("code"))
                .and_then(Value::as_str)
                .map(str::to_owned),
            fixable: false,
        };
        if !out.contains(&finding) {
            out.push(finding);
        }
    }
    (out, messages)
}

/// The span's file, if it is one of the workspace's (not a dependency's, not
/// a macro's from elsewhere).
fn file(span: &Value, root: &Path) -> Option<PathBuf> {
    let name = span.get("file_name").and_then(Value::as_str)?;
    let path = Path::new(name);
    // A rooted path without a drive (`\\x` on Windows) is not below the
    // workspace either; on Unix it is the same as an absolute one.
    if path.is_absolute() || path.has_root() {
        path.starts_with(root).then(|| path.to_path_buf())
    } else {
        Some(root.join(path))
    }
}

/// The span's range: 1-based lines, 1-based character columns, with the text
/// of its first and last lines to turn the columns into bytes.
fn range(span: &Value) -> (Position, Position) {
    let number = |key: &str| span.get(key).and_then(Value::as_u64).unwrap_or(1);
    let texts: Vec<&str> = span
        .get("text")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|line| line.get("text").and_then(Value::as_str))
        .collect();
    let column = |text: Option<&&str>, column: u64| match text {
        Some(text) => saturate(char_column(text, column)),
        None => saturate(column.saturating_sub(1)),
    };
    let start = Position::new(
        saturate(number("line_start").saturating_sub(1)),
        column(texts.first(), number("column_start")),
    );
    let end = Position::new(
        saturate(number("line_end").saturating_sub(1)),
        column(texts.last(), number("column_end")),
    );
    (start, end.max(start))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::test_support::TempDir;

    /// `cargo clippy --message-format=json` (clippy 0.1.100), shortened: a
    /// warning repeated for the binary and its tests, a Clippy lint, a
    /// message without a place, one from a dependency, the build's end.
    const OUTPUT: &str = r#"{"reason":"compiler-message","package_id":"p","target":{"kind":["bin"]},"message":{"rendered":"…","children":[{"children":[],"code":null,"level":"note","message":"`#[warn(unused_variables)]` on by default","spans":[]},{"children":[],"code":null,"level":"help","message":"if this is intentional, prefix it with an underscore","spans":[]}],"code":{"code":"unused_variables","explanation":null},"level":"warning","message":"unused variable: `é`","spans":[{"byte_end":22,"byte_start":20,"column_end":10,"column_start":9,"file_name":"src/main.rs","is_primary":true,"line_end":2,"line_start":2,"text":[{"highlight_end":10,"highlight_start":9,"text":"    let é = 1;"}]}]}}
{"reason":"compiler-message","package_id":"p","target":{"kind":["bin"]},"message":{"rendered":"…","children":[{"children":[],"code":null,"level":"note","message":"`#[warn(unused_variables)]` on by default","spans":[]},{"children":[],"code":null,"level":"help","message":"if this is intentional, prefix it with an underscore","spans":[]}],"code":{"code":"unused_variables","explanation":null},"level":"warning","message":"unused variable: `é`","spans":[{"byte_end":22,"byte_start":20,"column_end":10,"column_start":9,"file_name":"src/main.rs","is_primary":true,"line_end":2,"line_start":2,"text":[{"highlight_end":10,"highlight_start":9,"text":"    let é = 1;"}]}]}}
{"reason":"compiler-message","package_id":"p","message":{"children":[],"code":{"code":"clippy::len_zero","explanation":null},"level":"warning","message":"length comparison to zero","spans":[{"column_end":20,"column_start":8,"file_name":"src/main.rs","is_primary":true,"line_end":4,"line_start":4,"text":[{"highlight_end":20,"highlight_start":8,"text":"    if v.len() == 0 {"}]}]}}
{"reason":"compiler-message","package_id":"p","message":{"children":[],"code":{"code":"E0308","explanation":"…"},"level":"error","message":"mismatched types","spans":[{"column_end":3,"column_start":5,"file_name":"src/lib.rs","is_primary":false,"line_end":9,"line_start":9,"text":[]},{"column_end":2,"column_start":18,"file_name":"src/lib.rs","is_primary":true,"line_end":8,"line_start":7,"text":[{"highlight_end":21,"highlight_start":18,"text":"    let x: u32 = \"s"},{"highlight_end":2,"highlight_start":1,"text":"\";"}]}]}}
{"reason":"compiler-message","package_id":"p","message":{"children":[],"code":null,"level":"warning","message":"`probe` (bin \"probe\") generated 4 warnings","spans":[]}}
{"reason":"compiler-message","package_id":"dep","message":{"children":[],"code":null,"level":"warning","message":"in a dependency","spans":[{"column_end":2,"column_start":1,"file_name":"/home/u/.cargo/registry/src/x/lib.rs","is_primary":true,"line_end":1,"line_start":1,"text":[]}]}}
{"reason":"compiler-artifact","package_id":"p"}
{"reason":"build-finished","success":true}
not json
"#;

    #[test]
    fn findings_are_read_once_each_for_files_of_the_workspace() {
        let root = Path::new("/work/probe");
        let (found, messages) = findings(OUTPUT, root);
        assert_eq!(messages, 6);
        let brief: Vec<_> = found
            .iter()
            .map(|f| {
                (
                    f.path.clone(),
                    f.code.as_deref(),
                    f.severity,
                    f.start,
                    f.end,
                )
            })
            .collect();
        assert_eq!(
            brief,
            [
                (
                    root.join("src/main.rs"),
                    Some("unused_variables"),
                    Severity::Warning,
                    Position::new(1, 8),
                    // é is two bytes: character column 10 is byte 10.
                    Position::new(1, 10),
                ),
                (
                    root.join("src/main.rs"),
                    Some("clippy::len_zero"),
                    Severity::Warning,
                    Position::new(3, 7),
                    Position::new(3, 19),
                ),
                (
                    root.join("src/lib.rs"),
                    Some("E0308"),
                    Severity::Error,
                    Position::new(6, 17),
                    Position::new(7, 1),
                ),
            ]
        );
        assert_eq!(
            found[0].message,
            "unused variable: `é`\nhelp: if this is intentional, prefix it with an underscore"
        );
        assert!(
            found
                .iter()
                .all(|f| f.linter == Linter::Clippy && !f.fixable)
        );
    }

    /// One run lints the whole workspace, from its manifest's folder; a file gets its share.
    #[cfg(unix)]
    #[test]
    fn the_project_is_linted_from_its_manifests_folder() {
        let dir = TempDir::new("clippy-run");
        dir.write("out.jsonl", OUTPUT);
        let clippy = dir.linter(Linter::Clippy, "cat out.jsonl; echo 'warning: build' >&2");
        let main = dir.path().join("src/main.rs");
        let found = |findings: Result<Vec<Finding>, Error>| findings.expect("lints").len();
        assert_eq!(found(clippy.lint_project(&Cancel::default())), 3);
        let ran = dir.ran();
        assert_eq!(
            ran.args(),
            [
                "clippy",
                "--workspace",
                "--all-targets",
                "--message-format=json"
            ]
        );
        assert_eq!(ran.cwd, ".");
        assert_eq!(found(clippy.lint(&main, None, &Cancel::default())), 2);
        // It fixes nothing.
        assert_eq!(
            clippy.fix(&main, "fn main() {}", &Cancel::default()),
            Ok(None)
        );
    }
}
