//! ESLint: `eslint --format json-with-metadata`, the text on its input.
//!
//! Besides the findings, its JSON holds what VS Code's ESLint extension makes its quick fixes of:
//! each problem's `fix` and `suggestions`, and each rule's page in `metadata.rulesMeta`.
//! [`quick_fixes`] makes the same rows, in the extension's order and words.

use std::collections::HashSet;
use std::ffi::OsString;
use std::ops::RangeInclusive;
use std::path::Path;
use std::time::Duration;

use serde_json::Value;

use crate::process::{self, Cancel};
use crate::quick_fix::{
    DisableComment, Fixes, QuickFix, QuickFixAction, QuickFixOptions, Report, Suggestion, TextEdit,
    Utf16Offsets, applicable,
};
use crate::text::{Lines, explain};
use crate::{Error, Finding, Found, Linter, Position, Severity};

const LIMIT: Duration = Duration::from_secs(60);

/// The rule VS Code's extension gives ESLint's "Unused eslint-disable
/// directive" problems, which have none but have a fix (the comment's
/// removal).
const UNUSED_DIRECTIVE: &str = "unused-disable-directive";
const UNUSED_DIRECTIVE_PAGE: &str =
    "https://eslint.org/docs/latest/use/configure/rules#report-unused-eslint-disable-comments";

pub(crate) fn lint(
    found: &Found,
    path: &Path,
    text: Option<&str>,
    cancel: &Cancel,
) -> Result<Report, Error> {
    let value = run(found, path, text, false, cancel)?;
    // The text ESLint read: the one given, else the file's.
    let disk;
    let text = match text {
        Some(text) => text,
        None => {
            disk = std::fs::read_to_string(path).unwrap_or_default();
            &disk
        }
    };
    Ok(report(&value, path, text))
}

pub(crate) fn fix(
    found: &Found,
    path: &Path,
    text: &str,
    cancel: &Cancel,
) -> Result<Option<String>, Error> {
    let value = run(found, path, Some(text), true, cancel)?;
    Ok(results(&value)
        .first()
        .and_then(|result| result.get("output"))
        .and_then(Value::as_str)
        .map(str::to_owned))
}

fn run(
    found: &Found,
    path: &Path,
    text: Option<&str>,
    fix: bool,
    cancel: &Cancel,
) -> Result<Value, Error> {
    // `json-with-metadata` (ESLint 5.16 and newer) is `json` with the rules'
    // metadata beside it: their pages.
    let mut args = process::args(&["--format", "json-with-metadata", "--no-color"]);
    if fix {
        args.push("--fix-dry-run".into());
    }
    match text {
        Some(_) => {
            args.push("--stdin".into());
            args.push("--stdin-filename".into());
            args.push(OsString::from(path));
        }
        None => args.push(OsString::from(path)),
    }
    let output = process::run(&found.program, &args, &found.root, text, LIMIT, cancel)?;
    // 0: clean; 1: it found errors; 2: it could not run.
    if !matches!(output.code, Some(0 | 1)) {
        let said = if output.stderr.trim().is_empty() {
            &output.stdout
        } else {
            &output.stderr
        };
        return Err(Error::Failed(format!("ESLint: {}", explain(said))));
    }
    serde_json::from_str(output.stdout.trim()).map_err(|_| {
        // Not its JSON: node failing to start it, say. Its own words, if any.
        let said = if output.stderr.trim().is_empty() {
            &output.stdout
        } else {
            &output.stderr
        };
        Error::Failed(format!("ESLint: {}", explain(said)))
    })
}

/// The files' results: `json-with-metadata`'s `results`, or `json`'s whole
/// array.
fn results(value: &Value) -> &[Value] {
    value
        .get("results")
        .unwrap_or(value)
        .as_array()
        .map_or(&[], Vec::as_slice)
}

/// The findings in ESLint's JSON for `path`, whose text is `text`, with what
/// ESLint offers for each. Lines are 1-based; columns are 1-based UTF-16 code
/// units, the end exclusive; fix ranges are UTF-16 offsets into the text.
fn report(value: &Value, path: &Path, text: &str) -> Report {
    let lines = Lines::new(text);
    let offsets = Utf16Offsets::new(text);
    let rules = value.get("metadata").and_then(|meta| meta.get("rulesMeta"));
    let mut out = Report::default();
    for result in results(value) {
        for message in result
            .get("messages")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let said = message
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let mut rule = message.get("ruleId").and_then(Value::as_str);
            // "File ignored because of a matching ignore pattern", "… because
            // no matching configuration was supplied": not a problem of the file.
            if rule.is_none() && said.starts_with("File ignored") {
                continue;
            }
            // As VS Code's extension names it, so that it can be fixed.
            if rule.is_none() && said.starts_with("Unused eslint-disable directive") {
                rule = Some(UNUSED_DIRECTIVE);
            }
            let number = |key: &str| message.get(key).and_then(Value::as_u64);
            let (line, column) = (number("line").unwrap_or(1), number("column").unwrap_or(1));
            let start = lines.at_utf16(line, column);
            let end = match (number("endLine"), number("endColumn")) {
                (Some(line), Some(column)) => lines.at_utf16(line, column).max(start),
                _ => start,
            };
            let fatal = message.get("fatal").and_then(Value::as_bool) == Some(true);
            let fix = edit(message.get("fix"), &offsets);
            out.findings.push(Finding {
                path: path.to_path_buf(),
                start,
                end,
                severity: match number("severity") {
                    Some(1) if !fatal => Severity::Warning,
                    _ => Severity::Error,
                },
                message: said.to_string(),
                linter: Linter::Eslint,
                code: rule.map(str::to_owned),
                fixable: fix.is_some(),
            });
            let suggestions = message
                .get("suggestions")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|suggestion| {
                    Some(Suggestion {
                        description: suggestion.get("desc")?.as_str()?.to_string(),
                        edit: edit(suggestion.get("fix"), &offsets)?,
                    })
                })
                .collect();
            let documentation = match rule {
                Some(UNUSED_DIRECTIVE) => Some(UNUSED_DIRECTIVE_PAGE.to_string()),
                Some(rule) => rules
                    .and_then(|rules| rules.get(rule))
                    .and_then(|meta| meta.get("docs"))
                    .and_then(|docs| docs.get("url"))
                    .and_then(Value::as_str)
                    .and_then(web_page),
                None => None,
            };
            out.fixes.push(Fixes {
                fix,
                suggestions,
                documentation,
            });
        }
    }
    out
}

