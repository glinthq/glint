//! Line layout for the editor element: fonts and metrics, the display text of a row (tabs
//! expanded, very long lines cut like VS Code's `editor.stopRenderingLineAfter`), syntax
//! colored text runs, and two caches that survive between frames:
//!
//! - a **row cache** keyed by `(buffer version, syntax generation, palette, metrics)`: on
//!   frames without an edit (caret blink, scrolling back and forth) every visible row is a
//!   hit and nothing is re-highlighted or re-shaped;
//! - a **shape cache** keyed by the row's content (text + runs): after an edit only the
//!   rows whose text or colors changed are shaped again.
//!
//! GPUI's own line-layout cache evicts layouts not requested in the previous frame; ours
//! keeps them while they are in or near the viewport.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;

use glint_syntax::{HighlightKind, HighlightSpan, fill_gaps};
use glint_text::{Rope, RopeExt};
use glint_theme::{SyntaxColors, Theme};
use gpui_kit::{
    Font, FontFeatures, FontStyle, FontWeight, Hsla, Pixels, ShapedLine, SharedString, TextRun,
    Window, px,
};
use smallvec::SmallVec;

use crate::display_map::{InlayMap, InlaySide, RowInlay, WrapMap};

/// Characters rendered per line before the rest is cut (VS Code's default).
pub const MAX_RENDERED_LINE_BYTES: usize = 10_000;

/// The theme color of a highlight kind.
pub fn syntax_color(colors: &SyntaxColors, kind: HighlightKind) -> Hsla {
    use HighlightKind as K;
    match kind {
        K::Text => colors.text,
        K::Comment => colors.comment,
        K::DocComment => colors.doc_comment,
        K::Keyword => colors.keyword,
        K::Control => colors.control,
        K::Function => colors.function,
        K::Method => colors.method,
        K::Macro => colors.macro_,
        K::Type => colors.r#type,
        K::BuiltinType => colors.builtin_type,
        K::Constructor => colors.constructor,
        K::Variable => colors.variable,
        K::VariableBuiltin => colors.variable_builtin,
        K::Parameter => colors.parameter,
        K::Property => colors.property,
        K::Constant => colors.constant,
        K::Number => colors.number,
        K::Boolean => colors.boolean,
        K::String => colors.string,
        K::StringEscape => colors.string_escape,
        K::StringSpecial => colors.string_special,
        K::Character => colors.character,
        K::Operator => colors.operator,
        K::Punctuation => colors.punctuation,
        K::PunctuationBracket => colors.punctuation_bracket,
        K::Attribute => colors.attribute,
        K::Namespace => colors.namespace,
        K::Label => colors.label,
        K::Tag => colors.tag,
        K::Link => colors.link,
        K::Emphasis => colors.emphasis,
        K::Title => colors.title,
    }
}

/// Font variant of a highlight kind (comments italic; headings and emphasis semibold).
fn font_variant(kind: HighlightKind) -> usize {
    match kind {
        HighlightKind::Comment | HighlightKind::DocComment => 1,
        HighlightKind::Title | HighlightKind::Emphasis => 2,
        _ => 0,
    }
}

fn hash_hsla<H: Hasher>(c: &Hsla, h: &mut H) {
    c.h.to_bits().hash(h);
    c.s.to_bits().hash(h);
    c.l.to_bits().hash(h);
    c.a.to_bits().hash(h);
}

/// A hash of every syntax color (cache key part: a theme switch invalidates rows).
pub fn palette_key(theme: &Theme) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for kind in HighlightKind::ALL {
        hash_hsla(&syntax_color(&theme.syntax, kind), &mut h);
    }
    h.finish()
}

/// Resolved fonts and cell metrics.
#[derive(Clone, Debug)]
pub struct Metrics {
    /// Family in use.
    pub family: SharedString,
    /// Code font size.
    pub font_size: Pixels,
    /// Row height.
    pub line_height: Pixels,
    /// Advance of one cell (`M`).
    pub cell_width: Pixels,
    /// Line-number font size.
    pub gutter_font_size: Pixels,
    /// Advance of one line-number digit.
    pub gutter_cell_width: Pixels,
    /// Regular, italic, bold.
    pub fonts: [Font; 3],
    ligatures: bool,
}

