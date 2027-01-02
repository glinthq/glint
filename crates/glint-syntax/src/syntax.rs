//! [`SyntaxTree`]: per-buffer syntax state (root tree + injection layers), full and
//! incremental parsing from a rope.

use std::cell::{Cell, RefCell};
use std::fmt;
use std::ops::{ControlFlow, Range};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ropey::Rope;
use tree_sitter::{Node, Parser, QueryCursor, StreamingIterator, Tree};

use crate::edit::TextEdit;
use crate::grammar::{GrammarId, InjectionLanguage, grammar, is_loaded};
use crate::language::LanguageId;
use crate::text::{RopeProvider, chunk_at, text_in};

/// Deepest injection nesting (root = 0). Markdown → fenced Rust → macro arguments is 3.
const MAX_INJECTION_DEPTH: usize = 4;
/// Upper bound on layer parses in one parse or reparse call: a guard against pathological
/// documents, far above real ones (a Markdown paragraph is one layer; 16k, the previous
/// value, dropped the inline highlighting of every paragraph after line ~33k of a long
/// changelog). About 15 µs per layer, so the cap is reached after a few seconds of
/// background parsing.
const MAX_LAYER_PARSES: usize = 262_144;
/// Injected layers smaller than this are re-parsed from scratch instead of incrementally.
const MIN_REUSE_BYTES: usize = 2048;
/// Pending edit ranges are merged beyond this count.
const MAX_PENDING_RANGES: usize = 32;
/// Longest text considered as an injection language name.
const MAX_LANGUAGE_NAME: usize = 64;

/// How long a parse may take.
///
/// ```
/// use std::time::Duration;
/// use glint_syntax::ParseControl;
///
/// let control = ParseControl::new().timeout(Duration::from_millis(500));
/// # let _ = control;
/// ```
#[derive(Clone, Debug)]
pub struct ParseControl {
    deadline: Option<Instant>,
    /// How many more times a parse may look at its limits.
    looks: Cell<usize>,
    /// See [`Self::ready_only`].
    ready_only: bool,
}

impl Default for ParseControl {
    fn default() -> Self {
        Self::new()
    }
}

impl ParseControl {
    /// No limit.
    pub fn new() -> Self {
        Self {
            deadline: None,
            looks: Cell::new(usize::MAX),
            ready_only: false,
        }
    }

    /// Stop with [`ParseError::TimedOut`] after `timeout` (measured from this call).
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.deadline = Instant::now().checked_add(timeout);
        self
    }

    /// Stop with [`ParseError::NotReady`] at a language that was not used yet, the text's own or
    /// one inside it (a fenced block of a Markdown file). Its first use compiles its queries, which
    /// takes too long for a thread that draws: parse the same text in the background then, and
    /// every language in it is ready.
    pub fn ready_only(mut self) -> Self {
        self.ready_only = true;
        self
    }

    /// Stop with [`ParseError::TimedOut`] once a parse has looked at its limits `looks`
    /// times. A time limit for tests: a parse looks at the same places on every machine,
    /// however busy, so it is interrupted at the same place.
    #[doc(hidden)]
    pub fn looks(self, looks: usize) -> Self {
        self.looks.set(looks);
        self
    }

    /// How many looks are left.
    #[doc(hidden)]
    pub fn looks_left(&self) -> usize {
        self.looks.get()
    }

    /// Time left before the time limit, if there is one.
    fn remaining(&self) -> Option<Duration> {
        self.deadline
            .map(|deadline| deadline.saturating_duration_since(Instant::now()))
    }

    fn check(&self) -> Result<(), ParseError> {
        if self
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            return Err(ParseError::TimedOut);
        }
        let left = self.looks.get().checked_sub(1);
        self.looks.set(left.ok_or(ParseError::TimedOut)?);
        Ok(())
    }
}

/// Why a parse did not produce a tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// The time limit of the [`ParseControl`] passed.
    TimedOut,
    /// The text needs the grammar of this name, which was not used yet, and the
    /// [`ParseControl`] is for those that are ready ([`ParseControl::ready_only`]).
    NotReady(&'static str),
    /// The grammar could not be loaded (ABI mismatch); not expected in a correct build.
    Grammar(String),
    /// Glint has no grammar for the language ([`LanguageId::has_grammar`] is `false`): it
    /// is edited as plain text with the language's comment tokens and brackets.
    NoGrammar(LanguageId),
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TimedOut => f.write_str("parse timed out"),
            Self::NotReady(grammar) => write!(f, "the {grammar} grammar was not used yet"),
            Self::Grammar(message) => write!(f, "grammar error: {message}"),
            Self::NoGrammar(language) => write!(f, "no grammar for {}", language.name()),
        }
    }
}

impl std::error::Error for ParseError {}

thread_local! {
    /// One parser per thread; `set_language` per parse is cheap.
    static PARSER: RefCell<Parser> = RefCell::new(Parser::new());
}

/// Whether a parse runs with a grammar whose scanner keeps its state for the whole process
/// ([`GrammarId::has_process_wide_scanner`]).
static SCANNER_BUSY: Mutex<bool> = Mutex::new(false);
/// Signalled when such a parse ends.
static SCANNER_FREE: Condvar = Condvar::new();

