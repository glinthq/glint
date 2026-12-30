//! Links in code: the spans of a text that may name a file or a web address.
//!
//! - **Module specifiers** in JavaScript and TypeScript (also inside HTML, Vue and Svelte
//!   `<script>`): the string of `import … from "x"`, `export … from "x"`, `import("x")`,
//!   `require("x")`, `import x = require("x")`.
//! - **CSS references**: `@import`, `url()`, SCSS `@use` and `@forward`.
//! - **HTML** `src` and `href` values, in Vue and Svelte templates too.
//! - **Markdown** inline links, images, reference definitions and autolinks.
//! - **Web addresses** (`http://`, `https://`) anywhere in the text, found by scanning it
//!   ([`web_addresses`]), as VS Code's link detector does.
//!
//! A span says what the text names, not whether it is there: the resolver (`glint-lsp`'s
//! `links`) turns it into a file, and only a file that exists makes a link.

use std::ops::Range;

use ropey::Rope;
use tree_sitter::{Node, TreeCursor};

use crate::grammar::GrammarId;
use crate::syntax::{Layer, SyntaxTree};
use crate::text::text_in;

/// Longest path or address kept: longer text is not a path anyone wrote by hand.
const MAX_TARGET: usize = 4096;

/// What kind of reference a [`LinkSpan`] is, which decides how it resolves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LinkKind {
    /// A JavaScript or TypeScript module specifier (`./a`, `@/x`, `react`, `node:fs`).
    Module,
    /// A path in CSS, SCSS or Less (`@import`, `url()`, `@use`).
    Css,
    /// An HTML `src` or `href` value.
    Html,
    /// A Markdown link's destination (a path, or `#heading`).
    Markdown,
    /// An `http://` or `https://` address.
    Web,
}

/// A span of the text that may be a link.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LinkSpan {
    /// Bytes of the path or address, without quotes or angle brackets.
    pub range: Range<usize>,
    /// What it is.
    pub kind: LinkKind,
    /// The text of `range`, as written.
    pub target: String,
}

impl SyntaxTree {
    /// The link spans that start in `range` of `text` (the text the tree was parsed or
    /// edited to), in document order, without overlaps.
    ///
    /// Spans come from the syntax of each layer (see the module docs) and from a scan for
    /// web addresses; where the two overlap the syntax wins (a Markdown link whose
    /// destination is an address is one span, of kind [`LinkKind::Web`]). Code inside
    /// Markdown (fenced blocks, front matter) is an example, not the project's code: its
    /// imports are not spans, though a web address in it is.
    ///
    /// The text is searched for the words a reference starts with (`import`, `from`,
    /// `require`, `url(`, `@import`, `src`, `href`, `](`), and the tree at each says whether
    /// it is one: a query would visit every node of the file, which a 10,000-line file
    /// cannot afford on every edit.
    ///
    /// ```
    /// use glint_syntax::{LanguageId, LinkKind, Rope, SyntaxTree};
    ///
    /// let text = Rope::from_str("import a from \"./a\";\n");
    /// let tree = SyntaxTree::parse(LanguageId::TypeScript, &text).unwrap();
    /// let links = tree.links(&text, 0..text.len());
    /// assert_eq!((links[0].range.clone(), links[0].kind), (15..18, LinkKind::Module));
    /// ```
    pub fn links(&self, text: &Rope, range: Range<usize>) -> Vec<LinkSpan> {
        let end = range.end.min(text.len());
        let range = range.start.min(end)..end;
        let mut spans = Vec::new();
        collect(&self.root, None, text, &range, &mut spans);
        spans.sort_by_key(|span| (span.range.start, span.range.end));
        spans.dedup_by(|b, a| a.range == b.range);
        let web = web_addresses(text, range);
        merge(spans, web)
    }
}

/// How far before a span its word may be (`from` before `"./a"`, `src=` before a value).
const LOOK_BEHIND: usize = 1024;

/// What a grammar's references start with, and how its tree spells them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Family {
    /// JavaScript and TypeScript.
    Script,
    /// CSS and Less.
    Css,
    /// SCSS: CSS with `@use` and `@forward`.
    Scss,
    /// HTML, and Vue and Svelte templates.
    Html,
    /// Markdown's blocks: reference definitions.
    MarkdownBlock,
    /// Markdown's inline text: links and images.
    MarkdownInline,
}

