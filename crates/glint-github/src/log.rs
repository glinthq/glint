//! A job's log, cut into its steps.
//!
//! GitHub gives a job's log as one text (`GET …/actions/jobs/{id}/logs`), every line led by
//! the moment it was written (`2026-11-29T10:03:12.6543210Z Compiling glint …`). The job's
//! steps say when each started and ended, to the second. [`cut`] puts each line under the step
//! that was running when it was written, drops the moments and GitHub's `##[group]` /
//! `##[endgroup]` markers, and writes each step as a header line (`✓ Set up job · 2s`) with
//! its lines indented two spaces under it, so indentation folding folds each step.

use glint_platform::num::saturate;

use crate::model::{Outcome, Step};
use crate::time::{Timestamp, duration};

/// The text of a job's log, cut into its steps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobLog {
    /// The whole text: step headers at the start of a line, their lines indented under them.
    pub text: String,
    /// The steps, in order, with the rows they take in [`JobLog::text`].
    pub steps: Vec<StepRows>,
}

/// Where one step is in a [`JobLog`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepRows {
    /// The step's number in the job (GitHub's `number`).
    pub number: u32,
    /// How it ended.
    pub outcome: Outcome,
    /// The row of its header line, from 0.
    pub header: usize,
    /// The row of its last line (its header's when it has no lines).
    pub last: usize,
}

impl StepRows {
    /// Whether the step has lines under its header, which a fold can hide.
    pub fn has_lines(&self) -> bool {
        self.last > self.header
    }
}

impl JobLog {
    /// The first step that failed, if one did.
    pub fn first_failed(&self) -> Option<&StepRows> {
        self.steps.iter().find(|s| s.outcome == Outcome::Failed)
    }

    /// The step with GitHub's `number`.
    pub fn step(&self, number: u32) -> Option<&StepRows> {
        self.steps.iter().find(|s| s.number == number)
    }
}

/// Cuts `log` into `steps` (a job's steps, in order).
///
/// A line goes under the step that was running when it was written: lines stay with a step
/// until one is written after the step ended, and a `##[group]` line written in the second
/// the next step started opens that step (GitHub starts each step with one). Lines before
/// the first step go under the first, lines after the last under the last. Lines with no
/// moment of their own (a message that runs over several lines) stay where the line before
/// went. Steps that never ran keep their header and no lines.
pub fn cut(log: &str, steps: &[Step]) -> JobLog {
    let log = log.strip_prefix('\u{feff}').unwrap_or(log);
    // The steps that ran, with their times, in order: the windows lines fall into.
    let windows: Vec<(usize, Timestamp, Timestamp)> = steps
        .iter()
        .enumerate()
        .filter_map(|(i, step)| {
            let start = Timestamp::parse(step.started_at.as_deref()?)?;
            let end = step
                .completed_at
                .as_deref()
                .and_then(Timestamp::parse)
                .unwrap_or(Timestamp(i64::MAX));
            (step.outcome() != Outcome::Skipped || end > start).then_some((i, start, end))
        })
        .collect();

    let mut lines_of: Vec<Vec<String>> = vec![Vec::new(); steps.len().max(1)];
    let mut at = 0usize; // index into `windows`
    for raw in log.lines() {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        let (moment, text) = split_moment(raw);
        // GitHub's runner colours a `run:` script's lines and programs colour their own
        // output; the tab shows plain text.
        let plain = strip_escapes(text);
        let text = plain.as_ref();
        if let Some(t) = moment {
            while at + 1 < windows.len() {
                let (_, _, end) = windows[at];
                let (_, next_start, _) = windows[at + 1];
                let opens_next = t >= next_start && text.starts_with("##[group]");
                if t > end || opens_next {
                    at += 1;
                } else {
                    break;
                }
            }
        }
        let text = text.strip_prefix("##[group]").unwrap_or(text);
        if text.starts_with("##[endgroup]") {
            continue;
        }
        let step = windows.get(at).map(|w| w.0).unwrap_or(0);
        lines_of[step].push(text.to_string());
    }

    let mut text = String::new();
    let mut rows = Vec::with_capacity(steps.len());
    let mut row = 0usize;
    if steps.is_empty() {
        // A job without steps: the lines as they are.
        for line in &lines_of[0] {
            text.push_str(line);
            text.push('\n');
        }
        return JobLog { text, steps: rows };
    }
    for (i, step) in steps.iter().enumerate() {
        let outcome = step.outcome();
        text.push_str(outcome.mark());
        text.push(' ');
        text.push_str(&step.name);
        if let Some(seconds) = step.seconds()
            && outcome != Outcome::Skipped
        {
            text.push_str(" · ");
            text.push_str(&duration(seconds));
        }
        text.push('\n');
        let header = row;
        row += 1;
        for line in &lines_of[i] {
            text.push_str("  ");
            text.push_str(line);
            text.push('\n');
            row += 1;
        }
        rows.push(StepRows {
            number: if step.number == 0 {
                saturate::<u32>(i).saturating_add(1)
            } else {
                step.number
            },
            outcome,
            header,
            last: row - 1,
        });
    }
    JobLog { text, steps: rows }
}

