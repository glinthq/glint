//! The text buffer: a rope plus versioning, dirty tracking, line-ending and
//! BOM metadata, and undo history.

use std::io::{self, Read, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ropey::{Rope, RopeBuilder};

use crate::change::{self, ChangeSet, ChangeSetError, Edit, TextEdit};
use crate::history::{Composition, EditKind, History};
use crate::indent::{IndentStyle, detect_indent};
use crate::line_ending::{self, LineEnding, LineEndingStats, Normalizer};
use crate::rope_ext::RopeExt;
use crate::selection::SelectionSet;

/// Default time window in which consecutive typing merges into one undo step.
pub const DEFAULT_UNDO_GROUP_INTERVAL: Duration = Duration::from_millis(500);

const UTF8_BOM: &str = "\u{feff}";
const READ_CHUNK: usize = 1 << 16;

/// The result of applying a change set to a buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Applied {
    /// The change set that was applied (old text → new text). Use it to map
    /// positions held elsewhere (other views, diagnostics, markers) and to
    /// build LSP incremental changes (apply its edits in reverse order).
    pub changes: ChangeSet,
    /// Tree-sitter edits, to be applied to a syntax tree in order.
    pub edits: Vec<TextEdit>,
}

/// The result of an undo or redo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reverted {
    /// What changed in the text.
    pub applied: Applied,
    /// The selections to restore, when the edit recorded them.
    pub selections: Option<SelectionSet>,
}

/// Metadata recorded with an edit for undo grouping and selection restore.
#[derive(Clone, Debug, Default)]
pub struct EditMeta {
    /// Kind of edit (decides undo coalescing).
    pub kind: EditKind,
    /// Selections before the edit (restored by undo).
    pub selections_before: Option<SelectionSet>,
    /// Selections after the edit (restored by redo).
    pub selections_after: Option<SelectionSet>,
    /// Time of the edit; `None` means now. Tests pass explicit instants.
    pub timestamp: Option<Instant>,
    /// The edit's place in an input method's composition, if it is part of one
    /// (one composition is one undo step).
    pub composition: Option<Composition>,
}

/// An immutable, cheap (`O(1)`) copy of a buffer's text and metadata for
/// background work (parsing, search, saving, diffing). `Send + Sync`.
#[derive(Clone, Debug)]
pub struct BufferSnapshot {
    text: Rope,
    version: u64,
    line_ending: LineEnding,
    has_bom: bool,
}

impl BufferSnapshot {
    /// The buffer version this snapshot was taken at.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Writes the text with the document's line ending and BOM.
    pub fn write_to<W: Write>(&self, writer: W) -> io::Result<()> {
        write_text(&self.text, self.line_ending, self.has_bom, writer)
    }

    /// The text as it would be saved (line endings and BOM restored).
    pub fn to_saved_string(&self) -> String {
        saved_string(&self.text, self.line_ending, self.has_bom)
    }
}

/// A text buffer.
///
/// The text is always LF-normalized in memory; the original line ending is
/// remembered and restored by [`BufferSnapshot::write_to`]. All offsets are bytes.
///
/// ```
/// use glint_text::{Buffer, ChangeSet, LineEnding, Point};
/// let mut buf = Buffer::from_str("one\r\ntwo\r\n");
/// assert_eq!(buf.line_ending(), LineEnding::CrLf);
/// assert_eq!(buf.text().to_string(), "one\ntwo\n");
/// let applied = buf.edit(ChangeSet::insert(3, "!")).unwrap();
/// assert_eq!(applied.edits[0].new_end_point, Point::new(0, 4));
/// assert!(buf.is_dirty());
/// buf.undo();
/// assert!(!buf.is_dirty());
/// assert_eq!(buf.snapshot().to_saved_string(), "one\r\ntwo\r\n");
/// ```
#[derive(Clone, Debug)]
pub struct Buffer {
    text: Rope,
    version: u64,
    line_ending: LineEnding,
    has_bom: bool,
    indent: Option<IndentStyle>,
    history: History,
    saved_state: u64,
    saved_line_ending: LineEnding,
    saved_bom: bool,
}

