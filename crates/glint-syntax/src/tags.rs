//! Matching tags: the opening and closing tag names of the element at a position, in
//! HTML, XML, Vue templates, Svelte and JSX, also inside injected layers of those files
//! and of PHP (its HTML). Other files have none, Markdown's raw HTML included.

use std::ops::Range;

use ropey::Rope;
use tree_sitter::Node;

use crate::grammar::GrammarId;
use crate::syntax::{Layer, SyntaxTree};
use crate::text::text_in;

/// Longest tag name compared by text (a JSX name such as `Foo.Bar.Baz`).
const MAX_NAME: usize = 1024;

/// The names of an element's opening and closing tags.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TagPair {
    /// Byte range of the opening tag's name (`div` in `<div class="a">`, `Foo.Bar` in
    /// `<Foo.Bar>`).
    pub open: Range<usize>,
    /// Byte range of the closing tag's name (`div` in `</div>`).
    pub close: Range<usize>,
}

/// How a grammar spells elements and tags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Markup {
    /// HTML, Vue templates and Svelte: `element` → `start_tag` / `end_tag` → `tag_name`.
    Html,
    /// XML: `element` → `STag` / `ETag` → `Name`.
    Xml,
    /// JSX: `jsx_element` → fields `open_tag` / `close_tag` → field `name`.
    Jsx,
}

impl Markup {
    fn of(grammar: GrammarId) -> Option<Self> {
        match grammar {
            GrammarId::Html | GrammarId::Vue | GrammarId::Svelte => Some(Self::Html),
            GrammarId::Xml => Some(Self::Xml),
            GrammarId::JavaScript | GrammarId::Tsx => Some(Self::Jsx),
            _ => None,
        }
    }

    /// Nodes that hold the content between two tags: an offset inside one (and not in a
    /// nested tag) is in the content, which has no pair.
    fn is_element(self, kind: &str) -> bool {
        match self {
            // `<script>` and `<style>` are elements of their own kind in the HTML grammars.
            Self::Html => matches!(kind, "element" | "script_element" | "style_element"),
            Self::Xml => kind == "element",
            Self::Jsx => kind == "jsx_element",
        }
    }

    fn is_opening(self, kind: &str) -> bool {
        match self {
            Self::Html => kind == "start_tag",
            Self::Xml => kind == "STag",
            Self::Jsx => kind == "jsx_opening_element",
        }
    }

    fn is_closing(self, kind: &str) -> bool {
        match self {
            Self::Html => kind == "end_tag",
            Self::Xml => kind == "ETag",
            Self::Jsx => kind == "jsx_closing_element",
        }
    }

    /// Tags that stand alone (`<br/>`, `<e/>`, `<Foo />`): no pair.
    fn is_self_closing(self, kind: &str) -> bool {
        match self {
            Self::Html => kind == "self_closing_tag",
            Self::Xml => kind == "EmptyElemTag",
            Self::Jsx => kind == "jsx_self_closing_element",
        }
    }

    /// The name of an opening or closing tag. A JSX fragment's tags have none.
    fn name(self, tag: Node<'_>) -> Option<Range<usize>> {
        let name = match self {
            Self::Html => named_child_of_kind(tag, "tag_name"),
            Self::Xml => named_child_of_kind(tag, "Name"),
            // The whole name: an identifier, `Foo.Bar` or `svg:rect`.
            Self::Jsx => tag.child_by_field_name("name"),
        }?;
        (!name.is_missing() && name.start_byte() < name.end_byte()).then(|| name.byte_range())
    }

    /// The opening and closing tags of `element` (`None` without a closing tag). A tag
    /// with a syntax error does not pair: a tag still being typed (`<b` with no `>` yet)
    /// is joined by tree-sitter's error recovery to the next element's closing tag, and
    /// renaming that one would edit code the person never touched.
    fn tags(self, element: Node<'_>) -> Option<(Node<'_>, Node<'_>)> {
        let (open, close) = if self == Self::Jsx {
            (
                element.child_by_field_name("open_tag")?,
                element.child_by_field_name("close_tag")?,
            )
        } else {
            let count = u32::try_from(element.child_count()).ok()?;
            let first = element.child(0)?;
            let last = element.child(count.checked_sub(1)?)?;
            if !self.is_opening(first.kind()) || !self.is_closing(last.kind()) {
                return None;
            }
            (first, last)
        };
        let broken = |tag: Node<'_>| tag.is_missing() || tag.has_error();
        (!broken(open) && !broken(close)).then_some((open, close))
    }
}

fn named_child_of_kind<'tree>(node: Node<'tree>, kind: &str) -> Option<Node<'tree>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .find(|child| child.kind() == kind)
}

