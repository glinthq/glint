//! A copy of the visible terminal state, taken under the emulator lock and read lock-free
//! while painting.

use std::ops::Range;

use glint_platform::num::saturate;

use super::types::{Cell, CursorShape, GridPoint, GridSize, Rgb, TermModes};

/// Number of color slots programs can override (256 palette entries + special colors).
pub(crate) const COLOR_SLOTS: usize = 269;

/// The text cursor as it should be drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CursorState {
    /// Viewport row (only meaningful when [`Self::visible`]).
    pub row: usize,
    /// Column.
    pub col: usize,
    /// Shape requested by the program, or [`CursorShape::Hidden`].
    pub shape: CursorShape,
    /// Whether the program asked for a blinking cursor.
    pub blinking: bool,
    /// The cursor sits on a double-width character and spans two cells.
    pub wide: bool,
    /// The cursor's line is inside the viewport (false while scrolled into history).
    pub visible: bool,
}

/// A selection in grid coordinates, normalized so that `start <= end`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectionSpan {
    /// First selected cell.
    pub start: GridPoint,
    /// Last selected cell (inclusive).
    pub end: GridPoint,
    /// Rectangular selection.
    pub is_block: bool,
}

/// The visible part of the terminal at one point in time.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub(crate) size: GridSize,
    pub(crate) cells: Vec<Cell>,
    pub(crate) colors: Vec<Option<Rgb>>,
    /// Cursor position and shape.
    pub cursor: CursorState,
    /// Current selection.
    pub selection: Option<SelectionSpan>,
    /// How many lines the viewport is scrolled up into the history (`0` = live screen).
    pub display_offset: usize,
    /// Number of lines in the scrollback history.
    pub history_size: usize,
    /// Active terminal modes.
    pub modes: TermModes,
}

impl Snapshot {
    /// Grid size at the time of the snapshot.
    pub fn size(&self) -> GridSize {
        self.size
    }

    /// Number of visible rows.
    pub fn rows(&self) -> usize {
        self.size.rows as usize
    }

    /// Number of columns.
    pub fn cols(&self) -> usize {
        self.size.cols as usize
    }

    /// Cells of a visible row (empty for out-of-range rows).
    pub fn row(&self, row: usize) -> &[Cell] {
        let cols = self.cols();
        self.cells
            .get(row * cols..(row + 1) * cols)
            .unwrap_or_default()
    }

    /// A color the program set with OSC 4/10/11/12 for a palette index (`0..=255`, `256`
    /// foreground, `257` background, `258` cursor, `259..=266` dim colors).
    pub fn color_override(&self, index: usize) -> Option<Rgb> {
        self.colors.get(index).copied().flatten()
    }

    /// The selected columns of a visible row as a half-open range.
    pub fn selection_columns(&self, row: usize) -> Option<Range<usize>> {
        let sel = self.selection?;
        let cols = self.cols();
        if row >= self.rows() || cols == 0 {
            return None;
        }
        let line = saturate::<i32>(row) - saturate::<i32>(self.display_offset);
        if line < sel.start.line || line > sel.end.line {
            return None;
        }
        let last = cols - 1;
        let (from, to) = if sel.is_block {
            let (a, b) = (sel.start.column, sel.end.column);
            (a.min(b), a.max(b))
        } else {
            let from = if line == sel.start.line {
                sel.start.column
            } else {
                0
            };
            let to = if line == sel.end.line {
                sel.end.column
            } else {
                last
            };
            (from, to)
        };
        let from = from.min(last);
        let to = to.min(last);
        (from <= to).then_some(from..to + 1)
    }

    /// The text of a visible row with trailing blanks removed.
    pub fn row_text(&self, row: usize) -> String {
        let mut text = String::with_capacity(self.cols());
        for cell in self.row(row) {
            if cell.is_spacer() {
                continue;
            }
            // A tab stores `\t` in the cell it started at; it displays as a blank.
            text.push(if cell.ch == '\t' { ' ' } else { cell.ch });
            text.extend(cell.zerowidth());
        }
        let trimmed = text.trim_end().len();
        text.truncate(trimmed);
        text
    }

    /// All visible rows joined with `\n`, trailing blank lines removed.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for row in 0..self.rows() {
            if row > 0 {
                out.push('\n');
            }
            out.push_str(&self.row_text(row));
        }
        let trimmed = out.trim_end_matches('\n').len();
        out.truncate(trimmed);
        out
    }

    /// Resizes the cell storage; its cells start blank when the shape changed.
    pub(crate) fn ensure_size(&mut self, size: GridSize) {
        if self.size.cols != size.cols || self.size.rows != size.rows || self.cells.is_empty() {
            self.cells.clear();
            self.cells.resize(size.cell_count(), Cell::default());
        }
        self.size = size;
        if self.colors.len() != COLOR_SLOTS {
            self.colors = vec![None; COLOR_SLOTS];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines count from the top of the live screen, so a scrolled window shows lines below 0 (−2 is
    /// two lines up in the history).
    #[test]
    fn the_selected_columns_of_each_visible_row() {
        type At = (i32, usize);
        type Selected = [Option<Range<usize>>; 4];
        let cases: [(&str, usize, At, At, bool, Selected); 5] = [
            (
                "a text over three lines",
                0,
                (1, 3),
                (3, 2),
                false,
                [None, Some(3..10), Some(0..10), Some(0..3)],
            ),
            (
                "one cell",
                0,
                (2, 9),
                (2, 9),
                false,
                [None, None, Some(9..10), None],
            ),
            (
                "a block dragged to the left, scrolled up by two",
                2,
                (-2, 5),
                (-1, 1),
                true,
                [Some(1..6), Some(1..6), None, None],
            ),
            (
                "a text that goes on under the last row",
                1,
                (2, 4),
                (5, 0),
                false,
                [None, None, None, Some(4..10)],
            ),
            (
                "columns a narrower screen no longer has",
                0,
                (0, 4),
                (0, 30),
                false,
                [Some(4..10), None, None, None],
            ),
        ];
        for (what, scrolled, start, end, is_block, columns) in cases {
            let mut s = Snapshot::default();
            s.ensure_size(GridSize::new(10, 4));
            s.display_offset = scrolled;
            s.selection = Some(SelectionSpan {
                start: GridPoint::new(start.0, start.1),
                end: GridPoint::new(end.0, end.1),
                is_block,
            });
            assert_eq!(
                [0, 1, 2, 3].map(|row| s.selection_columns(row)),
                columns,
                "{what}"
            );
        }
    }
}