impl Metrics {
    /// Resolves fonts for `family`, measuring the cell width with the window's text system.
    /// `fallbacks` draw what it lacks ([`glint_theme::Typography::fallbacks_of_code`]).
    pub fn new(
        family: SharedString,
        fallbacks: Option<gpui_kit::FontFallbacks>,
        font_size: f32,
        line_height: f32,
        ligatures: bool,
        window: &Window,
    ) -> Self {
        let features = if ligatures {
            FontFeatures::default()
        } else {
            FontFeatures::disable_ligatures()
        };
        let regular = Font {
            family: family.clone(),
            features,
            fallbacks,
            weight: FontWeight::NORMAL,
            style: FontStyle::Normal,
        };
        let italic = Font {
            style: FontStyle::Italic,
            ..regular.clone()
        };
        let bold = Font {
            weight: FontWeight::SEMIBOLD,
            ..regular.clone()
        };
        let font_size = px(font_size);
        let gutter_font_size = px((f32::from(font_size) - 1.0).max(6.0));
        let text_system = window.text_system();
        let id = text_system.resolve_font(&regular);
        let advance = |size: Pixels| {
            text_system
                .advance(id, size, 'M')
                .map(|a| a.width)
                .ok()
                .filter(|w| f32::from(*w) > 0.0)
                .unwrap_or(size * 0.6)
        };
        Self {
            family,
            cell_width: advance(font_size),
            gutter_cell_width: advance(gutter_font_size),
            font_size,
            line_height: px(line_height),
            gutter_font_size,
            fonts: [regular, italic, bold],
            ligatures,
        }
    }

    /// Whether these metrics were computed for the given inputs.
    pub fn matches(
        &self,
        family: &SharedString,
        font_size: f32,
        line_height: f32,
        lig: bool,
    ) -> bool {
        self.family == *family
            && self.font_size == px(font_size)
            && self.line_height == px(line_height)
            && self.ligatures == lig
    }

    /// A key that changes whenever the metrics change.
    pub fn key(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.family.hash(&mut h);
        f32::from(self.font_size).to_bits().hash(&mut h);
        f32::from(self.line_height).to_bits().hash(&mut h);
        self.ligatures.hash(&mut h);
        h.finish()
    }
}

/// One thing that widens a row's display text past its buffer text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Piece {
    /// The tab at this column takes `extra` display bytes beyond its own.
    Tab { extra: usize },
    /// An inlay of `len` bytes stands at this column, on `side` of the caret.
    Inlay { len: usize, side: InlaySide },
}

/// The display text of a row against its buffer text: where each tab sits and how many extra
/// display bytes it takes, and where inlays put text in. Rows without either have an empty map
/// (identity).
///
/// At one column the `Before` inlays come first, then the caret's place, then the
/// `After` inlays, then the column's character.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TabMap {
    /// `(buffer column, piece)`, by column; at one column inlays before the tab.
    pieces: SmallVec<[(usize, Piece); 4]>,
}

impl TabMap {
    /// Buffer column (bytes from the line start) → display byte index of the caret there.
    pub fn to_display(&self, col: usize) -> usize {
        let mut d = col;
        for &(c, piece) in &self.pieces {
            if c > col {
                break;
            }
            match piece {
                Piece::Tab { extra } if c < col => d += extra,
                Piece::Inlay { len, side } if c < col || side == InlaySide::Before => d += len,
                _ => {}
            }
        }
        d
    }

    /// Display byte index where the inlays of buffer column `col` start (the column's
    /// caret index when it has none): where a screen row that starts at `col` starts.
    pub fn group_start(&self, col: usize) -> usize {
        let mut d = col;
        for &(c, piece) in &self.pieces {
            if c >= col {
                break;
            }
            d += match piece {
                Piece::Tab { extra } => extra,
                Piece::Inlay { len, .. } => len,
            };
        }
        d
    }

    /// Display byte index → buffer column (inside an expanded tab: the nearer edge;
    /// inside an inlay: the inlay's column).
    pub fn to_buffer(&self, display: usize) -> usize {
        self.walk_to_buffer(display, None)
    }

    /// Display byte index → buffer column; inside an expanded tab its start with `left`,
    /// else its end; inside an inlay the inlay's column.
    pub fn to_buffer_biased(&self, display: usize, left: bool) -> usize {
        self.walk_to_buffer(display, Some(left))
    }

