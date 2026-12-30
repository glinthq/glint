//! Shared helpers for the integration tests.

use std::ops::Range;
use std::path::Path;

use glint_syntax::{HighlightKind, LanguageId as L, Rope, SyntaxTree, fill_gaps};
use proptest::prelude::*;

/// Every language that has a grammar (the others cannot be parsed).
pub fn languages_with_grammar() -> Vec<L> {
    let mut languages = L::ALL.to_vec();
    languages.retain(|language| language.has_grammar());
    languages
}

/// Parses `source` as `language`.
pub fn parse(language: L, source: &str) -> (Rope, SyntaxTree) {
    let rope = Rope::from_str(source);
    let tree = SyntaxTree::parse(language, &rope).expect("parse");
    (rope, tree)
}

/// The sample file of `language` (what is in it: `samples.rs`).
pub fn sample_file(language: L) -> String {
    // These have the grammar of another language, and its sample.
    let id = match language {
        L::JavaScriptReact => L::JavaScript,
        L::TerraformVars | L::Hcl => L::Terraform,
        L::ObjectiveCpp => L::ObjectiveC,
        L::Xsl => L::Xml,
        language => language,
    }
    .as_str();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/samples/{id}.txt"));
    std::fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("{language} has no sample {id}.txt: {error}"))
}

/// A page or less of `language`: the first text of its sample file.
pub fn sample(language: L) -> String {
    let file = sample_file(language);
    file.split("~~~ ").next().unwrap_or_default().to_owned()
}

/// A text with marks in it, taken apart: `ˇ` marks a place, `«…»` a range.
pub struct Marked {
    pub text: String,
    pub places: Vec<usize>,
    pub ranges: Vec<Range<usize>>,
}

pub fn marked(source: &str) -> Marked {
    let (mut text, mut places, mut ranges) = (String::new(), Vec::new(), Vec::new());
    for char in source.chars() {
        match char {
            'ˇ' => places.push(text.len()),
            '«' => ranges.push(text.len()..text.len()),
            '»' => ranges.last_mut().expect("« before »").end = text.len(),
            char => text.push(char),
        }
    }
    Marked {
        text,
        places,
        ranges,
    }
}

/// The color of every byte of the text.
pub fn colors(tree: &SyntaxTree, rope: &Rope) -> Vec<HighlightKind> {
    let mut colors = vec![HighlightKind::Text; rope.len()];
    for span in tree.highlights(rope, 0..rope.len()) {
        colors[span.range].fill(span.kind);
    }
    colors
}

/// The color of every byte in `range`, from spans as the editor needs them: in order, without
/// overlap, none of them empty, two of one color in a row, or half a character.
pub fn colors_in(rope: &Rope, tree: &SyntaxTree, range: Range<usize>) -> Vec<HighlightKind> {
    let spans = tree.highlights(rope, range.clone());
    let runs = fill_gaps(range.clone(), &spans);
    let colored = runs.iter().filter(|run| run.kind != HighlightKind::Text);
    assert!(colored.eq(&spans), "{range:?}: {spans:?}");
    assert!(
        runs.windows(2).all(|two| two[0].kind != two[1].kind),
        "{range:?}: {spans:?}"
    );
    let (mut at, mut colors) = (range.start, Vec::new());
    for run in &runs {
        assert!(run.range.start == at && at < run.range.end, "{runs:?}");
        assert!(rope.is_char_boundary(at), "{range:?}: {spans:?}");
        at = run.range.end;
        colors.resize(at - range.start, run.kind);
    }
    assert_eq!(at, range.end, "{range:?}: {spans:?}");
    colors
}

/// Asks everything the editor asks about a selection, which may lie outside of the text: it can
/// come from before an edit. The answers lie in the text.
pub fn ask(rope: &Rope, tree: &SyntaxTree, range: Range<usize>) {
    let mut answers = Vec::new();
    for offset in [range.start, range.end] {
        tree.language_at(offset);
        tree.scope_at(rope, offset);
        let brackets = tree.matching_bracket(offset);
        answers.extend(
            brackets
                .into_iter()
                .flat_map(|pair| [pair.open, pair.close]),
        );
        let tags = tree.tag_pair(rope, offset);
        answers.extend(tags.into_iter().flat_map(|pair| [pair.open, pair.close]));
        answers.extend(tree.symbols_at(rope, offset).into_iter().map(|s| s.range));
    }
    answers.extend(tree.links(rope, range.clone()).into_iter().map(|l| l.range));
    let inside = |inner: &Range<usize>, outer: &Range<usize>| {
        inner != outer && outer.start <= inner.start && inner.end <= outer.end
    };
    if let Some(wider) = tree.expand_selection(range.clone()) {
        assert!(inside(&range, &wider), "{wider:?} around {range:?}");
        answers.push(wider);
    }
    if let Some(inner) = tree.shrink_selection(range.clone()) {
        assert!(inside(&inner, &range), "{inner:?} in {range:?}");
        answers.push(inner);
    }
    for answer in answers {
        assert!(
            answer.start <= answer.end && answer.end <= rope.len(),
            "{answer:?} for {range:?}"
        );
    }
    let len = rope.len();
    colors_in(rope, tree, range.start.min(len)..range.end.min(len));
}

/// The byte `share` (0–1) of the way through `len` bytes.
// A float cast stops at the ends of `usize`, and a share is never negative.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn part_of(len: usize, share: f64) -> usize {
    (len as f64 * share) as usize
}

/// Random text: pieces of code in many languages, so that much of it nearly parses.
pub fn pieces(count: Range<usize>) -> impl Strategy<Value = String> {
    let piece = prop::sample::select(vec![
        "a",
        "Foo",
        "_1",
        "1",
        "2.5",
        " ",
        "  ",
        "\n",
        "\n\n",
        "\r\n",
        "\t",
        "{",
        "}",
        "(",
        ")",
        "[",
        "]",
        "<",
        ">",
        "\"",
        "'",
        "`",
        "\"s\"",
        "'c'",
        "`t`",
        "\"\"\"",
        "/",
        "*",
        "**",
        "#",
        "-",
        "--",
        "- ",
        "> ",
        ":",
        "::",
        ";",
        ",",
        ".",
        "=",
        "+",
        "!",
        "\\",
        "$",
        "$x",
        "${",
        "é",
        "😀",
        "//",
        "//c\n",
        "/*",
        "*/",
        "/*b*/",
        "<!--",
        "-->",
        "<b>",
        "<div>",
        "</div>",
        "```rust\n",
        "```\n",
        "fn ",
        "def ",
        "func ",
        "let ",
        "if ",
        "return ",
        "println!(",
        "vec![",
    ]);
    prop::collection::vec(piece, count).prop_map(|pieces| pieces.concat())
}
