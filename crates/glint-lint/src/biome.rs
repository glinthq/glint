//! Biome: `biome lint --reporter=json <file>`. Its input mode prints the fixed text, not the
//! findings, so it lints the file on the disk and fixes the text it is given.
//! `biome format --stdin-file-path <file>` formats the text it is given.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use glint_platform::num::saturate;
use serde_json::Value;

use crate::process::{self, Cancel};
use crate::text::{Lines, explain};
use crate::{Error, Finding, Found, Linter, Position, Severity};

const LIMIT: Duration = Duration::from_secs(60);

pub(crate) fn lint(found: &Found, path: &Path, cancel: &Cancel) -> Result<Vec<Finding>, Error> {
    let mut args = process::args(&["lint", "--reporter=json", "--colors=off"]);
    args.push(OsString::from(path));
    let output = process::run(&found.program, &args, &found.root, None, LIMIT, cancel)?;
    let Some(json) = output.stdout.find('{').map(|at| &output.stdout[at..]) else {
        // A file its configuration ignores: nothing to say about it.
        if output.stderr.contains("No files were processed") {
            return Ok(Vec::new());
        }
        return Err(Error::Failed(format!("Biome: {}", explain(&output.stderr))));
    };
    let value: Value = serde_json::from_str(json.trim()).map_err(|_| {
        Error::Failed(format!(
            "Biome: unexpected output\n{}",
            explain(&output.stdout)
        ))
    })?;
    let disk = std::fs::read_to_string(path).unwrap_or_default();
    Ok(findings(&value, path, &disk))
}

pub(crate) fn fix(
    found: &Found,
    path: &Path,
    text: &str,
    cancel: &Cancel,
) -> Result<Option<String>, Error> {
    let mut args = process::args(&["lint", "--write", "--colors=off"]);
    let mut option = OsString::from("--stdin-file-path=");
    option.push(path);
    args.push(option);
    let output = process::run(
        &found.program,
        &args,
        &found.root,
        Some(text),
        LIMIT,
        cancel,
    )?;
    if !matches!(output.code, Some(0 | 1)) {
        return Err(Error::Failed(format!("Biome: {}", explain(&output.stderr))));
    }
    // It prints the whole text back; nothing printed is nothing to fix.
    Ok((!output.stdout.is_empty() || text.is_empty()).then_some(output.stdout))
}

/// `text` (of `path`) formatted: Biome reads it with `--stdin-file-path
/// <path>`, so the project's configuration applies to that path, and writes
/// the result. Stopped after `limit` or by `cancel`; an error is Biome's
/// first diagnostic.
pub(crate) fn format(
    found: &Found,
    path: &Path,
    text: &str,
    limit: Duration,
    cancel: &Cancel,
) -> Result<String, Error> {
    let mut args = process::args(&["format", "--colors=off", "--stdin-file-path"]);
    args.push(OsString::from(path));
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
        return Err(Error::Failed(first_diagnostic(said)));
    }
    // Nothing back for a text that has something: never taken for the
    // formatted file.
    if output.stdout.is_empty() && !text.trim().is_empty() {
        return Err(Error::Failed("Biome returned no text".into()));
    }
    Ok(output.stdout)
}

/// Biome's first diagnostic, without its mark: `Expected an expression …`.
fn first_diagnostic(said: &str) -> String {
    let plain = explain(said);
    plain
        .lines()
        .map(str::trim)
        .find_map(|line| line.strip_prefix(['×', '✖']))
        .or_else(|| plain.lines().map(str::trim).find(|line| !line.is_empty()))
        .unwrap_or("Biome did not say why")
        .trim()
        .to_string()
}

