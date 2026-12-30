//! What a linter can do about what it found, besides saying it: its own fix
//! of a finding, the fixes its rule suggests, the rule's page, and the rows a
//! quick-fix list (⌘.) makes of them.
//!
//! A run that keeps these is [`Found::lint_with_fixes`](crate::Found::lint_with_fixes):
//! a [`Report`] holds the findings and, for each, its [`Fixes`]. Edits are in
//! bytes of the text the linter read, so they apply to that text only; the
//! caller keeps the text's version with the report. Nothing here knows ESLint:
//! [`Report::quick_fixes`] asks the linter of the findings for its rows.

use std::ops::{Range, RangeInclusive};
use std::path::Path;

use crate::{Finding, Linter};

/// A change to the text a linter read: bytes `range` become `text`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEdit {
    /// The bytes replaced (empty for an insertion).
    pub range: Range<usize>,
    /// What replaces them.
    pub text: String,
}

impl TextEdit {
    /// An edit.
    pub fn new(range: Range<usize>, text: impl Into<String>) -> Self {
        Self {
            range,
            text: text.into(),
        }
    }

    /// An insertion at byte `at`.
    pub fn insert(at: usize, text: impl Into<String>) -> Self {
        Self::new(at..at, text)
    }

    /// The same change to `text` without the start and the end it leaves
    /// as they are: `let a = 1;` → `const a = 1;` is `le` → `cons`. A caret
    /// in the part kept stays with its text.
    pub fn trimmed(&self, text: &str) -> TextEdit {
        let Some(old) = text.get(self.range.clone()) else {
            return self.clone();
        };
        let new = self.text.as_str();
        let prefix: usize = old
            .chars()
            .zip(new.chars())
            .take_while(|(a, b)| a == b)
            .map(|(a, _)| a.len_utf8())
            .sum();
        let (old_rest, new_rest) = (&old[prefix..], &new[prefix..]);
        let suffix: usize = old_rest
            .chars()
            .rev()
            .zip(new_rest.chars().rev())
            .take_while(|(a, b)| a == b)
            .map(|(a, _)| a.len_utf8())
            .sum();
        let start = self.range.start + prefix;
        let end = self.range.end - suffix;
        TextEdit::new(start..end, &new[prefix..new.len() - suffix])
    }
}

/// A fix a rule suggests but does not make by itself (it may change what the
/// code means): ESLint's `suggestions`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    /// What it does, in the rule's words ("Add await operator.").
    pub description: String,
    /// Its edit.
    pub edit: TextEdit,
}

/// What a linter offers for one finding.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fixes {
    /// The linter's own fix of it (what its safe fixes would do here).
    pub fix: Option<TextEdit>,
    /// Other fixes its rule suggests.
    pub suggestions: Vec<Suggestion>,
    /// The rule's page: an `https://` or `http://` address.
    pub documentation: Option<String>,
}

/// One run of a file linter: what it found, and what can be done about each
/// finding (`fixes[i]` is about `findings[i]`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// The findings, as [`Found::lint`](crate::Found::lint) gives them.
    pub findings: Vec<Finding>,
    /// For each finding, what the linter offers.
    pub fixes: Vec<Fixes>,
}

impl Report {
    /// A report of findings the linter offers nothing for.
    pub fn without_fixes(findings: Vec<Finding>) -> Self {
        let fixes = vec![Fixes::default(); findings.len()];
        Self { findings, fixes }
    }

    /// The rows of a quick-fix list for the findings that touch `lines`
    /// (0-based, of `text`, the text the linter read), the one nearest to byte
    /// `caret` first where that matters. `path` is the file (its kind decides
    /// the comment syntax).
    pub fn quick_fixes(
        &self,
        path: &Path,
        text: &str,
        lines: RangeInclusive<u32>,
        caret: usize,
        options: &QuickFixOptions,
    ) -> Vec<QuickFix> {
        let eslint = self
            .findings
            .iter()
            .any(|finding| finding.linter == Linter::Eslint);
        if eslint {
            crate::eslint::quick_fixes(self, path, text, lines, caret, options)
        } else {
            Vec::new()
        }
    }
}

/// A row of the quick-fix list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickFix {
    /// What it does: `Fix this prefer-const problem`.
    pub title: String,
    /// The fix to make (drawn first and stronger).
    pub preferred: bool,
    /// Made from a finding's own fix or suggestion (such rows come before the
    /// others, as in VS Code).
    pub about_problem: bool,
    /// What picking it does.
    pub action: QuickFixAction,
}

/// What picking a quick fix does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuickFixAction {
    /// These edits of the text the linter read: sorted, none overlapping,
    /// made together.
    Edit(Vec<TextEdit>),
    /// Open this page in the browser.
    Open(String),
    /// Run the linter's safe fixes on the whole text ([`Found::fix`](crate::Found::fix)).
    FixAll,
}

/// Which rows a quick-fix list has, from the settings
/// (`eslint.codeAction.disableRuleComment`, `eslint.codeAction.showDocumentation`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickFixOptions {
    /// How to write a comment that turns a rule off; `None`: no such rows.
    pub disable: Option<DisableComment>,
    /// Rows that open a rule's page.
    pub documentation: bool,
}

impl Default for QuickFixOptions {
    fn default() -> Self {
        Self {
            disable: Some(DisableComment::default()),
            documentation: true,
        }
    }
}