    fn walk_to_buffer(&self, display: usize, left: Option<bool>) -> usize {
        let mut shift = 0;
        for &(c, piece) in &self.pieces {
            let start = c + shift;
            if display < start {
                break;
            }
            match piece {
                Piece::Inlay { len, .. } => {
                    if display < start + len {
                        return c;
                    }
                    shift += len;
                }
                Piece::Tab { extra } => {
                    let width = extra + 1;
                    if display < start + width {
                        let left = match left {
                            Some(left) => display == start || left,
                            None => display - start <= width / 2,
                        };
                        return if left { c } else { c + 1 };
                    }
                    shift += extra;
                }
            }
        }
        display - shift
    }

    /// The display byte ranges of the row's inlays.
    pub fn inlay_ranges(&self) -> SmallVec<[Range<usize>; 2]> {
        let mut out = SmallVec::new();
        let mut shift = 0;
        for &(c, piece) in &self.pieces {
            match piece {
                Piece::Inlay { len, .. } => {
                    out.push(c + shift..c + shift + len);
                    shift += len;
                }
                Piece::Tab { extra } => shift += extra,
            }
        }
        out
    }
}

/// The displayed text of a buffer row.
#[derive(Clone, Debug)]
pub struct RowText {
    /// Display text (tabs expanded to spaces, inlays put in, cut at
    /// [`MAX_RENDERED_LINE_BYTES`]).
    pub text: String,
    /// Tab expansion and inlays.
    pub tabs: TabMap,
    /// Buffer bytes covered by `text` (less than the line length when cut).
    pub buffer_len: usize,
}

/// Builds the display text of `row` with `inlays` (its inlays, by column then side, as
/// [`crate::display_map::InlayMap::row`] gives them) put in. Tab stops count the inlays'
/// text, as soft wrap does.
pub fn row_text(rope: &Rope, row: usize, tab_size: usize, inlays: &[RowInlay]) -> RowText {
    let range = rope.line_range(row);
    let full_len = range.len();
    let mut end = range.start + full_len.min(MAX_RENDERED_LINE_BYTES);
    end = rope.clip_offset(end, glint_text::Bias::Left);
    // Only the rendered prefix is copied (a minified file can be one 100 MB line).
    let raw = rope.text_in(range.start..end);
    let raw: &str = &raw;
    let tab = tab_size.max(1);
    if inlays.is_empty() && !raw.contains('\t') {
        return RowText {
            text: raw.to_string(),
            tabs: TabMap::default(),
            buffer_len: raw.len(),
        };
    }
    let mut text = String::with_capacity(raw.len() + 16);
    let mut pieces = SmallVec::new();
    let mut column = 0usize;
    let mut next = 0;
    let mut put_inlays = |at: usize,
                          text: &mut String,
                          column: &mut usize,
                          pieces: &mut SmallVec<[(usize, Piece); 4]>| {
        while let Some(inlay) = inlays.get(next) {
            if inlay.column > at {
                break;
            }
            next += 1;
            // Inlays off a character boundary are skipped, as soft wrap skips them.
            if inlay.column < at {
                continue;
            }
            pieces.push((
                at,
                Piece::Inlay {
                    len: inlay.text.len(),
                    side: inlay.side,
                },
            ));
            text.push_str(&inlay.text);
            *column += glint_text::chars::display_width(&inlay.text, tab);
        }
    };
    for (i, ch) in raw.char_indices() {
        put_inlays(i, &mut text, &mut column, &mut pieces);
        if ch == '\t' {
            let width = tab - column % tab;
            pieces.push((i, Piece::Tab { extra: width - 1 }));
            for _ in 0..width {
                text.push(' ');
            }
            column += width;
        } else {
            text.push(ch);
            column += glint_text::chars::grapheme_width(ch.encode_utf8(&mut [0; 4]));
        }
    }
    put_inlays(raw.len(), &mut text, &mut column, &mut pieces);
    RowText {
        text,
        tabs: TabMap { pieces },
        buffer_len: raw.len(),
    }
}