impl Default for Buffer {
    fn default() -> Self {
        Self::new()
    }
}

impl Buffer {
    /// An empty buffer (LF line ending, clean).
    pub fn new() -> Self {
        Self::from_parts(Rope::new(), LineEnding::Lf, false, None)
    }

    fn from_parts(
        text: Rope,
        line_ending: LineEnding,
        has_bom: bool,
        indent: Option<IndentStyle>,
    ) -> Self {
        let history = History::new(DEFAULT_UNDO_GROUP_INTERVAL);
        Self {
            text,
            version: 0,
            line_ending,
            has_bom,
            indent,
            saved_state: history.state_id(),
            history,
            saved_line_ending: line_ending,
            saved_bom: has_bom,
        }
    }

    /// Loads text: strips a UTF-8 BOM, detects and normalizes line endings,
    /// detects indentation.
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(text: &str) -> Self {
        let (text, has_bom) = match text.strip_prefix(UTF8_BOM) {
            Some(rest) => (rest, true),
            None => (text, false),
        };
        let line_ending = if text.contains('\r') {
            LineEndingStats::of(text).majority().unwrap_or_default()
        } else {
            LineEnding::Lf
        };
        let normalized = line_ending::normalize(text);
        let rope = Rope::from_str(&normalized);
        let indent = detect_rope_indent(&rope);
        Self::from_parts(rope, line_ending, has_bom, indent)
    }

