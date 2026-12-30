//! Turns a [`Snapshot`] into paint-ready runs: merged background rectangles, batched text
//! segments with styled runs, and geometric glyphs. Pure (no window), so it is unit tested;
//! the element only converts the result into `shape_line` calls and quads.

use std::ops::Range;

use gpui_kit::Hsla;

use crate::boxdraw::{self, BoxShape};
use crate::model::{Cell, CellFlags, Rgb, Snapshot, TermColor};
use crate::palette::{Palette, rgb_to_hsla};

/// Underline variants we can draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Underline {
    pub color: Hsla,
    pub wavy: bool,
}

/// Everything that decides how a glyph is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GlyphStyle {
    pub color: Hsla,
    pub bold: bool,
    pub italic: bool,
    pub underline: Option<Underline>,
    pub strikethrough: Option<Hsla>,
}

impl GlyphStyle {
    fn decorated(&self) -> bool {
        self.underline.is_some() || self.strikethrough.is_some()
    }

    /// Whether `other` can join a run of `self` when the cell is blank (no glyph): only the
    /// decorations are visible on blanks.
    fn blank_compatible(&self, other: &GlyphStyle) -> bool {
        self.underline == other.underline && self.strikethrough == other.strikethrough
    }
}

/// A styled byte range of a segment's text.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Run {
    pub len: usize,
    pub style: GlyphStyle,
}

/// A batch of consecutive cells shaped as one line.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Segment {
    pub row: usize,
    /// First column.
    pub col: usize,
    /// Number of grid cells covered.
    pub cells: usize,
    pub text: String,
    pub runs: Vec<Run>,
    /// One glyph per cell: shape with a forced advance of one cell. False for a lone wide
    /// character, which spans two cells.
    pub grid_aligned: bool,
}

/// A rectangle of cells with a non-default background.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BgRect {
    pub rows: Range<usize>,
    pub cols: Range<usize>,
    pub color: Hsla,
}

/// A cell drawn with quads instead of the font.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BoxGlyph {
    pub row: usize,
    pub col: usize,
    pub shape: BoxShape,
    pub color: Hsla,
}

/// Paint-ready content of the whole viewport.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct FrameLayout {
    pub background: Option<Hsla>,
    pub backgrounds: Vec<BgRect>,
    pub selections: Vec<(usize, Range<usize>)>,
    pub segments: Vec<Segment>,
    pub boxes: Vec<BoxGlyph>,
}

/// Inputs besides the snapshot.
pub(crate) struct LayoutOptions<'a> {
    pub palette: &'a Palette,
    /// A cell covered by a filled block cursor: its glyph takes this color instead.
    pub cursor_glyph: Option<(usize, usize, Hsla)>,
    /// The link under the pointer: its cells are underlined in their color.
    pub link: Option<&'a crate::links::Link>,
}

#[derive(Clone, Copy)]
struct CellPaint {
    style: GlyphStyle,
    /// `None` for the default background.
    background: Option<Hsla>,
}

/// The cell attributes that decide its paint (everything but the character).
#[derive(Clone, Copy, PartialEq, Eq)]
struct StyleKey {
    fg: TermColor,
    bg: TermColor,
    flags: CellFlags,
    underline: Option<TermColor>,
}

impl StyleKey {
    const STYLE_FLAGS: CellFlags = CellFlags::BOLD
        .union(CellFlags::ITALIC)
        .union(CellFlags::DIM)
        .union(CellFlags::ALL_UNDERLINES)
        .union(CellFlags::INVERSE)
        .union(CellFlags::HIDDEN)
        .union(CellFlags::STRIKEOUT);

    fn of(cell: &Cell) -> Self {
        Self {
            fg: cell.fg,
            bg: cell.bg,
            flags: cell.flags.intersection(Self::STYLE_FLAGS),
            underline: cell.underline_color(),
        }
    }
}