/// One screen row of a soft-wrapped buffer row.
#[derive(Clone, Debug)]
pub struct Segment {
    /// Buffer column (bytes from the line start) of the segment's first character.
    pub start: usize,
    /// Index of that character in the row's display text (tabs expanded).
    pub display_start: usize,
    /// x of that character on the unwrapped line.
    pub line_x: Pixels,
    /// x where the segment is drawn: the wrap indent (0 for the first segment).
    pub indent: Pixels,
    /// The segment's glyphs (cut from the row's shaped line).
    pub shaped: ShapedLine,
}

/// One shaped visible row.
#[derive(Clone, Debug)]
pub struct RowLayout {
    /// Buffer row.
    pub row: usize,
    /// Byte offset of the row start.
    pub line_start: usize,
    /// Row length in bytes (without the line break).
    pub line_len: usize,
    /// The shaped display text (the whole row, unwrapped).
    pub shaped: ShapedLine,
    /// Tab expansion.
    pub tabs: TabMap,
    /// Buffer bytes covered by `shaped`.
    pub buffer_len: usize,
    /// The screen rows of a soft-wrapped row (`None`: one row).
    pub segments: Option<Arc<[Segment]>>,
    /// Display byte ranges of the row's inlays, drawn on a rounded background.
    pub inlays: SmallVec<[Range<usize>; 2]>,
    shape_key: u64,
}

impl RowLayout {
    /// The x offset (from the text origin) of buffer `offset` on this row, unwrapped.
    pub fn x_for_offset(&self, offset: usize, cell: Pixels) -> Pixels {
        let col = offset.saturating_sub(self.line_start).min(self.line_len);
        if col > self.buffer_len {
            return self.shaped.width() + cell * (col - self.buffer_len) as f32;
        }
        self.shaped.x_for_index(self.tabs.to_display(col))
    }

    /// The buffer offset closest to x (from the text origin) on this row, unwrapped.
    pub fn offset_for_x(&self, x: Pixels, rope: &Rope) -> usize {
        let display = self.shaped.closest_index_for_x(x.max(px(0.)));
        let col = self.tabs.to_buffer(display).min(self.buffer_len);
        rope.clip_offset(self.line_start + col, glint_text::Bias::Left)
    }

    /// Number of screen rows (1 unless the row wraps).
    pub fn segment_count(&self) -> usize {
        self.segments.as_ref().map_or(1, |s| s.len())
    }

    /// Buffer column where segment `k` starts.
    pub fn segment_start(&self, k: usize) -> usize {
        match &self.segments {
            None => 0,
            Some(s) => s.get(k).map_or(self.line_len, |seg| seg.start),
        }
    }

    /// Buffer column where segment `k` ends (where the next one starts, or the line end).
    pub fn segment_end(&self, k: usize) -> usize {
        match &self.segments {
            None => self.line_len,
            Some(s) => s.get(k + 1).map_or(self.line_len, |seg| seg.start),
        }
    }

    /// The segment showing buffer `offset`: a wrap boundary belongs to the next segment,
    /// or with `upstream` to the end of the previous one.
    pub fn segment_of(&self, offset: usize, upstream: bool) -> usize {
        let Some(segments) = &self.segments else {
            return 0;
        };
        let col = offset.saturating_sub(self.line_start).min(self.line_len);
        let k = segments
            .partition_point(|s| s.start <= col)
            .saturating_sub(1);
        if upstream && k > 0 && segments[k].start == col {
            k - 1
        } else {
            k
        }
    }

    /// The x (from the text origin) of buffer `offset` drawn on segment `k`; offsets
    /// outside the segment clamp to its ends.
    pub fn x_on_segment(&self, k: usize, offset: usize, cell: Pixels) -> Pixels {
        let Some(seg) = self.segments.as_ref().and_then(|s| s.get(k)) else {
            return self.x_for_offset(offset, cell);
        };
        let end = self.segment_end(k);
        let offset = offset.clamp(self.line_start + seg.start, self.line_start + end);
        // At a wrap boundary the inlays of the boundary's column start the next row: a
        // caret drawn at the end of this one stands before them.
        let x = if offset == self.line_start + end && k + 1 < self.segment_count() {
            self.shaped.x_for_index(self.tabs.group_start(end))
        } else {
            self.x_for_offset(offset, cell)
        };
        seg.indent + x - seg.line_x
    }