/// ESLint's `{ "range": [from, to], "text": … }`, in bytes of the text.
fn edit(fix: Option<&Value>, offsets: &Utf16Offsets) -> Option<TextEdit> {
    let fix = fix?;
    let range = fix.get("range")?.as_array()?;
    let from = usize::try_from(range.first()?.as_u64()?).ok()?;
    let to = usize::try_from(range.get(1)?.as_u64()?).ok()?;
    let start = offsets.byte(from);
    let end = offsets.byte(to).max(start);
    let text = fix.get("text").and_then(Value::as_str).unwrap_or_default();
    Some(TextEdit::new(start..end, text))
}

/// `url`, if it is a web page. A rule's metadata is the project's code: an
/// address in another scheme (`file:`, an app's own) is not opened.
fn web_page(url: &str) -> Option<String> {
    let url = url.trim();
    let scheme = url.split_once("://")?.0;
    (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
        .then(|| url.to_string())
}

/// The quick-fix rows for ESLint's findings of `report` that touch `lines` of
/// `text`, as VS Code's ESLint extension makes them: per rule, in the order
/// the rules come, its fix, its suggestions, "Disable … for this line", "Fix
/// all … problems", "Disable … for the entire file", "Show documentation for
/// …"; then "Fix all auto-fixable problems". Where a rule has several
/// problems there, the one under byte `caret`, else the nearest, is the one
/// fixed (with no "Fix this" row when the one under the caret has no fix) and
/// disabled. A finding without a rule (a parsing error) has none.
pub(crate) fn quick_fixes(
    report: &Report,
    path: &Path,
    text: &str,
    lines: RangeInclusive<u32>,
    caret: usize,
    options: &QuickFixOptions,
) -> Vec<QuickFix> {
    let starts = line_starts(text);
    let offset = |position: Position| {
        starts
            .get(position.line as usize)
            .map_or(text.len(), |start| start + position.column as usize)
    };
    // How far a finding is from the caret: 0 under it.
    let distance = |finding: &Finding| {
        let (start, end) = (offset(finding.start), offset(finding.end));
        if (start..=end).contains(&caret) {
            0
        } else {
            start.abs_diff(caret).min(end.abs_diff(caret))
        }
    };
    let rule_of = |index: usize| {
        let finding = &report.findings[index];
        (finding.linter == Linter::Eslint)
            .then_some(finding.code.as_deref())
            .flatten()
    };
    let scoped: Vec<usize> = (0..report.findings.len().min(report.fixes.len()))
        .filter(|&index| {
            let finding = &report.findings[index];
            rule_of(index).is_some()
                && finding.start.line <= *lines.end()
                && finding.end.line >= *lines.start()
        })
        .collect();
    let mut rules: Vec<&str> = Vec::new();
    for &index in &scoped {
        if let Some(rule) = rule_of(index)
            && !rules.contains(&rule)
        {
            rules.push(rule);
        }
    }
    // As VS Code's: the "fix all" rows only where a problem there is fixed.
    let fixes_here = scoped
        .iter()
        .any(|&index| report.fixes[index].fix.is_some());
    let row =
        |title: String, preferred: bool, about_problem: bool, action: QuickFixAction| QuickFix {
            title,
            preferred,
            about_problem,
            action,
        };
    let mut out = Vec::new();
    let mut titles = HashSet::new();
    for rule in rules {
        let mut problems: Vec<usize> = scoped
            .iter()
            .copied()
            .filter(|&index| rule_of(index) == Some(rule))
            .collect();
        problems.sort_by_key(|&index| distance(&report.findings[index]));
        let nearest = problems[0];
        // "Fix this" is the problem under the caret, if one is: when it has
        // no fix, no other problem is fixed in its name. Else the nearest
        // that has one.
        let under: Vec<usize> = problems
            .iter()
            .copied()
            .filter(|&index| distance(&report.findings[index]) == 0)
            .collect();
        let candidates = if under.is_empty() { &problems } else { &under };
        if let Some(fix) = candidates
            .iter()
            .find_map(|&index| report.fixes[index].fix.clone())
        {
            out.push(row(
                format!("Fix this {rule} problem"),
                true,
                true,
                QuickFixAction::Edit(vec![fix]),
            ));
        }
        for &index in &problems {
            for suggestion in &report.fixes[index].suggestions {
                let title = format!("{} ({rule})", suggestion.description);
                if titles.insert(title.clone()) {
                    out.push(row(
                        title,
                        false,
                        true,
                        QuickFixAction::Edit(vec![suggestion.edit.clone()]),
                    ));
                }
            }
        }
        // A comment that turns off a rule which is not there would itself be
        // reported.
        let disable = options.disable.filter(|_| rule != UNUSED_DIRECTIVE);
        if let Some(style) = disable
            && let Some(edit) =
                disable_line(path, text, report.findings[nearest].start.line, rule, style)
        {
            out.push(row(
                format!("Disable {rule} for this line"),
                false,
                false,
                QuickFixAction::Edit(vec![edit]),
            ));
        }
        if fixes_here {
            let same = applicable(
                (0..report.findings.len().min(report.fixes.len()))
                    .filter(|&index| rule_of(index) == Some(rule))
                    .filter_map(|index| report.fixes[index].fix.as_ref()),
            );
            if same.len() > 1 {
                out.push(row(
                    format!("Fix all {rule} problems"),
                    false,
                    false,
                    QuickFixAction::Edit(same),
                ));
            }
        }
        if disable.is_some()
            && let Some(edit) = disable_file(path, text, rule)
        {
            out.push(row(
                format!("Disable {rule} for the entire file"),
                false,
                false,
                QuickFixAction::Edit(vec![edit]),
            ));
        }
        if options.documentation
            && let Some(page) = problems
                .iter()
                .find_map(|&index| report.fixes[index].documentation.clone())
        {
            out.push(row(
                format!("Show documentation for {rule}"),
                false,
                false,
                QuickFixAction::Open(page),
            ));
        }
    }
    if fixes_here {
        out.push(row(
            "Fix all auto-fixable problems".to_string(),
            false,
            false,
            QuickFixAction::FixAll,
        ));
    }
    out
}

/// The byte where each line of `text` starts.
fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    starts.extend(text.match_indices('\n').map(|(at, _)| at + 1));
    starts
}

