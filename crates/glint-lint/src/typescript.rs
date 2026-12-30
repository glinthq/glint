//! TypeScript: the project's own `tsc` checks the types of the projects a
//! `tsconfig.json` stands for — what the project's build (`tsc -b`) would
//! report — and writes nothing (`--noEmit`).
//!
//! A `tsconfig.json` that only lists its projects (`"files": []` and
//! `"references"`, as Vite's templates have it) is checked through each of
//! them (`tsconfig.app.json`, `tsconfig.node.json`); one that has files of its
//! own is checked itself, and its references too. One run covers every file
//! of those projects, the configurations' own errors included (an option the
//! TypeScript in use no longer takes).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use glint_platform::num::saturate;
use serde_json::Value;

use crate::process::{self, Cancel};
use crate::text::{char_column, explain};
use crate::{Error, Finding, Found, Linter, Position, Severity};

/// A large project takes a while to check.
const LIMIT: Duration = Duration::from_secs(10 * 60);

pub(crate) fn lint(found: &Found, cancel: &Cancel) -> Result<Vec<Finding>, Error> {
    let mut findings: Vec<Finding> = Vec::new();
    let mut lines = Lines::default();
    for config in projects(&found.root.join("tsconfig.json")) {
        let config = config
            .strip_prefix(&found.root)
            .unwrap_or(&config)
            .to_path_buf();
        let mut args = process::args(&["--noEmit", "--pretty", "false", "-p"]);
        args.push(config.clone().into_os_string());
        let output = process::run(&found.program, &args, &found.root, None, LIMIT, cancel)?;
        let (found_here, diagnostics) = parse(
            &output.stdout,
            &found.root,
            &found.root.join(&config),
            &mut lines,
        );
        // Not one diagnostic and a failure: tsc could not run at all.
        if diagnostics == 0 && output.code != Some(0) {
            let said = if output.stderr.trim().is_empty() {
                &output.stdout
            } else {
                &output.stderr
            };
            return Err(Error::Failed(format!("TypeScript: {}", explain(said))));
        }
        for finding in found_here {
            if !findings.contains(&finding) {
                findings.push(finding);
            }
        }
    }
    Ok(findings)
}

/// The configurations to check for the `tsconfig.json` at `root_config`: its
/// references (a folder stands for its `tsconfig.json`), and itself unless it
/// has no files of its own (`"files": []` and no `"include"`).
pub(crate) fn projects(root_config: &Path) -> Vec<PathBuf> {
    let Some(config) = read_jsonc(root_config) else {
        return vec![root_config.to_path_buf()];
    };
    let dir = root_config.parent().unwrap_or(Path::new("."));
    let mut out = Vec::new();
    let only_references = config
        .get("files")
        .and_then(Value::as_array)
        .is_some_and(|files| files.is_empty())
        && config.get("include").is_none();
    if !only_references {
        out.push(root_config.to_path_buf());
    }
    for reference in config
        .get("references")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(path) = reference.get("path").and_then(Value::as_str) else {
            continue;
        };
        let path = dir.join(path);
        let path = if path.is_dir() {
            path.join("tsconfig.json")
        } else {
            path
        };
        if path.is_file() && !out.contains(&path) {
            out.push(path);
        }
    }
    if out.is_empty() {
        out.push(root_config.to_path_buf());
    }
    out
}

/// The lines of the files findings are in, read once a run (a column is a
/// character count; a finding's is in bytes).
#[derive(Default)]
struct Lines(HashMap<PathBuf, Vec<String>>);

impl Lines {
    fn line(&mut self, path: &Path, line: u32) -> String {
        self.0
            .entry(path.to_path_buf())
            .or_insert_with(|| {
                std::fs::read_to_string(path)
                    .map(|text| text.lines().map(str::to_owned).collect())
                    .unwrap_or_default()
            })
            .get(line as usize)
            .cloned()
            .unwrap_or_default()
    }
}

/// The findings in `tsc --pretty false`'s output (paths from `root`), and how
/// many diagnostics there were. A diagnostic without a place (an option tsc
/// cannot read) is the configuration's (`config`), on its first line.
fn parse(output: &str, root: &Path, config: &Path, lines: &mut Lines) -> (Vec<Finding>, usize) {
    let mut out: Vec<Finding> = Vec::new();
    let mut count = 0;
    for line in output.lines() {
        // A message's further lines are indented under it, two spaces a level
        // of its chain of reasons. The indentation is kept, as the TypeScript
        // server keeps it in its message: it says which line explains which.
        if line.starts_with(' ') || line.starts_with('\t') {
            if let Some(last) = out.last_mut()
                && !line.trim().is_empty()
            {
                last.message.push('\n');
                last.message.push_str(line.trim_end());
            }
            continue;
        }
        let Some((place, rest)) = split_place(line) else {
            continue;
        };
        let Some((kind, rest)) = rest.split_once(' ') else {
            continue;
        };
        let severity = match kind {
            "error" => Severity::Error,
            "warning" => Severity::Warning,
            "suggestion" | "message" => Severity::Info,
            _ => continue,
        };
        let Some((code, message)) = rest.split_once(": ") else {
            continue;
        };
        if !code.starts_with("TS") {
            continue;
        }
        count += 1;
        let (path, row, column) = match place {
            Some((file, row, column)) => {
                (normalize(&root.join(file)), row.saturating_sub(1), column)
            }
            None => (config.to_path_buf(), 0, 1),
        };
        // tsc names files outside the project with `../`: not the project's.
        if !path.starts_with(root) {
            continue;
        }
        let text = lines.line(&path, row);
        let start = char_column(&text, u64::from(column));
        let end = word_end(&text, start);
        out.push(Finding {
            path,
            start: Position::new(row, saturate(start)),
            end: Position::new(row, saturate(end)),
            severity,
            message: message.to_string(),
            linter: Linter::TypeScript,
            code: Some(code.to_string()),
            fixable: false,
        });
    }
    (out, count)
}