    /// The segment and x (from the text origin) of display byte index `index` of the
    /// row's display text.
    pub fn x_for_display_index(&self, index: usize) -> (usize, Pixels) {
        match &self.segments {
            None => (0, self.shaped.x_for_index(index)),
            Some(segments) => {
                let k = segments
                    .partition_point(|s| s.display_start <= index)
                    .saturating_sub(1);
                let seg = &segments[k];
                (k, seg.indent + self.shaped.x_for_index(index) - seg.line_x)
            }
        }
    }

    /// The segment and x where a caret at `offset` is drawn.
    pub fn position(&self, offset: usize, upstream: bool, cell: Pixels) -> (usize, Pixels) {
        let k = self.segment_of(offset, upstream);
        (k, self.x_on_segment(k, offset, cell))
    }

    /// The buffer offset closest to x on segment `k`; right of the segment's end that is
    /// the end. Also says whether that is a wrap boundary shown at the end of `k`.
    pub fn hit_segment(&self, k: usize, x: Pixels, rope: &Rope) -> (usize, bool) {
        let Some(segments) = &self.segments else {
            return (self.offset_for_x(x, rope), false);
        };
        let Some(seg) = segments.get(k) else {
            return (self.line_start + self.line_len, false);
        };
        let end_display = segments
            .get(k + 1)
            .map_or(self.shaped.len(), |next| next.display_start);
        let line_x = (x - seg.indent).max(px(0.)) + seg.line_x;
        let display = self
            .shaped
            .closest_index_for_x(line_x)
            .clamp(seg.display_start, end_display.max(seg.display_start));
        let end = self.segment_end(k);
        let col = self
            .tabs
            .to_buffer(display)
            .min(self.buffer_len)
            .clamp(seg.start, end);
        let offset = rope.clip_offset(self.line_start + col, glint_text::Bias::Left);
        let boundary = k + 1 < segments.len() && offset == self.line_start + end;
        (offset, boundary)
    }

    /// The glyphs of segment `k` and the x they are drawn at.
    pub fn segment_line(&self, k: usize) -> (&ShapedLine, Pixels) {
        match self.segments.as_ref().and_then(|s| s.get(k)) {
            Some(seg) => (&seg.shaped, seg.indent),
            None => (&self.shaped, px(0.)),
        }
    }

    /// The x where the last segment's text ends (fold chips go there).
    pub fn end_x(&self) -> Pixels {
        match self.segments.as_ref().and_then(|s| s.last()) {
            Some(seg) => seg.indent + seg.shaped.width(),
            None => self.shaped.width(),
        }
    }

    /// The widest screen row of this row.
    pub fn extent(&self) -> Pixels {
        match &self.segments {
            Some(s) => s
                .iter()
                .map(|seg| seg.indent + seg.shaped.width())
                .fold(px(0.), Pixels::max),
            None => self.shaped.width(),
        }
    }

    /// The part of `range` on each segment as `(segment, byte range)`, for ranges that
    /// touch this row. A non-empty range ending at a wrap boundary leaves the next
    /// segment alone; one starting there skips the segment before; an empty one sits on
    /// the segment after. The last segment includes the line end.
    pub fn segment_ranges(&self, range: &Range<usize>) -> SmallVec<[(usize, Range<usize>); 2]> {
        let mut out = SmallVec::new();
        let n = self.segment_count();
        for k in 0..n {
            let a = self.line_start + self.segment_start(k);
            let b = self.line_start + self.segment_end(k);
            let last = k + 1 == n;
            if range.end < a || (last && range.start > b) || (!last && range.start >= b) {
                continue;
            }
            if k > 0 && range.end == a && !range.is_empty() {
                continue;
            }
            out.push((k, range.start.max(a)..range.end.min(b)));
        }
        out
    }
}