/// Vue, Svelte and Astro files: JavaScript only in their `<script>` blocks (and
/// Astro's front matter), where `//` is a comment. Elsewhere it is text.
fn is_component(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["vue", "svelte", "astro"]
                .iter()
                .any(|kind| extension.eq_ignore_ascii_case(kind))
        })
}

/// The byte ranges of `text` that hold script in a component: the inside of
/// each `<script …>` block, and Astro's `---` front matter.
fn script_ranges(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut ranges = Vec::new();
    let mut first = text.lines();
    if first.next().map(str::trim_end) == Some("---") {
        let body = text.find('\n').map_or(text.len(), |at| at + 1);
        let mut at = body;
        for line in text[body..].split_inclusive('\n') {
            if line.trim_end() == "---" {
                ranges.push(body..at);
                break;
            }
            at += line.len();
        }
    }
    let lower = text.to_ascii_lowercase();
    let mut from = 0;
    while let Some(open) = lower[from..].find("<script").map(|at| from + at) {
        let Some(body) = lower[open..].find('>').map(|at| open + at + 1) else {
            break;
        };
        let end = lower[body..]
            .find("</script")
            .map_or(text.len(), |at| body + at);
        ranges.push(body..end);
        from = end;
    }
    ranges
}

/// Whether line `line` of `text` lies wholly inside a script range.
fn in_script(text: &str, starts: &[usize], line: u32) -> bool {
    let Some(&start) = starts.get(line as usize) else {
        return false;
    };
    let end = starts
        .get(line as usize + 1)
        .map_or(text.len(), |next| next - 1);
    script_ranges(text)
        .iter()
        .any(|range| range.start <= start && end <= range.end)
}

/// Where `, <rule>` goes in a disable comment that starts at byte `at` of
/// `line`: before its ` -- description`, else before a block comment's end,
/// else at the line's end (VS Code's `getDisableRuleEditInsertionIndex`, the
/// search started at the comment).
fn rule_list_end(line: &str, at: usize, block: bool) -> usize {
    let back_over_spaces = |mut end: usize| {
        while end > at && line.as_bytes()[end - 1] == b' ' {
            end -= 1;
        }
        end
    };
    if let Some(dashes) = line[at..].find("--") {
        return back_over_spaces(at + dashes);
    }
    match line[at..].find("*/") {
        Some(close) if block => back_over_spaces(at + close),
        _ => line.len(),
    }
}

/// The edit that turns `rule` off for line `line` (0-based) of `text`, as
/// `eslint.codeAction.disableRuleComment` says; `None` where a comment cannot
/// go (a component's markup).
fn disable_line(
    path: &Path,
    text: &str,
    line: u32,
    rule: &str,
    style: DisableComment,
) -> Option<TextEdit> {
    let starts = line_starts(text);
    if is_component(path) && !in_script(text, &starts, line) {
        return None;
    }
    let lines = Lines::new(text);
    let start = *starts.get(line as usize)?;
    let current = lines.line(line as usize);
    // A comment of the same kind already there gets the rule added.
    let add_to = |row: usize, said: &str, directive: &str| -> Option<TextEdit> {
        for (opener, block) in [("//", false), ("/*", true)] {
            let comment = format!("{opener} {directive}");
            if let Some(at) = said.find(&comment) {
                let end = rule_list_end(said, at + comment.len(), block);
                return Some(TextEdit::insert(starts[row] + end, format!(", {rule}")));
            }
        }
        None
    };
    if style.same_line {
        if let Some(edit) = add_to(line as usize, current, "eslint-disable-line") {
            return Some(edit);
        }
        let comment = if style.block {
            format!(" /* eslint-disable-line {rule} */")
        } else {
            format!(" // eslint-disable-line {rule}")
        };
        return Some(TextEdit::insert(start + current.len(), comment));
    }
    if line > 0 {
        let above = line as usize - 1;
        let fits = !is_component(path) || in_script(text, &starts, line - 1);
        if fits && let Some(edit) = add_to(above, lines.line(above), "eslint-disable-next-line") {
            return Some(edit);
        }
    }
    let indent: String = current
        .chars()
        .take_while(|ch| *ch == ' ' || *ch == '\t')
        .collect();
    let comment = if style.block {
        format!("{indent}/* eslint-disable-next-line {rule} */\n")
    } else {
        format!("{indent}// eslint-disable-next-line {rule}\n")
    };
    Some(TextEdit::insert(start, comment))
}

