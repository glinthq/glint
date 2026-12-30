//! Find and replace over a rope: literal or regex, case sensitivity, whole
//! word (VS Code semantics, using the word separators).
//!
//! Single-line patterns are searched line by line (in blocks of whole lines,
//! so the cost is one copy plus one regex pass per ~64 KB). Patterns that can
//! span lines (a literal containing a newline, or a regex using `\n`) are
//! searched over the whole range at once.

use std::fmt;
use std::ops::{ControlFlow, Range};
use std::sync::Arc;

use regex::{Regex, RegexBuilder};
use ropey::Rope;

use crate::change::{ChangeSet, Edit};
use crate::chars::{CharClass, DEFAULT_WORD_SEPARATORS, WordClassifier};
use crate::line_ending;
use crate::point::Bias;
use crate::rope_ext::{RopeExt, slice_to_cow};

const BLOCK_BYTES: usize = 64 * 1024;

/// Match visitor: absolute range, haystack, match start within it.
type Visit<'a> = dyn FnMut(Range<usize>, &str, usize) -> ControlFlow<()> + 'a;

/// What to search for.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct SearchQuery {
    /// The text or regular expression.
    pub pattern: String,
    /// Interpret `pattern` as a regular expression (Rust `regex` syntax).
    pub is_regex: bool,
    /// Match case exactly.
    pub case_sensitive: bool,
    /// Only matches delimited by non-word characters (per word separators).
    pub whole_word: bool,
}

impl SearchQuery {
    /// A case-sensitive literal query.
    pub fn literal(pattern: impl Into<String>) -> Self {
        Self {
            pattern: pattern.into(),
            is_regex: false,
            case_sensitive: true,
            whole_word: false,
        }
    }

    /// A case-sensitive regex query.
    pub fn regex(pattern: impl Into<String>) -> Self {
        Self {
            pattern: pattern.into(),
            is_regex: true,
            case_sensitive: true,
            whole_word: false,
        }
    }

    /// Sets case sensitivity.
    pub fn case_sensitive(mut self, yes: bool) -> Self {
        self.case_sensitive = yes;
        self
    }

    /// Sets whole-word matching.
    pub fn whole_word(mut self, yes: bool) -> Self {
        self.whole_word = yes;
        self
    }
}

/// Why a query cannot be compiled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchError {
    /// The pattern is empty.
    EmptyPattern,
    /// The regular expression is invalid (message from the regex engine).
    InvalidRegex(String),
}

impl fmt::Display for SearchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SearchError::EmptyPattern => f.write_str("empty search pattern"),
            SearchError::InvalidRegex(msg) => write!(f, "invalid regular expression: {msg}"),
        }
    }
}

impl std::error::Error for SearchError {}

/// A compiled query. Cheap to reuse across searches and snapshots.
///
/// ```
/// use glint_text::{Rope, SearchQuery, Searcher};
/// let rope = Rope::from_str("foo food Foo\nfoo");
/// let s = Searcher::new(&SearchQuery::literal("foo").whole_word(true)).unwrap();
/// assert_eq!(s.find_all(&rope, 0..rope.len(), usize::MAX), vec![0..3, 13..16]);
/// let s = Searcher::new(&SearchQuery::regex(r"f(o+)").case_sensitive(false)).unwrap();
/// let r = s.replacements(&rope, 0..rope.len(), "g$1", usize::MAX);
/// assert_eq!(r[2], (9..12, "goo".to_string()));
/// ```
#[derive(Clone, Debug)]
pub struct Searcher {
    matcher: Matcher,
    is_regex: bool,
    whole_word: bool,
    multiline: bool,
    words: WordClassifier,
}

enum Step {
    Continue,
    Stop,
}

/// Case-sensitive literals up to this many bytes compile to a regex; longer
/// ones use [`Matcher::Exact`].
const MAX_EXACT_REGEX_BYTES: usize = 1024;
/// Case-insensitive literals up to this many chars compile to one regex;
/// longer ones use [`Matcher::FoldedPrefix`] (compiling a regex for a
/// selection of hundreds of KB takes minutes).
const MAX_FOLDED_REGEX_CHARS: usize = 256;
/// Chars of a long case-insensitive literal searched by regex.
const FOLDED_PREFIX_CHARS: usize = 64;

