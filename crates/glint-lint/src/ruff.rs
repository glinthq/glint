//! Ruff: `ruff check --output-format json`, the text on its input;
//! `ruff format --stdin-filename <file> -` formats it, all of it or a range.

use std::ffi::OsString;
use std::ops::Range;
use std::path::Path;
use std::time::Duration;

use serde_json::Value;

use crate::process::{self, Cancel};
use crate::text::{Lines, explain};
use crate::{Error, Finding, Found, Linter, Severity};

const LIMIT: Duration = Duration::from_secs(60);

pub(crate) fn lint(
    found: &Found,
    path: &Path,
    text: Option<&str>,
    cancel: &Cancel,
) -> Result<Vec<Finding>, Error> {
    let mut args = process::args(&[
        "check",
        "--output-format",
        "json",
        "--exit-zero",
        "--quiet",
        "--force-exclude",
    ]);
    let output = run(found, &mut args, path, text, cancel)?;
    let value: Value = serde_json::from_str(output.trim())
        .map_err(|_| Error::Failed(format!("Ruff: unexpected output\n{}", explain(&output))))?;
    let disk;
    let text = match text {
        Some(text) => text,
        None => {
            disk = std::fs::read_to_string(path).unwrap_or_default();
            &disk
        }
    };
    Ok(findings(&value, path, text))
}

pub(crate) fn fix(
    found: &Found,
    path: &Path,
    text: &str,
    cancel: &Cancel,
) -> Result<Option<String>, Error> {
    let mut args = process::args(&[
        "check",
        "--fix",
        "--exit-zero",
        "--quiet",
        "--force-exclude",
    ]);
    let output = run(found, &mut args, path, Some(text), cancel)?;
    // It prints the whole text back; nothing printed is nothing to fix.
    Ok((!output.is_empty() || text.is_empty()).then_some(output))
}

/// `text` (of `path`) formatted, or only `range` of it (bytes; Ruff widens
/// it to whole statements): Ruff reads it with `--stdin-filename <path>`, so
/// the project's configuration applies to that path, and writes the result.
/// Stopped after `limit` or by `cancel`; an error is Ruff's first line.
pub(crate) fn format(
    found: &Found,
    path: &Path,
    text: &str,
    range: Option<Range<usize>>,
    limit: Duration,
    cancel: &Cancel,
) -> Result<String, Error> {
    let mut args = process::args(&["format", "--force-exclude", "--stdin-filename"]);
    args.push(OsString::from(path));
    if let Some(range) = range {
        args.push(
            format!(
                "--range={}-{}",
                place(text, range.start),
                place(text, range.end)
            )
            .into(),
        );
    }
    args.push("-".into());
    let output = process::run(
        &found.program,
        &args,
        &found.root,
        Some(text),
        limit,
        cancel,
    )?;
    if output.code != Some(0) {
        let said = if output.stderr.trim().is_empty() {
            &output.stdout
        } else {
            &output.stderr
        };
        let plain = explain(said);
        let line = plain
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("Ruff did not say why");
        return Err(Error::Failed(
            line.strip_prefix("error:")
                .unwrap_or(line)
                .trim()
                .to_string(),
        ));
    }
    if output.stdout.is_empty() && !text.trim().is_empty() {
        return Err(Error::Failed("Ruff returned no text".into()));
    }
    Ok(output.stdout)
}

/// The byte `at` of `text` as Ruff's `--range` names a place:
/// `<line>:<column>`, both from 1, the column in characters.
fn place(text: &str, at: usize) -> String {
    let at = (0..=at.min(text.len()))
        .rev()
        .find(|&at| text.is_char_boundary(at))
        .unwrap_or(0);
    let before = &text[..at];
    let line = before.matches('\n').count() + 1;
    let start = before.rfind('\n').map_or(0, |newline| newline + 1);
    let column = before[start..].chars().count() + 1;
    format!("{line}:{column}")
}

/// Runs Ruff on `text` (its input, named `path`) or on the file, and returns
/// what it printed.
fn run(
    found: &Found,
    args: &mut Vec<OsString>,
    path: &Path,
    text: Option<&str>,
    cancel: &Cancel,
) -> Result<String, Error> {
    match text {
        Some(_) => {
            args.push("--stdin-filename".into());
            args.push(OsString::from(path));
            args.push("-".into());
        }
        None => args.push(OsString::from(path)),
    }
    let output = process::run(&found.program, args, &found.root, text, LIMIT, cancel)?;
    // With --exit-zero, anything else is Ruff failing to run.
    if output.code != Some(0) {
        return Err(Error::Failed(format!("Ruff: {}", explain(&output.stderr))));
    }
    Ok(output.stdout)
}