/// Per-frame color lookup: the palette plus the program's overrides flattened into tables,
/// so resolving a cell is an array index instead of a color-space conversion.
struct ColorTable {
    indexed: [Hsla; 256],
    foreground: Hsla,
    background: Hsla,
    cursor: Hsla,
    bright_foreground: Hsla,
    dim_foreground: Hsla,
    dim_ansi: [Hsla; 8],
    /// Truecolor runs usually repeat one color: remember the last conversion.
    last_rgb: std::cell::Cell<Option<(Rgb, Hsla)>>,
    last_dim: std::cell::Cell<Option<(Hsla, Hsla)>>,
}

impl ColorTable {
    fn new(palette: &Palette, snapshot: &Snapshot) -> Self {
        let mut indexed = [palette.foreground; 256];
        for (i, slot) in (0_u8..=255).zip(indexed.iter_mut()) {
            let color = if i < 16 {
                TermColor::Ansi(i)
            } else {
                TermColor::Indexed(i)
            };
            *slot = palette.resolve(color, snapshot);
        }
        let mut dim_ansi = [palette.dim_foreground; 8];
        for (i, slot) in (0_u8..).zip(dim_ansi.iter_mut()) {
            *slot = palette.resolve(TermColor::DimAnsi(i), snapshot);
        }
        Self {
            indexed,
            foreground: palette.resolve(TermColor::Foreground, snapshot),
            background: palette.resolve(TermColor::Background, snapshot),
            cursor: palette.resolve(TermColor::Cursor, snapshot),
            bright_foreground: palette.resolve(TermColor::BrightForeground, snapshot),
            dim_foreground: palette.resolve(TermColor::DimForeground, snapshot),
            dim_ansi,
            last_rgb: std::cell::Cell::new(None),
            last_dim: std::cell::Cell::new(None),
        }
    }

    fn get(&self, color: TermColor) -> Hsla {
        match color {
            TermColor::Foreground => self.foreground,
            TermColor::Background => self.background,
            TermColor::Cursor => self.cursor,
            TermColor::BrightForeground => self.bright_foreground,
            TermColor::DimForeground => self.dim_foreground,
            TermColor::Ansi(i) => self.indexed[(i & 15) as usize],
            TermColor::DimAnsi(i) => self.dim_ansi[(i & 7) as usize],
            TermColor::Indexed(i) => self.indexed[i as usize],
            TermColor::Rgb(rgb) => match self.last_rgb.get() {
                Some((last, hsla)) if last == rgb => hsla,
                _ => {
                    let hsla = rgb_to_hsla(rgb);
                    self.last_rgb.set(Some((rgb, hsla)));
                    hsla
                }
            },
        }
    }

    /// Two thirds strength over the background (SGR 2 on a non-default color).
    fn dimmed(&self, color: Hsla) -> Hsla {
        match self.last_dim.get() {
            Some((from, to)) if from == color => to,
            _ => {
                let dimmed = self.background.blend(color.opacity(0.66));
                self.last_dim.set(Some((color, dimmed)));
                dimmed
            }
        }
    }
}

fn paint_for(cell: &Cell, colors: &ColorTable) -> CellPaint {
    let flags = cell.flags;
    let default_bg = colors.background;
    let mut fg = if flags.contains(CellFlags::DIM) {
        match cell.fg {
            TermColor::Foreground => colors.dim_foreground,
            other => colors.dimmed(colors.get(other)),
        }
    } else {
        colors.get(cell.fg)
    };
    let mut bg = (cell.bg != TermColor::Background).then(|| colors.get(cell.bg));
    if flags.contains(CellFlags::INVERSE) {
        let new_bg = fg;
        fg = bg.unwrap_or(default_bg);
        bg = Some(new_bg);
    }
    let underline = flags
        .intersects(CellFlags::ALL_UNDERLINES)
        .then(|| Underline {
            color: cell.underline_color().map_or(fg, |c| colors.get(c)),
            wavy: flags.contains(CellFlags::UNDERCURL),
        });
    CellPaint {
        style: GlyphStyle {
            color: fg,
            bold: flags.contains(CellFlags::BOLD),
            italic: flags.contains(CellFlags::ITALIC),
            underline,
            strikethrough: flags.contains(CellFlags::STRIKEOUT).then_some(fg),
        },
        background: bg.filter(|c| *c != default_bg),
    }
}