impl Family {
    fn of(grammar: GrammarId) -> Option<Self> {
        Some(match grammar {
            GrammarId::JavaScript | GrammarId::TypeScript | GrammarId::Tsx => Self::Script,
            GrammarId::Css | GrammarId::Less => Self::Css,
            GrammarId::Scss => Self::Scss,
            GrammarId::Html | GrammarId::Vue | GrammarId::Svelte => Self::Html,
            GrammarId::Markdown => Self::MarkdownBlock,
            GrammarId::MarkdownInline => Self::MarkdownInline,
            _ => return None,
        })
    }

    fn words(self) -> &'static [&'static str] {
        match self {
            Self::Script => &["import", "from", "require"],
            Self::Css => &["@import", "url("],
            Self::Scss => &["@import", "@use", "@forward", "url("],
            Self::Html => &["src", "href"],
            Self::MarkdownBlock => &["]:"],
            Self::MarkdownInline => &["]("],
        }
    }

    fn kind(self) -> LinkKind {
        match self {
            Self::Script => LinkKind::Module,
            Self::Css | Self::Scss => LinkKind::Css,
            Self::Html => LinkKind::Html,
            Self::MarkdownBlock | Self::MarkdownInline => LinkKind::Markdown,
        }
    }

    /// The node a reference starting with `name` at `word` names (the string, the
    /// attribute value, the link destination), if the tree says it is one.
    fn target<'tree>(
        self,
        walker: &mut Walker<'tree>,
        name: &str,
        word: Range<usize>,
    ) -> Option<Node<'tree>> {
        // `url(`'s node is the name `url`: the parenthesis is the call's.
        let word = match name.strip_suffix('(') {
            Some(_) => word.start..word.end - 1,
            None => word,
        };
        let found = walker.at(&word);
        match self {
            Self::Script => script_target(&found, name, &word),
            Self::Css | Self::Scss => css_target(&found, &word),
            Self::Html => html_target(&found, &word),
            Self::MarkdownBlock => found
                .ancestor("link_reference_definition")
                .and_then(|definition| child(definition, "link_destination")),
            Self::MarkdownInline => found
                .ancestor("inline_link")
                .or_else(|| found.ancestor("image"))
                .and_then(|link| child(link, "link_destination")),
        }
    }
}

/// How many ancestors of a found node the lookups read.
const PARENTS: usize = 4;

/// A node and its nearest ancestors, nearest first.
struct Found<'tree> {
    node: Node<'tree>,
    parents: Vec<Node<'tree>>,
}

impl<'tree> Found<'tree> {
    /// The node or the nearest of its ancestors of `kind`.
    fn ancestor(&self, kind: &str) -> Option<Node<'tree>> {
        std::iter::once(self.node)
            .chain(self.parents.iter().copied())
            .find(|node| node.kind() == kind)
    }
}

/// Finds nodes at offsets in increasing order with one cursor. tree-sitter finds a node's
/// parent, and a node at an offset, by walking down from the root again, past every
/// top-level statement before it: thousands of them in a large file, for every word. A
/// cursor that moves forward keeps its ancestors and visits each statement once.
struct Walker<'tree> {
    cursor: TreeCursor<'tree>,
}

impl<'tree> Walker<'tree> {
    fn new(root: Node<'tree>) -> Self {
        Self {
            cursor: root.walk(),
        }
    }

    /// The smallest node that holds `range`, with its nearest ancestors. Calls come with
    /// `range.start` never smaller than the call before.
    fn at(&mut self, range: &Range<usize>) -> Found<'tree> {
        let holds =
            |node: Node<'_>| node.start_byte() <= range.start && range.end <= node.end_byte();
        // Up, or forward along the siblings, to a node that holds the range.
        loop {
            let node = self.cursor.node();
            if holds(node) {
                break;
            }
            if node.end_byte() <= range.start && self.cursor.goto_next_sibling() {
                continue;
            }
            if !self.cursor.goto_parent() {
                break;
            }
        }
        // Down to the smallest one.
        while self.cursor.goto_first_child() {
            while self.cursor.node().end_byte() <= range.start {
                if !self.cursor.goto_next_sibling() {
                    break;
                }
            }
            if !holds(self.cursor.node()) {
                self.cursor.goto_parent();
                break;
            }
        }
        let mut up = self.cursor.clone();
        let mut parents = Vec::with_capacity(PARENTS);
        while parents.len() < PARENTS && up.goto_parent() {
            parents.push(up.node());
        }
        Found {
            node: self.cursor.node(),
            parents,
        }
    }
}