/// How a comment that turns a rule off for a line is written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DisableComment {
    /// At the end of the line (`eslint-disable-line`) instead of a line above
    /// it (`eslint-disable-next-line`).
    pub same_line: bool,
    /// `/* … */` instead of `// …`.
    pub block: bool,
}

/// Offsets in UTF-16 code units of a text (JavaScript's string indices)
/// turned into its bytes.
pub(crate) struct Utf16Offsets<'a> {
    text: &'a str,
    /// For each line, its first byte and its first UTF-16 unit.
    starts: Vec<(usize, usize)>,
}

impl<'a> Utf16Offsets<'a> {
    pub(crate) fn new(text: &'a str) -> Self {
        let mut starts = vec![(0, 0)];
        let mut units = 0;
        for (at, ch) in text.char_indices() {
            units += ch.len_utf16();
            if ch == '\n' {
                starts.push((at + 1, units));
            }
        }
        Self { text, starts }
    }

    /// The byte of UTF-16 offset `units` (clamped to the text's end; inside a
    /// character, its start).
    pub(crate) fn byte(&self, units: usize) -> usize {
        let line = match self.starts.binary_search_by_key(&units, |&(_, u)| u) {
            Ok(line) => line,
            Err(next) => next - 1,
        };
        let (mut byte, mut seen) = self.starts[line];
        for ch in self.text[byte..].chars() {
            if seen + ch.len_utf16() > units {
                break;
            }
            seen += ch.len_utf16();
            byte += ch.len_utf8();
        }
        byte
    }
}

/// The edits that can be made together: sorted by where they start, then by
/// length (an insertion first), each one that starts before the previous one
/// ends, or replaces the same bytes, left out (VS Code's order for "Fix all …
/// problems").
pub(crate) fn applicable<'a>(edits: impl IntoIterator<Item = &'a TextEdit>) -> Vec<TextEdit> {
    let mut sorted: Vec<&TextEdit> = edits.into_iter().collect();
    sorted.sort_by_key(|edit| (edit.range.start, edit.range.len()));
    let mut out: Vec<TextEdit> = Vec::with_capacity(sorted.len());
    for edit in sorted {
        if let Some(last) = out.last()
            && (last.range.end > edit.range.start || last.range == edit.range)
        {
            continue;
        }
        out.push(edit.clone());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_offsets_become_bytes() {
        // é: 2 bytes, 1 unit; 🙂: 4 bytes, 2 units.
        let text = "#!/usr/bin/env node\n// é 🙂\nlet a = 1;\n";
        let offsets = Utf16Offsets::new(text);
        let third = text.find("let").unwrap();
        // 20 units of the first line, 8 of the second ("// é 🙂\n").
        assert_eq!(offsets.byte(28), third);
        assert_eq!(offsets.byte(0), 0);
        assert_eq!(offsets.byte(23), text.find('é').unwrap());
        // Inside 🙂 (its second unit): its start.
        let smile = text.find('🙂').unwrap();
        assert_eq!(offsets.byte(26), smile);
        assert_eq!(offsets.byte(27), smile + 4);
        assert_eq!(offsets.byte(9999), text.len());
    }

    #[test]
    fn an_edit_is_cut_to_what_changes() {
        let text = "let a = 1;\nlet é = 2;\n";
        // `t a = 1;` is kept: only `le` becomes `cons`.
        let edit = TextEdit::new(0..10, "const a = 1;");
        assert_eq!(edit.trimmed(text), TextEdit::new(0..2, "cons"));
        // The same text: an empty edit where it was.
        let same = TextEdit::new(0..10, "let a = 1;");
        assert_eq!(same.trimmed(text).range.len(), 0);
        assert_eq!(same.trimmed(text).text, "");
        // A removal, and characters of several bytes.
        let second = text.find("let é").unwrap();
        let edit = TextEdit::new(second..second + 11, "var é = 2;");
        assert_eq!(edit.trimmed(text), TextEdit::new(second..second + 3, "var"));
        let gone = TextEdit::new(0..11, "");
        assert_eq!(gone.trimmed(text), gone);
        // An insertion stays one; a range outside the text is left as it is.
        assert_eq!(
            TextEdit::insert(3, "x").trimmed(text),
            TextEdit::insert(3, "x")
        );
        let outside = TextEdit::new(90..99, "x");
        assert_eq!(outside.trimmed(text), outside);
        // A prefix and a suffix that would overlap: the suffix is shorter.
        let doubled = TextEdit::new(0..1, "ll");
        assert_eq!(doubled.trimmed("l"), TextEdit::insert(1, "l"));
    }

    #[test]
    fn fixes_of_a_rule_do_not_overlap() {
        let edits = [
            TextEdit::new(10..14, "b"),
            TextEdit::new(0..4, "a"),
            // Starts inside the one before: left out.
            TextEdit::new(2..6, "x"),
            // An insertion at 10 comes before the replacement at 10.
            TextEdit::insert(10, ";"),
            // The same bytes as one already taken: left out.
            TextEdit::new(10..14, "c"),
            TextEdit::new(20..21, "d"),
        ];
        let taken = applicable(&edits);
        assert_eq!(
            taken,
            [
                TextEdit::new(0..4, "a"),
                TextEdit::insert(10, ";"),
                TextEdit::new(10..14, "b"),
                TextEdit::new(20..21, "d"),
            ]
        );
    }
}