/// Cuts a shaped row into the segments of its soft wrap (`breaks` are buffer columns).
/// `None` when the breaks do not fit the shaped text.
fn split_segments(
    shaped: &ShapedLine,
    tabs: &TabMap,
    buffer_len: usize,
    breaks: &[u32],
    indent: Pixels,
) -> Option<Arc<[Segment]>> {
    let text = shaped.text.clone();
    if shaped.len() != text.len() {
        return None;
    }
    let mut cursor = shaped.cursor();
    let mut segments = Vec::with_capacity(breaks.len() + 1);
    let (mut start, mut display_start) = (0, 0);
    let ends = breaks
        .iter()
        .map(|&b| Some(b as usize))
        .chain(std::iter::once(None));
    for end in ends {
        let (end_col, end_display) = match end {
            Some(col) => (col, tabs.group_start(col)),
            None => (buffer_len, text.len()),
        };
        if end.is_some()
            && (end_col <= start
                || end_col > buffer_len
                || end_display <= display_start
                || end_display > text.len()
                || !text.is_char_boundary(end_display))
        {
            return None;
        }
        segments.push(Segment {
            start,
            display_start,
            line_x: shaped.x_for_index(display_start),
            indent: if segments.is_empty() { px(0.) } else { indent },
            shaped: cursor.take_until(end_display),
        });
        start = end_col;
        display_start = end_display;
    }
    Some(segments.into())
}

struct ShapeEntry {
    line: ShapedLine,
    runs_hash: u64,
    last_used: u64,
}

/// `(version, generation, palette, metrics key, tab size, wrap generation, inlay
/// generation)`: what the rows of a [`LayoutCache`] were laid out for.
type RowKey = (u64, u64, u64, u64, usize, Option<u64>, u64);

/// Caches shaped rows between frames (see the module docs).
#[derive(Default)]
pub struct LayoutCache {
    /// What the row cache is valid for.
    row_key: Option<RowKey>,
    rows: HashMap<usize, RowLayout>,
    shapes: HashMap<u64, ShapeEntry>,
    frame: u64,
    spans: Vec<HighlightSpan>,
    /// Rows laid out (shaped or reused) during the last frame.
    pub stats: CacheStats,
}

/// Counters of the last frame (for perf tests).
#[derive(Clone, Copy, Debug, Default)]
pub struct CacheStats {
    /// Rows served from the row cache.
    pub row_hits: usize,
    /// Rows served from the shape cache.
    pub shape_hits: usize,
    /// Rows shaped by the text system.
    pub shaped: usize,
}

/// Inputs to lay out rows.
pub struct RowInputs<'a> {
    /// Text.
    pub rope: &'a Rope,
    /// Buffer version.
    pub version: u64,
    /// Syntax generation.
    pub generation: u64,
    /// Theme palette key.
    pub palette: u64,
    /// Syntax colors.
    pub colors: &'a SyntaxColors,
    /// Tab width.
    pub tab_size: usize,
    /// Fonts.
    pub metrics: &'a Metrics,
    /// Soft wrap, when on (rows are cut into segments at its breaks).
    pub wraps: Option<&'a WrapMap>,
    /// Inlays, put into the rows' text.
    pub inlays: &'a InlayMap,
    /// Color of an inlay's text.
    pub inlay_color: Hsla,
}

impl LayoutCache {
    /// Starts a frame: invalidates the row cache when its key changed.
    pub fn begin_frame(&mut self, inputs: &RowInputs<'_>) {
        self.frame += 1;
        self.stats = CacheStats::default();
        let key = (
            inputs.version,
            inputs.generation,
            inputs.palette,
            inputs.metrics.key(),
            inputs.tab_size,
            inputs.wraps.map(WrapMap::generation),
            inputs.inlays.generation(),
        );
        if self.row_key != Some(key) {
            self.row_key = Some(key);
            self.rows.clear();
        }
    }

    /// Forgets the layouts of buffer `rows`: what is drawn in them changed without the
    /// text changing (the link under the pointer takes the link colour).
    pub fn forget_rows(&mut self, rows: Range<usize>) {
        if rows.len() > self.rows.len() {
            self.rows.retain(|row, _| !rows.contains(row));
        } else {
            for row in rows {
                self.rows.remove(&row);
            }
        }
    }

    /// Ends a frame: drops shapes not used recently and rows far from the viewport.
    pub fn end_frame(&mut self, visible: Range<usize>) {
        let frame = self.frame;
        self.shapes.retain(|_, e| frame - e.last_used <= 2);
        if self.rows.len() > 4 * visible.len().max(64) {
            let keep = visible.start.saturating_sub(visible.len())..visible.end + visible.len();
            self.rows.retain(|row, _| keep.contains(row));
        }
    }

