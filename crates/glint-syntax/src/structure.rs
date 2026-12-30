//! Structural helpers: expand / shrink selection by syntax node, the bracket that matches one,
//! string / comment scope at a position.

use std::ops::Range;

use ropey::Rope;
use tree_sitter::Node;

use crate::language::{BracketPair, LanguageId, PairScope};
use crate::syntax::{Layer, SyntaxTree};
use crate::text::{range_ends_with, range_starts_with};

/// A matched pair of brackets.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BracketMatch {
    /// Byte range of the opening bracket.
    pub open: Range<usize>,
    /// Byte range of the closing bracket.
    pub close: Range<usize>,
}

/// Quote-like delimiters treated as pairs for structural selection (not for bracket
/// matching).
const QUOTES: [&str; 6] = ["\"", "'", "`", "\"\"\"", "'''", "```"];

impl SyntaxTree {
    /// The next larger syntactic range strictly containing `range`: the enclosing token,
    /// then the contents of the enclosing brackets / quotes, then the enclosing node, and so
    /// on, crossing from injected languages into their host. `None` once the whole document
    /// is selected.
    pub fn expand_selection(&self, range: Range<usize>) -> Option<Range<usize>> {
        let range = normalize(range);
        let mut best: Option<Range<usize>> = None;
        self.for_layers_containing(&range, &mut |layer| {
            if let Some(candidate) = expand_in_layer(layer, &range)
                && best.as_ref().is_none_or(|b| candidate.len() < b.len())
            {
                best = Some(candidate);
            }
        });
        // tree-sitter's root node starts at the first token: the whole document (with its
        // leading and trailing whitespace) is the last step.
        let document = self.root.span.clone();
        best.or_else(|| strictly_contains(&document, &range).then_some(document))
    }

    /// The largest syntactic range strictly inside `range`: the contents of a bracketed or
    /// quoted node, else its first named child. Editors should prefer popping their own
    /// expand history and use this when there is none.
    pub fn shrink_selection(&self, range: Range<usize>) -> Option<Range<usize>> {
        let range = normalize(range);
        if range.is_empty() {
            return None;
        }
        let mut best: Option<Range<usize>> = None;
        self.for_layers_containing(&range, &mut |layer| {
            if let Some(candidate) = shrink_in_layer(layer, &range)
                && best.as_ref().is_none_or(|b| candidate.len() > b.len())
            {
                best = Some(candidate);
            }
        });
        best
    }

    /// The bracket matching the one at `offset` (or just before it), if any: returns the
    /// pair, so `open`/`close` tell which side the cursor is on.
    pub fn matching_bracket(&self, offset: usize) -> Option<BracketMatch> {
        let layer = self.innermost_layer(offset);
        let brackets = layer.grammar.language_id().brackets();
        let root = layer.root_node();
        let candidates = [Some(offset), offset.checked_sub(1)];
        for at in candidates.into_iter().flatten() {
            let Some(token) = root.descendant_for_byte_range(at, at.saturating_add(1)) else {
                continue;
            };
            if token.child_count() != 0 || token.start_byte() != at {
                continue;
            }
            let Some(parent) = token.parent() else {
                continue;
            };
            if let Some(found) = bracket_pair(parent, token, brackets)
                && (found.open.start == at || found.close.start == at)
            {
                return Some(found);
            }
        }
        None
    }

    /// Whether a cursor at `offset` is inside a string or a comment (for auto-pair `notIn`).
    ///
    /// Strings and closed block comments contain the offsets strictly between their first
    /// and last byte. Line comments (and unterminated block comments) also contain the
    /// offset at their end, so typing at the end of a `// comment` line counts as typing in
    /// the comment. `text` must be the text the tree was parsed or edited to.
    pub fn scope_at(&self, text: &Rope, offset: usize) -> Option<PairScope> {
        let layer = self.innermost_layer(offset);
        let language = layer.grammar.language_id();
        // The smallest node touching `offset - 1..offset`: every node strictly containing
        // `offset` is an ancestor of it, and so is a comment ending exactly at `offset`.
        let mut node = layer
            .root_node()
            .descendant_for_byte_range(offset.saturating_sub(1), offset)?;
        loop {
            let (start, end) = (node.start_byte(), node.end_byte());
            let kind = node.kind();
            // SQL's grammar calls a block comment `marginalia`, XML's calls it `Comment`.
            let is_comment = kind.contains("comment") || matches!(kind, "marginalia" | "Comment");
            if start < offset && offset < end {
                if is_comment {
                    return Some(PairScope::Comment);
                }
                if kind.contains("string")
                    || kind.contains("char")
                    || kind == "rune_literal"
                    || kind == "heredoc_body"
                    || kind == "regex"
                    || kind == "template_string"
                {
                    return Some(PairScope::String);
                }
            } else if is_comment
                && start < offset
                && offset == end
                && comment_is_open_ended(text, start..end, language)
            {
                return Some(PairScope::Comment);
            }
            node = node.parent()?;
        }
    }

    fn for_layers_containing(&self, range: &Range<usize>, f: &mut impl FnMut(&Layer)) {
        self.root.visit(range, 0, &mut |layer, _| {
            if layer.contains_range(range) {
                f(layer);
            }
        });
    }
}