/// The findings in Biome's JSON for `path`, whose text on the disk is `disk`. A finding with no
/// place in the file is left out. Biome calls this format experimental, and 2.4.0 changed it: the
/// words went from `description` to `message`, and [`place`] and [`fixable`] say what else.
fn findings(value: &Value, path: &Path, disk: &str) -> Vec<Finding> {
    let lines = Lines::new(disk);
    let mut out = Vec::new();
    for diagnostic in value
        .get("diagnostics")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some((start, end)) = diagnostic
            .get("location")
            .and_then(|location| place(location, &lines))
        else {
            continue;
        };
        let text = |key: &str| diagnostic.get(key).and_then(Value::as_str);
        out.push(Finding {
            path: path.to_path_buf(),
            start,
            end: end.max(start),
            severity: match text("severity") {
                Some("warning") => Severity::Warning,
                // The second is the word before 2.4.0.
                Some("info" | "information") => Severity::Info,
                Some("hint") => Severity::Hint,
                _ => Severity::Error,
            },
            // Before 2.4.0 `message` was there too, as a list of styled pieces.
            message: text("description")
                .or_else(|| text("message"))
                .unwrap_or_default()
                .to_string(),
            linter: Linter::Biome,
            code: text("category").map(str::to_owned),
            fixable: fixable(diagnostic),
        });
    }
    out
}

/// Where a finding is. Since Biome 2.4.0: `start` and `end`, each a line and a column from 1, the
/// column in characters; line 0 is Biome's word for no place in the file. Before: `span`, byte
/// offsets in the file. The `sourceCode` beside it is not used: some versions drop parts of emoji
/// and accents from it, and the offsets are not moved to match.
fn place(location: &Value, lines: &Lines) -> Option<(Position, Position)> {
    if let Some(span) = location.get("span") {
        let at = |index: usize| Some(lines.position(saturate(span.get(index)?.as_u64()?)));
        return Some((at(0)?, at(1)?));
    }
    let at = |key: &str| {
        let point = location.get(key)?;
        let line = point.get("line")?.as_u64().filter(|line| *line > 0)?;
        Some(lines.at_chars(line, point.get("column")?.as_u64()?))
    };
    Some((at("start")?, at("end")?))
}