/// A parse's turn with a process-wide scanner. Two such parses at once flip the scanner's
/// state under each other, and one of them then takes a token of no width at the end of
/// the text forever, allocating as it goes, so they take turns. The next may start when
/// this is dropped.
struct ScannerTurn;

impl ScannerTurn {
    /// Waits for the turn, no longer than `control` allows: the editor's inline reparse on
    /// the UI thread has 3 ms, and may queue behind a large file parsing in the background.
    fn take(control: &ParseControl) -> Result<Self, ParseError> {
        let mut busy = lock_scanner();
        while *busy {
            control.check()?;
            busy = match control.remaining() {
                Some(left) => {
                    SCANNER_FREE
                        .wait_timeout(busy, left)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
                None => SCANNER_FREE
                    .wait(busy)
                    .unwrap_or_else(PoisonError::into_inner),
            };
        }
        *busy = true;
        Ok(Self)
    }
}

impl Drop for ScannerTurn {
    fn drop(&mut self) {
        *lock_scanner() = false;
        // One waiter wakes and takes the turn, even one whose time has just run out.
        SCANNER_FREE.notify_one();
    }
}

/// The state is one plain value, so a panic while it was held leaves nothing to distrust.
fn lock_scanner() -> MutexGuard<'static, bool> {
    SCANNER_BUSY.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Parses `rope` (restricted to `ranges` unless empty) with the grammar `id`.
fn parse_text(
    id: GrammarId,
    rope: &Rope,
    ranges: &[tree_sitter::Range],
    old_tree: Option<&Tree>,
    control: &ParseControl,
) -> Result<Tree, ParseError> {
    control.check()?;
    if control.ready_only && !is_loaded(id) {
        return Err(ParseError::NotReady(id.name()));
    }
    let _turn = if id.has_process_wide_scanner() {
        Some(ScannerTurn::take(control)?)
    } else {
        None
    };
    let run = |parser: &mut Parser| -> Result<Tree, ParseError> {
        // An interrupted parse leaves resumable state behind; never resume a stale one.
        parser.reset();
        parser
            .set_language(&grammar(id).language)
            .map_err(|error| ParseError::Grammar(error.to_string()))?;
        parser
            .set_included_ranges(ranges)
            .map_err(|error| ParseError::Grammar(format!("invalid included range {error}")))?;
        let mut stopped = None;
        let mut progress = |_: &tree_sitter::ParseState| match control.check() {
            Ok(()) => ControlFlow::Continue(()),
            Err(error) => {
                stopped = Some(error);
                ControlFlow::Break(())
            }
        };
        let options = tree_sitter::ParseOptions::new().progress_callback(&mut progress);
        let tree = parser.parse_with_options(
            &mut |offset, _| chunk_at(rope, offset),
            old_tree,
            Some(options),
        );
        tree.ok_or_else(|| stopped.unwrap_or(ParseError::TimedOut))
    };
    PARSER
        .try_with(|parser| match parser.try_borrow_mut() {
            Ok(mut parser) => run(&mut parser),
            Err(_) => run(&mut Parser::new()),
        })
        .unwrap_or_else(|_| run(&mut Parser::new()))
}

/// One parsed region: the root document or an injected language.
#[derive(Clone)]
pub(crate) struct Layer {
    pub(crate) grammar: GrammarId,
    pub(crate) tree: Tree,
    /// Included ranges; empty for the root layer (whole document).
    pub(crate) ranges: Vec<tree_sitter::Range>,
    /// Bounding byte range of the layer.
    pub(crate) span: Range<usize>,
    /// Byte range of the injection match that produced the layer (e.g. the whole fenced
    /// code block for its content); equal to `span` for the root.
    pub(crate) match_span: Range<usize>,
    /// Injected layers, sorted by `span.start`.
    pub(crate) children: Vec<Layer>,
    /// The injection pattern this layer combines over its whole host
    /// (`injection.combined "document"`: the HTML of a PHP file), if any.
    whole_pattern: Option<usize>,
    /// All its descendants were (re)built for this tree. After a refresh that was stopped, the
    /// next one looks through the whole layer: it cannot tell what this tree changed any more.
    complete: bool,
    /// The layer is complete and no edit has touched its injection match since: a refresh that
    /// finds the same site again can keep it as it is. This is what lets an interrupted reparse
    /// resume instead of starting over.
    clean: bool,
}

impl Layer {
    fn apply_edit(&mut self, edit: &TextEdit, input: &tree_sitter::InputEdit) {
        // The match can end after the content (a closing code fence): it must follow
        // edits there too.
        if self.span.end.max(self.match_span.end) < edit.start_byte {
            return;
        }
        if edit.start_byte <= self.match_span.end && self.match_span.start <= edit.old_end_byte {
            self.clean = false;
        }
        self.tree.edit(input);
        for range in &mut self.ranges {
            input.edit_range(range);
        }
        self.span = edit.map_range(self.span.clone());
        self.match_span = edit.map_range(self.match_span.clone());
        for child in &mut self.children {
            child.apply_edit(edit, input);
        }
    }

    /// Whether `offset` lies in text this layer parses.
    pub(crate) fn contains(&self, offset: usize) -> bool {
        if self.ranges.is_empty() {
            return self.span.start <= offset && offset <= self.span.end;
        }
        self.ranges
            .iter()
            .any(|range| range.start_byte <= offset && offset < range.end_byte)
    }

