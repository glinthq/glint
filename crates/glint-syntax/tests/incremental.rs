//! A tree kept through edits ends as a fresh parse of the text: the same nodes, the same layers
//! of injected languages, the same colors.

use std::ops::Range;
use std::time::Duration;

use glint_syntax::{
    HighlightKind, LanguageId as L, ParseControl, ParseError, Rope, SyntaxTree, TextEdit,
};
use proptest::prelude::*;
use tree_sitter::Node;

use crate::common::{self, ask, part_of, pieces, sample};

/// A document and its tree, edited and parsed again as the editor does it.
#[derive(Clone)]
struct Edited {
    rope: Rope,
    tree: SyntaxTree,
}

impl Edited {
    fn new(language: L, text: &str) -> Self {
        let (rope, tree) = common::parse(language, text);
        Self { rope, tree }
    }

    fn edit(&mut self, range: Range<usize>, text: &str) {
        let edit = TextEdit::replace(&self.rope, range.clone(), text);
        self.rope.remove(range.clone());
        self.rope.insert(range.start, text);
        self.tree.edit(&[edit]);
    }

    fn reparse(&mut self, control: &ParseControl) -> Result<(), ParseError> {
        let outcome = self.tree.reparse_with(&self.rope, control);
        assert_eq!(self.tree.is_stale(), outcome.is_err());
        outcome
    }

    /// How often a reparse looks at its limits until it is through: a time that is the same on
    /// every machine. One look goes to each small layer, the first ones to the document's own tree,
    /// which is parsed whole or not at all.
    fn looks(&self) -> usize {
        let control = ParseControl::new();
        let mut tree = self.tree.clone();
        tree.reparse_with(&self.rope, &control).expect("no limit");
        usize::MAX - control.looks_left()
    }

    /// Compares with a fresh parse. In text with errors tree-sitter may come out elsewhere by way
    /// of the old tree: `false` then.
    fn is_fresh(&self) -> bool {
        let language = self.tree.language();
        let (_, fresh) = common::parse(language, &self.rope.to_string());
        let same_colors =
            || common::colors(&self.tree, &self.rope) == common::colors(&fresh, &self.rope);
        if nodes(&self.tree) != nodes(&fresh) {
            // tree-sitter-perl hangs a comment after a block on another parent when it parses
            // again, as plain tree-sitter does. The tokens are the same.
            let moved = || leaves(&self.tree) == leaves(&fresh) && same_colors();
            assert!(
                fresh.tree().root_node().has_error() || language == L::Perl && moved(),
                "not the tree of a fresh parse:\n{:?}",
                self.rope
            );
            return false;
        }
        // What lies in a text follows from its tree: as long as the trees agree, the layers do.
        let layers = |tree: &SyntaxTree| {
            let layers = tree.injections().into_iter().zip(tree.injection_trees());
            layers.collect::<Vec<_>>().into_iter().peekable()
        };
        let (mut ours, mut theirs) = (layers(&self.tree), layers(&fresh));
        let mut same = true;
        loop {
            let (our, their) = (ours.next(), theirs.next());
            assert_eq!(
                our.as_ref().map(|(layer, _)| layer),
                their.as_ref().map(|(layer, _)| layer),
                "not the layers of a fresh parse:\n{:?}",
                self.rope
            );
            let (Some(((depth, ..), our)), Some((_, their))) = (our, their) else {
                break;
            };
            if our != their {
                let (tree, error) = their;
                assert!(error, "{our:?} is not {tree}:\n{:?}", self.rope);
                same = false;
                for rest in [&mut ours, &mut theirs] {
                    while rest.next_if(|((deeper, ..), _)| *deeper > depth).is_some() {}
                }
            }
        }
        assert!(!same || same_colors(), "other colors:\n{:?}", self.rope);
        same
    }
}