/// Whether Biome says that it can fix a finding. Before 2.4.0 it tagged each one it could. Since
/// then a fix shows only as the text of an advice, and only for some rules: its JSON keeps an
/// advice when it points at a place in the file.
fn fixable(diagnostic: &Value) -> bool {
    let any = |key: &str, says: &dyn Fn(&Value) -> bool| {
        diagnostic
            .get(key)
            .and_then(Value::as_array)
            .is_some_and(|items| items.iter().any(says))
    };
    any("tags", &|tag| tag.as_str() == Some("fixable"))
        || any("advices", &|advice| {
            advice
                .get("text")
                .and_then(Value::as_str)
                .is_some_and(|text| text.starts_with("Safe fix:"))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::test_support::TempDir;

    /// Biome 2.2.4 on `let a = 1⏎const é = "ü"; foo(é)⏎function f() { … }` (shortened).
    const OUTPUT: &str = r#"{"summary":{"errors":2,"warnings":1},"diagnostics":[
      {"category":"lint/style/useConst","severity":"warning","description":"This let declares a variable that is only assigned once.","location":{"path":{"file":"a.js"},"span":[0,3],"sourceCode":"let a = 1\nconst é = \"ü\"; foo(é)\nfunction f() { debugger; }\n"},"tags":["fixable"],"source":null},
      {"category":"lint/suspicious/noDebugger","severity":"error","description":"This is an unexpected use of the debugger statement.","location":{"path":{"file":"a.js"},"span":[50,59],"sourceCode":"let a = 1\nconst é = \"ü\"; foo(é)\nfunction f() { debugger; }\n"},"tags":["fixable"],"source":null},
      {"category":"parse","severity":"error","description":"Expected an expression","location":{"path":{"file":"a.js"},"span":[10,11]},"tags":[]},
      {"category":"configuration","severity":"information","description":"No span here","location":{"path":null},"tags":[]}
    ]}"#;

    /// The text of [`PLACES`]: a character of four bytes and two UTF-16 units before a finding,
    /// and a finding of several lines.
    const PLACES_TEXT: &str = "let a = 1\nconst é = \"😀\"; debugger; foo(é)\nfunction f() {\n\treturn a;\n\tfoo(\n\t\t\"b\"\n\t);\n}\n";

    /// What Biome 2.6.12 printed for [`PLACES_TEXT`], `useConst` set to `info` (the summary cut).
    const PLACES: &str = r#"{"summary":{"errors":2,"warnings":1,"infos":1},"diagnostics":[
{"severity":"info","message":"This let declares a variable that is only assigned once.","category":"lint/style/useConst","location":{"path":"a.js","start":{"line":1,"column":1},"end":{"line":1,"column":4}},"advices":[{"start":{"line":1,"column":5},"end":{"line":1,"column":6},"text":"Safe fix: Use const instead."}]},
{"severity":"warning","message":"This function f is unused.","category":"lint/correctness/noUnusedVariables","location":{"path":"a.js","start":{"line":3,"column":10},"end":{"line":3,"column":11}},"advices":[]},
{"severity":"error","message":"This is an unexpected use of the debugger statement.","category":"lint/suspicious/noDebugger","location":{"path":"a.js","start":{"line":2,"column":16},"end":{"line":2,"column":25}},"advices":[]},
{"severity":"error","message":"This code will never be reached ...","category":"lint/correctness/noUnreachable","location":{"path":"a.js","start":{"line":5,"column":2},"end":{"line":7,"column":4}},"advices":[{"start":{"line":4,"column":2},"end":{"line":4,"column":11},"text":"... because this statement will return from the function beforehand"}]}
],"command":"lint"}"#;

    /// What Biome 2.6.12 printed for a file over `files.maxSize` (the summary cut): line 0 is no
    /// place in the file.
    const NO_PLACE: &str = r#"{"summary":{"warnings":1},"diagnostics":[
{"severity":"warning","message":"The size of the file is 130 B, which exceeds the configured maximum of 10 B for this project.\nUse the `files.maxSize` configuration to change the maximum size of files processed, or `files.includes` to ignore the file.","category":"lint","location":{"path":"a.js","start":{"line":0,"column":0},"end":{"line":0,"column":0}},"advices":[]}
],"command":"lint"}"#;

    #[test]
    fn findings_are_read_from_lines_and_character_columns() {
        let value: Value = serde_json::from_str(PLACES).unwrap();
        let found = findings(&value, Path::new("/p/a.js"), PLACES_TEXT);
        let brief: Vec<_> = found
            .iter()
            .map(|f| (f.code.as_deref(), f.severity, f.start, f.end, f.fixable))
            .collect();
        // `debugger;` is at character column 16; é takes two bytes and 😀 four.
        let line = PLACES_TEXT.lines().nth(1).unwrap();
        assert_eq!(line.find("debugger;"), Some(19));
        assert_eq!(
            brief,
            [
                (
                    Some("lint/style/useConst"),
                    Severity::Info,
                    Position::new(0, 0),
                    Position::new(0, 3),
                    true
                ),
                (
                    Some("lint/correctness/noUnusedVariables"),
                    Severity::Warning,
                    Position::new(2, 9),
                    Position::new(2, 10),
                    false
                ),
                (
                    Some("lint/suspicious/noDebugger"),
                    Severity::Error,
                    Position::new(1, 19),
                    Position::new(1, 28),
                    false
                ),
                // An advice that is no fix.
                (
                    Some("lint/correctness/noUnreachable"),
                    Severity::Error,
                    Position::new(4, 1),
                    Position::new(6, 3),
                    false
                ),
            ]
        );
        assert_eq!(
            found[2].message,
            "This is an unexpected use of the debugger statement."
        );

        let value: Value = serde_json::from_str(NO_PLACE).unwrap();
        assert_eq!(findings(&value, Path::new("/p/a.js"), PLACES_TEXT), []);
    }

    #[test]
    fn findings_are_read_from_byte_spans() {
        let source = "let a = 1\nconst é = \"ü\"; foo(é)\nfunction f() { debugger; }\n";
        assert_eq!(&source[50..59], "debugger;");
        let value: Value = serde_json::from_str(OUTPUT).unwrap();
        let found = findings(&value, Path::new("/p/a.js"), source);
        let brief: Vec<_> = found
            .iter()
            .map(|f| (f.code.as_deref(), f.severity, f.start, f.end, f.fixable))
            .collect();
        assert_eq!(
            brief,
            [
                (
                    Some("lint/style/useConst"),
                    Severity::Warning,
                    Position::new(0, 0),
                    Position::new(0, 3),
                    true
                ),
                (
                    Some("lint/suspicious/noDebugger"),
                    Severity::Error,
                    Position::new(2, 15),
                    Position::new(2, 24),
                    true
                ),
                // Without a span: skipped.
                (
                    Some("parse"),
                    Severity::Error,
                    Position::new(1, 0),
                    Position::new(1, 1),
                    false
                ),
            ]
        );
    }

    /// Biome 2.2.4's answer for this text (shortened): the source it sends along has lost a part
    /// of the emoji, while the span is that of the file.
    #[test]
    fn a_byte_span_is_a_place_in_the_file_not_in_the_source_sent_along() {
        let text = "\"é 👨\u{200d}👩\u{200d}👧\"; debugger;\n";
        let value: Value = serde_json::from_str(
            r#"{"diagnostics":[{"category":"lint/suspicious/noDebugger","severity":"error","description":"This is an unexpected use of the debugger statement.","location":{"path":{"file":"a.js"},"span":[25,34],"sourceCode":"\"é 👨\"; debugger;\n"},"tags":["fixable"],"source":null}]}"#,
        )
        .unwrap();
        let found = findings(&value, Path::new("/p/a.js"), text);
        assert_eq!(&text[25..34], "debugger;");
        assert_eq!(
            (found[0].start, found[0].end),
            (Position::new(0, 25), Position::new(0, 34))
        );
    }

    /// The saved file is linted, whatever text is given: Biome's input mode prints the fixed
    /// text, not the findings. The text given is the one fixed.
    #[cfg(unix)]
    #[test]
    fn the_saved_file_is_linted_and_the_given_text_fixed() {
        let dir = TempDir::new("biome-run");
        dir.write("out.json", OUTPUT);
        let biome = dir.linter(
            Linter::Biome,
            "case \"$*\" in\n  *--write*) tr a-z A-Z < input.txt ;;\n  *) echo 'The --json option is unstable' >&2; cat out.json; exit 1 ;;\nesac",
        );
        let file = dir.write("a.js", "let a = 1\n");
        let findings = biome
            .lint(&file, Some("ignored: unsaved"), &Cancel::default())
            .expect("lints");
        assert_eq!(findings.len(), 3);
        assert!(
            findings
                .iter()
                .all(|f| f.path == file && f.linter == Linter::Biome)
        );
        assert_eq!(
            dir.ran().args(),
            ["lint", "--reporter=json", "--colors=off", "./a.js"]
        );
        assert_eq!(
            biome.fix(&file, "let a = 1\n", &Cancel::default()),
            Ok(Some("LET A = 1\n".into()))
        );
        assert_eq!(
            dir.ran().args(),
            [
                "lint",
                "--write",
                "--colors=off",
                "--stdin-file-path=./a.js"
            ]
        );
    }

    /// `biome format --stdin-file-path` gets the unsaved text and gives the formatted one; its
    /// error is its first diagnostic, said as Prettier's is.
    #[cfg(unix)]
    #[test]
    fn formats_unsaved_text() {
        let dir = TempDir::new("biome-format");
        let file = dir.write("src/a.ts", "on disk\n");
        let format = |body: &str, range| {
            dir.linter(Linter::Biome, body).format(
                &file,
                "let a = 1\n",
                range,
                glint_platform::timing::HANG_GUARD,
                &Cancel::default(),
            )
        };
        // The unsaved text, not the file's.
        assert_eq!(
            format("tr a-z A-Z < input.txt", None),
            Ok("LET A = 1\n".into())
        );
        let ran = dir.ran();
        assert_eq!(
            ran.args(),
            ["format", "--colors=off", "--stdin-file-path", "./src/a.ts"]
        );
        assert_eq!(ran.cwd, ".");
        for (body, range, error) in [
            (
                "printf 'a.ts:1:5 parse ━━━━\\n\\n  × Expected an expression but instead found =.\\n\\n  > 1 │ let = 1\\n' >&2; exit 1",
                None,
                "Expected an expression but instead found =.",
            ),
            // Nothing back for a text that has something is never the formatted file.
            ("", None, "Biome returned no text"),
            (
                "cat input.txt",
                Some(0..3),
                "Biome formats whole files only",
            ),
        ] {
            assert_eq!(
                format(body, range),
                Err(Error::Failed(error.into())),
                "{body}"
            );
        }
    }
}