    /// The layout of buffer `row`, from a cache or freshly shaped.
    pub fn row(
        &mut self,
        row: usize,
        inputs: &RowInputs<'_>,
        highlights: &mut dyn FnMut(Range<usize>, &mut Vec<HighlightSpan>),
        window: &Window,
    ) -> RowLayout {
        if let Some(layout) = self.rows.get(&row) {
            self.stats.row_hits += 1;
            if let Some(e) = self.shapes.get_mut(&layout.shape_key) {
                e.last_used = self.frame;
            }
            return layout.clone();
        }
        let rope = inputs.rope;
        let RowText {
            text,
            tabs,
            buffer_len,
        } = row_text(
            rope,
            row,
            inputs.tab_size,
            &inputs.inlays.row(rope, row, MAX_RENDERED_LINE_BYTES),
        );
        let line_start = rope.line_start(row);
        let line_len = rope.line_len(row);
        // Highlight spans → contiguous runs in display coordinates.
        let mut spans = std::mem::take(&mut self.spans);
        let range = line_start..line_start + buffer_len;
        highlights(range.clone(), &mut spans);
        let filled = fill_gaps(range, &spans);
        self.spans = spans;
        let mut runs: SmallVec<[(usize, Hsla, usize); 16]> = SmallVec::new();
        for span in &filled {
            let start = tabs.to_display(span.range.start - line_start);
            let end = tabs.to_display(span.range.end - line_start);
            if end <= start {
                continue;
            }
            let color = syntax_color(inputs.colors, span.kind);
            let variant = font_variant(span.kind);
            match runs.last_mut() {
                Some(last) if last.1 == color && last.2 == variant => last.0 += end - start,
                _ => runs.push((end - start, color, variant)),
            }
        }
        let total: usize = runs.iter().map(|r| r.0).sum();
        if total < text.len() {
            runs.push((text.len() - total, inputs.colors.text, 0));
        }
        let inlays = tabs.inlay_ranges();
        if !inlays.is_empty() {
            runs = overlay_inlays(&runs, &inlays, inputs.inlay_color);
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for (len, color, variant) in &runs {
            len.hash(&mut h);
            hash_hsla(color, &mut h);
            variant.hash(&mut h);
        }
        let runs_hash = h.finish();
        let key = shape_key(&text, inputs);
        let frame = self.frame;
        let shaped = match self.shapes.get_mut(&key) {
            Some(e) if e.runs_hash == runs_hash && e.line.text.as_ref() == text => {
                e.last_used = frame;
                self.stats.shape_hits += 1;
                e.line.clone()
            }
            _ => {
                self.stats.shaped += 1;
                let text_runs: Vec<TextRun> = runs
                    .iter()
                    .map(|(len, color, variant)| TextRun {
                        len: *len,
                        font: inputs.metrics.fonts[*variant].clone(),
                        color: *color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    })
                    .collect();
                let line = window.text_system().shape_line(
                    SharedString::from(text),
                    inputs.metrics.font_size,
                    &text_runs,
                    None,
                );
                self.shapes.insert(
                    key,
                    ShapeEntry {
                        line: line.clone(),
                        runs_hash,
                        last_used: frame,
                    },
                );
                line
            }
        };
        let segments = inputs.wraps.and_then(|wraps| {
            let (breaks, indent) = wraps.row(row);
            if breaks.is_empty() {
                return None;
            }
            let indent = inputs.metrics.cell_width * indent as f32;
            split_segments(&shaped, &tabs, buffer_len, breaks, indent)
        });
        let layout = RowLayout {
            row,
            line_start,
            line_len,
            shaped,
            tabs,
            buffer_len,
            segments,
            inlays,
            shape_key: key,
        };
        self.rows.insert(row, layout.clone());
        layout
    }
}

/// The runs of a row with its inlays' ranges cut out of the syntax runs and given the
/// inlay color in italic (DESIGN.md: inlay hints italic `text.faint`).
fn overlay_inlays(
    runs: &[(usize, Hsla, usize)],
    inlays: &[Range<usize>],
    color: Hsla,
) -> SmallVec<[(usize, Hsla, usize); 16]> {
    let mut out: SmallVec<[(usize, Hsla, usize); 16]> = SmallVec::new();
    let mut push = |len: usize, color: Hsla, variant: usize| {
        if len == 0 {
            return;
        }
        match out.last_mut() {
            Some(last) if last.1 == color && last.2 == variant => last.0 += len,
            _ => out.push((len, color, variant)),
        }
    };
    let mut next = inlays.iter().peekable();
    let mut at = 0;
    for &(len, run_color, variant) in runs {
        let end = at + len;
        while at < end {
            match next.peek() {
                Some(inlay) if inlay.start < end => {
                    if inlay.start > at {
                        push(inlay.start - at, run_color, variant);
                        at = inlay.start;
                    }
                    let stop = inlay.end.min(end);
                    push(stop - at, color, 1);
                    at = stop;
                    if inlay.end <= end {
                        next.next();
                    }
                }
                _ => {
                    push(end - at, run_color, variant);
                    at = end;
                }
            }
        }
    }
    out
}

fn shape_key(text: &str, inputs: &RowInputs<'_>) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    inputs.metrics.key().hash(&mut h);
    h.finish()
}

/// Shapes a short plain string (line numbers, chips) in one color.
pub fn shape_plain(
    text: impl Into<SharedString>,
    font: &Font,
    size: Pixels,
    color: Hsla,
    window: &Window,
) -> ShapedLine {
    let text: SharedString = text.into();
    let run = TextRun {
        len: text.len(),
        font: font.clone(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window.text_system().shape_line(text, size, &[run], None)
}

/// Line-number strings for rows, shared between frames (`"1"`, `"2"`, …).
#[derive(Default)]
pub struct NumberStrings {
    cache: HashMap<usize, SharedString>,
}

impl NumberStrings {
    /// The decimal string of `n`.
    pub fn get(&mut self, n: usize) -> SharedString {
        if self.cache.len() > 4096 {
            self.cache.clear();
        }
        self.cache
            .entry(n)
            .or_insert_with(|| SharedString::from(n.to_string()))
            .clone()
    }
}

/// Indentation (display columns) of a row's leading whitespace, `None` when blank.
pub fn indent_columns(rope: &Rope, row: usize, tab_size: usize) -> Option<usize> {
    let range = rope.line_range(row);
    let mut columns = 0usize;
    let tab = tab_size.max(1);
    let end = rope.clip_offset(range.end.min(range.start + 4096), glint_text::Bias::Left);
    for ch in rope.slice(range.start..end).chars() {
        match ch {
            ' ' => columns += 1,
            '\t' => columns += tab - columns % tab,
            _ => return Some(columns),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_map_round_trips() {
        let rope = Rope::from_str("a\tb\t\tc\n");
        let rt = row_text(&rope, 0, 4, &[]);
        assert_eq!(rt.text, "a   b       c");
        let m = &rt.tabs;
        assert_eq!(m.to_display(0), 0);
        assert_eq!(m.to_display(1), 1);
        assert_eq!(m.to_display(2), 4);
        assert_eq!(m.to_display(3), 5);
        assert_eq!(m.to_display(4), 8);
        assert_eq!(m.to_display(5), 12);
        for col in 0..=6 {
            assert_eq!(m.to_buffer(m.to_display(col)), col);
        }
        assert_eq!(m.to_buffer(2), 1, "inside a tab: nearer edge");
        assert_eq!(m.to_buffer(3), 2);
    }

    #[test]
    fn long_lines_are_cut_on_char_boundaries() {
        let line = "é".repeat(MAX_RENDERED_LINE_BYTES);
        let rope = Rope::from_str(&line);
        let rt = row_text(&rope, 0, 4, &[]);
        assert!(rt.buffer_len <= MAX_RENDERED_LINE_BYTES);
        assert!(line.is_char_boundary(rt.buffer_len));
    }

    #[test]
    fn indent_detection() {
        let rope = Rope::from_str("    x\n\t y\n   \n");
        assert_eq!(indent_columns(&rope, 0, 4), Some(4));
        assert_eq!(indent_columns(&rope, 1, 4), Some(5));
        assert_eq!(indent_columns(&rope, 2, 4), None);
    }

    /// Or a line would keep the old theme's colours until its text changes.
    #[test]
    fn a_theme_switch_gives_the_cached_rows_another_key() {
        assert_ne!(palette_key(&Theme::dark()), palette_key(&Theme::light()));
    }
}