impl SyntaxTree {
    /// The tag names of the element whose opening or closing tag holds `offset`, from
    /// `<` to `>` inclusive (on the name, an attribute, or touching a bracket), in HTML,
    /// XML, Vue, Svelte and JSX files, and the HTML of a PHP file. The innermost layer at
    /// `offset` answers (the HTML of a PHP file, a Vue template), else the layers around
    /// it (a Vue directive's value is JavaScript inside a tag).
    ///
    /// `None` in an element's content, for an element without a closing tag (unclosed or
    /// void: `<br>`), for a self-closing tag (`<Foo />`), for a JSX fragment (`<>`), for a
    /// tag with a syntax error (one still being typed), and in files of other languages
    /// (Markdown's HTML included). Nested elements of the same name pair by the tree, not
    /// by text.
    ///
    /// `text` is the text the tree was parsed or edited to: JSX names are compared whole
    /// by it, since the grammar pairs a `<Button>` still being typed with the `</Box>` of
    /// the element around it (the HTML and XML grammars compare names themselves).
    ///
    /// ```
    /// use glint_syntax::{LanguageId, Rope, SyntaxTree};
    ///
    /// let text = Rope::from_str("<div class=\"a\">text</div>");
    /// let tree = SyntaxTree::parse(LanguageId::Html, &text).unwrap();
    /// let pair = tree.tag_pair(&text, 7).unwrap(); // on `class`
    /// assert_eq!((pair.open, pair.close), (1..4, 21..24));
    /// assert_eq!(tree.tag_pair(&text, 17), None); // in `text`
    /// ```
    pub fn tag_pair(&self, text: &Rope, offset: usize) -> Option<TagPair> {
        // Only files of a markup language, and PHP for its HTML: "in a file of another language,
        // nothing changes", so Markdown's HTML has no pair.
        if Markup::of(self.root.grammar).is_none() && self.root.grammar != GrammarId::Php {
            return None;
        }
        // The character after the caret first, then the one before it: a caret right
        // after `>` still touches its tag, as a caret after a bracket does.
        let candidates = [Some(offset), offset.checked_sub(1)];
        for at in candidates.into_iter().flatten() {
            let mut layers = Vec::new();
            layers_containing(&self.root, at, &mut layers);
            for layer in layers.iter().rev() {
                let Some(markup) = Markup::of(layer.grammar) else {
                    continue;
                };
                match tag_at(layer, markup, text, at) {
                    Lookup::Pair(pair) => return Some(pair),
                    // Content, a lone tag or a fragment: this position has no pair, and an
                    // outer layer cannot have one either (it would be in its content).
                    Lookup::NoPair => break,
                    Lookup::NotATag => {}
                }
            }
        }
        None
    }
}

/// Every layer whose included text holds the byte at `at`, outermost first.
fn layers_containing<'a>(root: &'a Layer, at: usize, out: &mut Vec<&'a Layer>) {
    let mut layer = root;
    out.push(layer);
    'descend: loop {
        for child in &layer.children {
            if child.span.start > at {
                break;
            }
            if child.contains(at) && child.span.end > at {
                layer = child;
                out.push(layer);
                continue 'descend;
            }
        }
        return;
    }
}

enum Lookup {
    Pair(TagPair),
    /// In a tag or content of this layer that has no pair.
    NoPair,
    /// Not in markup of this layer at all (a script, a directive's value).
    NotATag,
}

/// The pair of the tag holding the byte at `at` in `layer`.
fn tag_at(layer: &Layer, markup: Markup, text: &Rope, at: usize) -> Lookup {
    let root = layer.root_node();
    let Some(mut node) = root.descendant_for_byte_range(at, at.saturating_add(1)) else {
        return Lookup::NotATag;
    };
    loop {
        let kind = node.kind();
        if markup.is_self_closing(kind) {
            return Lookup::NoPair;
        }
        if markup.is_opening(kind) || markup.is_closing(kind) {
            let Some(element) = node.parent().filter(|e| markup.is_element(e.kind())) else {
                return Lookup::NoPair;
            };
            return match pair_of(markup, element, text) {
                Some(pair) => Lookup::Pair(pair),
                None => Lookup::NoPair,
            };
        }
        if markup.is_element(kind) {
            return Lookup::NoPair;
        }
        match node.parent() {
            Some(parent) => node = parent,
            None => return Lookup::NotATag,
        }
    }
}

fn pair_of(markup: Markup, element: Node<'_>, text: &Rope) -> Option<TagPair> {
    let (open, close) = markup.tags(element)?;
    let pair = TagPair {
        open: markup.name(open)?,
        close: markup.name(close)?,
    };
    if markup == Markup::Jsx {
        let name = |range: &Range<usize>| text_in(text, range.clone(), MAX_NAME);
        if name(&pair.open)? != name(&pair.close)? {
            return None;
        }
    }
    Some(pair)
}