    /// Whether `range` lies entirely in one included range of this layer.
    pub(crate) fn contains_range(&self, range: &Range<usize>) -> bool {
        if self.ranges.is_empty() {
            return self.span.start <= range.start && range.end <= self.span.end;
        }
        self.ranges
            .iter()
            .any(|r| r.start_byte <= range.start && range.end <= r.end_byte)
    }

    pub(crate) fn root_node(&self) -> Node<'_> {
        self.tree.root_node()
    }

    /// Whether the layer's text overlaps `span` (see [`text_overlaps`]).
    fn overlaps(&self, span: &Range<usize>) -> bool {
        text_overlaps(self.whole_pattern, &self.span, &self.ranges, span)
    }

    fn count(&self) -> usize {
        1 + self.children.iter().map(Layer::count).sum::<usize>()
    }

    /// Visits this layer and every descendant whose span intersects `range`, depth first,
    /// with its depth (0 = this layer).
    pub(crate) fn visit<'a>(
        &'a self,
        range: &Range<usize>,
        depth: usize,
        f: &mut impl FnMut(&'a Layer, usize),
    ) {
        f(self, depth);
        for child in &self.children {
            if child.span.start > range.end {
                break;
            }
            if child.span.end >= range.start {
                child.visit(range, depth + 1, f);
            }
        }
    }
}

/// An injection site found by an injection query.
struct Site {
    grammar: GrammarId,
    ranges: Vec<tree_sitter::Range>,
    span: Range<usize>,
    match_span: Range<usize>,
    /// See [`Layer::whole_pattern`].
    whole_pattern: Option<usize>,
}

impl Site {
    /// Whether the site's text overlaps `span` (see [`text_overlaps`]).
    fn overlaps(&self, span: &Range<usize>) -> bool {
        text_overlaps(self.whole_pattern, &self.span, &self.ranges, span)
    }
}

/// Whether the text of a site or a layer overlaps `other`. One combined over the whole host
/// spans nearly all of it but holds only its own ranges (the HTML between PHP code), so layers
/// in the gaps (PHP heredocs) do not collide with it.
fn text_overlaps(
    whole_pattern: Option<usize>,
    span: &Range<usize>,
    ranges: &[tree_sitter::Range],
    other: &Range<usize>,
) -> bool {
    if whole_pattern.is_none() {
        return overlaps(span, other);
    }
    ranges
        .iter()
        .any(|range| overlaps(&(range.start_byte..range.end_byte), other))
}

/// Per-buffer syntax state: the parse tree of the document plus the trees of injected
/// languages (Markdown inline content and fenced code, `<script>`/`<style>` in HTML, Rust
/// macro arguments, tagged template literals, ...).
///
/// `SyntaxTree` is `Send + Sync + Clone` (cloning shares the immutable tree nodes), so a
/// snapshot can be re-parsed on a background thread and swapped back in. See the crate docs
/// for the edit → reparse workflow.
#[derive(Clone)]
pub struct SyntaxTree {
    language: LanguageId,
    pub(crate) root: Layer,
    /// Byte ranges (current coordinates) edited since the last complete reparse.
    pending: Vec<Range<usize>>,
    stale: bool,
}

impl fmt::Debug for SyntaxTree {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SyntaxTree")
            .field("language", &self.language)
            .field("layers", &self.layer_count())
            .field("stale", &self.stale)
            .finish()
    }
}

impl SyntaxTree {
    /// Parses `text` from scratch, including injected languages.
    ///
    /// Without a [`ParseControl`] this fails only with [`ParseError::NoGrammar`] for
    /// languages without a grammar (check [`LanguageId::has_grammar`] first to avoid it)
    /// and [`ParseError::Grammar`], which the test suite rules out for every bundled
    /// grammar.
    pub fn parse(language: LanguageId, text: &Rope) -> Result<Self, ParseError> {
        Self::parse_with(language, text, &ParseControl::new())
    }

    /// [`SyntaxTree::parse`] with a time limit.
    pub fn parse_with(
        language: LanguageId,
        text: &Rope,
        control: &ParseControl,
    ) -> Result<Self, ParseError> {
        let id = GrammarId::of(language).ok_or(ParseError::NoGrammar(language))?;
        let tree = parse_text(id, text, &[], None, control)?;
        let len = text.len();
        let mut root = Layer {
            grammar: id,
            tree,
            ranges: Vec::new(),
            span: 0..len,
            match_span: 0..len,
            children: Vec::new(),
            whole_pattern: None,
            // `pending` tells what the root's layers lack.
            complete: true,
            // The root's tree matches the text (see `reparse_with`).
            clean: true,
        };
        let mut budget = MAX_LAYER_PARSES;
        refresh_children(
            &mut root,
            text,
            std::slice::from_ref(&(0..len)),
            1,
            control,
            &mut budget,
        )?;
        Ok(Self {
            language,
            root,
            pending: Vec::new(),
            stale: false,
        })
    }

    /// The language this tree was parsed as.
    pub fn language(&self) -> LanguageId {
        self.language
    }