/// `path` with its `.` and `..` resolved by name (tsc writes `../lib/a.ts`).
fn normalize(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// `src/a.ts(12,5): error TS2322: …` → (`Some((src/a.ts, 12, 5))`, `error TS2322: …`);
/// `error TS5083: …` → (`None`, the same).
#[allow(clippy::type_complexity)]
fn split_place(line: &str) -> Option<(Option<(&str, u32, u32)>, &str)> {
    if line.starts_with("error TS") || line.starts_with("warning TS") {
        return Some((None, line));
    }
    let (head, rest) = line.split_once("): ")?;
    let open = head.rfind('(')?;
    let (row, column) = head[open + 1..].split_once(',')?;
    Some((
        Some((
            &head[..open],
            row.trim().parse().ok()?,
            column.trim().parse().ok()?,
        )),
        rest,
    ))
}

/// Where the word at byte `start` of `line` ends (one character on, when
/// there is none to mark).
fn word_end(line: &str, start: usize) -> usize {
    let rest = &line[start.min(line.len())..];
    let word: usize = rest
        .chars()
        .take_while(|c| {
            c.is_alphanumeric() || matches!(c, '_' | '$' | '"' | '\'' | '.' | '-' | '@')
        })
        .map(char::len_utf8)
        .sum();
    if word > 0 {
        start + word
    } else {
        start + rest.chars().next().map_or(0, char::len_utf8)
    }
}

/// The JSON of a file that may have comments and trailing commas, as
/// `tsconfig.json` and `jsconfig.json` do. `None` when it cannot be read or is
/// not JSON even without them.
pub fn read_jsonc(path: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&strip_jsonc(&text)).ok()
}