/// `import "x"`, `import … from "x"`, `export … from "x"`, `import("x")`, `require("x")`
/// and `import x = require("x")`: the string, whichever word was found.
fn script_target<'tree>(
    found: &Found<'tree>,
    name: &str,
    word: &Range<usize>,
) -> Option<Node<'tree>> {
    let mut node = found.node;
    if node.byte_range() != *word {
        // Part of a longer name (`fromEvent`, `requireAll`) or inside a string.
        return None;
    }
    // The keyword of `import("x")` is a token inside a named `import` node of the same
    // bytes; the call holds the named one.
    let mut parents = &found.parents[..];
    while let Some((outer, rest)) = parents.split_first() {
        if outer.byte_range() != node.byte_range() {
            break;
        }
        node = *outer;
        parents = rest;
    }
    let parent = *parents.first()?;
    let source = match (node.kind(), parent.kind()) {
        ("from", "import_statement" | "export_statement") => parent.child_by_field_name("source"),
        ("import", "import_statement") => parent
            .child_by_field_name("source")
            .or_else(|| child(parent, "import_require_clause")?.child_by_field_name("source")),
        ("require", "import_require_clause") => parent.child_by_field_name("source"),
        // `import("x")`, and a call of `require` (not of `from`, RxJS's).
        ("import" | "identifier", "call_expression")
            if parent.child_by_field_name("function") == Some(node)
                && (node.kind() == "import" || name == "require") =>
        {
            let arguments = parent.child_by_field_name("arguments")?;
            only_named_child(arguments)
        }
        _ => None,
    }?;
    (source.kind() == "string").then_some(source)
}

/// `@import "x"`, `@use "x"`, `@forward "x"`: the string; `url(x)`: its only argument.
fn css_target<'tree>(found: &Found<'tree>, word: &Range<usize>) -> Option<Node<'tree>> {
    let node = found.node;
    let parent = found.parents.first().copied();
    if node.kind() == "function_name" {
        if node.byte_range() != *word {
            return None;
        }
        let call = parent.filter(|call| call.kind() == "call_expression")?;
        let value = only_named_child(child(call, "arguments")?)?;
        return matches!(value.kind(), "string_value" | "plain_value").then_some(value);
    }
    let is_statement = |node: &Node<'_>| {
        matches!(
            node.kind(),
            "import_statement" | "use_statement" | "forward_statement"
        )
    };
    let statement = if is_statement(&node) {
        node
    } else if node.byte_range() == *word {
        parent.filter(is_statement)?
    } else {
        return None;
    };
    if statement.start_byte() != word.start {
        return None;
    }
    child(statement, "string_value")
}

/// `src` or `href` (any case) as a whole attribute name: its value, quoted or not.
fn html_target<'tree>(found: &Found<'tree>, word: &Range<usize>) -> Option<Node<'tree>> {
    let node = found.node;
    if node.kind() != "attribute_name" || node.byte_range() != *word {
        return None;
    }
    let attribute = found
        .parents
        .first()
        .copied()
        .filter(|attribute| attribute.kind() == "attribute")?;
    child(attribute, "attribute_value").or_else(|| {
        child(
            child(attribute, "quoted_attribute_value")?,
            "attribute_value",
        )
    })
}

/// The first named child of `node` of `kind`.
fn child<'tree>(node: Node<'tree>, kind: &str) -> Option<Node<'tree>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .find(|child| child.kind() == kind)
}

