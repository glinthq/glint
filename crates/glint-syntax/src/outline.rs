//! Document outline (the Structure island): symbols with kind, range and nesting depth.

use std::collections::HashMap;
use std::ops::Range;

use ropey::Rope;
use tree_sitter::{QueryCursor, StreamingIterator};

use crate::grammar::{OutlineRole, grammar};
use crate::syntax::SyntaxTree;
use crate::text::text_in;

/// Longest symbol name kept (longer names are truncated with `…`).
const MAX_NAME_CHARS: usize = 160;
/// Longest source text read for one name part.
const MAX_NAME_SOURCE: usize = 4096;
/// Most symbols [`SyntaxTree::outline`] returns (the first ones in document order). Data
/// files have one symbol per key, so a large lock file would otherwise produce hundreds of
/// thousands; VS Code caps JSON outlines at 5000 items the same way.
pub const MAX_OUTLINE_SYMBOLS: usize = 5000;

/// Kind of an outline symbol.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SymbolKind {
    /// Module, namespace, TOML table.
    Module,
    /// Class.
    Class,
    /// Struct or union.
    Struct,
    /// Enum.
    Enum,
    /// Enum variant / member.
    EnumMember,
    /// Interface.
    Interface,
    /// Trait.
    Trait,
    /// `impl` block.
    Impl,
    /// Free function.
    Function,
    /// Method (function inside a class, impl or trait).
    Method,
    /// Field or property.
    Field,
    /// Constant.
    Constant,
    /// Variable.
    Variable,
    /// Type alias.
    TypeAlias,
    /// Macro.
    Macro,
    /// Markup heading.
    Heading,
}

impl SymbolKind {
    /// Parses the suffix of an outline capture name (`@item.function` → `function`).
    pub(crate) fn from_capture_suffix(suffix: &str) -> Option<Self> {
        Some(match suffix {
            "module" => Self::Module,
            "class" => Self::Class,
            "struct" => Self::Struct,
            "enum" => Self::Enum,
            "enum_member" => Self::EnumMember,
            "interface" => Self::Interface,
            "trait" => Self::Trait,
            "impl" => Self::Impl,
            "function" => Self::Function,
            "method" => Self::Method,
            "field" => Self::Field,
            "constant" => Self::Constant,
            "variable" => Self::Variable,
            "type_alias" => Self::TypeAlias,
            "macro" => Self::Macro,
            "heading" => Self::Heading,
            _ => return None,
        })
    }
}

/// A symbol of the document outline.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Symbol {
    /// Display name (`"main"`, `"impl Display for Point"`, `"Installation"`).
    pub name: String,
    /// Symbol kind.
    pub kind: SymbolKind,
    /// Byte range of the whole declaration.
    pub range: Range<usize>,
    /// Byte range of the name (jump target, breadcrumb highlight).
    pub name_range: Range<usize>,
    /// Nesting depth: 0 for top-level symbols, 1 inside them, ...
    pub depth: usize,
}

impl SyntaxTree {
    /// The outline of the document in document order (parents before children), at most
    /// [`MAX_OUTLINE_SYMBOLS`] symbols. Empty for languages without an outline query (most
    /// grammars have one: declarations in code, headings in Markdown, keys in JSON, YAML
    /// and TOML, sections in INI files).
    pub fn outline(&self, text: &Rope) -> Vec<Symbol> {
        let Some(config) = grammar(self.root.grammar).outline.as_ref() else {
            return Vec::new();
        };
        // Item range → (pattern index, symbol); the first pattern matching a node wins.
        let mut by_item: HashMap<(usize, usize), (usize, Symbol)> = HashMap::new();
        let mut cursor = QueryCursor::new();
        let mut matches = cursor.matches(
            &config.query,
            self.root.root_node(),
            crate::text::RopeProvider(text),
        );
        while let Some(m) = matches.next() {
            let mut item = None;
            let mut parts: Vec<(Range<usize>, bool)> = Vec::new();
            for capture in m.captures {
                match config.roles.get(capture.index as usize) {
                    Some(OutlineRole::Item(kind)) => {
                        item = Some((*kind, capture.node.byte_range()))
                    }
                    Some(OutlineRole::Name) => parts.push((capture.node.byte_range(), true)),
                    Some(OutlineRole::Context) => parts.push((capture.node.byte_range(), false)),
                    Some(OutlineRole::Ignore) | None => {}
                }
            }
            let Some((kind, range)) = item else { continue };
            match by_item.get(&(range.start, range.end)) {
                Some((pattern, _)) if *pattern <= m.pattern_index => continue,
                // Matches arrive in document order: everything after the cap is later.
                None if by_item.len() >= MAX_OUTLINE_SYMBOLS => break,
                _ => {}
            }
            let Some(symbol) = make_symbol(text, kind, range.clone(), &mut parts) else {
                continue;
            };
            by_item.insert((range.start, range.end), (m.pattern_index, symbol));
        }

        let mut symbols: Vec<Symbol> = by_item.into_values().map(|(_, symbol)| symbol).collect();
        symbols.sort_by(|a, b| {
            a.range
                .start
                .cmp(&b.range.start)
                .then(b.range.end.cmp(&a.range.end))
        });
        let mut open: Vec<(usize, SymbolKind)> = Vec::new();
        for symbol in &mut symbols {
            while open
                .last()
                .is_some_and(|&(end, _)| end <= symbol.range.start)
            {
                open.pop();
            }
            symbol.depth = open.len();
            symbol.kind = nested_kind(symbol.kind, open.last().map(|&(_, kind)| kind));
            open.push((symbol.range.end, symbol.kind));
        }
        symbols
    }
}