/// `text` without its comments (`//`, `/* */`) and trailing commas, strings
/// left as they are.
fn strip_jsonc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            match c {
                '\\' => out.extend(chars.next()),
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                in_string = true;
                out.push(c);
            }
            ('/', Some('/')) => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            ('/', Some('*')) => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
            }
            _ => out.push(c),
        }
    }
    // Trailing commas: a comma whose next non-blank character closes.
    let bytes: Vec<char> = out.chars().collect();
    let mut cleaned = String::with_capacity(out.len());
    let mut in_string = false;
    let mut escaped = false;
    for (ix, &c) in bytes.iter().enumerate() {
        if in_string {
            cleaned.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        if c == '"' {
            in_string = true;
        }
        if c == ',' {
            let next = bytes[ix + 1..].iter().find(|c| !c.is_whitespace());
            if matches!(next, Some('}' | ']')) {
                continue;
            }
        }
        cleaned.push(c);
    }
    cleaned
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tsc_output_reads_as_findings() {
        let root = glint_platform::temp::run_dir("glint-tsc-parse");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("src/app.ts"),
            "const a = 1;\nconst ünïcode: number = \"x\";\n",
        )
        .unwrap();
        std::fs::write(
            root.join("tsconfig.app.json"),
            "{\n  \"compilerOptions\": {}\n}\n",
        )
        .unwrap();
        let output = "src/app.ts(2,7): error TS2322: Type 'string' is not assignable to type 'number'.\n\
                      tsconfig.app.json(2,3): error TS5101: Option 'baseUrl' is deprecated and will stop functioning in TypeScript 7.0.\n  \
                      Visit https://aka.ms/ts6 for migration information.\n\
                      error TS5083: Cannot read file 'missing.json'.\n\
                      ../elsewhere/node_modules/x/index.d.ts(1,1): error TS2717: Not the project's.\n\
                      Found 4 errors.\n";
        let config = root.join("tsconfig.app.json");
        let (findings, count) = parse(output, &root, &config, &mut Lines::default());
        assert_eq!(count, 4);
        assert_eq!(findings.len(), 3, "a file outside the project is not its");
        let typed = &findings[0];
        assert_eq!(typed.path, root.join("src/app.ts"));
        assert_eq!(typed.start, Position::new(1, 6));
        // The word: `ünïcode` is 9 bytes.
        assert_eq!(typed.end, Position::new(1, 15));
        assert_eq!(typed.code.as_deref(), Some("TS2322"));
        assert_eq!(typed.severity, Severity::Error);
        let option = &findings[1];
        assert_eq!(option.path, config);
        // A further line keeps tsc's indentation, untrimmed.
        assert!(
            option
                .message
                .ends_with("\n  Visit https://aka.ms/ts6 for migration information.")
        );
        // No place: the configuration's first line.
        assert_eq!(findings[2].path, config);
        assert_eq!(findings[2].start, Position::new(0, 0));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_solution_config_is_checked_through_its_projects() {
        let root = glint_platform::temp::run_dir("glint-tsc-projects");
        std::fs::create_dir_all(root.join("packages/lib")).unwrap();
        std::fs::write(
            root.join("tsconfig.json"),
            "{\n  // Vite's template\n  \"files\": [],\n  \"references\": [\n    { \"path\": \"./tsconfig.app.json\" },\n    { \"path\": \"./tsconfig.node.json\" }, /* trailing */\n    { \"path\": \"packages/lib\" },\n    { \"path\": \"./gone.json\" },\n  ],\n}\n",
        )
        .unwrap();
        for name in [
            "tsconfig.app.json",
            "tsconfig.node.json",
            "packages/lib/tsconfig.json",
        ] {
            std::fs::write(root.join(name), "{}").unwrap();
        }
        assert_eq!(
            projects(&root.join("tsconfig.json")),
            [
                root.join("tsconfig.app.json"),
                root.join("tsconfig.node.json"),
                root.join("packages/lib/tsconfig.json"),
            ],
            "its projects, not the list itself; a missing one left out"
        );
        // A config with files of its own is checked itself.
        std::fs::write(root.join("tsconfig.json"), "{ \"include\": [\"src\"] }").unwrap();
        assert_eq!(
            projects(&root.join("tsconfig.json")),
            [root.join("tsconfig.json")]
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn comments_and_trailing_commas_are_stripped_not_strings() {
        let text =
            "{ \"a\": \"//not a comment\", // one\n \"b\": [1, 2,], /* two */ \"c\": \"x,]\", }";
        let value: Value = serde_json::from_str(&strip_jsonc(text)).expect("json");
        assert_eq!(value["a"], "//not a comment");
        assert_eq!(value["b"], serde_json::json!([1, 2]));
        assert_eq!(value["c"], "x,]");
    }
}

// The stand-in programs are shell scripts.
#[cfg(test)]
#[cfg(unix)]
mod run_tests {
    use crate::test_support::TempDir;
    use crate::{Cancel, Linter};

    /// A Vite project: its `tsconfig.json` lists the app's and the tooling's
    /// projects, and the project's own `tsc` checks each of them (writing
    /// nothing); what it reports lands on the files, the configuration's
    /// own error on the configuration.
    #[test]
    fn the_projects_own_tsc_checks_each_project() {
        let dir = TempDir::new("tsc-run");
        dir.write(
            "tsconfig.json",
            "{ \"files\": [], \"references\": [{ \"path\": \"./tsconfig.app.json\" }, { \"path\": \"./tsconfig.node.json\" }] }",
        );
        let config = dir.write(
            "tsconfig.app.json",
            "{\n  \"compilerOptions\": {\n    \"baseUrl\": \".\"\n  }\n}\n",
        );
        dir.write("tsconfig.node.json", "{}\n");
        let app = dir.write("src/app.ts", "let count: number = \"one\";\n");
        // Notes each run; reports for the app's project, one error by both.
        let tsc = dir.linter(
            Linter::TypeScript,
            r#"echo "$@" >> runs.txt
echo "src/app.ts(1,5): error TS2322: Type 'string' is not assignable to type 'number'."
case "$*" in
  *tsconfig.app.json*)
    echo "tsconfig.app.json(3,5): error TS5101: Option 'baseUrl' is deprecated."
    echo "  Visit https://aka.ms/ts6 for migration information."
esac
exit 2"#,
        );
        let findings = tsc.lint_project(&Cancel::default()).expect("checked");
        let runs = std::fs::read_to_string(dir.path().join("runs.txt")).expect("ran");
        assert_eq!(
            runs.lines().collect::<Vec<_>>(),
            [
                "--noEmit --pretty false -p tsconfig.app.json",
                "--noEmit --pretty false -p tsconfig.node.json"
            ],
            "each project, writing nothing"
        );
        let found: Vec<_> = findings
            .iter()
            .map(|f| (&f.path, f.code.as_deref(), f.message.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                (
                    &app,
                    Some("TS2322"),
                    "Type 'string' is not assignable to type 'number'."
                ),
                (
                    &config,
                    Some("TS5101"),
                    "Option 'baseUrl' is deprecated.\n  Visit https://aka.ms/ts6 for migration information."
                ),
            ]
        );
        // A file's own findings, as a file linter gives them.
        assert_eq!(
            tsc.lint(&app, None, &Cancel::default()).as_deref(),
            Ok(&findings[..1])
        );
    }
}