/// The named child of `node` when it has exactly one (a call's single argument).
fn only_named_child(node: Node<'_>) -> Option<Node<'_>> {
    if node.named_child_count() != 1 {
        return None;
    }
    let mut cursor = node.walk();
    node.named_children(&mut cursor).next()
}

/// Spans of `layer` and of the layers in it, inside `range`.
fn collect(
    layer: &Layer,
    parent: Option<GrammarId>,
    text: &Rope,
    range: &Range<usize>,
    out: &mut Vec<LinkSpan>,
) {
    let in_markdown = matches!(
        parent,
        Some(GrammarId::Markdown | GrammarId::MarkdownInline)
    );
    // Markdown's own inline text and its raw HTML are the document; a fenced block or
    // front matter is an example of some other file.
    let skip = in_markdown
        && (!matches!(layer.grammar, GrammarId::MarkdownInline | GrammarId::Html)
            || is_fenced(text, &layer.match_span));
    if skip {
        return;
    }
    if let Some(family) = Family::of(layer.grammar) {
        let hits = words_in(layer, family, text, range);
        let mut walker = Walker::new(layer.root_node());
        for (at, word) in hits {
            let Some(node) = family.target(&mut walker, word, at..at + word.len()) else {
                continue;
            };
            let node = node.byte_range();
            if node.start < range.start || node.start > range.end {
                continue;
            }
            if let Some(span) = span_of(text, node, family.kind()) {
                out.push(span);
            }
        }
    }
    for child in &layer.children {
        if child.span.start > range.end {
            break;
        }
        if child.span.end >= range.start {
            collect(child, Some(layer.grammar), text, range, out);
        }
    }
}

/// Whether the injection match at `span` is a fenced code block (```` ``` ```` or `~~~`):
/// HTML there is an example, while an HTML block of the document is its own.
fn is_fenced(text: &Rope, span: &Range<usize>) -> bool {
    let head = span.start..text.floor_char_boundary((span.start + 8).min(span.end));
    text_in(text, head, 8).is_some_and(|head| {
        let head = head.trim_start_matches(' ');
        head.starts_with("```") || head.starts_with("~~~")
    })
}

/// Where `family`'s words are in the text `layer` parses, near `range` (from
/// [`LOOK_BEHIND`] before it: a word comes before its span), in increasing order.
fn words_in(
    layer: &Layer,
    family: Family,
    text: &Rope,
    range: &Range<usize>,
) -> Vec<(usize, &'static str)> {
    // On character boundaries: a window that starts inside a character would be read
    // with a replacement character, and every offset after it would be off.
    let window = text.floor_char_boundary(range.start.saturating_sub(LOOK_BEHIND))
        ..text.floor_char_boundary(range.end.min(text.len()));
    let pieces: Vec<Range<usize>> = if layer.ranges.is_empty() {
        vec![layer.span.clone()]
    } else {
        layer
            .ranges
            .iter()
            .map(|r| r.start_byte..r.end_byte)
            .collect()
    };
    let mut hits = Vec::new();
    for piece in pieces {
        let piece = piece.start.max(window.start)..piece.end.min(window.end);
        if piece.start >= piece.end {
            continue;
        }
        let Some(source) = text_in(text, piece.clone(), usize::MAX) else {
            continue;
        };
        // HTML attribute names are matched in any case.
        let haystack = if family == Family::Html {
            source.to_ascii_lowercase()
        } else {
            source
        };
        for word in family.words() {
            hits.extend(
                haystack
                    .match_indices(word)
                    .map(|(at, _)| (piece.start + at, *word)),
            );
        }
    }
    hits.sort_unstable();
    hits
}

/// The span of a captured node: its text without quotes (`"./a"`) or angle brackets
/// (`<./a b.md>`), if what it names can be a link of `kind`.
fn span_of(text: &Rope, node: Range<usize>, kind: LinkKind) -> Option<LinkSpan> {
    let raw = text_in(text, node.clone(), MAX_TARGET + 2)?;
    let (open, close) = match raw.as_bytes() {
        [b'"', .., b'"'] | [b'\'', .., b'\''] | [b'<', .., b'>'] if raw.len() > 1 => (1, 1),
        // An unterminated string still being typed.
        [b'"' | b'\'', ..] => (1, 0),
        _ => (0, 0),
    };
    let range = node.start + open..node.end - close;
    let target = raw.get(open..raw.len() - close)?.to_string();
    let kind = classify(kind, &target)?;
    Some(LinkSpan {
        range,
        kind,
        target,
    })
}

/// What `target`, found as a `kind`, is: a web address whatever it was found as, nothing
/// for an empty one, another scheme (`data:`, `mailto:`, `javascript:`) or a template;
/// a `#fragment` only in Markdown (a heading of the file).
fn classify(kind: LinkKind, target: &str) -> Option<LinkKind> {
    let trimmed = target.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_TARGET {
        return None;
    }
    if is_web_address(trimmed) {
        return Some(LinkKind::Web);
    }
    if kind == LinkKind::Module {
        // `node:fs` is a module of Node's own, not a scheme.
        return Some(kind);
    }
    if has_scheme(trimmed) || ["{{", "${", "<?", "{%"].iter().any(|t| trimmed.contains(t)) {
        return None;
    }
    if trimmed.starts_with('#') && kind != LinkKind::Markdown {
        return None;
    }
    Some(kind)
}

fn is_web_address(text: &str) -> bool {
    let lower = text.get(..8).unwrap_or(text).to_ascii_lowercase();
    ["https://", "http://"]
        .iter()
        .any(|scheme| lower.starts_with(scheme) && text.len() > scheme.len())
}

/// Whether `text` starts with a URL scheme (`mailto:`, `data:`). One letter before the
/// colon is a Windows drive, not a scheme.
fn has_scheme(text: &str) -> bool {
    let Some(colon) = text.find(':') else {
        return false;
    };
    let name = &text[..colon];
    name.len() > 1
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// The `http://` and `https://` addresses that start in `range` of `text`, in order. An
/// address ends at a space or a character an address does not carry (a quote, `<`, `>`),
/// without trailing punctuation and without a closing bracket it did not open: the
/// terminal's rule (DESIGN.md, Terminal links).
///
/// ```
/// use glint_syntax::{Rope, web_addresses};
///
/// let text = Rope::from_str("// see https://tryglint.dev/docs.\n");
/// let found = web_addresses(&text, 0..text.len());
/// assert_eq!(found[0].target, "https://tryglint.dev/docs");
/// ```
pub fn web_addresses(text: &Rope, range: Range<usize>) -> Vec<LinkSpan> {
    let end = text.floor_char_boundary(range.end.min(text.len()));
    let start = text.floor_char_boundary(range.start.min(end));
    // An address that starts in the range may run past its end.
    let read_end = text.floor_char_boundary((end + MAX_TARGET).min(text.len()));
    let Some(source) = text_in(text, start..read_end, usize::MAX) else {
        return Vec::new();
    };
    let bytes = source.as_bytes();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(found) = source[from..].find("http") {
        let at = from + found;
        from = at + 4;
        if start + at >= end {
            break;
        }
        let rest = &source[at..];
        let scheme = if rest.starts_with("https://") {
            8
        } else if rest.starts_with("http://") {
            7
        } else {
            continue;
        };
        // `xhttp://` is not an address: it starts at a word's start.
        if at > 0 && (bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_') {
            continue;
        }
        let len = address_len(rest);
        if len <= scheme {
            continue;
        }
        out.push(LinkSpan {
            range: start + at..start + at + len,
            kind: LinkKind::Web,
            target: rest[..len].to_string(),
        });
        from = at + len;
    }
    out
}

/// How many bytes of `text` (which starts with a scheme) belong to the address.
fn address_len(text: &str) -> usize {
    let mut end = text
        .char_indices()
        .find(|&(at, ch)| {
            at >= MAX_TARGET
                || ch.is_whitespace()
                || ch.is_control()
                || matches!(
                    ch,
                    '<' | '>' | '"' | '\'' | '`' | '{' | '}' | '|' | '\\' | '^'
                )
        })
        .map_or(text.len(), |(at, _)| at);
    loop {
        let head = &text[..end];
        let Some(last) = head.chars().last() else {
            return 0;
        };
        let unbalanced = |open: char, close: char| {
            last == close
                && head.chars().filter(|&c| c == open).count()
                    < head.chars().filter(|&c| c == close).count()
        };
        if matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | '*')
            || unbalanced('(', ')')
            || unbalanced('[', ']')
        {
            end -= last.len_utf8();
        } else {
            return end;
        }
    }
}

/// `syntax` spans (sorted) with the `web` addresses that overlap none of them, in order.
fn merge(syntax: Vec<LinkSpan>, web: Vec<LinkSpan>) -> Vec<LinkSpan> {
    let overlaps = |a: &Range<usize>, b: &Range<usize>| a.start < b.end && b.start < a.end;
    let mut out: Vec<LinkSpan> = web
        .into_iter()
        .filter(|address| !syntax.iter().any(|s| overlaps(&s.range, &address.range)))
        .collect();
    out.extend(syntax);
    out.sort_by_key(|span| (span.range.start, span.range.end));
    out
}