/// The edit that turns `rule` off for the whole of `text`: a comment on its
/// first line, or its second after a `#!` line. `None` for a component, where
/// that depends on its plugin.
fn disable_file(path: &Path, text: &str, rule: &str) -> Option<TextEdit> {
    if is_component(path) {
        return None;
    }
    let comment = format!("/* eslint-disable {rule} */");
    if text.starts_with("#!") {
        return Some(match text.find('\n') {
            Some(end) => TextEdit::insert(end + 1, format!("{comment}\n")),
            None => TextEdit::insert(text.len(), format!("\n{comment}")),
        });
    }
    Some(TextEdit::insert(0, format!("{comment}\n")))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::test_support::TempDir;

    /// ESLint 9.21 on `let a = 1⏎const é = "ü"; foo(é)⏎…` (shortened).
    const OUTPUT: &str = r#"[{"filePath":"/p/a.js","messages":[
      {"ruleId":"no-unused-vars","severity":1,"message":"'a' is assigned a value but never used.","line":1,"column":5,"nodeType":"Identifier","messageId":"unusedVar","endLine":1,"endColumn":6,"suggestions":[]},
      {"ruleId":"prefer-const","severity":2,"message":"'a' is never reassigned. Use 'const' instead.","line":1,"column":5,"endLine":1,"endColumn":6,"fix":{"range":[0,9],"text":"const a = 1"}},
      {"ruleId":"semi","severity":2,"message":"Missing semicolon.","line":1,"column":10,"endLine":2,"endColumn":1,"fix":{"range":[9,9],"text":";"}},
      {"ruleId":"no-undef","severity":2,"message":"'foo' is not defined.","line":2,"column":16,"endLine":2,"endColumn":19},
      {"ruleId":null,"fatal":true,"severity":2,"message":"Parsing error: Unexpected token }","line":3,"column":1},
      {"ruleId":null,"severity":1,"message":"File ignored because of a matching ignore pattern. Use \"--no-ignore\" to disable file ignore settings or use \"--no-warn-ignored\" to suppress this warning."}
    ],"errorCount":4,"warningCount":2,"source":"…"}]"#;

    /// The text of [`TYPED`]: a `#!` line, é and 🙂 before the problems, ü
    /// in one.
    const TYPED_TEXT: &str = "#!/usr/bin/env node\n// é 🙂\nlet a = 1; let d = 2;\nvar b: any = \"ü\";\nconst p = Promise.resolve(1);\np.then(() => b);\n// eslint-disable-next-line no-console\nexport const c = a + d;\n";

    /// What ESLint 10.16.0 with typescript-eslint 8.74.0
    /// (`recommendedTypeChecked`) printed for [`TYPED_TEXT`] with `--format
    /// json-with-metadata` (paths shortened; the rules' metadata cut to what
    /// is read, and no-unsafe-return's page made a `file:` address, which
    /// must be dropped).
    const TYPED: &str = r#"{"results":[{"filePath":"/p/src/a.ts","messages":[{"ruleId":"prefer-const","severity":2,"message":"'a' is never reassigned. Use 'const' instead.","line":3,"column":5,"messageId":"useConst","endLine":3,"endColumn":6,"fix":{"range":[28,38],"text":"const a = 1;"}},
{"ruleId":"prefer-const","severity":2,"message":"'d' is never reassigned. Use 'const' instead.","line":3,"column":16,"messageId":"useConst","endLine":3,"endColumn":17,"fix":{"range":[39,49],"text":"const d = 2;"}},
{"ruleId":"no-var","severity":2,"message":"Unexpected var, use let or const instead.","line":4,"column":1,"messageId":"unexpectedVar","endLine":4,"endColumn":18,"fix":{"range":[50,67],"text":"let b: any = \"ü\";"}},
{"ruleId":"@typescript-eslint/no-explicit-any","severity":2,"message":"Unexpected any. Specify a different type.","line":4,"column":8,"messageId":"unexpectedAny","endLine":4,"endColumn":11,"suggestions":[{"messageId":"suggestUnknown","fix":{"range":[57,60],"text":"unknown"},"desc":"Use `unknown` instead, this will force you to explicitly, and safely assert the type is correct."},{"messageId":"suggestNever","fix":{"range":[57,60],"text":"never"},"desc":"Use `never` instead, this is useful when instantiating generic type parameters that you don't need to know the type of."}]},
{"ruleId":"@typescript-eslint/no-floating-promises","severity":2,"message":"Promises must be awaited, end with a call to .catch, end with a call to .then with a rejection handler or be explicitly marked as ignored with the `void` operator.","line":6,"column":1,"messageId":"floatingVoid","endLine":6,"endColumn":17,"suggestions":[{"messageId":"floatingFixVoid","fix":{"range":[98,98],"text":"void "},"desc":"Add void operator to ignore."},{"messageId":"floatingFixAwait","fix":{"range":[98,98],"text":"await "},"desc":"Add await operator."}]},
{"ruleId":"@typescript-eslint/no-unsafe-return","severity":2,"message":"Unsafe return of a value of type `any`.","line":6,"column":14,"messageId":"unsafeReturn","endLine":6,"endColumn":15},
{"ruleId":null,"message":"Unused eslint-disable directive (no problems were reported from 'no-console').","line":7,"column":1,"severity":1,"fix":{"range":[115,153],"text":" "}}],"errorCount":6,"warningCount":1}],"metadata":{"cwd":"/p",
"rulesMeta":{"prefer-const":{"type":"suggestion","docs":{"url":"https://eslint.org/docs/latest/rules/prefer-const"},"fixable":"code","hasSuggestions":null},"no-var":{"type":"suggestion","docs":{"url":"https://eslint.org/docs/latest/rules/no-var"},"fixable":"code","hasSuggestions":null},"@typescript-eslint/no-explicit-any":{"type":"suggestion","docs":{"url":"https://typescript-eslint.io/rules/no-explicit-any"},"fixable":"code","hasSuggestions":true},"@typescript-eslint/no-floating-promises":{"type":"problem","docs":{"url":"https://typescript-eslint.io/rules/no-floating-promises"},"fixable":null,"hasSuggestions":true},"@typescript-eslint/no-unsafe-return":{"type":"problem","docs":{"url":"file:///etc/hosts"},"fixable":null,"hasSuggestions":null}}}}"#;

    fn typed() -> Report {
        let value: Value = serde_json::from_str(TYPED).expect("json");
        report(&value, Path::new("/p/src/a.ts"), TYPED_TEXT)
    }

    /// The bytes of the `nth` (0-based) `needle` in `text`.
    fn bytes_of(text: &str, needle: &str, nth: usize) -> std::ops::Range<usize> {
        let at = text.match_indices(needle).nth(nth).expect("found").0;
        at..at + needle.len()
    }

    /// `text` with `edits` made (sorted, not overlapping).
    fn apply(text: &str, edits: &[TextEdit]) -> String {
        let mut out = text.to_string();
        for edit in edits.iter().rev() {
            out.replace_range(edit.range.clone(), &edit.text);
        }
        out
    }

    fn titles(rows: &[QuickFix]) -> Vec<&str> {
        rows.iter().map(|row| row.title.as_str()).collect()
    }

    /// The rows for line `line` (0-based) of [`TYPED_TEXT`], the caret at
    /// the start of `at`.
    fn rows_at(report: &Report, line: u32, at: &str, options: &QuickFixOptions) -> Vec<QuickFix> {
        let caret = TYPED_TEXT.find(at).expect("caret");
        report.quick_fixes(
            Path::new("/p/src/a.ts"),
            TYPED_TEXT,
            line..=line,
            caret,
            options,
        )
    }

    #[test]
    fn findings_are_read_with_their_rules_and_ranges() {
        let text = "let a = 1\nconst é = \"ü\"; foo(é)\n}\n";
        let value: Value = serde_json::from_str(OUTPUT).unwrap();
        let found = report(&value, Path::new("/p/a.js"), text).findings;
        let brief: Vec<_> = found
            .iter()
            .map(|f| (f.code.as_deref(), f.severity, f.start, f.end, f.fixable))
            .collect();
        // `foo` is at UTF-16 column 16; é and ü take two bytes each.
        let foo = text.lines().nth(1).unwrap().find("foo").unwrap();
        let foo = u32::try_from(foo).unwrap();
        assert_eq!(foo, 17);
        assert_eq!(
            brief,
            [
                (
                    Some("no-unused-vars"),
                    Severity::Warning,
                    Position::new(0, 4),
                    Position::new(0, 5),
                    false
                ),
                (
                    Some("prefer-const"),
                    Severity::Error,
                    Position::new(0, 4),
                    Position::new(0, 5),
                    true
                ),
                (
                    Some("semi"),
                    Severity::Error,
                    Position::new(0, 9),
                    Position::new(1, 0),
                    true
                ),
                (
                    Some("no-undef"),
                    Severity::Error,
                    Position::new(1, foo),
                    Position::new(1, foo + 3),
                    false
                ),
                // A parsing error: no rule, a point; the ignored-file note is dropped.
                (
                    None,
                    Severity::Error,
                    Position::new(2, 0),
                    Position::new(2, 0),
                    false
                ),
            ]
        );
        assert!(found.iter().all(|f| f.linter == Linter::Eslint));
        assert_eq!(found[3].message, "'foo' is not defined.");
    }

    /// Each finding's fix, suggestions and its rule's page, in bytes of the text read; a page in
    /// another scheme is dropped.
    #[test]
    fn reads_fixes_suggestions_and_documentation() {
        let report = typed();
        let text = TYPED_TEXT;
        assert_eq!(report.findings.len(), 7);
        assert_eq!(report.fixes.len(), 7);
        let codes: Vec<_> = report.findings.iter().map(|f| f.code.as_deref()).collect();
        assert_eq!(
            codes,
            [
                Some("prefer-const"),
                Some("prefer-const"),
                Some("no-var"),
                Some("@typescript-eslint/no-explicit-any"),
                Some("@typescript-eslint/no-floating-promises"),
                Some("@typescript-eslint/no-unsafe-return"),
                Some("unused-disable-directive"),
            ]
        );
        // After the `#!` line, é and 🙂: the bytes of `let a = 1;`.
        assert_eq!(
            report.fixes[0].fix,
            Some(TextEdit::new(
                bytes_of(text, "let a = 1;", 0),
                "const a = 1;"
            ))
        );
        assert_eq!(
            report.fixes[2].fix,
            Some(TextEdit::new(
                bytes_of(text, "var b: any = \"ü\";", 0),
                "let b: any = \"ü\";"
            ))
        );
        assert!(report.findings[0].fixable && !report.findings[3].fixable);
        let any = &report.fixes[3];
        assert_eq!(any.fix, None);
        let suggested: Vec<_> = any
            .suggestions
            .iter()
            .map(|s| (s.description.as_str(), s.edit.clone()))
            .collect();
        assert_eq!(
            suggested,
            [
                (
                    "Use `unknown` instead, this will force you to explicitly, and safely assert the type is correct.",
                    TextEdit::new(bytes_of(text, "any", 0), "unknown")
                ),
                (
                    "Use `never` instead, this is useful when instantiating generic type parameters that you don't need to know the type of.",
                    TextEdit::new(bytes_of(text, "any", 0), "never")
                ),
            ]
        );
        let floating = &report.fixes[4].suggestions;
        assert_eq!(
            floating[1].edit,
            TextEdit::insert(text.find("p.then").unwrap(), "await ")
        );
        assert_eq!(
            report.fixes[0].documentation.as_deref(),
            Some("https://eslint.org/docs/latest/rules/prefer-const")
        );
        assert_eq!(
            any.documentation.as_deref(),
            Some("https://typescript-eslint.io/rules/no-explicit-any")
        );
        // `file:///etc/hosts`: not a web page.
        assert_eq!(report.fixes[5].documentation, None);
        assert_eq!(
            web_page(" HTTPS://x.dev/r "),
            Some("HTTPS://x.dev/r".into())
        );
        assert_eq!(web_page("javascript:alert(1)"), None);
        assert_eq!(web_page("vscode://open"), None);
    }

    /// The unused directive is a rule of its own, with its fix and ESLint's page, and no disable
    /// rows; a parsing error has no rows.
    #[test]
    fn an_unused_directive_is_a_rule_of_its_own() {
        let report = typed();
        let text = TYPED_TEXT;
        let directive = &report.fixes[6];
        assert_eq!(
            directive.fix,
            Some(TextEdit::new(
                bytes_of(text, "// eslint-disable-next-line no-console", 0),
                " "
            ))
        );
        assert_eq!(
            directive.documentation.as_deref(),
            Some(UNUSED_DIRECTIVE_PAGE)
        );
        let rows = rows_at(&report, 6, "// eslint-disable", &QuickFixOptions::default());
        assert_eq!(
            titles(&rows),
            [
                "Fix this unused-disable-directive problem",
                "Show documentation for unused-disable-directive",
                "Fix all auto-fixable problems",
            ]
        );

        let value: Value = serde_json::from_str(OUTPUT).unwrap();
        let text = "let a = 1\nconst é = \"ü\"; foo(é)\n}\n";
        let parsing = super::report(&value, Path::new("/p/a.js"), text);
        assert!(
            parsing
                .quick_fixes(
                    Path::new("/p/a.js"),
                    text,
                    2..=2,
                    text.len() - 2,
                    &QuickFixOptions::default()
                )
                .is_empty()
        );
    }

    /// The rows of a line, in VS Code's order and words. The one to make (`*`) and the others made
    /// from the problem itself (`-`) are told apart from the rest; the settings leave the disable
    /// and documentation rows out.
    #[test]
    fn rows_in_vscodes_order_and_words() {
        let report = typed();
        let all = QuickFixOptions::default();
        let quiet = QuickFixOptions {
            disable: None,
            documentation: false,
        };
        let shown = |report: &Report, line: u32, at: &str, options: &QuickFixOptions| {
            rows_at(report, line, at, options)
                .into_iter()
                .map(|row| {
                    let mark = match (row.preferred, row.about_problem) {
                        (true, true) => "* ",
                        (false, true) => "- ",
                        (false, false) => "",
                        (true, false) => "a preferred row about no problem: ",
                    };
                    format!("{mark}{}", row.title)
                })
                .collect::<Vec<_>>()
        };
        const UNKNOWN: &str = "- Use `unknown` instead, this will force you to explicitly, and safely assert the type is correct. (@typescript-eslint/no-explicit-any)";
        const NEVER: &str = "- Use `never` instead, this is useful when instantiating generic type parameters that you don't need to know the type of. (@typescript-eslint/no-explicit-any)";
        for (line, at, options, rows) in [
            (
                2,
                "d = 2",
                &all,
                vec![
                    "* Fix this prefer-const problem",
                    "Disable prefer-const for this line",
                    "Fix all prefer-const problems",
                    "Disable prefer-const for the entire file",
                    "Show documentation for prefer-const",
                    "Fix all auto-fixable problems",
                ],
            ),
            // Two rules on the line, one of them with suggestions only.
            (
                3,
                "var b",
                &all,
                vec![
                    "* Fix this no-var problem",
                    "Disable no-var for this line",
                    "Disable no-var for the entire file",
                    "Show documentation for no-var",
                    UNKNOWN,
                    NEVER,
                    "Disable @typescript-eslint/no-explicit-any for this line",
                    "Disable @typescript-eslint/no-explicit-any for the entire file",
                    "Show documentation for @typescript-eslint/no-explicit-any",
                    "Fix all auto-fixable problems",
                ],
            ),
            (
                3,
                "var b",
                &quiet,
                vec![
                    "* Fix this no-var problem",
                    UNKNOWN,
                    NEVER,
                    "Fix all auto-fixable problems",
                ],
            ),
            // No problem of the line has a fix: neither "fix all" row.
            (
                5,
                "p.then",
                &all,
                vec![
                    "- Add void operator to ignore. (@typescript-eslint/no-floating-promises)",
                    "- Add await operator. (@typescript-eslint/no-floating-promises)",
                    "Disable @typescript-eslint/no-floating-promises for this line",
                    "Disable @typescript-eslint/no-floating-promises for the entire file",
                    "Show documentation for @typescript-eslint/no-floating-promises",
                    "Disable @typescript-eslint/no-unsafe-return for this line",
                    "Disable @typescript-eslint/no-unsafe-return for the entire file",
                ],
            ),
        ] {
            assert_eq!(shown(&report, line, at, options), rows, "line {line}");
        }
        // One problem of the rule in the file: nothing more for "Fix all prefer-const problems".
        let mut one = typed();
        one.findings.remove(1);
        one.fixes.remove(1);
        assert_eq!(
            shown(&one, 2, "let a", &quiet),
            [
                "* Fix this prefer-const problem",
                "Fix all auto-fixable problems"
            ]
        );

        // What a row does: the line its edit writes, with its number, or the page it opens.
        for (line, at, title, done) in [
            // Two problems of a rule: the one under the caret is fixed.
            (2, "d = 2", "Fix this", "2: let a = 1; const d = 2;"),
            (2, "let a", "Fix this", "2: const a = 1; let d = 2;"),
            (
                2,
                "let a",
                "Fix all prefer-const",
                "2: const a = 1; const d = 2;",
            ),
            (2, "let a", "Fix all auto-fixable", "ESLint fixes the file"),
            (3, "var b", "Use `unknown`", "3: var b: unknown = \"ü\";"),
            (
                3,
                "var b",
                "Disable no-var for this line",
                "3: // eslint-disable-next-line no-var",
            ),
            (
                3,
                "var b",
                "Disable no-var for the entire file",
                "1: /* eslint-disable no-var */",
            ),
            (
                3,
                "var b",
                "Show documentation for no-var",
                "https://eslint.org/docs/latest/rules/no-var",
            ),
        ] {
            let row = rows_at(&report, line, at, &all)
                .into_iter()
                .find(|row| row.title.starts_with(title))
                .expect(title);
            let does = match row.action {
                QuickFixAction::Edit(edits) => apply(TYPED_TEXT, &edits)
                    .lines()
                    .enumerate()
                    .find(|(_, line)| !TYPED_TEXT.contains(line))
                    .map(|(number, line)| format!("{number}: {line}"))
                    .expect("a line"),
                QuickFixAction::Open(page) => page,
                QuickFixAction::FixAll => "ESLint fixes the file".to_owned(),
            };
            assert_eq!(does, done, "{title}");
        }
        // The comment's style is the setting's.
        let same_line = QuickFixOptions {
            disable: Some(DisableComment {
                same_line: true,
                block: false,
            }),
            documentation: true,
        };
        let rows = rows_at(&report, 3, "var b", &same_line);
        let QuickFixAction::Edit(edits) = &rows[1].action else {
            panic!("an edit");
        };
        assert!(
            apply(TYPED_TEXT, edits)
                .contains("var b: any = \"ü\"; // eslint-disable-line no-var\n")
        );
    }

    /// "Fix this … problem" is about the problem under the caret: when that one has no fix, another
    /// problem of the rule on the line is not fixed in its name.
    #[test]
    fn fix_this_is_the_problem_under_the_caret() {
        // ESLint 10 with `prefer-const: error`: `a` has a fix; `b` has none,
        // because `c`, declared with it, is reassigned.
        let text = "let a = 1; let {b, c} = o; c++;\n";
        let json = r#"[{"messages":[
          {"ruleId":"prefer-const","severity":2,"message":"'a' is never reassigned. Use 'const' instead.","line":1,"column":5,"endLine":1,"endColumn":6,"fix":{"range":[0,10],"text":"const a = 1;"}},
          {"ruleId":"prefer-const","severity":2,"message":"'b' is never reassigned. Use 'const' instead.","line":1,"column":17,"endLine":1,"endColumn":18}
        ]}]"#;
        let value: Value = serde_json::from_str(json).expect("json");
        let report = report(&value, Path::new("/p/a.js"), text);
        let rows = |at: &str| {
            report.quick_fixes(
                Path::new("/p/a.js"),
                text,
                0..=0,
                text.find(at).expect("caret"),
                &QuickFixOptions::default(),
            )
        };
        let on_b = rows("b, c");
        assert!(
            !titles(&on_b).contains(&"Fix this prefer-const problem"),
            "{:?}",
            titles(&on_b)
        );
        assert!(titles(&on_b).contains(&"Disable prefer-const for this line"));
        // Under the caret, or nearest when none is: its fix.
        for at in ["a = 1", "c++"] {
            let rows = rows(at);
            assert_eq!(rows[0].title, "Fix this prefer-const problem", "at {at}");
            assert_eq!(
                rows[0].action,
                QuickFixAction::Edit(vec![TextEdit::new(0..10, "const a = 1;")])
            );
        }
    }

    /// The comments that turn a rule off, as VS Code writes them: above the line, indented as it
    /// is, or at its end; added to a comment that is there already, before its description; and for
    /// the entire file. In a Vue, Svelte or Astro file a comment goes only where script is, and
    /// there is none for the entire file.
    #[test]
    fn disable_comments() {
        let comment = |same_line, block| Some(DisableComment { same_line, block });
        let next = comment(false, false);
        // `None`: for the entire file.
        for (path, line, style, marked) in [
            (
                "a.js",
                1,
                next,
                "function f() {\n«\t  // eslint-disable-next-line prefer-const\n»\t  let a = 1;\n}\n",
            ),
            (
                "a.js",
                1,
                comment(false, true),
                "function f() {\n«\t  /* eslint-disable-next-line prefer-const */\n»\t  let a = 1;\n}\n",
            ),
            (
                "a.js",
                0,
                next,
                "«// eslint-disable-next-line prefer-const\n»let a = 1;\n",
            ),
            (
                "a.js",
                1,
                next,
                "  // eslint-disable-next-line no-var«, prefer-const» -- old code\n  let a = 1;\n",
            ),
            (
                "a.js",
                1,
                comment(false, true),
                "// eslint-disable-next-line no-var«, prefer-const»\nlet a = 1;\n",
            ),
            (
                "a.js",
                1,
                next,
                "/* eslint-disable-next-line no-var«, prefer-const» */\nlet a = 1;\n",
            ),
            (
                "a.js",
                0,
                comment(true, false),
                "let a = 1;« // eslint-disable-line prefer-const»\n",
            ),
            (
                "a.js",
                0,
                comment(true, true),
                "let a = 1;« /* eslint-disable-line prefer-const */»\n",
            ),
            (
                "a.js",
                0,
                comment(true, false),
                "let a = 1; // eslint-disable-line no-var«, prefer-const»\n",
            ),
            (
                "App.vue",
                2,
                next,
                "<p>{{ a }}</p>\n<script lang=\"ts\">\n«  // eslint-disable-next-line prefer-const\n»  let a = 1\n</script>\n",
            ),
            // Markup, the `<script>` line itself, and a script of one line.
            (
                "App.vue",
                0,
                next,
                "<p>{{ a }}</p>\n<script>\nlet a = 1\n</script>\n",
            ),
            (
                "App.vue",
                1,
                next,
                "<p>{{ a }}</p>\n<script>\nlet a = 1\n</script>\n",
            ),
            ("A.svelte", 0, next, "<script>let a = 1</script>\n"),
            (
                "A.Svelte",
                1,
                next,
                "<SCRIPT>\n«// eslint-disable-next-line prefer-const\n»let a = 1\n</SCRIPT>\n<p>{a}</p>\n",
            ),
            (
                "A.svelte",
                3,
                next,
                "<script>\nlet a = 1\n</script>\n<p>{a}</p>\n",
            ),
            // Astro's front matter is script too.
            (
                "a.astro",
                1,
                next,
                "---\n«// eslint-disable-next-line prefer-const\n»let a = 1\n---\n<p>{a}</p>\n",
            ),
            ("a.astro", 3, next, "---\nlet a = 1\n---\n<p>{a}</p>\n"),
            (
                "a.astro",
                4,
                next,
                "---\nlet a = 1\n---\n<script>\n«// eslint-disable-next-line prefer-const\n»let b = 2\n</script>\n",
            ),
            (
                "a.ts",
                0,
                None,
                "«/* eslint-disable prefer-const */\n»let a = 1;\n",
            ),
            (
                "a.ts",
                0,
                None,
                "#!/usr/bin/env node\n«/* eslint-disable prefer-const */\n»let a = 1;\n",
            ),
            (
                "a.ts",
                0,
                None,
                "#!/usr/bin/env node«\n/* eslint-disable prefer-const */»",
            ),
            ("App.vue", 0, None, "<script>\nlet a = 1\n</script>\n"),
        ] {
            // What the comment adds is between « and »; without them, there is no comment.
            let (before, after) = match marked.split_once('«') {
                Some((start, rest)) => {
                    let (added, end) = rest.split_once('»').expect("marked");
                    (format!("{start}{end}"), format!("{start}{added}{end}"))
                }
                None => (marked.to_owned(), marked.to_owned()),
            };
            let path = Path::new(path);
            let edit = match style {
                Some(style) => disable_line(path, &before, line, "prefer-const", style),
                None => disable_file(path, &before, "prefer-const"),
            };
            assert_eq!(apply(&before, edit.as_slice()), after, "{path:?}");
        }
    }

    /// The unsaved text goes in under the file's name, and what ESLint prints is read: the
    /// findings with their fixes and pages, and the fixed text, absent when nothing changes.
    #[cfg(unix)]
    #[test]
    fn unsaved_text_goes_in_and_the_fixed_text_comes_out() {
        let dir = TempDir::new("eslint-run");
        dir.write("out.json", TYPED);
        let eslint = dir.linter(Linter::Eslint, "cat out.json; exit 1");
        let file = dir.path().join("src/a.ts");
        let report = eslint
            .lint_with_fixes(&file, Some(TYPED_TEXT), &Cancel::default())
            .expect("lints");
        assert_eq!(report.findings.len(), 7);
        assert_eq!(report.findings[0].path, file);
        assert_eq!(
            report.fixes[0].documentation.as_deref(),
            Some("https://eslint.org/docs/latest/rules/prefer-const")
        );
        let ran = dir.ran();
        assert_eq!(
            ran.args(),
            [
                "--format",
                "json-with-metadata",
                "--no-color",
                "--stdin",
                "--stdin-filename",
                "./src/a.ts"
            ]
        );
        assert_eq!(ran.input, TYPED_TEXT);

        for (printed, fixed) in [
            (
                r#"{"results":[{"messages":[],"output":"const a = 1;\n"}],"metadata":{"rulesMeta":{}}}"#,
                Some("const a = 1;\n"),
            ),
            (r#"[{"messages":[]}]"#, None),
        ] {
            dir.write("out.json", printed);
            assert_eq!(
                eslint.fix(&file, "let a = 1\n", &Cancel::default()),
                Ok(fixed.map(str::to_owned))
            );
            assert_eq!(dir.ran().args()[3..5], ["--fix-dry-run", "--stdin"]);
        }
    }
}