/// Every node of the document's own tree that `keep` takes, in order.
fn walk<T>(tree: &SyntaxTree, keep: impl Fn(Node<'_>) -> Option<T>) -> Vec<T> {
    let mut kept = Vec::new();
    let mut cursor = tree.tree().walk();
    loop {
        kept.extend(keep(cursor.node()));
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return kept;
            }
        }
    }
}

/// `to_sexp` would leave out the tokens without a name, which error recovery splits and joins.
fn nodes(tree: &SyntaxTree) -> Vec<(u16, Range<usize>, bool, bool)> {
    walk(tree, |node| {
        let (error, missing) = (node.is_error(), node.is_missing());
        Some((node.kind_id(), node.byte_range(), error, missing))
    })
}

fn leaves(tree: &SyntaxTree) -> Vec<(u16, Range<usize>)> {
    let leaf = |node: Node<'_>| node.child_count() == 0;
    walk(tree, |node| {
        leaf(node).then(|| (node.kind_id(), node.byte_range()))
    })
}

/// An edit written into the text around it, `«old→new»`: the text before it, the place of `old`
/// in that text, and `new`.
fn written_edit(source: &str) -> (String, Range<usize>, &str) {
    let (before, rest) = source.split_once('«').expect("« of an edit");
    let (old, rest) = rest.split_once('→').expect("→ of an edit");
    let (new, after) = rest.split_once('»').expect("» of an edit");
    let range = before.len()..before.len() + old.len();
    ([before, old, after].concat(), range, new)
}

/// The languages in a text after an edit.
#[test]
fn edits_keep_and_replace_injected_layers() {
    for (language, source, want) in [
        // Another language for code that is not touched itself; an unknown one and none.
        (
            L::Markdown,
            "```«rust→python»\nfn main() {}\n```\n\ntext *em*\n",
            "python markdown_inline",
        ),
        (L::Markdown, "```«→(»rust\nfn main() {}\n```\n", ""),
        (L::Markdown, "```«rust→»\nfn main() {}\n```\n", ""),
        // What is typed at the end of a paragraph is in its layer. The last one's ends with the
        // text.
        (
            L::Markdown,
            "one«→ *two*»\n\nthree *four*",
            "markdown_inline markdown_inline",
        ),
        // Rust in the fence, and in the macro in the fence.
        (
            L::Markdown,
            "```rust\nfn main() {\n    let x = «1→vec![2]»;\n}\n```\n",
            "rust >rust",
        ),
        // A template's text is one layer in pieces. When its tag was renamed, or one of the
        // templates in it was edited, the others were dropped: the layer claimed their place.
        (
            L::JavaScript,
            "const a = html`<p>${x}<«→\n\n»/p>`;\n",
            "html",
        ),
        (
            L::JavaScript,
            "const a = «x→css»`a{${html`<b>c</b>`}}`;\n",
            "css html",
        ),
        (
            L::JavaScript,
            "const a = «x→html»`<i>${css`a{}`}</i>`;\n",
            "html css",
        ),
        (
            L::JavaScript,
            "const a = foo`${css`a{«→ »}`} ${css`b{}`}`;\n",
            "css css",
        ),
        (
            L::JavaScript,
            "const a = html`<i«→ »>${css`a{}`}</i>${css`b{}`}`;\n",
            "html css css",
        ),
        // The HTML around PHP code is one layer over the whole file, but claims only its own
        // text: the SQL was dropped when something was typed before the code.
        (
            L::Php,
            "«→b»a<?php $q = <<<SQL\nSELECT 1\nSQL;\n?>\n<p>x</p>\n",
            "html sql",
        ),
    ] {
        let (text, range, typed) = written_edit(source);
        let mut edited = Edited::new(language, &text);
        edited.edit(range, typed);
        edited.reparse(&ParseControl::new()).expect("no limit");
        let layer = |(depth, name, _): &(usize, &str, _)| ">".repeat(depth - 1) + name;
        let got: Vec<String> = edited.tree.injections().iter().map(layer).collect();
        assert_eq!(got.join(" "), want, "{source}");
        assert!(edited.is_fresh(), "{source}");
    }
    // A layer is the text in its language alone: not the marks between the lines of a quote.
    let text = "> one *two*\n> three\n\nfour\n";
    let tree = SyntaxTree::parse(L::Markdown, &Rope::from_str(text)).expect("no limit");
    let pieces = tree.injections().into_iter().flat_map(|layer| layer.2);
    let pieces: Vec<&str> = pieces.map(|piece| &text[piece]).collect();
    assert_eq!(pieces, ["one *two*\n", "three", "four"]);
}