/// Accumulates one segment.
struct SegmentBuilder {
    seg: Segment,
    /// Byte length and cell count up to the last visible glyph (trailing blanks are trimmed).
    visible_bytes: usize,
    visible_cells: usize,
}

impl SegmentBuilder {
    fn new(row: usize, col: usize) -> Self {
        Self {
            seg: Segment {
                row,
                col,
                cells: 0,
                text: String::new(),
                runs: Vec::new(),
                grid_aligned: true,
            },
            visible_bytes: 0,
            visible_cells: 0,
        }
    }

    fn push(&mut self, cell: &Cell, glyph: char, style: GlyphStyle, blank: bool) {
        let start = self.seg.text.len();
        self.seg.text.push(glyph);
        if !blank {
            self.seg
                .text
                .extend(cell.zerowidth().iter().filter(|c| !c.is_control()));
        }
        let len = self.seg.text.len() - start;
        self.seg.cells += 1;
        match self.seg.runs.last_mut() {
            Some(last) if last.style == style || (blank && last.style.blank_compatible(&style)) => {
                last.len += len
            }
            _ => self.seg.runs.push(Run { len, style }),
        }
        if !blank || style.decorated() {
            self.visible_bytes = self.seg.text.len();
            self.visible_cells = self.seg.cells;
        }
    }

    fn finish(mut self, out: &mut Vec<Segment>) {
        if self.visible_cells == 0 {
            return;
        }
        self.seg.text.truncate(self.visible_bytes);
        self.seg.cells = self.visible_cells;
        let mut remaining = self.visible_bytes;
        self.seg.runs.retain_mut(|run| {
            if remaining == 0 {
                return false;
            }
            run.len = run.len.min(remaining);
            remaining -= run.len;
            true
        });
        out.push(self.seg);
    }
}