/// How a compiled query finds its next match.
#[derive(Clone, Debug)]
enum Matcher {
    /// Regex queries and short case-insensitive literals.
    Regex(Regex),
    /// Long case-sensitive literals: plain substring search (no compile
    /// cost, linear in the haystack for any needle size).
    Exact(Arc<str>),
    /// Long case-insensitive literals: a regex over a short prefix finds
    /// candidates; the rest is compared char by char ignoring case.
    FoldedPrefix {
        /// Case-insensitive regex for the first chars of the literal.
        prefix: Regex,
        /// The remaining chars.
        rest: Arc<str>,
    },
}

impl Matcher {
    fn literal(literal: &str, case_sensitive: bool) -> Result<Self, SearchError> {
        if case_sensitive {
            // Short literals: the regex engine's SIMD substring search is
            // ~3x faster than `str::find`; long ones would take ages to
            // compile.
            return Ok(if literal.len() <= MAX_EXACT_REGEX_BYTES {
                Matcher::Regex(build_regex(&regex::escape(literal), true)?)
            } else {
                Matcher::Exact(literal.into())
            });
        }
        let split = literal
            .char_indices()
            .nth(FOLDED_PREFIX_CHARS)
            .map_or(literal.len(), |(i, _)| i);
        if split == literal.len() || literal.chars().count() <= MAX_FOLDED_REGEX_CHARS {
            return Ok(Matcher::Regex(build_regex(&regex::escape(literal), false)?));
        }
        Ok(Matcher::FoldedPrefix {
            prefix: build_regex(&regex::escape(&literal[..split]), false)?,
            rest: literal[split..].into(),
        })
    }

    /// The leftmost match starting at or after `pos` (a char boundary).
    fn find_at(&self, hay: &str, pos: usize) -> Option<(usize, usize)> {
        match self {
            Matcher::Regex(re) => re.find_at(hay, pos).map(|m| (m.start(), m.end())),
            Matcher::Exact(needle) => hay
                .get(pos..)?
                .find(&**needle)
                .map(|i| (pos + i, pos + i + needle.len())),
            Matcher::FoldedPrefix { prefix, rest } => {
                let mut from = pos;
                loop {
                    let m = prefix.find_at(hay, from)?;
                    if let Some(end) = match_folded(hay, m.end(), rest) {
                        return Some((m.start(), end));
                    }
                    from = next_char(hay, m.start())?;
                }
            }
        }
    }
}

/// Matches `rest` at `at` in `hay` ignoring case (per char); returns the end
/// of the match.
fn match_folded(hay: &str, at: usize, rest: &str) -> Option<usize> {
    let mut hay_chars = hay.get(at..)?.char_indices();
    for pc in rest.chars() {
        let (_, hc) = hay_chars.next()?;
        let same = pc == hc
            || pc.to_lowercase().eq(hc.to_lowercase())
            || pc.to_uppercase().eq(hc.to_uppercase());
        if !same {
            return None;
        }
    }
    Some(at + hay_chars.next().map_or(hay.len() - at, |(i, _)| i))
}

fn build_regex(source: &str, case_sensitive: bool) -> Result<Regex, SearchError> {
    RegexBuilder::new(source)
        .case_insensitive(!case_sensitive)
        .multi_line(true)
        .build()
        .map_err(|e| SearchError::InvalidRegex(e.to_string()))
}

impl Searcher {
    /// Compiles a query with VS Code's default word separators.
    pub fn new(query: &SearchQuery) -> Result<Self, SearchError> {
        Self::with_word_separators(query, DEFAULT_WORD_SEPARATORS)
    }