/// A reparse on the UI thread has a few milliseconds. What an attempt finished stays, so that a
/// few of them get through a long document, and until then the old colors stay on their words.
#[test]
fn timeouts_during_injection_refresh_converge() {
    let page = "para *x*\n\n```rust\nfn f() { v!(1); }\n```\n\n".repeat(400);
    let mut edited = Edited::new(L::Markdown, &page);
    // Every code layer has to be replaced.
    for (fence, _) in page.rmatch_indices("rust") {
        edited.edit(fence..fence + "rust".len(), "python");
    }
    let last = edited.rope.to_string().rfind("*x*").expect("a paragraph") + 1;
    let color = |edited: &Edited| common::colors(&edited.tree, &edited.rope)[last];
    assert_eq!(color(&edited), HighlightKind::Emphasis);
    let no_time = ParseControl::new().timeout(Duration::ZERO);
    assert_eq!(edited.reparse(&no_time), Err(ParseError::TimedOut));

    let mut looks = edited.looks() - 350;
    let mut attempts = 1;
    while edited.reparse(&ParseControl::new().looks(looks)).is_err() {
        assert_eq!(color(&edited), HighlightKind::Emphasis);
        looks = 50;
        attempts += 1;
        assert!(attempts <= 16, "the attempts make no progress");
    }
    assert!(attempts > 1, "nothing was interrupted");
    assert!(edited.is_fresh());
}

/// What the random tests below found, made short, and whether the text has no errors by the end,
/// so that the tree must be a fresh one. An edit is made at the first place that reads like it.
#[test]
fn edits_the_random_tests_found() {
    let templates = "const x = html`<b>${1}</b>`;\n".repeat(80);
    let script = format!("<script>\n/*\n{templates}/**/\n</script>\n");
    let cases: [(L, &str, &[&str], bool); 5] = [
        // The reparse takes ` $x + 1` from the old tree and comes to the space before `}` in
        // another state than a fresh parse. The scanner looked for `--` in one state only, skipped
        // the space on its way and put the end of the statement after it (vendor/README.md).
        (
            L::PowerShell,
            "function Get-A($x) { return $x + 1 }\nfunction Get-B($x) { return $x + 1 }\n",
            &["{ return«→#» $x", "{ «→>»return"],
            true,
        ),
        // Without the line break the next line is in the comment, which a fresh parse hangs on the
        // block before it.
        (
            L::Perl,
            "sub f { return 1; }\n# c\nsub g { return 2; }\n",
            &["# c«\n→»"],
            false,
        ),
        // The HTML is in six pieces: only the one with the typed text was left.
        (L::Php, PHP_TEMPLATE, &["«→ ?>»<?php $items"], true),
        // The time runs out when the SQL between its pieces is kept already: the HTML waits, too.
        (
            L::Php,
            "a<?php $q = <<<SQL\nSELECT 1\nSQL;\n?>\n<p>x</p>\n",
            &["«→b»a<?php"],
            true,
        ),
        // The script is long enough to be parsed with its old tree. What changed in it was
        // forgotten when the time ran out among its templates, and the rest of them had no layer.
        (L::Html, &script, &["/*«→*/»\n"], true),
    ];
    for (language, text, edits, fresh) in cases {
        let mut edited = Edited::new(language, text);
        for edit in edits {
            let (place, range, typed) = written_edit(edit);
            let text = edited.rope.to_string();
            let start = text.find(&place).expect("the place of the edit");
            edited.edit(start + range.start..start + range.end, typed);
            // Wherever the time runs out, the reparse after it comes to the same tree.
            let looks = edited.looks();
            for too_few in (0..looks).rev().step_by(looks.div_ceil(8)) {
                let mut stopped = edited.clone();
                let control = ParseControl::new().looks(too_few);
                assert_eq!(stopped.reparse(&control), Err(ParseError::TimedOut));
                stopped.reparse(&ParseControl::new()).expect("no limit");
                stopped.is_fresh();
            }
            edited.reparse(&ParseControl::new()).expect("no limit");
        }
        assert_eq!(edited.is_fresh(), fresh, "{language}: {}", edited.rope);
    }
}

