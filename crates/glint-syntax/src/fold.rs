//! Syntax-based folding ranges (the gutter fold chevrons).

use std::ops::Range;

use tree_sitter::{Node, TreeCursor};

use crate::syntax::SyntaxTree;

/// A foldable region: rows `start_row + 1 ..= end_row` can be hidden behind `start_row`,
/// which keeps showing the fold chevron (and usually the opening bracket). A closing
/// bracket or keyword on a row of its own (`}`, `end`, `fi`) stays visible, as in VS Code.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FoldRange {
    /// The row that stays visible.
    pub start_row: usize,
    /// The last hidden row (`> start_row`).
    pub end_row: usize,
    /// Byte range of the syntax node that folds (for a placeholder or a peek).
    pub node: Range<usize>,
}

impl SyntaxTree {
    /// Folding ranges of the document, sorted by `start_row`, at most one per start row
    /// (the innermost construct starting there). Every named node spanning several rows folds: bracketed blocks and
    /// argument lists, multi-line comments and strings, Python/YAML blocks, Markdown
    /// sections and code fences, Lua `function … end`, ...
    ///
    /// Linear in the number of multi-row nodes; compute it after a reparse and cache it.
    pub fn folding_ranges(&self) -> Vec<FoldRange> {
        let mut folds: Vec<FoldRange> = Vec::new();
        let root = self.root.root_node();
        let mut cursor = root.walk();
        visit_multi_row(&mut cursor, &mut |node| {
            if let Some(fold) = fold_of(node) {
                folds.push(fold);
            }
        });
        // Per start row keep the innermost construct: `if … {` folds to its `} else {`,
        // a YAML key folds its value, not the whole mapping that starts on the same row.
        folds.sort_by_key(|fold| (fold.start_row, fold.end_row));
        folds.dedup_by_key(|fold| fold.start_row);
        folds
    }
}

/// Depth-first walk over the nodes spanning more than one row. Single-row nodes cannot
/// contain multi-row ones, so their subtrees are skipped.
fn visit_multi_row<'tree>(cursor: &mut TreeCursor<'tree>, f: &mut impl FnMut(Node<'tree>)) {
    loop {
        let node = cursor.node();
        let multi_row = node.end_position().row > node.start_position().row;
        if multi_row {
            f(node);
        }
        if multi_row && cursor.goto_first_child() {
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return;
            }
        }
    }
}

/// Multi-row nodes that are content rather than a construct with a header line: folding
/// them would hide all but their first line (a code block's body, a paragraph).
const NOT_FOLDABLE: &[&str] = &[
    "code_fence_content",
    "paragraph",
    "inline",
    "block_continuation",
    "string_content",
    "raw_text",
    "text",
];

/// The last row a node covers, not counting a final line break.
fn last_row(node: Node<'_>) -> usize {
    let end = node.end_position();
    if end.column == 0 {
        end.row.saturating_sub(1).max(node.start_position().row)
    } else {
        end.row
    }
}

/// A node whose first row belongs to its first element rather than to a header: a YAML
/// mapping or list, a Markdown list (all named children of one kind), or an indentation
/// block (Python, Lua) that starts at its first statement.
fn is_headerless(node: Node<'_>) -> bool {
    let Some(first) = node.child(0) else {
        return false;
    };
    if !first.is_named() || first.start_byte() != node.start_byte() {
        return false;
    }
    if node.kind() == "block" || last_row(first) > first.start_position().row {
        return true;
    }
    let mut cursor = node.walk();
    let mut named = node.named_children(&mut cursor);
    named.all(|child| child.kind() == first.kind())
}

fn fold_of(node: Node<'_>) -> Option<FoldRange> {
    if !node.is_named()
        || node.parent().is_none()
        || NOT_FOLDABLE.contains(&node.kind())
        || is_headerless(node)
    {
        return None;
    }
    let start_row = node.start_position().row;
    let end = node.end_position();
    let mut end_row = end.row;
    if end.column == 0 {
        // The node ends with a line break (Markdown sections, doc comments).
        end_row = end_row.saturating_sub(1);
    } else if first_leaf_on_row(node, end_row).is_some_and(|leaf| {
        // The closer must close something opened on the fold's first row (the `}` of a
        // function, the `]` of `vec![`), not a nested list inside a Python class.
        CLOSERS.contains(&leaf.kind()) && closed_construct(leaf).start_position().row == start_row
    }) {
        // A last row starting with `}` / `];` / `end` / `fi` stays visible.
        end_row -= 1;
    }
    (end_row > start_row).then(|| FoldRange {
        start_row,
        end_row,
        node: node.byte_range(),
    })
}

/// Tokens that close a construct; a last row starting with one stays visible.
const CLOSERS: &[&str] = &["}", "]", ")", "</", "end", "fi", "done", "esac"];

/// The construct a closing token closes: its parent, skipping wrappers that start with the
/// token itself (HTML's `end_tag` around `</`).
fn closed_construct(closer: Node<'_>) -> Node<'_> {
    let mut node = closer;
    while let Some(parent) = node.parent() {
        node = parent;
        if parent.start_byte() != closer.start_byte() {
            break;
        }
    }
    node
}

/// The first token inside `node` that starts on `row` (its last row).
///
/// It looks forward with a cursor. `Node::prev_sibling` must not be used to step back from
/// the last token: next to tokens of no width, which tree-sitter adds where text is missing,
/// it can give a sibling that is not before the node, and stepping back then never ends.
fn first_leaf_on_row(node: Node<'_>, row: usize) -> Option<Node<'_>> {
    let mut cursor = node.walk();
    if !cursor.goto_first_child() {
        return None;
    }
    loop {
        let here = cursor.node();
        // What ends above the row has no token on it.
        if here.end_position().row >= row {
            if cursor.goto_first_child() {
                continue;
            }
            if here.start_position().row >= row {
                return Some(here);
            }
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return None;
            }
        }
    }
}