/// `text` without terminal escape sequences: colours and styles (CSI, `ESC [ … m`),
/// titles and links (OSC, `ESC ] … BEL`), and other two-byte escapes.
fn strip_escapes(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains('\u{1b}') {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.next() {
            // CSI: parameters and intermediates, then one final byte in @..~.
            Some('[') => {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            // OSC: up to BEL or ESC \.
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\u{7}' {
                        break;
                    }
                    if c == '\u{1b}' {
                        if chars.peek() == Some(&'\\') {
                            chars.next();
                        }
                        break;
                    }
                }
            }
            // A character-set choice takes one more byte (`ESC ( B`).
            Some('(' | ')' | '*' | '+') => {
                chars.next();
            }
            _ => {}
        }
    }
    std::borrow::Cow::Owned(out)
}

/// Splits a log line into its leading moment and the rest: `(Some(t), "Compiling …")`. A
/// line that does not start with a moment is `(None, line)`.
fn split_moment(line: &str) -> (Option<Timestamp>, &str) {
    let Some((head, rest)) = line.split_once(' ') else {
        return match Timestamp::parse(line) {
            Some(t) if looks_like_moment(line) => (Some(t), ""),
            _ => (None, line),
        };
    };
    if looks_like_moment(head)
        && let Some(t) = Timestamp::parse(head)
    {
        return (Some(t), rest);
    }
    (None, line)
}