/// A PHP template with code inside elements and attributes.
const PHP_TEMPLATE: &str = "<?php $items = [1, 2]; ?>\n<ul class=\"<?= $c ?>\">\n<?php foreach ($items as $i): ?>\n  <li><?= $i ?></li>\n<?php endforeach; ?>\n</ul>\n<script>let a = 1;</script>\n<p>text <b>bold</b></p>\n";

/// Where an edit is, as a share of the text, how many bytes go, what is typed, and how often the
/// reparse after it may look at its limit.
type Edit = (f64, usize, String, usize);

/// Every other reparse gets through; the rest stop somewhere, many before they begin.
fn edits(typed: impl Strategy<Value = String>) -> impl Strategy<Value = Vec<Edit>> {
    let looks = prop_oneof![Just(usize::MAX), 0..16usize];
    prop::collection::vec((0.0..=1.0, 0..12usize, typed, looks), 1..8)
}

fn play(language: L, text: &str, edits: &[Edit]) {
    let mut edited = Edited::new(language, text);
    for (share, delete, typed, looks) in edits {
        let len = edited.rope.len();
        let start = edited.rope.floor_char_boundary(part_of(len, *share));
        let end = edited.rope.floor_char_boundary((start + delete).min(len));
        edited.edit(start..end, typed);
        edited.reparse(&ParseControl::new().looks(*looks)).ok();
    }
    edited.reparse(&ParseControl::new()).expect("no limit");
    edited.is_fresh();
    let Edited { rope, tree } = &edited;
    for (share, len, ..) in edits {
        let start = part_of(rope.len(), *share);
        let end = rope.floor_char_boundary((start + len).min(rope.len()));
        ask(rope, tree, rope.floor_char_boundary(start)..end);
    }
    tree.outline(rope);
    tree.folding_ranges();
}

/// The sample of `language` some times over. The script in the HTML one is long, so that its
/// layer is parsed again with its old tree, and it has layers of its own.
fn document(language: L, times: usize) -> String {
    let text = sample(language);
    if language == L::Html {
        let line = "const x = html`<b>${1}</b>`;\n";
        return text.replacen("const x = 1;", &line.repeat(80 * times), 1);
    }
    text.repeat(times)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn every_language_survives_random_edits(
        language in prop_oneof![
            prop::sample::select(common::languages_with_grammar()),
            // Those with others inside.
            prop::sample::select(vec![L::Html, L::JavaScript, L::Markdown, L::Rust, L::Vue]),
        ],
        times in prop_oneof![Just(1), 2..12usize],
        edits in edits(pieces(0..5)),
    ) {
        play(language, &document(language, times), &edits);
    }

    /// The HTML of a template is one layer over all the text between the PHP code, made again from
    /// its old pieces and the edited text.
    #[test]
    fn php_templates_survive_random_edits(
        edits in edits(
            prop::collection::vec(
                prop::sample::select(vec![
                    "a", " ", "\n", "<?php ", " ?>", "<?= $x ?>", "?>", "<?", "<p>", "</p>", "<",
                    ">", "/", "\"", "=", "$", ";", "<!--", "-->", "<script>", "</script>", "{", "}",
                ]),
                0..4,
            )
            .prop_map(|pieces| pieces.concat()),
        ),
    ) {
        play(L::Php, PHP_TEMPLATE, &edits);
    }
}