    /// Streams UTF-8 text from `reader` into a buffer (BOM, line endings and
    /// indentation handled as in [`Buffer::from_str`]). Invalid UTF-8 yields
    /// an [`io::ErrorKind::InvalidData`] error.
    pub fn from_reader<R: Read>(mut reader: R) -> io::Result<Self> {
        let mut builder = RopeBuilder::new();
        let mut normalizer = Normalizer::new();
        let mut buf = vec![0u8; READ_CHUNK];
        let mut carry: Vec<u8> = Vec::new();
        let mut out = String::with_capacity(READ_CHUNK + 4);
        let mut first = true;
        let mut has_bom = false;
        loop {
            let n = match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            carry.extend_from_slice(&buf[..n]);
            let valid_len = match std::str::from_utf8(&carry) {
                Ok(_) => carry.len(),
                Err(e) if e.error_len().is_none() => e.valid_up_to(),
                Err(e) => return Err(io::Error::new(io::ErrorKind::InvalidData, e)),
            };
            let (valid, _) = carry.split_at(valid_len);
            // `valid` was checked above.
            let mut text = std::str::from_utf8(valid)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            if first && !text.is_empty() {
                first = false;
                if let Some(rest) = text.strip_prefix(UTF8_BOM) {
                    has_bom = true;
                    text = rest;
                }
            }
            out.clear();
            normalizer.push(text, &mut out);
            builder.append(&out);
            carry.drain(..valid_len);
        }
        if !carry.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "stream did not contain valid UTF-8 (truncated sequence at end)",
            ));
        }
        let stats = normalizer.stats();
        let rope = builder.finish();
        let indent = detect_rope_indent(&rope);
        Ok(Self::from_parts(
            rope,
            stats.majority().unwrap_or_default(),
            has_bom,
            indent,
        ))
    }

    /// The text (LF-normalized).
    pub fn text(&self) -> &Rope {
        &self.text
    }

    /// Length in bytes.
    pub fn len(&self) -> usize {
        self.text.len()
    }

    /// Whether the buffer is empty.
    pub fn is_empty(&self) -> bool {
        self.text.len() == 0
    }

    /// Incremented on every text change (edit, undo, redo).
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The document's line ending (used when saving).
    pub fn line_ending(&self) -> LineEnding {
        self.line_ending
    }

    /// Changes the line ending used when saving; marks the buffer dirty
    /// when it differs from the saved one. The in-memory text is unchanged.
    pub fn set_line_ending(&mut self, ending: LineEnding) {
        self.line_ending = ending;
    }

    /// Whether the file had a UTF-8 BOM (restored when saving).
    pub fn has_bom(&self) -> bool {
        self.has_bom
    }

    /// Adds or removes the BOM written when saving.
    pub fn set_bom(&mut self, bom: bool) {
        self.has_bom = bom;
    }

    /// Indentation detected at load time (`None` if undecidable).
    pub fn detected_indent(&self) -> Option<IndentStyle> {
        self.indent
    }

    /// Re-runs indentation detection on the current text.
    pub fn redetect_indent(&mut self) -> Option<IndentStyle> {
        self.indent = detect_rope_indent(&self.text);
        self.indent
    }

    /// An `O(1)` snapshot for background work.
    pub fn snapshot(&self) -> BufferSnapshot {
        BufferSnapshot {
            text: self.text.clone(),
            version: self.version,
            line_ending: self.line_ending,
            has_bom: self.has_bom,
        }
    }

    /// Whether the text or save metadata differ from the last saved state.
    /// Undoing back to the saved state makes the buffer clean again.
    pub fn is_dirty(&self) -> bool {
        self.history.state_id() != self.saved_state
            || self.line_ending != self.saved_line_ending
            || self.has_bom != self.saved_bom
    }

    /// Records that the current state was saved (also ends the current undo
    /// group so later typing does not merge into the saved step).
    pub fn mark_saved(&mut self) {
        self.history.seal();
        self.saved_state = self.history.state_id();
        self.saved_line_ending = self.line_ending;
        self.saved_bom = self.has_bom;
    }

    /// Applies a change set as its own undo step (kind [`EditKind::Other`]).
    ///
    /// Inserted text is LF-normalized. Fails without changing anything when
    /// a range is out of bounds or not on a char boundary.
    pub fn edit(&mut self, changes: ChangeSet) -> Result<Applied, ChangeSetError> {
        self.edit_with(changes, EditMeta::default())
    }

    /// Applies a change set with undo metadata.
    pub fn edit_with(
        &mut self,
        changes: ChangeSet,
        meta: EditMeta,
    ) -> Result<Applied, ChangeSetError> {
        let changes = normalize_changes(changes);
        changes.validate(&self.text)?;
        if changes.is_empty() {
            // Nothing changes: no version bump, no undo step.
            return Ok(Applied {
                changes,
                edits: Vec::new(),
            });
        }
        let (edits, inverse) = change::apply(&changes, &mut self.text, true);
        self.version += 1;
        self.history.record(
            changes.clone(),
            inverse.unwrap_or_default(),
            meta.selections_before,
            meta.selections_after,
            meta.kind,
            meta.timestamp.unwrap_or_else(Instant::now),
            meta.composition,
        );
        Ok(Applied { changes, edits })
    }

    /// The minimal single replacement (common prefix and suffix kept) that
    /// turns the current text into `text` (a leading BOM is ignored and line
    /// endings are normalized), so syntax trees, selections and undo stay cheap
    /// when little changed. Empty when the texts are equal.
    pub fn changes_to(&self, text: &str) -> ChangeSet {
        let normalized = line_ending::normalize(text.strip_prefix(UTF8_BOM).unwrap_or(text));
        let new = normalized.as_ref();
        let old_len = self.text.len();
        let mut prefix = self
            .text
            .bytes()
            .zip(new.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        while !new.is_char_boundary(prefix) {
            prefix -= 1;
        }
        let max_suffix = (old_len - prefix).min(new.len() - prefix);
        let mut suffix = 0;
        let mut old_rev = self.text.bytes_at(old_len);
        let mut new_rev = new.bytes().rev();
        while suffix < max_suffix {
            match (old_rev.prev(), new_rev.next()) {
                (Some(a), Some(b)) if a == b => suffix += 1,
                _ => break,
            }
        }
        while !new.is_char_boundary(new.len() - suffix) {
            suffix -= 1;
        }
        ChangeSet::replace(prefix..old_len - suffix, &new[prefix..new.len() - suffix])
    }

    /// Reverts the last undo step.
    pub fn undo(&mut self) -> Option<Reverted> {
        let entry = self.history.pop_undo()?;
        let (edits, _) = change::apply(&entry.inverse, &mut self.text, false);
        self.version += 1;
        let reverted = Reverted {
            applied: Applied {
                changes: entry.inverse.clone(),
                edits,
            },
            selections: entry.selections_before.clone(),
        };
        self.history.push_redo(entry);
        Some(reverted)
    }

    /// Re-applies the last undone step.
    pub fn redo(&mut self) -> Option<Reverted> {
        let entry = self.history.pop_redo()?;
        let (edits, _) = change::apply(&entry.changes, &mut self.text, false);
        self.version += 1;
        let reverted = Reverted {
            applied: Applied {
                changes: entry.changes.clone(),
                edits,
            },
            selections: entry.selections_after.clone(),
        };
        self.history.push_undo(entry);
        Some(reverted)
    }

    /// Opens a transaction: all edits until the matching
    /// [`Buffer::end_transaction`] form one undo step (nesting allowed).
    pub fn begin_transaction(&mut self) {
        self.history.begin_transaction();
    }

    /// Closes a transaction opened with [`Buffer::begin_transaction`].
    pub fn end_transaction(&mut self) {
        self.history.end_transaction();
    }

    /// Ends the current undo group: the next edit starts a new step.
    pub fn seal_undo_group(&mut self) {
        self.history.seal();
    }

    /// Sets the typing coalescing window (default 500 ms).
    pub fn set_undo_group_interval(&mut self, interval: Duration) {
        self.history.set_group_interval(interval);
    }

    /// Bounds the undo history: at most `max_steps` steps and about
    /// `max_bytes` of stored text (defaults: 10 000 steps, 256 MiB). The
    /// oldest steps are dropped first.
    pub fn set_undo_limits(&mut self, max_steps: usize, max_bytes: usize) {
        self.history.set_limits(max_steps, max_bytes);
    }

    /// Number of undo steps available.
    pub fn undo_depth(&self) -> usize {
        self.history.undo_len()
    }
}