    /// Applies edits to every tree so positions match the edited text. Cheap; highlights
    /// stay usable (slightly stale) until [`SyntaxTree::reparse`] runs.
    pub fn edit(&mut self, edits: &[TextEdit]) {
        for edit in edits {
            let input = edit.to_input_edit();
            self.root.apply_edit(edit, &input);
            self.root.clean = false;
            for range in &mut self.pending {
                *range = edit.map_range(range.clone());
            }
            self.pending.push(edit.start_byte..edit.new_end_byte);
            if self.pending.len() > MAX_PENDING_RANGES {
                // Many edits without a reparse (e.g. typing during a background parse):
                // merge overlapping and adjacent ranges to keep `edit` cheap.
                let pending = std::mem::take(&mut self.pending);
                self.pending = normalize_ranges(pending, usize::MAX, 0);
            }
            self.stale = true;
        }
    }

    /// Whether edits were applied since the last successful parse.
    pub fn is_stale(&self) -> bool {
        self.stale
    }

    /// Incrementally re-parses after [`SyntaxTree::edit`].
    pub fn reparse(&mut self, text: &Rope) {
        // Without a limit only a grammar that does not load stops it (see `parse`).
        self.reparse_with(text, &ParseControl::new()).ok();
    }

    /// [`SyntaxTree::reparse`] with a time limit. On error the tree stays
    /// usable (edited, possibly stale) and a later reparse picks up where this one stopped:
    /// the document tree and the injection layers finished so far are kept. A time limit shorter
    /// than the document parse itself never succeeds.
    pub fn reparse_with(&mut self, text: &Rope, control: &ParseControl) -> Result<(), ParseError> {
        let len = text.len();
        let mut dirty: Vec<Range<usize>> = self.pending.clone();
        // For the root layer `clean` means "its tree matches the text": after an
        // interrupted injection refresh the next attempt skips the document parse (a
        // Markdown block parse is not cheap even without edits).
        if !self.root.clean {
            let new_tree =
                parse_text(self.root.grammar, text, &[], Some(&self.root.tree), control)?;
            dirty.extend(
                self.root
                    .tree
                    .changed_ranges(&new_tree)
                    .map(|range| range.start_byte..range.end_byte),
            );
            self.root.tree = new_tree;
            self.root.clean = true;
        }
        let dirty = normalize_ranges(dirty, len, 1);

        self.root.span = 0..len;
        self.root.match_span = 0..len;
        // Keep the dirty ranges pending until the injection layers are refreshed too.
        self.pending.clone_from(&dirty);

        let mut budget = MAX_LAYER_PARSES;
        // Layers finished before the limit are kept (and marked clean, so the next attempt
        // skips them).
        refresh_children(&mut self.root, text, &dirty, 1, control, &mut budget)?;
        self.pending.clear();
        self.stale = false;
        Ok(())
    }

    /// Number of parsed layers (1 + injections).
    pub fn layer_count(&self) -> usize {
        self.root.count()
    }

    /// The language at `offset`: the innermost injected language there, else the document
    /// language (use it to pick comment tokens inside `<script>` or a fenced code block).
    pub fn language_at(&self, offset: usize) -> LanguageId {
        let layer = self.innermost_layer(offset);
        if layer.grammar == self.root.grammar {
            self.language
        } else {
            layer.grammar.language_id()
        }
    }

    pub(crate) fn innermost_layer(&self, offset: usize) -> &Layer {
        let mut layer = &self.root;
        'descend: loop {
            for child in &layer.children {
                if child.span.start > offset {
                    break;
                }
                if child.contains(offset) {
                    layer = child;
                    continue 'descend;
                }
            }
            return layer;
        }
    }

    /// The document's tree-sitter tree (escape hatch for features not covered here).
    pub fn tree(&self) -> &Tree {
        &self.root.tree
    }

    /// S-expression of the document tree (debugging aid).
    pub fn to_sexp(&self) -> String {
        self.root.root_node().to_sexp()
    }

    /// S-expression and error flag of every injected layer, in the order of
    /// [`SyntaxTree::injections`] (debugging aid).
    #[doc(hidden)]
    pub fn injection_trees(&self) -> Vec<(String, bool)> {
        let mut out = Vec::new();
        let everything = 0..usize::MAX;
        self.root.visit(&everything, 0, &mut |layer, depth| {
            if depth > 0 {
                let root = layer.root_node();
                out.push((root.to_sexp(), root.has_error()));
            }
        });
        out
    }

    /// Every injected layer as `(depth, grammar name, included byte ranges)`, in document
    /// order (debugging aid).
    pub fn injections(&self) -> Vec<(usize, &'static str, Vec<Range<usize>>)> {
        let mut out = Vec::new();
        let everything = 0..usize::MAX;
        self.root.visit(&everything, 0, &mut |layer, depth| {
            if depth > 0 {
                let ranges = layer
                    .ranges
                    .iter()
                    .map(|range| range.start_byte..range.end_byte)
                    .collect();
                out.push((depth, layer.grammar.name(), ranges));
            }
        });
        out
    }
}