/// GitHub's moments are UTC with a `Z`; a line of output that happens to start with a date
/// and a space stays as it is.
fn looks_like_moment(head: &str) -> bool {
    head.len() >= 20 && head.as_bytes()[10] == b'T' && head.ends_with('Z')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(
        number: u32,
        name: &str,
        conclusion: &str,
        start: Option<&str>,
        end: Option<&str>,
    ) -> Step {
        Step {
            name: name.into(),
            number,
            status: "completed".into(),
            conclusion: Some(conclusion.into()),
            started_at: start.map(|s| format!("2026-11-29T10:00:{s}Z")),
            completed_at: end.map(|s| format!("2026-11-29T10:00:{s}Z")),
        }
    }

    #[test]
    fn cuts_a_log_into_steps() {
        let steps = vec![
            step(1, "Set up job", "success", Some("00"), Some("02")),
            step(
                2,
                "Run actions/checkout@v4",
                "success",
                Some("02"),
                Some("05"),
            ),
            step(3, "Lint", "skipped", Some("05"), Some("05")),
            step(4, "Run cargo test", "failure", Some("05"), Some("47")),
            step(5, "Complete job", "success", Some("47"), Some("48")),
        ];
        let lines = [
            "\u{feff}2026-11-29T09:59:59.9000000Z Requested labels: ubuntu-latest",
            "2026-11-29T10:00:00.5000000Z Current runner version: '2.321.0'",
            "2026-11-29T10:00:01.0000000Z ##[group]Operating System",
            "2026-11-29T10:00:01.1000000Z Ubuntu",
            "2026-11-29T10:00:01.2000000Z ##[endgroup]",
            "2026-11-29T10:00:02.1000000Z Download action repository 'actions/checkout@v4'",
            "2026-11-29T10:00:02.4000000Z ##[group]Run actions/checkout@v4",
            "2026-11-29T10:00:02.5000000Z with:",
            // A line with no moment of its own stays with the line before.
            "  repository: glinthq/glint",
            "2026-11-29T10:00:04.9000000Z ##[endgroup]",
            "2026-11-29T10:00:05.0000000Z ##[group]Run cargo test",
            // GitHub's runner colours a `run:` script's lines, cargo its own words.
            "2026-11-29T10:00:05.1000000Z \u{1b}[36;1mcargo test --workspace\u{1b}[0m",
            "2026-11-29T10:00:46.0000000Z test result: \u{1b}[31mFAILED\u{1b}[0m. 1 failed",
            "2026-11-29T10:00:46.5000000Z ##[error]Process completed with exit code 101.",
            "2026-11-29T10:00:47.2000000Z ##[group]Post job cleanup.",
            "2026-11-29T10:00:47.9000000Z Cleaning up orphan processes",
            // After the last step ended: still the last step's.
            "2026-11-29T10:00:49.0000000Z Finishing up",
        ];
        let log = lines.join("\r\n") + "\r\n";
        let cut = cut(&log, &steps);
        let expected = "\
✓ Set up job · 2s
  Requested labels: ubuntu-latest
  Current runner version: '2.321.0'
  Operating System
  Ubuntu
  Download action repository 'actions/checkout@v4'
✓ Run actions/checkout@v4 · 3s
  Run actions/checkout@v4
  with:
    repository: glinthq/glint
⊘ Lint
✗ Run cargo test · 42s
  Run cargo test
  cargo test --workspace
  test result: FAILED. 1 failed
  ##[error]Process completed with exit code 101.
✓ Complete job · 1s
  Post job cleanup.
  Cleaning up orphan processes
  Finishing up
";
        assert_eq!(cut.text, expected);
        // The moments are gone, and so are the group markers and the colours.
        assert!(!cut.text.contains('\u{1b}'));
        assert!(!cut.text.contains("2026-11-29T"));
        assert!(!cut.text.contains("##[group]") && !cut.text.contains("##[endgroup]"));
        let rows: Vec<(u32, usize, usize)> = cut
            .steps
            .iter()
            .map(|s| (s.number, s.header, s.last))
            .collect();
        assert_eq!(
            rows,
            vec![(1, 0, 5), (2, 6, 9), (3, 10, 10), (4, 11, 15), (5, 16, 19)]
        );
        assert_eq!(cut.first_failed().map(|s| s.number), Some(4));
        assert!(!cut.step(3).expect("step 3").has_lines());
        assert_eq!(cut.step(2).map(|s| s.header), Some(6));
    }

    /// Colors and links of a program's output are not text, a line without a moment is its
    /// step's, and nothing GitHub sent is lost.
    #[test]
    fn odd_lines_and_jobs_without_steps_are_kept() {
        let run = step(1, "Run", "success", Some("00"), Some("09"));
        let at = "2026-11-29T10:00:01.0000000Z ";
        let rows = [
            // A job GitHub names no steps for.
            (None, "hello", "hello\n"),
            (
                None,
                "\u{1b}[1m\u{1b}[92m   Compiling\u{1b}[0m glint",
                "   Compiling glint\n",
            ),
            (
                None,
                "a\u{1b}]8;;https://x\u{7}link\u{1b}]8;;\u{7}b",
                "alinkb\n",
            ),
            (None, "a\u{1b}(Bb\u{1b}", "ab\n"),
            // A line that itself begins with a date.
            (
                Some(run),
                "2026-11-29 build started",
                "✓ Run · 9s\n  2026-11-29 build started\n",
            ),
        ];
        for (step, line, text) in rows {
            let steps = Vec::from_iter(step);
            let cut = cut(&format!("{at}{line}\n"), &steps);
            assert_eq!(cut.text, text, "{line:?}");
            assert_eq!(cut.steps.len(), steps.len(), "{line:?}");
        }
    }
}