/// LF-normalizes the inserted texts of `changes`.
pub(crate) fn normalize_changes(changes: ChangeSet) -> ChangeSet {
    if !changes.edits().iter().any(|e| e.text.contains('\r')) {
        return changes;
    }
    let edits = changes
        .edits()
        .iter()
        .map(|e| {
            if e.text.contains('\r') {
                Edit::new(
                    e.range.clone(),
                    Arc::<str>::from(line_ending::normalize(&e.text).as_ref()),
                )
            } else {
                e.clone()
            }
        })
        .collect();
    ChangeSet::from_sorted(edits)
}

fn detect_rope_indent(rope: &Rope) -> Option<IndentStyle> {
    let rows = rope.line_count().min(crate::indent::DETECT_MAX_LINES);
    let lines: Vec<std::borrow::Cow<'_, str>> = (0..rows).map(|r| rope.line_text(r)).collect();
    detect_indent(lines.iter().map(|l| l.as_ref()))
}

fn write_text<W: Write>(
    text: &Rope,
    ending: LineEnding,
    bom: bool,
    mut writer: W,
) -> io::Result<()> {
    if bom {
        writer.write_all(UTF8_BOM.as_bytes())?;
    }
    for chunk in text.chunks() {
        writer.write_all(line_ending::denormalize(chunk, ending).as_bytes())?;
    }
    writer.flush()
}