/// Sorts, expands by `pad` on both sides (clamped to `0..len`) and merges ranges.
fn normalize_ranges(mut ranges: Vec<Range<usize>>, len: usize, pad: usize) -> Vec<Range<usize>> {
    for range in &mut ranges {
        let end = range.end.max(range.start).saturating_add(pad).min(len);
        let start = range.start.saturating_sub(pad).min(end);
        *range = start..end;
    }
    ranges.sort_unstable_by_key(|range| range.start);
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

/// Re-discovers the injections of `layer` inside `dirty`, re-parsing changed ones and
/// reusing old trees where possible. Children whose injection match does not touch `dirty`
/// are kept as they are.
fn refresh_children(
    layer: &mut Layer,
    rope: &Rope,
    dirty: &[Range<usize>],
    depth: usize,
    control: &ParseControl,
    budget: &mut usize,
) -> Result<(), ParseError> {
    if dirty.is_empty() {
        return Ok(());
    }
    if depth > MAX_INJECTION_DEPTH || grammar(layer.grammar).injections.is_none() {
        layer.children.clear();
        return Ok(());
    }

    // 1. Children whose whole injection match (e.g. the fenced code block, not only its
    //    content) touches the dirty ranges must be re-validated: a change of the info
    //    string can create, re-language or remove the code layer.
    let mut kept = Vec::with_capacity(layer.children.len());
    let mut pool = Vec::new();
    let mut query_ranges = dirty.to_vec();
    for child in std::mem::take(&mut layer.children) {
        // A child outside its parent's span belongs to some other site (an old layer can
        // be reused for a site that moved): never keep it.
        let outside = child.span.start < layer.span.start || child.span.end > layer.span.end;
        // A layer combined over the whole host is rebuilt from its own (edited) ranges
        // and what the query finds in the dirty text (`find_sites`), never by querying
        // its whole span again: that would cost a query of the whole file per keystroke.
        if child.whole_pattern.is_some() {
            pool.push(child);
            continue;
        }
        let touched = outside
            || child.span.is_empty()
            || dirty.iter().any(|range| overlaps(&child.match_span, range));
        if touched {
            if !outside {
                query_ranges.push(child.match_span.clone());
            }
            pool.push(child);
        } else {
            kept.push(child);
        }
    }
    let mut query_ranges = normalize_ranges(query_ranges, rope.len(), 0);

    // 2. Find the sites there; any other child colliding with them is replaced too.
    let whole_old: Vec<&Layer> = pool
        .iter()
        .filter(|child| {
            child.whole_pattern.is_some()
                && child.span.start >= layer.span.start
                && child.span.end <= layer.span.end
        })
        .collect();
    // A site combined over its parent claims the whole parent (all pieces of a template
    // literal), which can reach past the queried text: when an edit renamed only its tag,
    // or when the call of a template around the edit matches too. Children there collide
    // with the claim, so the query covers the parent and finds them again (a tagged
    // template inside `${}`) instead of dropping them. Other sites claim only what the
    // query reached. The parents only grow, inside the text, so this ends.
    let Found {
        sites,
        claimed,
        parents: _,
    } = loop {
        let found = find_sites(layer, rope, &query_ranges, &whole_old);
        let covered = normalize_ranges(
            query_ranges.iter().chain(&found.parents).cloned().collect(),
            rope.len(),
            0,
        );
        if covered == query_ranges {
            break found;
        }
        query_ranges = covered;
    };
    let (collide, keep): (Vec<Layer>, Vec<Layer>) = kept.into_iter().partition(|child| {
        claimed.iter().any(|range| overlaps(&child.span, range))
            || sites.iter().any(|site| site.overlaps(&child.span))
    });
    kept = keep;
    pool.extend(collide);

    // 3. Parse the sites, reusing the old tree of the same grammar at the same place.
    let mut result = Ok(());
    for site in sites {
        if *budget == 0 {
            break;
        }
        // A clean layer for exactly this site is up to date (its text is unchanged): keep
        // it without parsing. This is how a retry after a timeout makes progress.
        if let Some(index) = pool.iter().position(|old| {
            old.clean && old.grammar == site.grammar && same_ranges(&old.ranges, &site.ranges)
        }) {
            let mut layer = pool.swap_remove(index);
            layer.span = site.span;
            layer.match_span = site.match_span;
            kept.push(layer);
            continue;
        }
        *budget -= 1;
        let reuse = pool.iter().position(|old| {
            old.grammar == site.grammar && overlaps_or_touches(&old.span, &site.span)
        });
        let mut old = reuse.map(|index| pool.swap_remove(index));
        let (new_layer, outcome) = build_layer(site, &mut old, rope, dirty, depth, control, budget);
        kept.extend(new_layer);
        // Not parsed in time: the old layer waits with the others. One combined over the whole
        // host is needed again for its ranges, which no query of the dirty text would find.
        pool.extend(old);
        if let Err(error) = outcome {
            result = Err(error);
            break;
        }
    }

    if result.is_err() {
        // Keep the remaining old layers that do not collide with new ones: their trees are
        // edited and valid, just possibly stale. The caller keeps `dirty` pending.
        for old in pool {
            if !kept.iter().any(|layer| old.overlaps(&layer.span)) {
                kept.push(old);
            }
        }
    }
    kept.sort_by_key(|layer| layer.span.start);
    layer.children = kept;
    result
}

fn same_ranges(a: &[tree_sitter::Range], b: &[tree_sitter::Range]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.start_byte == y.start_byte && x.end_byte == y.end_byte)
}

fn overlaps_or_touches(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start <= b.end && b.start <= a.end
}

