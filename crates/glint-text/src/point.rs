//! Positions in a buffer: [`Point`] (row + byte column) and [`PointUtf16`]
//! (row + UTF-16 column, for LSP and IME).

use std::fmt;

/// A position as a zero-based row and a zero-based **byte** column within
/// that row.
///
/// This is the same convention tree-sitter uses for `Point`, so values can be
/// converted field by field.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Point {
    /// Zero-based line index.
    pub row: usize,
    /// Zero-based byte offset from the start of the line.
    pub column: usize,
}

impl Point {
    /// The start of the buffer.
    pub const ZERO: Point = Point { row: 0, column: 0 };

    /// Creates a point.
    pub const fn new(row: usize, column: usize) -> Self {
        Self { row, column }
    }
}

impl fmt::Display for Point {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.row, self.column)
    }
}

/// A position as a zero-based row and a zero-based column counted in
/// **UTF-16 code units** (the default LSP position encoding).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PointUtf16 {
    /// Zero-based line index.
    pub row: usize,
    /// Zero-based UTF-16 code unit offset from the start of the line.
    pub column: usize,
}

impl PointUtf16 {
    /// Creates a point.
    pub const fn new(row: usize, column: usize) -> Self {
        Self { row, column }
    }
}

/// Which side a position sticks to when text is inserted exactly at it, or
/// which way to round when a position is not on a valid boundary.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Bias {
    /// Stay before inserted text / round down.
    #[default]
    Left,
    /// Move after inserted text / round up.
    Right,
}