    /// Compiles a query; `word_separators` drive whole-word matching.
    pub fn with_word_separators(
        query: &SearchQuery,
        word_separators: &str,
    ) -> Result<Self, SearchError> {
        if query.pattern.is_empty() {
            return Err(SearchError::EmptyPattern);
        }
        let (matcher, multiline) = if query.is_regex {
            let source = query.pattern.replace("\\r\\n", "\\n").replace("\r\n", "\n");
            let multiline = regex_is_multiline(&source);
            (
                Matcher::Regex(build_regex(&source, query.case_sensitive)?),
                multiline,
            )
        } else {
            let literal = line_ending::normalize(&query.pattern);
            (
                Matcher::literal(&literal, query.case_sensitive)?,
                literal.contains('\n'),
            )
        };
        Ok(Self {
            matcher,
            is_regex: query.is_regex,
            whole_word: query.whole_word,
            multiline,
            words: WordClassifier::new(word_separators),
        })
    }

    /// All matches lying entirely inside `range`, in order, at most `limit`.
    pub fn find_all(&self, rope: &Rope, range: Range<usize>, limit: usize) -> Vec<Range<usize>> {
        let mut out = Vec::new();
        if limit == 0 {
            return out;
        }
        self.scan(rope, range, &mut |m, _, _| {
            out.push(m);
            if out.len() >= limit {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        });
        out
    }

    /// The first match starting at or after `from`; with `wrap`, the first
    /// match of the text when there is none after `from`.
    pub fn find_next(&self, rope: &Rope, from: usize, wrap: bool) -> Option<Range<usize>> {
        let len = rope.len();
        let from = rope.clip_offset(from, Bias::Left);
        if let Some(m) = self.find_all(rope, from..len, 1).pop() {
            return Some(m);
        }
        if wrap && from > 0 {
            return self.find_all(rope, 0..len, 1).pop();
        }
        None
    }

    /// The last match ending at or before `from`; with `wrap`, the last match
    /// of the text when there is none before `from`.
    pub fn find_prev(&self, rope: &Rope, from: usize, wrap: bool) -> Option<Range<usize>> {
        let from = rope.clip_offset(from, Bias::Left);
        if let Some(m) = self.find_last_before(rope, from) {
            return Some(m);
        }
        if wrap && from < rope.len() {
            return self.find_last_before(rope, rope.len());
        }
        None
    }

    fn find_last_before(&self, rope: &Rope, end: usize) -> Option<Range<usize>> {
        if self.multiline {
            let mut last = None;
            self.scan(rope, 0..end, &mut |m, _, _| {
                last = Some(m);
                ControlFlow::Continue(())
            });
            return last;
        }
        // Walk blocks of whole lines backwards; single-line matches never
        // cross a line, so the last match of the last non-empty block wins.
        let mut block_end = end;
        loop {
            let last_row = rope.row_of(block_end);
            let first_row = rope.row_of(rope.line_start(last_row).saturating_sub(BLOCK_BYTES));
            let block_start = rope.line_start(first_row);
            let mut last = None;
            self.scan(rope, block_start..block_end, &mut |m, _, _| {
                last = Some(m);
                ControlFlow::Continue(())
            });
            if last.is_some() {
                return last;
            }
            if first_row == 0 {
                return None;
            }
            block_end = rope.line_end(first_row - 1);
        }
    }

    /// Matches in `range` with their replacement text. In regex mode the
    /// template may use `$1`, `${name}`, `$0`/`$&` (whole match), `$$`, and
    /// the escapes `\n`, `\t`, `\\`; in literal mode it is inserted as is.
    pub fn replacements(
        &self,
        rope: &Rope,
        range: Range<usize>,
        template: &str,
        limit: usize,
    ) -> Vec<(Range<usize>, String)> {
        let mut out = Vec::new();
        if limit == 0 {
            return out;
        }
        let template = if self.is_regex {
            convert_template(template)
        } else {
            line_ending::normalize(template).into_owned()
        };
        self.scan(rope, range, &mut |m, hay, local_start| {
            let text = if self.is_regex {
                let mut dst = String::new();
                if let Matcher::Regex(re) = &self.matcher
                    && let Some(caps) = re.captures_at(hay, local_start)
                {
                    caps.expand(&template, &mut dst);
                }
                line_ending::normalize(&dst).into_owned()
            } else {
                template.clone()
            };
            out.push((m, text));
            if out.len() >= limit {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        });
        out
    }

    /// A change set replacing every match in `range`.
    pub fn replace_all(&self, rope: &Rope, range: Range<usize>, template: &str) -> ChangeSet {
        let edits = self
            .replacements(rope, range, template, usize::MAX)
            .into_iter()
            .map(|(r, t)| Edit::new(r, t))
            .collect();
        ChangeSet::from_sorted(edits)
    }

    /// Runs the search; `visit` receives each match (absolute range), the
    /// haystack it was found in and the match start within that haystack.
    fn scan(&self, rope: &Rope, range: Range<usize>, visit: &mut Visit<'_>) {
        let start = rope.clip_offset(range.start, Bias::Left);
        let end = rope.clip_offset(range.end, Bias::Left);
        if start > end {
            return;
        }
        let last_row = rope.row_of(end);
        let mut row = rope.row_of(start);
        while row <= last_row {
            let block_start = rope.line_start(row);
            let block_last_row = if self.multiline {
                last_row
            } else {
                rope.row_of(block_start.saturating_add(BLOCK_BYTES))
                    .clamp(row, last_row)
            };
            let block_end = rope.line_end(block_last_row);
            let hay = slice_to_cow(rope.slice(block_start..block_end));
            if let Step::Stop = self.search_block(&hay, block_start, start..end, visit) {
                return;
            }
            row = block_last_row + 1;
        }
    }

    fn search_block(
        &self,
        hay: &str,
        hay_off: usize,
        range: Range<usize>,
        visit: &mut Visit<'_>,
    ) -> Step {
        let mut pos = range.start.saturating_sub(hay_off).min(hay.len());
        let local_end = range.end.saturating_sub(hay_off);
        let mut last_end: Option<usize> = None;
        while pos <= hay.len() {
            let Some((ms, me)) = self.matcher.find_at(hay, pos) else {
                break;
            };
            if ms > local_end {
                return Step::Stop;
            }
            if ms == me && last_end == Some(ms) {
                match next_char(hay, ms) {
                    Some(p) => {
                        pos = p;
                        continue;
                    }
                    None => break,
                }
            }
            if !self.multiline && hay[ms..me].contains('\n') {
                // The block match spans lines; redo the search on its line
                // alone so results equal a strict line-by-line search.
                let line_s = hay[..ms].rfind('\n').map_or(0, |i| i + 1);
                let line_e = hay[ms..].find('\n').map_or(hay.len(), |i| ms + i);
                let line = &hay[line_s..line_e];
                let mut lp = ms - line_s;
                let mut line_last_end: Option<usize> = None;
                while lp <= line.len() {
                    let Some((ls, le)) = self.matcher.find_at(line, lp) else {
                        break;
                    };
                    if line_s + le > local_end {
                        return Step::Stop;
                    }
                    let skip_empty = ls == le && line_last_end == Some(ls);
                    if !skip_empty && (!self.whole_word || self.is_whole_word(line, ls, le)) {
                        if visit(hay_off + line_s + ls..hay_off + line_s + le, line, ls).is_break()
                        {
                            return Step::Stop;
                        }
                        line_last_end = Some(le);
                        lp = if ls == le {
                            match next_char(line, le) {
                                Some(p) => p,
                                None => break,
                            }
                        } else {
                            le
                        };
                    } else {
                        match next_char(line, ls) {
                            Some(p) => lp = p,
                            None => break,
                        }
                    }
                }
                pos = line_e + 1;
                last_end = None;
                continue;
            }
            if me > local_end {
                // Later matches start after this one ends: all out of range.
                return Step::Stop;
            }
            if self.whole_word && !self.is_whole_word(hay, ms, me) {
                match next_char(hay, ms) {
                    Some(p) => {
                        pos = p;
                        continue;
                    }
                    None => break,
                }
            }
            if visit(hay_off + ms..hay_off + me, hay, ms).is_break() {
                return Step::Stop;
            }
            last_end = Some(me);
            pos = if ms == me {
                match next_char(hay, me) {
                    Some(p) => p,
                    None => break,
                }
            } else {
                me
            };
        }
        Step::Continue
    }

    /// VS Code's whole-word test: each side is either the haystack edge, a
    /// non-word neighbour, or a non-word character at the match edge.
    fn is_whole_word(&self, hay: &str, start: usize, end: usize) -> bool {
        let regular =
            |c: Option<char>| c.is_some_and(|c| self.words.class(c) == CharClass::Regular);
        let before = hay[..start].chars().next_back();
        let after = hay[end..].chars().next();
        let first = hay[start..end].chars().next();
        let last = hay[start..end].chars().next_back();
        let left_ok = !regular(before) || (start < end && !regular(first));
        let right_ok = !regular(after) || (start < end && !regular(last));
        left_ok && right_ok
    }
}

fn next_char(s: &str, pos: usize) -> Option<usize> {
    s.get(pos..)?.chars().next().map(|c| pos + c.len_utf8())
}

/// Whether a regex source can match a line break (VS Code's heuristic:
/// a literal newline or a `\n` / `\r` escape).
fn regex_is_multiline(source: &str) -> bool {
    let mut chars = source.chars();
    while let Some(c) = chars.next() {
        match c {
            '\n' => return true,
            '\\' => {
                if matches!(chars.next(), Some('n' | 'r')) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// Converts a VS Code replace string to `regex` expansion syntax.
fn convert_template(template: &str) -> String {
    let mut out = String::with_capacity(template.len());
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.peek().copied() {
                Some('n') => {
                    chars.next();
                    out.push('\n');
                }
                Some('t') => {
                    chars.next();
                    out.push('\t');
                }
                Some('\\') => {
                    chars.next();
                    out.push('\\');
                }
                _ => out.push('\\'),
            },
            '$' if chars.peek() == Some(&'&') => {
                chars.next();
                out.push_str("${0}");
            }
            '$' if chars.peek().is_some_and(|c| c.is_ascii_digit()) => {
                // `$1x` means group 1 followed by `x` in VS Code; brace it.
                let mut digits = String::new();
                while let Some(d) = chars.peek().copied().filter(char::is_ascii_digit) {
                    digits.push(d);
                    chars.next();
                }
                out.push_str("${");
                out.push_str(&digits);
                out.push('}');
            }
            '$' if chars.peek() == Some(&'$') => {
                chars.next();
                out.push_str("$$");
            }
            // `${name}` / `${1}` pass through to the regex expander.
            '$' if chars.peek() == Some(&'{') => out.push('$'),
            // Any other `$` is literal, as in VS Code (`regex` would read
            // `$x` as a named group and expand it to nothing).
            '$' => out.push_str("$$"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn searcher(query: &SearchQuery) -> Searcher {
        Searcher::new(query).unwrap_or_else(|error| panic!("{:?}: {error}", query.pattern))
    }

    // A query with one match has a list of one range.
    #[allow(clippy::single_range_in_vec_init)]
    #[test]
    fn queries_find_their_matches() {
        let text = |pattern: &str| SearchQuery::literal(pattern);
        let regex = |pattern: &str| SearchQuery::regex(pattern);
        let words = "Foo foo foobar barfoo foo_x foo.y";
        let code = "let a = 1;\nlet bb = 22;\n\nend";
        let lines = "a\nb\na\nc";
        let wide = "Ärger ärger 😀x😀 中文中";
        for (hay, query, want) in [
            (
                words,
                text("foo"),
                &[4..7, 8..11, 18..21, 22..25, 28..31][..],
            ),
            (
                words,
                text("foo").case_sensitive(false),
                &[0..3, 4..7, 8..11, 18..21, 22..25, 28..31],
            ),
            (words, text("foo").whole_word(true), &[4..7, 28..31]),
            // A separator at the edge of the query ends a word by itself.
            ("a.b xa.b", text(".b").whole_word(true), &[1..3, 6..8]),
            (wide, text("ärger").case_sensitive(false), &[0..6, 7..13]),
            (wide, text("😀"), &[14..18, 19..23]),
            (wide, text("中"), &[24..27, 30..33]),
            (code, regex(r"^let \w+"), &[0..5, 11..17]),
            (code, regex(r"\d+;$"), &[8..10, 20..23]),
            (code, regex("^$"), &[24..24]),
            // A class that could match a line break stays on its line.
            (code, regex(r";\s*"), &[9..10, 22..23]),
            ("ab\ncd\n\nef", regex("[^x]+"), &[0..2, 3..5, 7..9]),
            ("ab\ncd\n\nef", regex(r"\s+"), &[]),
            // A pattern that names a line break crosses it, however it was typed.
            (lines, regex(r"a\nb"), &[0..3]),
            (lines, text("a\r\nc"), &[4..7]),
            // A backslash before an n that is no line break.
            (r"x\ny", regex(r"x\\ny"), &[0..4]),
            // Empty matches, one at a place.
            ("ab\n\ncd", regex("^"), &[0..0, 3..3, 4..4]),
            (
                "ab\n\ncd",
                regex("x*"),
                &[0..0, 1..1, 2..2, 3..3, 4..4, 5..5, 6..6],
            ),
            ("", regex("^"), &[0..0]),
            ("", text("x"), &[]),
        ] {
            let rope = Rope::from_str(hay);
            let found = searcher(&query).find_all(&rope, 0..rope.len(), usize::MAX);
            assert_eq!(found, want, "{:?} in {hay:?}", query.pattern);
        }

        // A part of the text, and how many matches at most.
        for (hay, query, range, limit, want) in [
            ("aaa aaa aaa", text("aaa"), 4..11, 9, &[4..7, 8..11][..]),
            ("aaa aaa aaa", text("aaa"), 5..11, 9, &[8..11]),
            ("aaa aaa aaa", text("aaa"), 0..6, 9, &[0..3]),
            ("aaaa", text("a"), 2..99, 9, &[2..3, 3..4]),
            ("aaaa", text("a"), Range { start: 3, end: 1 }, 9, &[]),
            ("aaaa", text("a"), 0..4, 2, &[0..1, 1..2]),
            ("aaaa", text("a"), 0..4, 0, &[]),
            // Where the part starts is no start of a line or of a word.
            ("aa\naa", regex("^a"), 1..5, 9, &[3..4]),
            ("aa\naa", regex(r"\ba"), 1..5, 9, &[3..4]),
        ] {
            let rope = Rope::from_str(hay);
            let found = searcher(&query).find_all(&rope, range, limit);
            assert_eq!(found, want, "{:?} in {hay:?}", query.pattern);
        }

        assert_eq!(
            Searcher::new(&text("")).unwrap_err(),
            SearchError::EmptyPattern
        );
        assert!(matches!(
            Searcher::new(&regex("(")).unwrap_err(),
            SearchError::InvalidRegex(_)
        ));
    }

    #[test]
    fn next_and_previous_match_wrap() {
        let ab = ("x ab ab\nab", SearchQuery::literal("ab"));
        let lines = ("ÄBC äbc\nend\näbc\nend", SearchQuery::literal("c\nend"));
        let none = ("", SearchQuery::literal("x"));
        // The text and the query, the way, from where, whether to wrap, the match.
        type Find = fn(&Searcher, &Rope, usize, bool) -> Option<Range<usize>>;
        let (next, prev): (Find, Find) = (Searcher::find_next, Searcher::find_prev);
        for ((hay, query), find, from, wrap, want) in [
            (&ab, next, 0, true, Some(2..4)),
            (&ab, next, 3, true, Some(5..7)),
            (&ab, next, 9, false, None),
            (&ab, next, 9, true, Some(2..4)),
            (&ab, prev, 7, false, Some(5..7)),
            (&ab, prev, 6, false, Some(2..4)),
            (&ab, prev, 2, false, None),
            (&ab, prev, 2, true, Some(8..10)),
            // A query of two lines.
            (&lines, prev, 22, false, Some(17..22)),
            (&lines, prev, 16, false, Some(8..13)),
            (&lines, next, 9, true, Some(17..22)),
            (&none, next, 0, true, None),
            (&none, prev, 0, true, None),
        ] {
            let found = find(&searcher(query), &Rope::from_str(hay), from, wrap);
            assert_eq!(found, want, "{hay:?} from {from}, wrap: {wrap}");
        }
    }

    /// A text over 64 KiB is searched in several blocks.
    #[test]
    fn search_works_across_blocks() {
        let words = |word: &str| SearchQuery::literal(word).whole_word(true);
        for (hay, query, found) in [
            // The only match is far away from the end.
            (
                format!("needle\n{}", "hay hay hay hay\n".repeat(20_000)),
                SearchQuery::literal("needle"),
                "needle",
            ),
            (
                "the quick brown fox jumps over the lazy dog\n".repeat(5_000),
                SearchQuery::literal("the"),
                "the",
            ),
            (
                "the quick brown fox jumps over the lazy dog\n".repeat(5_000),
                SearchQuery::regex(r"\bl\w+"),
                "lazy",
            ),
            // Matches on both sides of a border between blocks, and across it.
            (
                format!("{} foo\n", "x".repeat(1_000)).repeat(200),
                words("foo"),
                "foo",
            ),
        ] {
            let want: Vec<_> = hay
                .match_indices(found)
                .map(|(at, text)| at..at + text.len())
                .collect();
            let (rope, searcher) = (Rope::from_str(&hay), searcher(&query));
            let whole = 0..rope.len();
            assert_eq!(searcher.find_all(&rope, whole.clone(), usize::MAX), want);
            assert_eq!(
                searcher.find_prev(&rope, rope.len(), false).as_ref(),
                want.last()
            );
            let few = searcher.find_all(&rope, whole, 10);
            assert_eq!(few, want[..want.len().min(10)]);
        }
    }

    #[test]
    fn replacement_templates() {
        let regex = |pattern: &str| SearchQuery::regex(pattern);
        let pair = regex(r"(\w+)=(\w+)");
        let named = regex("(?P<x>a)(b)");
        for (hay, query, template, want) in [
            (
                "key=value\nname=glint",
                &pair,
                r"$2: $1\t$&",
                "value: key\tkey=value\nglint: name\tname=glint",
            ),
            // A query that is plain text has plain text put in its place.
            ("a=b", &SearchQuery::literal("="), "$1", "a$1b"),
            // As in VS Code, a group is one or two digits; an unknown name stays as it is.
            ("a b", &regex(r"(\w)"), "$x$1$$", "$xa$ $xb$"),
            ("a", &regex("(a)"), "$1x", "ax"),
            ("ab", &named, "${x}-$2", "a-b"),
            ("ab", &named, "$$1", "$1"),
            ("ab", &named, "cost: $", "cost: $"),
            ("ab", &named, "$9", ""),
            ("ab", &named, r"\n\t\\", "\n\t\\"),
            ("ab", &named, "a\r\nb", "a\nb"),
        ] {
            let rope = Rope::from_str(hay);
            let changes = searcher(query).replace_all(&rope, 0..rope.len(), template);
            assert_eq!(changes.apply_to_string(hay), want, "{template:?}");
        }
    }

    /// ⌘D on a large selection searches for the whole text of it.
    #[test]
    fn huge_literal_selection_can_be_searched() {
        let block = "fn f() { let x = 1; }\n".repeat(20_000);
        let rope = Rope::from_str(&format!("{block}--\n{block}"));
        for case_sensitive in [true, false] {
            let query = SearchQuery::literal(block.clone()).case_sensitive(case_sensitive);
            let found = searcher(&query).find_all(&rope, 0..rope.len(), 10);
            assert_eq!(found.len(), 2, "case sensitive: {case_sensitive}");
        }
    }
}