/// Parses one injection site, reusing `old` (same grammar, edited) incrementally; `old` is taken
/// only when the site is parsed. Returns the layer then, and whether nested refresh completed.
fn build_layer(
    site: Site,
    old: &mut Option<Layer>,
    rope: &Rope,
    parent_dirty: &[Range<usize>],
    depth: usize,
    control: &ParseControl,
    budget: &mut usize,
) -> (Option<Layer>, Result<(), ParseError>) {
    // Reuse the old tree only when its (edited) included ranges equal the new ones:
    // tree-sitter can produce a tree that differs from a fresh parse when an old tree is
    // combined with different included ranges (found by the property tests).
    // Small layers (macro arguments, paragraphs, short scripts) are always parsed fresh: it
    // costs microseconds and keeps their error recovery independent of the edit history.
    let reused = site.grammar.reuses_old_trees()
        && site.span.len() >= MIN_REUSE_BYTES
        && old
            .as_ref()
            .is_some_and(|old| same_ranges(&old.ranges, &site.ranges));
    let old_tree = old.as_ref().filter(|_| reused).map(|old| &old.tree);
    let tree = match parse_text(site.grammar, rope, &site.ranges, old_tree, control) {
        Ok(tree) => tree,
        // A site that cannot be parsed (rejected included ranges) is skipped, not retried
        // forever; only a time limit aborts the refresh.
        Err(ParseError::Grammar(_)) => return (None, Ok(())),
        Err(error) => return (None, Err(error)),
    };

    let mut layer = Layer {
        grammar: site.grammar,
        tree,
        ranges: site.ranges,
        span: site.span,
        match_span: site.match_span,
        children: Vec::new(),
        whole_pattern: site.whole_pattern,
        complete: false,
        clean: false,
    };

    let nested_dirty = match old.take() {
        // The new tree was parsed from the old one: only its changed ranges (which include
        // differences of the included ranges) and the parent's edits need new injections.
        Some(old) if reused && old.complete => {
            let mut dirty: Vec<Range<usize>> = old
                .tree
                .changed_ranges(&layer.tree)
                .map(|range| range.start_byte..range.end_byte)
                .collect();
            dirty.extend(
                parent_dirty
                    .iter()
                    .filter(|range| overlaps_or_touches(range, &layer.span))
                    .cloned(),
            );
            layer.children = old.children;
            normalize_ranges(dirty, rope.len(), 1)
        }
        // Fresh tree or missing children: re-discover everything, but offer the old children for
        // reuse.
        Some(old) => {
            layer.children = old.children;
            vec![layer.span.clone()]
        }
        None => vec![layer.span.clone()],
    };
    let outcome = refresh_children(&mut layer, rope, &nested_dirty, depth + 1, control, budget);
    // No time limit stopped it, no exhausted budget.
    layer.complete = outcome.is_ok() && *budget > 0;
    layer.clean = layer.complete;
    (Some(layer), outcome)
}

/// What [`find_sites`] found in the queried text.
#[derive(Default)]
struct Found {
    /// The sites, sorted by start.
    sites: Vec<Site>,
    /// The byte ranges every match claims, including matches whose language is unknown (an
    /// old layer there is obsolete: e.g. a fence whose info string became `(rust`).
    claimed: Vec<Range<usize>>,
    /// The parents claimed by sites combined per parent (the pieces of one template
    /// literal): the only claims that can reach past the queried text.
    parents: Vec<Range<usize>>,
}