impl SyntaxTree {
    /// The outline symbols enclosing `offset`, outermost first (breadcrumbs), with
    /// `depth` = position in the chain. Unlike [`SyntaxTree::outline`] this runs the
    /// outline query only at the ancestors of the node at `offset`: O(tree depth),
    /// cheap enough for every caret move and keystroke.
    pub fn symbols_at(&self, text: &Rope, offset: usize) -> Vec<Symbol> {
        let Some(config) = grammar(self.root.grammar).outline.as_ref() else {
            return Vec::new();
        };
        let root = self.root.root_node();
        let offset = offset.min(root.end_byte());
        // The node of the character after the caret: a node that ends at the caret, such as
        // the white space some grammars keep before a declaration, does not hold the caret.
        let Some(mut node) = root
            .descendant_for_byte_range(offset, offset + 1)
            .or_else(|| root.descendant_for_byte_range(offset, offset))
        else {
            return Vec::new();
        };
        let contains =
            |range: &Range<usize>| range.start <= offset && offset < range.end.max(range.start + 1);
        // Item range → (pattern index, symbol); the first pattern wins, as in `outline`.
        // A pattern rooted at an ancestor may capture a nested item (a trait's method),
        // so every match at every ancestor counts.
        let mut by_item: HashMap<(usize, usize), (usize, Symbol)> = HashMap::new();
        let mut cursor = QueryCursor::new();
        // Only patterns rooted at the visited node itself.
        cursor.set_max_start_depth(Some(0));
        loop {
            let mut matches = cursor.matches(&config.query, node, crate::text::RopeProvider(text));
            while let Some(m) = matches.next() {
                let mut item = None;
                let mut parts: Vec<(Range<usize>, bool)> = Vec::new();
                for capture in m.captures {
                    match config.roles.get(capture.index as usize) {
                        Some(OutlineRole::Item(kind)) => {
                            item = Some((*kind, capture.node.byte_range()))
                        }
                        Some(OutlineRole::Name) => parts.push((capture.node.byte_range(), true)),
                        Some(OutlineRole::Context) => {
                            parts.push((capture.node.byte_range(), false))
                        }
                        Some(OutlineRole::Ignore) | None => {}
                    }
                }
                let Some((kind, range)) = item.filter(|(_, r)| contains(r)) else {
                    continue;
                };
                if let Some((pattern, _)) = by_item.get(&(range.start, range.end))
                    && *pattern <= m.pattern_index
                {
                    continue;
                }
                if let Some(symbol) = make_symbol(text, kind, range.clone(), &mut parts) {
                    by_item.insert((range.start, range.end), (m.pattern_index, symbol));
                }
            }
            match node.parent() {
                Some(parent) => node = parent,
                None => break,
            }
        }
        let mut chain: Vec<Symbol> = by_item.into_values().map(|(_, s)| s).collect();
        // Innermost last after the reverse below.
        chain.sort_by(|a, b| {
            b.range
                .start
                .cmp(&a.range.start)
                .then(a.range.end.cmp(&b.range.end))
        });
        chain.reverse();
        let mut parent = None;
        for (depth, symbol) in chain.iter_mut().enumerate() {
            symbol.depth = depth;
            symbol.kind = nested_kind(symbol.kind, parent);
            parent = Some(symbol.kind);
        }
        chain
    }
}

/// A function declared directly in a type (class, struct, interface, impl, ...) is a
/// method. Outline queries can then match functions with one pattern, wherever they are:
/// in some grammars (Swift) every extra pattern on a function node costs tens of
/// milliseconds of query compilation.
fn nested_kind(kind: SymbolKind, parent: Option<SymbolKind>) -> SymbolKind {
    use SymbolKind as S;
    match (kind, parent) {
        (S::Function, Some(S::Class | S::Struct | S::Enum | S::Interface | S::Trait | S::Impl)) => {
            S::Method
        }
        _ => kind,
    }
}

fn make_symbol(
    text: &Rope,
    mut kind: SymbolKind,
    range: Range<usize>,
    parts: &mut [(Range<usize>, bool)],
) -> Option<Symbol> {
    parts.sort_by_key(|(range, _)| range.start);
    let mut name = String::new();
    let mut name_range: Option<Range<usize>> = None;
    for (part, is_name) in parts.iter() {
        let Some(raw) = text_in(text, part.clone(), MAX_NAME_SOURCE) else {
            continue;
        };
        let words = raw.split_whitespace();
        for word in words {
            if !name.is_empty() {
                name.push(' ');
            }
            name.push_str(word);
        }
        if *is_name {
            name_range = Some(match name_range {
                Some(r) => r.start.min(part.start)..r.end.max(part.end),
                None => part.clone(),
            });
        }
    }
    let name_range = name_range?;
    if name.is_empty() {
        return None;
    }
    if name.chars().count() > MAX_NAME_CHARS {
        name = name.chars().take(MAX_NAME_CHARS - 1).collect();
        name.push('…');
    }
    if kind == SymbolKind::Variable && is_constant_case(&name) {
        kind = SymbolKind::Constant;
    }
    Some(Symbol {
        name,
        kind,
        range,
        name_range,
        depth: 0,
    })
}

fn is_constant_case(name: &str) -> bool {
    // A leading underscore marks a private constant (`_MAX`) in Python and others.
    let name = name.trim_start_matches('_');
    name.len() > 1
        && name.starts_with(|c: char| c.is_ascii_uppercase())
        && name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}