/// Whether the comment at `range` has no closing delimiter: a line comment, or a block
/// comment that is not terminated yet. Typing at its end still types into the comment.
fn comment_is_open_ended(text: &Rope, range: Range<usize>, language: LanguageId) -> bool {
    // Some grammars include the line break in line comments (Rust doc comments): the
    // comment then ends before the next line, which is not part of it.
    if range_ends_with(text, range.clone(), "\n") {
        return false;
    }
    let Some((open, close)) = language.block_comment() else {
        return true;
    };
    if language == LanguageId::Lua {
        // `--[[ ]]` and `--[==[ ]==]` are block comments; `-- x` is a line comment.
        let block = range_starts_with(text, range.clone(), "--[[")
            || range_starts_with(text, range.clone(), "--[=");
        return !block || !range_ends_with(text, range, "]");
    }
    !range_starts_with(text, range.clone(), open) || !range_ends_with(text, range, close)
}

fn normalize(range: Range<usize>) -> Range<usize> {
    range.start.min(range.end)..range.end.max(range.start)
}

fn strictly_contains(outer: &Range<usize>, inner: &Range<usize>) -> bool {
    outer.start <= inner.start && inner.end <= outer.end && outer != inner
}

/// The pair of `token`, a bracket among `parent`'s children: usually the first and the last
/// child, but an index such as `x[0]` has the indexed expression in front.
fn bracket_pair(
    parent: Node<'_>,
    token: Node<'_>,
    brackets: &[BracketPair],
) -> Option<BracketMatch> {
    if let Some(found) = bracket_children(parent, brackets)
        && (found.open == token.byte_range() || found.close == token.byte_range())
    {
        return Some(found);
    }
    let pair = brackets
        .iter()
        .find(|pair| pair.open == token.kind() || pair.close == token.kind())?;
    let mut open = Vec::new();
    let mut cursor = parent.walk();
    for child in parent.children(&mut cursor).filter(|c| !c.is_missing()) {
        if child.kind() == pair.open {
            open.push(child.byte_range());
        } else if child.kind() == pair.close {
            let found = BracketMatch {
                open: open.pop()?,
                close: child.byte_range(),
            };
            if found.open == token.byte_range() || found.close == token.byte_range() {
                return Some(found);
            }
        }
    }
    None
}

/// If `node`'s first and last children form a bracket pair, the pair.
fn bracket_children(node: Node<'_>, brackets: &[BracketPair]) -> Option<BracketMatch> {
    let count = u32::try_from(node.child_count()).ok()?;
    if count < 2 {
        return None;
    }
    let first = node.child(0)?;
    let last = node.child(count - 1)?;
    if first.is_missing() || last.is_missing() {
        return None;
    }
    let (open, close) = (first.kind(), last.kind());
    brackets
        .iter()
        .any(|pair| pair.open == open && pair.close == close)
        .then(|| BracketMatch {
            open: first.byte_range(),
            close: last.byte_range(),
        })
}

/// The content between a node's delimiters (brackets or quotes), trimmed to the first and
/// last inner child.
fn delimited_content(node: Node<'_>, brackets: &[BracketPair]) -> Option<Range<usize>> {
    let count = u32::try_from(node.child_count()).ok()?;
    if count < 3 {
        // Empty brackets / quotes: select between the delimiters if there is room.
        if count == 2 {
            let (first, last) = (node.child(0)?, node.child(1)?);
            let is_pair = is_delimiter_pair(first.kind(), last.kind(), brackets);
            if is_pair && first.end_byte() < last.start_byte() {
                return Some(first.end_byte()..last.start_byte());
            }
        }
        return None;
    }
    let first = node.child(0)?;
    let last = node.child(count - 1)?;
    if first.is_missing() || last.is_missing() {
        return None;
    }
    if !is_delimiter_pair(first.kind(), last.kind(), brackets) {
        return None;
    }
    let inner_first = node.child(1)?;
    let inner_last = node.child(count - 2)?;
    let content = inner_first.start_byte()..inner_last.end_byte();
    (content.start < content.end).then_some(content)
}

fn is_delimiter_pair(open: &str, close: &str, brackets: &[BracketPair]) -> bool {
    brackets
        .iter()
        .any(|pair| pair.open == open && pair.close == close)
        || (open == close && QUOTES.contains(&open))
}

fn expand_in_layer(layer: &Layer, range: &Range<usize>) -> Option<Range<usize>> {
    let brackets = layer.grammar.language_id().brackets();
    let mut node = layer
        .root_node()
        .descendant_for_byte_range(range.start, range.end)?;
    loop {
        if let Some(content) = delimited_content(node, brackets)
            && strictly_contains(&content, range)
        {
            return Some(content);
        }
        let node_range = node.byte_range();
        let selectable = node.is_named() || node.parent().is_none();
        if selectable && strictly_contains(&node_range, range) {
            return Some(node_range);
        }
        node = node.parent()?;
    }
}

fn shrink_in_layer(layer: &Layer, range: &Range<usize>) -> Option<Range<usize>> {
    let brackets = layer.grammar.language_id().brackets();
    let node = layer
        .root_node()
        .descendant_for_byte_range(range.start, range.end)?;
    // Walk down through nodes covering exactly `range` (wrappers like expression_statement
    // without a semicolon) looking for the largest proper sub-range.
    let mut current = node;
    loop {
        if let Some(content) = delimited_content(current, brackets)
            && strictly_contains(range, &content)
        {
            return Some(content);
        }
        let mut cursor = current.walk();
        let mut covering_child = None;
        for child in current.named_children(&mut cursor) {
            let child_range = child.byte_range();
            if child_range.is_empty()
                || child_range.start < range.start
                || child_range.end > range.end
            {
                continue;
            }
            if child_range == *range {
                covering_child = Some(child);
                continue;
            }
            return Some(child_range);
        }
        current = covering_child?;
    }
}