fn saved_string(text: &Rope, ending: LineEnding, bom: bool) -> String {
    let mut out = String::with_capacity(text.len() + if bom { 3 } else { 0 });
    if bom {
        out.push_str(UTF8_BOM);
    }
    for chunk in text.chunks() {
        out.push_str(&line_ending::denormalize(chunk, ending));
    }
    out
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use super::*;
    use crate::Selection;

    /// A reader that hands out at most so many bytes a call.
    struct Chunked<'a>(&'a [u8], usize);

    impl Read for Chunked<'_> {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            let n = self.0.len().min(out.len()).min(self.1);
            out[..n].copy_from_slice(&self.0[..n]);
            self.0 = &self.0[n..];
            Ok(n)
        }
    }

    #[test]
    fn loading_and_saving_keep_line_endings_and_bom() {
        use LineEnding::{Cr, CrLf, Lf};
        // What the file holds, its text, its line ending, whether it has a BOM, what a save writes.
        for (file, text, ending, bom, saved) in [
            ("", "", Lf, false, ""),
            ("abc", "abc", Lf, false, "abc"),
            (
                "a\r\nb\r\n\r\nc",
                "a\nb\n\nc",
                CrLf,
                false,
                "a\r\nb\r\n\r\nc",
            ),
            ("a\rb\r\nc\r", "a\nb\nc\n", Cr, false, "a\rb\rc\r"),
            ("\r\n", "\n", CrLf, false, "\r\n"),
            // The most frequent one wins; of equals LF does, then CRLF.
            ("a\r\nb\r\nc\n", "a\nb\nc\n", CrLf, false, "a\r\nb\r\nc\r\n"),
            ("a\nb\r\nc\r", "a\nb\nc\n", Lf, false, "a\nb\nc\n"),
            (
                "a\r\nb\r\r\nc\r",
                "a\nb\n\nc\n",
                CrLf,
                false,
                "a\r\nb\r\n\r\nc\r\n",
            ),
            // A BOM is not part of the text, except where it is not the first character.
            ("\u{feff}", "", Lf, true, "\u{feff}"),
            (
                "\u{feff}a\r\nb😀\r\nc\r",
                "a\nb😀\nc\n",
                CrLf,
                true,
                "\u{feff}a\r\nb😀\r\nc\r\n",
            ),
            ("a\u{feff}", "a\u{feff}", Lf, false, "a\u{feff}"),
        ] {
            let mut loaded = vec![Buffer::from_str(file)];
            // Read a few bytes at a time, a pair or a character comes in two parts.
            loaded.extend(
                (1..8).map(|n| {
                    Buffer::from_reader(Chunked(file.as_bytes(), n)).expect("valid UTF-8")
                }),
            );
            for b in loaded {
                assert_eq!(b.text().to_string(), text, "{file:?}");
                assert_eq!((b.line_ending(), b.has_bom()), (ending, bom), "{file:?}");
                assert!(!b.is_dirty(), "{file:?}");
                let file_now = b.snapshot();
                assert_eq!(file_now.to_saved_string(), saved, "{file:?}");
                let mut written = Vec::new();
                file_now.write_to(&mut written).unwrap();
                assert_eq!(written, saved.as_bytes(), "{file:?}");
            }
        }
        // A file larger than one read. What is not UTF-8 is an error wherever it is.
        let big = "line é😀\r\n".repeat(20_000);
        let read = Buffer::from_reader(big.as_bytes()).unwrap();
        assert_eq!(read.text(), Buffer::from_str(&big).text());
        for broken in [
            b"a\xffb".to_vec(),
            "é".as_bytes()[..1].to_vec(),
            [big.as_bytes(), b"\xc0a"].concat(),
        ] {
            let error = Buffer::from_reader(&broken[..]).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        }
    }

    #[test]
    fn dirty_tracking() {
        let mut b = Buffer::from_str("abc");
        b.edit(ChangeSet::insert(3, "d")).unwrap();
        assert!(b.is_dirty());
        b.mark_saved();
        assert!(!b.is_dirty());
        b.undo();
        assert!(b.is_dirty(), "undone past the save");
        b.redo();
        assert!(!b.is_dirty());

        // The line ending and the BOM are in the file too.
        b.set_line_ending(LineEnding::CrLf);
        assert!(b.is_dirty());
        b.set_line_ending(LineEnding::Lf);
        assert!(!b.is_dirty());
        b.set_bom(true);
        assert!(b.is_dirty());
        b.mark_saved();
        assert!(!b.is_dirty());
        b.set_bom(false);
        assert!(b.is_dirty());
        b.mark_saved();

        // A letter typed right after a save is a step of its own: undoing it comes back to the
        // file.
        let now = Instant::now();
        let typed = EditMeta {
            kind: EditKind::Typing,
            timestamp: Some(now),
            ..Default::default()
        };
        b.edit_with(ChangeSet::insert(4, "e"), typed.clone())
            .unwrap();
        b.mark_saved();
        b.edit_with(ChangeSet::insert(5, "f"), typed).unwrap();
        assert!(b.is_dirty());
        b.undo();
        assert_eq!(b.text().to_string(), "abcde");
        assert!(!b.is_dirty());

        // What follows a save inside a transaction is not in the file, though it joins the step.
        b.begin_transaction();
        b.edit(ChangeSet::insert(0, "1")).unwrap();
        b.mark_saved();
        b.edit(ChangeSet::insert(0, "2")).unwrap();
        b.end_transaction();
        assert!(b.is_dirty());

        // An edit after an undo: the saved text is out of reach.
        b.mark_saved();
        b.undo();
        b.edit(ChangeSet::insert(0, "z")).unwrap();
        assert!(b.is_dirty());
    }

    /// What happens to a buffer in `timed_edits_and_compositions_make_undo_steps`.
    enum Step {
        Edit(
            u64,
            Range<usize>,
            &'static str,
            EditKind,
            Option<Composition>,
        ),
        Undo,
        Redo,
        Save,
    }

    #[test]
    fn timed_edits_and_compositions_make_undo_steps() {
        use Step::{Edit, Redo, Save, Undo};
        // Letters typed at a time (in milliseconds), and another edit, a language server's.
        let typed = |ms, at, text| Edit(ms, at..at, text, EditKind::Typing, None);
        let other = |ms, at, text| Edit(ms, at..at, text, EditKind::Other, None);
        // What an input method sends: its first marked text, then what replaces it, up to the
        // commit.
        let starts = |ms, at, text| {
            Edit(
                ms,
                at..at,
                text,
                EditKind::Typing,
                Some(Composition::Starts),
            )
        };
        let goes_on = |ms, range, text| {
            Edit(
                ms,
                range,
                text,
                EditKind::Typing,
                Some(Composition::Continues),
            )
        };
        // What happens, then the text and what each undo makes of it.
        for (what, steps, want) in [
            (
                "letters within half a second are one step",
                vec![typed(0, 1, "x"), typed(100, 2, "y"), typed(900, 3, "z")],
                &["axyzb", "axyb", "ab"][..],
            ),
            (
                "a composition is one step, however long the person looks for the candidate",
                vec![
                    starts(0, 1, "n"),
                    goes_on(2_000, 1..2, "ni"),
                    goes_on(4_000, 1..3, "你"),
                    goes_on(6_000, 1..4, "你"),
                ],
                &["a你b", "ab"],
            ),
            (
                "and wherever the input method moves the caret in the marked text",
                vec![
                    starts(0, 1, "かな"),
                    goes_on(10, 1..7, "仮名"),
                    goes_on(20, 1..7, "仮名"),
                ],
                &["a仮名b", "ab"],
            ),
            (
                "typing joins the composition before it, by its own window",
                vec![
                    typed(0, 1, "x"),
                    starts(900, 2, "n"),
                    goes_on(3_000, 2..3, "你"),
                    goes_on(5_000, 2..5, "你"),
                    typed(5_100, 5, "y"),
                    typed(5_700, 6, "z"),
                ],
                &["ax你yzb", "ax你yb", "axb", "ab"],
            ),
            (
                "another edit in between keeps its step, and the rest is one more",
                vec![
                    starts(0, 1, "n"),
                    other(100, 0, "!"),
                    goes_on(2_000, 2..3, "ni"),
                    goes_on(4_000, 2..4, "你"),
                ],
                &["!a你b", "!anb", "anb", "ab"],
            ),
            (
                "an undo ends the composition's step",
                vec![starts(0, 1, "n"), Undo, Redo, goes_on(10, 1..2, "ni")],
                &["anib", "anb", "ab"],
            ),
            (
                "a save does not",
                vec![starts(0, 1, "n"), Save, goes_on(2_000, 1..2, "你")],
                &["a你b", "ab"],
            ),
        ] {
            let mut b = Buffer::from_str("ab");
            let start = Instant::now();
            let saved = steps.iter().any(|step| matches!(step, Save));
            for step in steps {
                match step {
                    Edit(ms, range, text, kind, composition) => {
                        // The input method's marked text is selected between its edits.
                        let marked = |range| SelectionSet::single(Selection::from_range(range));
                        let after = range.start..range.start + text.len();
                        let meta = EditMeta {
                            kind,
                            timestamp: Some(start + Duration::from_millis(ms)),
                            selections_before: composition.map(|_| marked(range.clone())),
                            selections_after: composition.map(|_| SelectionSet::cursor(after.end)),
                            composition,
                        };
                        b.edit_with(ChangeSet::replace(range, text), meta).unwrap();
                    }
                    Undo => assert!(b.undo().is_some()),
                    Redo => assert!(b.redo().is_some()),
                    Save => b.mark_saved(),
                }
            }
            assert!(b.is_dirty(), "{what}");
            let mut shown = vec![b.text().to_string()];
            while b.undo().is_some() {
                shown.push(b.text().to_string());
            }
            assert_eq!(shown, want, "{what}");
            // The text of a save inside a step is out of reach.
            assert_eq!(b.is_dirty(), saved, "{what}");
            while b.redo().is_some() {}
            assert_eq!(b.text().to_string(), want[0], "{what}: redone");
        }
    }

    #[test]
    fn a_new_text_replaces_only_what_differs() {
        // The text, the one that comes instead, and the one edit made of it.
        for (old, new, want) in [
            (
                "hello wörld\nsecond line\n",
                "hello wärld\nsecond line\n",
                Some((7..9, "ä")),
            ),
            ("same", "same", None),
            ("aaa", "aa", Some((2..3, ""))),
            ("gone", "", Some((0..4, ""))),
            ("", "\u{feff}x\r\ny", Some((0..0, "x\ny"))),
            // The two faces share their first three bytes.
            ("αβγ😀δ", "αβγ😃δ", Some((6..10, "😃"))),
        ] {
            let mut b = Buffer::from_str(old);
            let changes = b.changes_to(new);
            let edits: Vec<_> = changes
                .edits()
                .iter()
                .map(|edit| (edit.range.clone(), &*edit.text))
                .collect();
            assert_eq!(edits, Vec::from_iter(want.clone()), "{old:?} to {new:?}");
            // No change is no step.
            b.edit(changes).unwrap();
            assert_eq!(b.version(), u64::from(want.is_some()), "{old:?}");
            assert_eq!(b.undo().is_some(), want.is_some(), "{old:?}");
            assert_eq!(b.text().to_string(), old);
        }
    }

    #[test]
    fn snapshots_are_send_sync_and_immutable() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<BufferSnapshot>();
        assert_send_sync::<Buffer>();
        assert_send_sync::<crate::Editor>();
        assert_send_sync::<crate::Searcher>();

        let text = "line\r\n".repeat(10_000);
        let mut b = Buffer::from_str(&text);
        let snapshot = b.snapshot();
        let worker = std::thread::spawn(move || (snapshot.to_saved_string(), snapshot.version()));
        for i in 0..1_000 {
            b.edit(ChangeSet::insert(i, "x")).unwrap();
        }
        assert_eq!(worker.join().unwrap(), (text, 0));
        assert_eq!(b.version(), 1_000);
    }
}