/// Runs the injection query of `layer` inside `dirty`.
///
/// A pattern combined over the whole host (`whole_old` holds its previous layers, with
/// edited ranges) makes one site: the old ranges outside the queried text, and the
/// content found in it.
fn find_sites(layer: &Layer, rope: &Rope, dirty: &[Range<usize>], whole_old: &[&Layer]) -> Found {
    let Some(config) = grammar(layer.grammar).injections.as_ref() else {
        return Found::default();
    };
    let mut sites: Vec<Site> = Vec::new();
    let mut claimed: Vec<Range<usize>> = Vec::new();
    let mut parents: Vec<Range<usize>> = Vec::new();
    let mut cursor = QueryCursor::new();
    let root = layer.root_node();
    // Content found in `dirty` for patterns combined over the whole layer.
    let mut whole_found: Vec<(usize, GrammarId, Vec<tree_sitter::Range>)> = Vec::new();

    for range in dirty {
        cursor.set_byte_range(range.clone());
        let mut matches = cursor.matches(&config.query, root, RopeProvider(rope));
        while let Some(m) = matches.next() {
            let Some(pattern) = config.patterns.get(m.pattern_index) else {
                continue;
            };
            for capture in m.captures {
                if capture.index != config.content_capture {
                    continue;
                }
                // A site combined per parent spans the parent's pieces. A document site
                // does not: the parent of text before `<?php` is the whole file, and
                // claiming it would replace every layer there (a heredoc's).
                if pattern.combined && !pattern.combined_document {
                    let parent = capture.node.parent().unwrap_or(capture.node);
                    claimed.push(parent.byte_range());
                    parents.push(parent.byte_range());
                } else {
                    claimed.push(capture.node.byte_range());
                }
            }
            let grammar_id = match pattern.language {
                InjectionLanguage::Fixed(id) => Some(id),
                InjectionLanguage::Unavailable => None,
                InjectionLanguage::FromCapture => config.language_capture.and_then(|index| {
                    m.captures
                        .iter()
                        .find(|capture| capture.index == index)
                        .and_then(|capture| {
                            text_in(rope, capture.node.byte_range(), MAX_LANGUAGE_NAME)
                        })
                        .and_then(|name| GrammarId::from_injection_name(&name))
                }),
            };
            let Some(grammar_id) = grammar_id else {
                continue;
            };
            if pattern.combined_document {
                let found = m
                    .captures
                    .iter()
                    .filter(|capture| capture.index == config.content_capture)
                    .flat_map(|capture| content_ranges(capture.node, pattern.include_children));
                match whole_found
                    .iter_mut()
                    .find(|(index, _, _)| *index == m.pattern_index)
                {
                    Some((_, _, ranges)) => ranges.extend(found),
                    None => whole_found.push((m.pattern_index, grammar_id, found.collect())),
                }
                continue;
            }
            let match_span = match_span(m.captures);

            let content = m
                .captures
                .iter()
                .filter(|capture| capture.index == config.content_capture)
                .map(|capture| capture.node);
            if pattern.combined {
                // Combined per parent: every sibling of the same kind as a captured node
                // (all string pieces of one template literal) forms one site. Each match of
                // the template yields the same site, which `push_site` deduplicates.
                for node in content {
                    let mut ranges = Vec::new();
                    match node.parent() {
                        Some(parent) => {
                            let mut walker = parent.walk();
                            for sibling in parent.children(&mut walker) {
                                if sibling.kind_id() == node.kind_id() {
                                    ranges
                                        .extend(content_ranges(sibling, pattern.include_children));
                                }
                            }
                        }
                        None => ranges.extend(content_ranges(node, pattern.include_children)),
                    }
                    push_site(&mut sites, layer, grammar_id, ranges, Some(&match_span));
                }
            } else {
                for node in content {
                    let ranges = content_ranges(node, pattern.include_children);
                    push_site(&mut sites, layer, grammar_id, ranges, Some(&match_span));
                }
            }
        }
    }
    for old in whole_old {
        let Some(index) = old.whole_pattern else {
            continue;
        };
        if !whole_found.iter().any(|(found, _, _)| *found == index) {
            whole_found.push((index, old.grammar, Vec::new()));
        }
    }
    for (index, grammar_id, found) in whole_found {
        // What was queried is replaced by what the query found there; the rest of the
        // old layer's ranges (edited to current offsets) stands.
        let replaced = |range: &tree_sitter::Range| {
            let range = range.start_byte..range.end_byte;
            dirty.iter().any(|d| overlaps(&range, d))
                || found
                    .iter()
                    .any(|f| overlaps(&range, &(f.start_byte..f.end_byte)))
        };
        let mut ranges: Vec<tree_sitter::Range> = whole_old
            .iter()
            .filter(|old| old.whole_pattern == Some(index) && old.grammar == grammar_id)
            .flat_map(|old| old.ranges.iter().copied())
            .filter(|range| !replaced(range))
            .collect();
        ranges.extend(found);
        // Its match is its own span: nothing outside it decides the site.
        if let Some(site) = push_site(&mut sites, layer, grammar_id, ranges, None) {
            site.whole_pattern = Some(index);
        }
    }
    sites.sort_by_key(|site| site.span.start);
    Found {
        sites,
        claimed,
        parents,
    }
}

/// The smallest node containing every captured node of a match (the content node itself
/// for single-capture patterns such as Markdown `(inline)`).
fn match_span(captures: &[tree_sitter::QueryCapture<'_>]) -> Range<usize> {
    let Some(first) = captures.first() else {
        return 0..0;
    };
    let start = captures
        .iter()
        .map(|c| c.node.start_byte())
        .min()
        .unwrap_or(0);
    let end = captures
        .iter()
        .map(|c| c.node.end_byte())
        .max()
        .unwrap_or(0);
    let mut node = first.node;
    while node.start_byte() > start || node.end_byte() < end {
        match node.parent() {
            Some(parent) => node = parent,
            None => break,
        }
    }
    node.start_byte().min(start)..node.end_byte().max(end)
}

/// Adds the site of `ranges` (clipped to the host's) unless an equal one is there, and
/// returns it. Its match spans `match_span` and the ranges (the ranges alone without one).
fn push_site<'s>(
    sites: &'s mut Vec<Site>,
    host: &Layer,
    grammar: GrammarId,
    ranges: Vec<tree_sitter::Range>,
    match_span: Option<&Range<usize>>,
) -> Option<&'s mut Site> {
    let mut ranges = if host.ranges.is_empty() {
        ranges
    } else {
        intersect_ranges(&ranges, &host.ranges)
    };
    ranges.retain(|range| range.start_byte < range.end_byte);
    ranges.sort_by_key(|range| range.start_byte);
    // Included ranges must be sorted and disjoint.
    ranges.dedup_by(|next, prev| next.start_byte < prev.end_byte);
    let (Some(first), Some(last)) = (ranges.first(), ranges.last()) else {
        return None;
    };
    let span = first.start_byte..last.end_byte;
    let duplicate = sites
        .iter()
        .any(|site| site.grammar == grammar && site.span == span);
    if duplicate {
        return None;
    }
    let match_span = match match_span {
        Some(m) => m.start.min(span.start)..m.end.max(span.end),
        None => span.clone(),
    };
    sites.push(Site {
        grammar,
        ranges,
        span,
        match_span,
        whole_pattern: None,
    });
    sites.last_mut()
}