/// The findings in Ruff's JSON for `path`, whose text is `text`. Rows and
/// columns are 1-based, columns in characters. Ruff has no severities: a
/// rule is a warning, a text it cannot parse an error.
fn findings(value: &Value, path: &Path, text: &str) -> Vec<Finding> {
    let lines = Lines::new(text);
    let mut out = Vec::new();
    for item in value.as_array().into_iter().flatten() {
        let place = |key: &str| {
            let location = item.get(key)?;
            Some(lines.at_chars(
                location.get("row")?.as_u64()?,
                location.get("column")?.as_u64()?,
            ))
        };
        let Some(start) = place("location") else {
            continue;
        };
        let code = item.get("code").and_then(Value::as_str);
        let syntax = code.is_none_or(|code| code == "invalid-syntax" || code.starts_with("E9"));
        out.push(Finding {
            path: path.to_path_buf(),
            start,
            end: place("end_location").unwrap_or(start).max(start),
            severity: if syntax {
                Severity::Error
            } else {
                Severity::Warning
            },
            message: item
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            linter: Linter::Ruff,
            code: code.map(str::to_owned),
            fixable: item.get("fix").is_some_and(|fix| !fix.is_null()),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Position;
    #[cfg(unix)]
    use crate::test_support::TempDir;

    /// Ruff's JSON, as its documentation gives it.
    const OUTPUT: &str = r#"[
      {"cell":null,"code":"F401","end_location":{"column":10,"row":1},"filename":"/p/app.py","fix":{"applicability":"safe","edits":[],"message":"Remove unused import: `os`"},"location":{"column":8,"row":1},"message":"`os` imported but unused","noqa_row":1,"url":"https://docs.astral.sh/ruff/rules/unused-import"},
      {"cell":null,"code":"E741","end_location":{"column":8,"row":2},"filename":"/p/app.py","fix":null,"location":{"column":7,"row":2},"message":"Ambiguous variable name: `l`","noqa_row":2,"url":""},
      {"cell":null,"code":null,"end_location":{"column":1,"row":4},"filename":"/p/app.py","fix":null,"location":{"column":9,"row":3},"message":"SyntaxError: Expected an expression","noqa_row":null,"url":null}
    ]"#;

    #[test]
    fn findings_are_read_with_character_columns() {
        let text = "import os\né = 1; l = 2\nx = (1 +\n";
        let value: Value = serde_json::from_str(OUTPUT).unwrap();
        let found = findings(&value, Path::new("/p/app.py"), text);
        let brief: Vec<_> = found
            .iter()
            .map(|f| (f.code.as_deref(), f.severity, f.start, f.end, f.fixable))
            .collect();
        assert_eq!(
            brief,
            [
                (
                    Some("F401"),
                    Severity::Warning,
                    Position::new(0, 7),
                    Position::new(0, 9),
                    true
                ),
                // `l` is the 7th character of its line, after a two-byte é.
                (
                    Some("E741"),
                    Severity::Warning,
                    Position::new(1, 7),
                    Position::new(1, 8),
                    false
                ),
                (
                    None,
                    Severity::Error,
                    Position::new(2, 8),
                    Position::new(3, 0),
                    false
                ),
            ]
        );
        assert_eq!(found[0].message, "`os` imported but unused");
    }

    #[cfg(unix)]
    #[test]
    fn unsaved_text_goes_in_and_the_fixed_text_comes_out() {
        let dir = TempDir::new("ruff-run");
        dir.write("out.json", OUTPUT);
        let ruff = dir.linter(
            Linter::Ruff,
            "case \"$*\" in\n  *--fix*) sed 's/^import os$//' < input.txt ;;\n  *) cat out.json ;;\nesac",
        );
        let file = dir.path().join("app.py");
        let text = "import os\né = 1; l = 2\n";
        let findings = ruff
            .lint(&file, Some(text), &Cancel::default())
            .expect("lints");
        assert_eq!(findings.len(), 3);
        let ran = dir.ran();
        assert_eq!(
            ran.args(),
            [
                "check",
                "--output-format",
                "json",
                "--exit-zero",
                "--quiet",
                "--force-exclude",
                "--stdin-filename",
                "./app.py",
                "-"
            ]
        );
        assert_eq!(ran.input, text);
        assert_eq!(
            ruff.fix(&file, text, &Cancel::default()),
            Ok(Some("\né = 1; l = 2\n".into()))
        );
        assert_eq!(dir.ran().args()[..3], ["check", "--fix", "--exit-zero"]);
    }

    /// `ruff format --stdin-filename` gets the unsaved text and gives the formatted one, all of it
    /// or a range; its error is its first line, said as Prettier's is.
    #[cfg(unix)]
    #[test]
    fn formats_unsaved_text_and_ranges() {
        let dir = TempDir::new("ruff-format");
        let file = dir.write("app.py", "on disk\n");
        let text = "é = 1\ny  =  2\nz = 3\n";
        let format = |body: &str, range| {
            dir.linter(Linter::Ruff, body).format(
                &file,
                text,
                range,
                glint_platform::timing::HANG_GUARD,
                &Cancel::default(),
            )
        };
        assert_eq!(
            format("tr a-z A-Z < input.txt", None),
            Ok("é = 1\nY  =  2\nZ = 3\n".into())
        );
        let named = ["format", "--force-exclude", "--stdin-filename", "./app.py"];
        assert_eq!(dir.ran().args(), [&named[..], &["-"]].concat());
        // A range, as lines and character columns from 1: `é` is two bytes and one character,
        // and a place inside it is its start.
        for (from, to, range) in [
            (
                text.find('y').expect("y"),
                text.find('z').expect("z"),
                "--range=2:1-3:1",
            ),
            (1, 2, "--range=1:1-1:2"),
        ] {
            format("cat input.txt", Some(from..to)).expect("formatted");
            assert_eq!(dir.ran().args(), [&named[..], &[range, "-"]].concat());
        }
        for (body, error) in [
            (
                "echo 'error: Failed to parse app.py:1:5: Expected an expression' >&2; exit 2",
                "Failed to parse app.py:1:5: Expected an expression",
            ),
            // Nothing back for a text that has something is never the formatted file.
            ("", "Ruff returned no text"),
        ] {
            assert_eq!(format(body, None), Err(Error::Failed(error.into())));
        }
    }
}
