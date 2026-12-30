//! Selection -> text.
//!
//! Adapted from `alacritty_terminal` 0.26 `Term::selection_to_string` / `bounds_to_string` /
//! `line_to_string` (Apache-2.0, Copyright the Alacritty contributors), with one fix:
//! when a selected line ends in the placeholder of a wide character that wrapped to the next
//! line, upstream appends the first character of the line *above* (`line - 1`), which is the
//! wrong character and indexes past the grid when the line is the oldest history line (a
//! panic in debug builds, found by `tests::operation_sequences_are_safe`). Here the
//! wrapped character is read from the line *below*, if there is one.
//!
//! Tab stops are private to the emulator; the default stops (every 8 columns) are assumed
//! when collapsing a tab back into a single `\t`.

use std::ops::Range;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::selection::{SelectionRange, SelectionType};
use alacritty_terminal::term::Term;
use alacritty_terminal::term::cell::{Flags, LineLength};

const TAB_STOP: usize = 8;

/// The text of `range`, selected as `ty`.
pub(crate) fn selection_to_string<T>(
    term: &Term<T>,
    range: SelectionRange,
    ty: SelectionType,
) -> String {
    let SelectionRange { start, end, .. } = range;
    match ty {
        SelectionType::Block => {
            let mut res = String::new();
            for line in (start.line.0..end.line.0).map(Line) {
                let cols = start.column..end.column;
                res += line_to_string(term, line, cols, start.column.0 != 0).trim_end();
                res.push('\n');
            }
            res += line_to_string(term, end.line, start.column..end.column, true).trim_end();
            res
        }
        SelectionType::Lines => bounds_to_string(term, start, end) + "\n",
        SelectionType::Simple | SelectionType::Semantic => bounds_to_string(term, start, end),
    }
}

fn bounds_to_string<T>(term: &Term<T>, start: Point, end: Point) -> String {
    let last_column = Column(term.columns().saturating_sub(1));
    let mut res = String::new();
    for line in (start.line.0..=end.line.0).map(Line) {
        let start_col = if line == start.line {
            start.column
        } else {
            Column(0)
        };
        let end_col = if line == end.line {
            end.column
        } else {
            last_column
        };
        res += &line_to_string(term, line, start_col..end_col, line == end.line);
    }
    res.strip_suffix('\n').map(str::to_owned).unwrap_or(res)
}

fn line_to_string<T>(
    term: &Term<T>,
    line: Line,
    mut cols: Range<Column>,
    include_wrapped_wide: bool,
) -> String {
    let grid = term.grid();
    let columns = term.columns();
    let mut text = String::new();
    if columns == 0 || cols.start.0 >= columns {
        return text;
    }

    let row = &grid[line];
    let line_length = row.line_length().min(cols.end + 1);

    // Include the wide character when its trailing spacer is selected.
    if cols.start.0 > 0 && row[cols.start].flags.contains(Flags::WIDE_CHAR_SPACER) {
        cols.start -= 1;
    }

    let mut tab_mode = false;
    for column in (cols.start.0..line_length.0).map(Column) {
        let cell = &row[column];

        // Skip the blanks a tab produced, up to the next tab stop.
        if tab_mode {
            if column.0 % TAB_STOP == 0 || cell.c != ' ' {
                tab_mode = false;
            } else {
                continue;
            }
        }
        if cell.c == '\t' {
            tab_mode = true;
        }

        if !cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            text.push(cell.c);
            for c in cell.zerowidth().into_iter().flatten() {
                text.push(*c);
            }
        }
    }

    if cols.end.0 + 1 >= columns
        && (line_length.0 == 0 || !row[line_length - 1].flags.contains(Flags::WRAPLINE))
    {
        text.push('\n');
    }

    // The line ends in the placeholder of a wide character that wrapped to the next line:
    // include that character, which the selection covers only through its placeholder.
    let below = line + 1i32;
    if include_wrapped_wide
        && line_length.0 == columns
        && columns >= 2
        && row[line_length - 1]
            .flags
            .contains(Flags::LEADING_WIDE_CHAR_SPACER)
        && below <= grid.bottommost_line()
    {
        let wrapped = &grid[below][Column(0)];
        if wrapped.flags.contains(Flags::WIDE_CHAR) {
            text.push(wrapped.c);
        }
    }

    text
}