/// The ranges of an injection content node: the whole node, or the node minus its *named*
/// children (e.g. Markdown block continuations `> `). Anonymous children stay included, as
/// tree-sitter-md's own inline parser and Helix's `include-unnamed-children` do: the
/// Markdown block grammar exposes every punctuation character of inline text as an
/// anonymous child.
fn content_ranges(node: Node<'_>, include_children: bool) -> Vec<tree_sitter::Range> {
    let whole = node.range();
    if include_children || node.named_child_count() == 0 {
        return vec![whole];
    }
    let mut ranges = Vec::new();
    let mut start_byte = whole.start_byte;
    let mut start_point = whole.start_point;
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        let child_range = child.range();
        if child_range.start_byte > start_byte {
            ranges.push(tree_sitter::Range {
                start_byte,
                end_byte: child_range.start_byte,
                start_point,
                end_point: child_range.start_point,
            });
        }
        if child_range.end_byte > start_byte {
            start_byte = child_range.end_byte;
            start_point = child_range.end_point;
        }
    }
    if whole.end_byte > start_byte {
        ranges.push(tree_sitter::Range {
            start_byte,
            end_byte: whole.end_byte,
            start_point,
            end_point: whole.end_point,
        });
    }
    ranges
}

/// Intersection of two sorted range lists.
fn intersect_ranges(a: &[tree_sitter::Range], b: &[tree_sitter::Range]) -> Vec<tree_sitter::Range> {
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        let (x, y) = (&a[i], &b[j]);
        let (start_byte, start_point) = if x.start_byte >= y.start_byte {
            (x.start_byte, x.start_point)
        } else {
            (y.start_byte, y.start_point)
        };
        let (end_byte, end_point) = if x.end_byte <= y.end_byte {
            (x.end_byte, x.end_point)
        } else {
            (y.end_byte, y.end_point)
        };
        if start_byte < end_byte {
            out.push(tree_sitter::Range {
                start_byte,
                end_byte,
                start_point,
                end_point,
            });
        }
        if x.end_byte <= y.end_byte {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts_range(start: usize, end: usize) -> tree_sitter::Range {
        tree_sitter::Range {
            start_byte: start,
            end_byte: end,
            start_point: tree_sitter::Point::new(0, start),
            end_point: tree_sitter::Point::new(0, end),
        }
    }

    #[test]
    fn normalize_merges_and_pads() {
        let ranges = normalize_ranges(vec![10..12, 0..1, 11..20, 30..30], 31, 1);
        assert_eq!(ranges, vec![0..2, 9..21, 29..31]);
        let reversed = Range { start: 5, end: 3 };
        let collapsed = normalize_ranges(vec![reversed], 10, 0);
        assert_eq!(collapsed.len(), 1);
        assert_eq!((collapsed[0].start, collapsed[0].end), (5, 5));
        assert!(normalize_ranges(Vec::new(), 10, 1).is_empty());
    }

    #[test]
    fn intersection() {
        let a = [ts_range(0, 5), ts_range(10, 20)];
        let b = [ts_range(3, 12), ts_range(15, 30)];
        let out: Vec<_> = intersect_ranges(&a, &b)
            .iter()
            .map(|r| r.start_byte..r.end_byte)
            .collect();
        assert_eq!(out, vec![3..5, 10..12, 15..20]);
    }

    /// A document site (the HTML of a PHP template) claims the text it found, not the
    /// text's parent: the parent of text before `<?php` is the whole file, and claiming it
    /// would make a keystroke there query, and replace, every layer in the file.
    #[test]
    fn a_document_site_claims_its_text_not_the_whole_file() {
        let rope = Rope::from_str("ab<?php $q = 1; ?>\n<p>x</p>\n");
        let tree = SyntaxTree::parse(LanguageId::Php, &rope).expect("parse");
        let found = find_sites(&tree.root, &rope, std::slice::from_ref(&(0..1)), &[]);
        assert_eq!(found.claimed, std::slice::from_ref(&(0..2)));
        assert!(found.parents.is_empty(), "{:?}", found.parents);
    }

    /// A parse queued behind another Properties parse (a large file in the background, the
    /// diff view) stops at its time limit while it waits, as it would inside the parse: the
    /// editor's inline reparse on the UI thread has 3 ms.
    #[test]
    fn a_parse_waiting_for_its_turn_stops_at_its_time_limit() {
        let rope = Rope::from_str("a=b");
        let turn = ScannerTurn::take(&ParseControl::new()).expect("nobody parses");
        // The limit is what the test is about, and nobody gives the turn back before it is over:
        // not a hang guard.
        let control = ParseControl::new().timeout(Duration::from_millis(20));
        let result = SyntaxTree::parse_with(LanguageId::Properties, &rope, &control);
        drop(turn);
        assert_eq!(result.err(), Some(ParseError::TimedOut));
        // With the turn free, a parse goes on as before.
        SyntaxTree::parse(LanguageId::Properties, &rope).unwrap();
    }
}