/// Lays out the visible grid.
pub(crate) fn layout_frame(snapshot: &Snapshot, options: &LayoutOptions<'_>) -> FrameLayout {
    let colors = ColorTable::new(options.palette, snapshot);
    let default_bg = colors.background;
    let mut frame = FrameLayout {
        background: Some(default_bg),
        ..FrameLayout::default()
    };
    // Background spans of the previous row that may still grow downwards.
    let mut open: Vec<usize> = Vec::new();
    let mut next_open: Vec<usize> = Vec::new();

    for row in 0..snapshot.rows() {
        let cells = snapshot.row(row);
        let mut builder: Option<SegmentBuilder> = None;
        let mut span: Option<(usize, Hsla)> = None;
        next_open.clear();

        let close_span = |span: &mut Option<(usize, Hsla)>,
                          end: usize,
                          frame: &mut FrameLayout,
                          open: &[usize],
                          next_open: &mut Vec<usize>| {
            if let Some((start, color)) = span.take() {
                let cols = start..end;
                let grown = open.iter().copied().find(|&i| {
                    let r = &frame.backgrounds[i];
                    r.cols == cols && r.color == color && r.rows.end == row
                });
                match grown {
                    Some(i) => {
                        frame.backgrounds[i].rows.end = row + 1;
                        next_open.push(i);
                    }
                    None => {
                        frame.backgrounds.push(BgRect {
                            rows: row..row + 1,
                            cols,
                            color,
                        });
                        next_open.push(frame.backgrounds.len() - 1);
                    }
                }
            }
        };

        // Neighboring cells usually share attributes: resolve each attribute set once.
        let mut last: Option<(StyleKey, CellPaint)> = None;
        for (col, cell) in cells.iter().enumerate() {
            let key = StyleKey::of(cell);
            let paint = match last {
                Some((last_key, paint)) if last_key == key => paint,
                _ => {
                    let paint = paint_for(cell, &colors);
                    last = Some((key, paint));
                    paint
                }
            };

            // Backgrounds (spacers share the wide character's background).
            if span.map(|(_, c)| Some(c)) != Some(paint.background) {
                close_span(&mut span, col, &mut frame, &open, &mut next_open);
                span = paint.background.map(|c| (col, c));
            }

            if cell.is_spacer() {
                continue;
            }

            let mut style = paint.style;
            if options.link.is_some_and(|link| link.covers(row, col)) {
                style.underline = Some(Underline {
                    color: style.color,
                    wavy: false,
                });
            }
            if let Some((r, c, color)) = options.cursor_glyph
                && r == row
                && c == col
            {
                style.color = color;
            }

            let hidden = cell.flags.contains(CellFlags::HIDDEN);
            let geometric = (!hidden).then(|| boxdraw::shape(cell.ch)).flatten();
            if let Some(shape) = geometric {
                frame.boxes.push(BoxGlyph {
                    row,
                    col,
                    shape,
                    color: style.color,
                });
            }
            let blank = hidden || geometric.is_some() || cell.is_blank();
            // Control characters never reach the grid, but `shape_line` must not see one.
            let glyph = if blank || cell.ch.is_control() {
                ' '
            } else {
                cell.ch
            };

            if cell.flags.contains(CellFlags::WIDE_CHAR) {
                if let Some(b) = builder.take() {
                    b.finish(&mut frame.segments);
                }
                let mut wide = SegmentBuilder::new(row, col);
                wide.push(cell, glyph, style, blank);
                wide.seg.grid_aligned = false;
                if wide.visible_cells > 0 {
                    wide.visible_cells = 2;
                }
                wide.finish(&mut frame.segments);
                continue;
            }

            match builder.as_mut() {
                Some(b) => b.push(cell, glyph, style, blank),
                None if blank && !style.decorated() => {}
                None => {
                    let mut b = SegmentBuilder::new(row, col);
                    b.push(cell, glyph, style, blank);
                    builder = Some(b);
                }
            }
        }
        close_span(&mut span, cells.len(), &mut frame, &open, &mut next_open);
        if let Some(b) = builder.take() {
            b.finish(&mut frame.segments);
        }
        std::mem::swap(&mut open, &mut next_open);

        if let Some(cols) = snapshot.selection_columns(row) {
            frame.selections.push((row, cols));
        }
    }
    frame
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{GridPoint, GridSize, SelectionKind, Side, Terminal};
    use glint_platform::num::saturate;

    fn frame_for(bytes: &str, cols: u16, rows: u16) -> (FrameLayout, Palette) {
        let mut t = Terminal::display_only(GridSize::new(cols, rows), 10);
        t.feed(bytes.as_bytes());
        let palette = Palette::from_theme(&glint_theme::Theme::dark().terminal);
        let frame = layout_frame(
            t.sync(),
            &LayoutOptions {
                palette: &palette,
                cursor_glyph: None,
                link: None,
            },
        );
        (frame, palette)
    }

    /// All of it stands in the second row. A segment here is its first column, its cells, its text,
    /// the bytes of its runs and whether its glyphs keep to the grid. The columns after them are
    /// drawn as geometry.
    #[test]
    fn a_row_becomes_segments_and_box_glyphs() {
        type Drawn<'a> = (usize, usize, &'a str, &'a [usize], bool);
        #[rustfmt::skip]
        let rows: [(&str, &[Drawn], &[usize]); 8] = [
            // Blanks join the run before them, and are left out at the end of the row.
            ("ab\x1b[31mcd\x1b[0m  ef   ", &[(0, 8, "abcd  ef", &[2, 4, 2], true)], &[]),
            ("    x", &[(4, 1, "x", &[1], true)], &[]),
            // Blanks with a line under them show.
            ("x\x1b[4m  \x1b[0m  ", &[(0, 3, "x  ", &[1, 2], true)], &[]),
            ("a日b", &[(0, 1, "a", &[1], true), (1, 2, "日", &[3], false), (3, 1, "b", &[1], true)], &[]),
            ("e\u{301}x", &[(0, 2, "e\u{301}x", &[4], true)], &[]),
            ("┌─┐", &[], &[0, 1, 2]),
            ("│ x", &[(2, 1, "x", &[1], true)], &[0]),
            ("\x1b[8msecret", &[], &[]),
        ];
        for (printed, segments, boxes) in rows {
            let (frame, _) = frame_for(&format!("\r\n{printed}"), 20, 2);
            let drawn: Vec<_> = frame.boxes.iter().map(|b| (b.row, b.col)).collect();
            let boxes: Vec<_> = boxes.iter().map(|&col| (1, col)).collect();
            assert_eq!(drawn, boxes, "{printed:?}");
            assert_eq!(frame.segments.len(), segments.len(), "{printed:?}");
            for (segment, wanted) in frame.segments.iter().zip(segments) {
                assert_eq!(segment.row, 1, "{printed:?}");
                let runs: Vec<_> = segment.runs.iter().map(|run| run.len).collect();
                let drawn = (
                    segment.col,
                    segment.cells,
                    &*segment.text,
                    &*runs,
                    segment.grid_aligned,
                );
                assert_eq!(drawn, *wanted, "{printed:?}");
            }
        }
    }

    #[test]
    fn attributes_decide_how_a_run_is_drawn() {
        let (_, p) = frame_for("", 1, 1);
        let plain = GlyphStyle {
            color: p.foreground,
            bold: false,
            italic: false,
            underline: None,
            strikethrough: None,
        };
        let colored = |color| GlyphStyle { color, ..plain };
        let line = |color, wavy| GlyphStyle {
            underline: Some(Underline { color, wavy }),
            ..plain
        };
        let [red, blue] = [p.ansi[1], p.ansi[4]];
        // Two thirds of a color over the background.
        let dim_red = p.background.blend(red.opacity(0.66));
        #[rustfmt::skip]
        let rows = [
            ("1", GlyphStyle { bold: true, ..plain }, None),
            ("3", GlyphStyle { italic: true, ..plain }, None),
            ("4", line(p.foreground, false), None),
            ("4:3", line(p.foreground, true), None),
            ("4;58;5;1", line(red, false), None),
            ("9", GlyphStyle { strikethrough: Some(p.foreground), ..plain }, None),
            ("9;31", GlyphStyle { strikethrough: Some(red), ..colored(red) }, None),
            ("31;44", colored(red), Some(blue)),
            ("7", colored(p.background), Some(p.foreground)),
            ("7;31;44", colored(blue), Some(red)),
            ("2", colored(p.dim_foreground), None),
            ("2;31", colored(dim_red), None),
        ];
        for (attributes, style, background) in rows {
            // Between two plain cells: neither takes the look of the one before it.
            let (frame, _) = frame_for(&format!("a\x1b[{attributes}mx\x1b[0mb"), 10, 1);
            let runs = frame.segments[0].runs.iter();
            let runs: Vec<_> = runs.map(|run| (run.len, run.style)).collect();
            assert_eq!(runs, [(1, plain), (1, style), (1, plain)], "{attributes}");
            let behind = frame.backgrounds.iter();
            let behind: Vec<_> = behind.map(|rect| (rect.cols.clone(), rect.color)).collect();
            let wanted: Vec<_> = background.into_iter().map(|color| (1..2, color)).collect();
            assert_eq!(behind, wanted, "{attributes}");
        }
    }

    #[test]
    fn backgrounds_merge_horizontally_and_vertically() {
        let (frame, p) = frame_for(
            "\x1b[44mabc\x1b[0m\r\n\x1b[44mxyz\x1b[0m\r\n\x1b[41mq",
            10,
            4,
        );
        assert_eq!(
            frame.backgrounds,
            vec![
                BgRect {
                    rows: 0..2,
                    cols: 0..3,
                    color: p.ansi[4]
                },
                BgRect {
                    rows: 2..3,
                    cols: 0..1,
                    color: p.ansi[1]
                },
            ]
        );
    }

    #[test]
    fn the_hovered_links_cells_are_underlined() {
        let mut t = Terminal::display_only(GridSize::new(40, 2), 10);
        t.feed(b"open http://localhost:3000 now");
        let palette = Palette::from_theme(&glint_theme::Theme::dark().terminal);
        let link = crate::links::link_at(t.sync(), 0, 8, None).expect("a link");
        let frame = layout_frame(
            t.snapshot(),
            &LayoutOptions {
                palette: &palette,
                cursor_glyph: None,
                link: Some(&link),
            },
        );
        let segment = &frame.segments[0];
        // "open " plain, the address underlined, " now" plain.
        let underlined: Vec<(usize, bool)> = segment
            .runs
            .iter()
            .map(|run| (run.len, run.style.underline.is_some()))
            .collect();
        assert_eq!(underlined, [(5, false), (21, true), (4, false)]);
        let (plain, _) = frame_for("open http://localhost:3000 now", 40, 2);
        assert!(
            plain.segments[0]
                .runs
                .iter()
                .all(|run| run.style.underline.is_none())
        );
    }

    /// Layout cost for a large, fully colored grid. Reported in the crate summary.
    ///
    /// Budget (`cargo perf-test`): at most 50 ms a frame on average.
    #[glint_perf_macros::perf]
    fn layout_cost_for_a_large_grid() {
        let (cols, rows) = (200u16, 60u16);
        let mut t = Terminal::display_only(GridSize::new(cols, rows), 0);
        let mut out = String::new();
        for r in 0..rows as usize {
            for c in 0..cols as usize {
                // A color change every 4 cells: far more runs than real output has.
                if c % 4 == 0 {
                    out.push_str(&format!("\x1b[38;5;{}m", (r + c) % 256));
                }
                out.push((b'a' + saturate::<u8>(c % 26)) as char);
            }
            if r + 1 < rows as usize {
                out.push_str("\r\n");
            }
        }
        t.feed(out.as_bytes());
        let palette = Palette::from_theme(&glint_theme::Theme::dark().terminal);
        let snapshot = t.sync().clone();
        let options = LayoutOptions {
            palette: &palette,
            cursor_glyph: None,
            link: None,
        };
        let iterations = 30;
        let mut runs = 0;
        for _ in 0..iterations {
            let frame = layout_frame(&snapshot, &options);
            runs = frame.segments.iter().map(|s| s.runs.len()).sum::<usize>();
        }
        eprintln!("layout {cols}x{rows}: {runs} runs");
    }

    #[test]
    fn selection_and_cursor_glyph() {
        let mut t = Terminal::display_only(GridSize::new(10, 2), 0);
        t.feed(b"hello");
        t.start_selection(GridPoint::new(0, 1), Side::Left, SelectionKind::Simple);
        t.update_selection(GridPoint::new(0, 3), Side::Right);
        let palette = Palette::from_theme(&glint_theme::Theme::dark().terminal);
        let frame = layout_frame(
            t.sync(),
            &LayoutOptions {
                palette: &palette,
                cursor_glyph: Some((0, 4, palette.background)),
                link: None,
            },
        );
        assert_eq!(frame.selections, vec![(0, 1..4)]);
        let last = frame.segments[0].runs.last().map(|r| r.style.color);
        assert_eq!(last, Some(palette.background));
    }
}
