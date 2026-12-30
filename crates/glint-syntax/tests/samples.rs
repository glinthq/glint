//! A text in every language: `samples/<VS Code's language id>.txt`. Under a text stand
//!
//! - `~~~ colors`: a [`HighlightKind`] a line and tokens that have it, two spaces apart. A token is
//!   the first place in the text that reads so; `fn «helper»` is the `helper` after a `fn`.
//! - `~~~ outline`: a [`SymbolKind`](glint_syntax::SymbolKind) and a name a line, two spaces of
//!   indent a level.
//!
//! `~~~ text` begins one more text of the language. A line `# …` in a list is a note.

use std::fmt::Write as _;

use glint_syntax::{HighlightKind, LanguageId as L, Rope, Symbol, SyntaxTree};

use crate::common;

/// A grammar without a sample fails here too.
#[test]
fn every_language_colors_and_outlines_its_sample() {
    let mut wrong = String::new();
    for language in common::languages_with_grammar() {
        let samples = common::sample_file(language);
        assert!(
            samples.contains("~~~ outline\n"),
            "{language}: which outline?"
        );
        for sample in samples.split("~~~ text\n") {
            let text = sample.split("~~~ ").next().unwrap_or_default();
            let (rope, tree) = common::parse(language, text);
            if tree.tree().root_node().has_error() && !BORROWED.contains(&language) {
                writeln!(wrong, "{language}: a syntax error in\n{text}").unwrap();
            }
            let colors = common::colors(&tree, &rope);
            for line in list(sample, "colors").unwrap_or_default() {
                let (kind, tokens) = line.split_once("  ").expect("a kind and its tokens");
                for token in tokens.split("  ").map(str::trim).filter(|t| !t.is_empty()) {
                    let token = common::marked(token);
                    let got = kinds(&colors, text, &token);
                    if got != kind {
                        writeln!(wrong, "{language}: `{}` is {got}, not {kind}", token.text)
                            .unwrap();
                    }
                }
            }
            if let Some(want) = list(sample, "outline") {
                let symbols = tree.outline(&rope);
                let line = |s: &Symbol| format!("{}{:?} {}", "  ".repeat(s.depth), s.kind, s.name);
                let got: Vec<String> = symbols.iter().map(line).collect();
                if got != want {
                    writeln!(wrong, "{language}: the outline is\n{}", got.join("\n")).unwrap();
                }
                a_symbol_holds_its_name(language, text, &symbols);
                breadcrumbs_are_the_outline_at_the_caret(language, text, &tree, &symbols);
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

/// These are read by the grammar of another language, C++ or JSON, for which `__global__`,
/// `: POSITION` and the comma after the last item are errors.
const BORROWED: [L; 3] = [L::CudaCpp, L::Hlsl, L::Jsonc];

/// The lines under `~~~ <name>`, without the notes.
fn list<'a>(sample: &'a str, name: &str) -> Option<Vec<&'a str>> {
    let (_, rest) = sample.split_once(&format!("~~~ {name}\n"))?;
    let lines = rest.lines().take_while(|line| !line.starts_with("~~~ "));
    Some(lines.filter(|line| !line.starts_with("# ")).collect())
}

/// The kinds of the first place in `text` that reads like `token`; one when all of it has one
/// color.
fn kinds(colors: &[HighlightKind], text: &str, token: &common::Marked) -> String {
    let start = text
        .find(&token.text)
        .unwrap_or_else(|| panic!("no `{}` in\n{text}", token.text));
    let whole = 0..token.text.len();
    let part = token.ranges.first().unwrap_or(&whole);
    let mut kinds = colors[start + part.start..start + part.end].to_vec();
    kinds.dedup();
    let names: Vec<String> = kinds.iter().map(|kind| format!("{kind:?}")).collect();
    names.join("+")
}

/// Go to Symbol selects the name, and the declaration around it is what folds and breadcrumbs use.
fn a_symbol_holds_its_name(language: L, text: &str, symbols: &[Symbol]) {
    for symbol in symbols {
        let (range, name) = (&symbol.range, &symbol.name_range);
        assert!(
            range.start <= name.start && name.end <= range.end,
            "{language}: {symbol:?}"
        );
        let written = text[name.clone()].trim();
        assert!(
            !written.is_empty() && symbol.name.contains(written),
            "{language}: {written:?} for {symbol:?}"
        );
    }
}

/// The walk up from the caret behind the breadcrumbs gives what the whole outline has there.
fn breadcrumbs_are_the_outline_at_the_caret(
    language: L,
    text: &str,
    tree: &SyntaxTree,
    symbols: &[Symbol],
) {
    let rope = Rope::from_str(text);
    for caret in (0..=text.len()).filter(|at| text.is_char_boundary(*at)) {
        let around =
            |s: &&Symbol| s.range.start <= caret && caret < s.range.end.max(s.range.start + 1);
        let mut want: Vec<&Symbol> = Vec::new();
        for symbol in symbols.iter().filter(around) {
            want.truncate(symbol.depth);
            want.push(symbol);
        }
        let got = tree.symbols_at(&rope, caret);
        assert!(got.iter().eq(want), "{language}: at {caret} {got:?}");
    }
}
