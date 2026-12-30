//! Structural selection, bracket matching, scopes and languages at a position.

use glint_syntax::{LanguageId as L, PairScope};

use crate::common::{languages_with_grammar, marked, parse};

/// The steps of Expand Selection from the caret; the last one is always the whole document, with
/// the blank lines around the code.
#[test]
fn expand_grows_by_syntax_to_the_whole_document() {
    let cases: [(L, &str, &[&str]); 5] = [
        (
            L::Rust,
            "fn main() {\n    let total = compute(alpha, beˇta + 1);\n}\n",
            &[
                "beta",
                "beta + 1",
                "alpha, beta + 1",
                "(alpha, beta + 1)",
                "compute(alpha, beta + 1)",
                "let total = compute(alpha, beta + 1);",
            ],
        ),
        // A string's text comes before its quotes.
        (
            L::JavaScript,
            "const s = \"hello ˇworld\";\n",
            &[
                "hello world",
                "\"hello world\"",
                "s = \"hello world\"",
                "const s = \"hello world\";",
            ],
        ),
        // From a fence into the Markdown around it.
        (
            L::Markdown,
            "# Doc\n\n```rust\nfn main() { rˇun(); }\n```\n",
            &[
                "run",
                "run()",
                "run();",
                "{ run(); }",
                "fn main() { run(); }",
                "fn main() { run(); }\n",
                "```rust\nfn main() { run(); }\n```\n",
            ],
        ),
        (L::Python, "ˇx = 1\n", &["x", "x = 1"]),
        (
            L::Rust,
            "\n\n  fn f() { ˇx(); }\n\n",
            &["x", "x()", "x();", "{ x(); }", "fn f() { x(); }"],
        ),
    ];
    for (language, source, want) in cases {
        let source = marked(source);
        let (_, tree) = parse(language, &source.text);
        let mut range = source.places[0]..source.places[0];
        let mut steps = Vec::new();
        while let Some(next) = tree.expand_selection(range.clone()) {
            assert!(
                next.start <= range.start && range.end <= next.end && next != range,
                "{language}: {next:?} after {range:?}"
            );
            steps.push(&source.text[next.clone()]);
            range = next;
        }
        assert!(steps.starts_with(want), "{language}: {steps:#?}");
        assert_eq!(range, 0..source.text.len(), "{language}");
    }
}

/// To the contents of brackets, else to the first part.
#[test]
fn shrink_is_roughly_inverse_of_expand() {
    let text = "fn f() { call(a, b); }\n";
    let (_, tree) = parse(L::Rust, text);
    for (from, to) in [("call(a, b)", "call"), ("(a, b)", "a, b"), ("a, b", "a")] {
        let start = text.find(from).expect("the selected text");
        let shrunk = tree.shrink_selection(start..start + from.len());
        assert_eq!(shrunk.map(|range| &text[range]), Some(to), "{from}");
    }
    assert_eq!(tree.shrink_selection(5..5), None);
}

/// The caret stands before or after one of the two marked brackets; without marks it has none.
#[test]
fn a_bracket_matches_its_pair() {
    for source in [
        "fn f(x: Vec<u8>) { if x[0] > 1 { gˇ«(»x«)» } }\n",
        "fn f(x: Vec<u8>) { if x[0] > 1 { g«(»x«)»ˇ } }\n",
        "fn f(x: Vecˇ«<»u8«>») { if x[0] > 1 { g(x) } }\n",
        "fn f(x: Vec<u8>) ˇ«{» if x[0] > 1 { g(x) } «}»\n",
        // Between two brackets, the one after the caret.
        "fn f() { g«(»(x)ˇ«)» }\n",
        "fn f(x: Vec<u8>) { if x[0] ˇ> 1 { g(x) } }\n",
        // An index's brackets are not the first of their expression.
        "fn f(x: Vec<u8>) { if xˇ«[»0«]» > 1 { g(x) } }\n",
        "fn f(x: Vec<u8>) { if x«[»0«]»ˇ > 1 { g(x) } }\n",
        "fn f() { x«[»y[0]«]»ˇ }\n",
        "fn f(x: Vec<u8>) { ˇif x[0] > 1 { g(x) } }\n",
        // The parser made up the missing one.
        "fn f() { gˇ(1, 2 }\n",
    ] {
        let source = marked(source);
        let (_, tree) = parse(L::Rust, &source.text);
        let pair = tree.matching_bracket(source.places[0]);
        let pair = pair.map_or(vec![], |pair| vec![pair.open, pair.close]);
        assert_eq!(pair, source.ranges, "{}", source.text);
    }
}

/// A quote typed in a string or a comment (`don't`) gets no second one. One letter a caret: `s`
/// in a string, `c` in a comment, `-` in neither.
#[test]
fn quotes_do_not_pair_in_comments_and_strings() {
    for (language, source, want) in [
        // A line comment goes on to the end of its line, and no further.
        (L::Rust, "fn a() {} // donˇ\nˇfn b() {}\n", "c-"),
        (L::Rust, "/// donˇ\nˇfn b() {}\n", "c-"),
        (L::Yaml, "a: 1 # donˇ\nˇ", "c-"),
        (L::Rust, "// donˇ", "c"),
        (L::Python, "# donˇ", "c"),
        // A closed one ends at its last character.
        (L::Rust, "/* c *ˇ/ˇ x", "c-"),
        (L::JavaScript, "/* c *ˇ/ˇ x", "c-"),
        (L::Css, "/* c *ˇ/ˇ a {}", "c-"),
        (L::Html, "<!-- c --ˇ>ˇ <p></p>", "c-"),
        (L::Lua, "--[[ c ]ˇ]ˇ x = 1", "c-"),
        (
            L::Rust,
            "ˇlet s = \"tˇext\"ˇ; // ˇnote\nlet c = 'ˇx';\n",
            "-s-cs",
        ),
        (L::Python, "x = ˇfˇ'{a}ˇ'ˇ  # ˇc\n", "-ss-c"),
    ] {
        let source = marked(source);
        let (rope, tree) = parse(language, &source.text);
        let letter = |caret: &usize| match tree.scope_at(&rope, *caret) {
            Some(PairScope::String) => 's',
            Some(PairScope::Comment) => 'c',
            None => '-',
        };
        let got: String = source.places.iter().map(letter).collect();
        assert_eq!(got, want, "{language}: {}", source.text);
    }
}

/// What Toggle Comment writes is a comment to the grammar too, up to the next line.
#[test]
fn every_languages_comment_tokens_make_a_comment() {
    for language in languages_with_grammar() {
        let before = if language == L::Php { "<?php\n" } else { "" };
        let info = language.info();
        let lines = info.line_comments.iter();
        let lines = lines.map(|token| format!("{before}{token} don\n"));
        let blocks = info.block_comment.iter().map(|(open, close)| {
            // Ruby's tokens have lines of their own.
            let space = if language == L::Ruby { "\n" } else { " " };
            format!("{before}{open}{space}don{space}{close}\n")
        });
        for text in lines.chain(blocks) {
            let (rope, tree) = parse(language, &text);
            let caret = text.find("don").expect("the comment") + 3;
            assert_eq!(
                tree.scope_at(&rope, caret),
                Some(PairScope::Comment),
                "{language}: {text:?}"
            );
            assert_eq!(
                tree.scope_at(&rope, text.len()),
                None,
                "{language}: {text:?}"
            );
        }
    }
}

/// Comments and pairs at the caret follow the language there.
#[test]
fn the_language_at_an_offset() {
    let cases: [(L, &str, &[L]); 4] = [
        (
            L::Html,
            "<p>ˇhi</p>\n<script>ˇlet a = 1;</script>\n<style>p { ˇcolor: red }</style>\n",
            &[L::Html, L::JavaScript, L::Css],
        ),
        // A fence is named as people write it; Glint has no grammar for the last one.
        (
            L::Markdown,
            "ˇText\n\n```python\nˇprint(1)\n```\n\n```c#\nˇclass B {}\n```\n\n\
             ```dockerfile\nˇFROM alpine\n```\n\n```tf\nˇvariable \"x\" {}\n```\n\n\
             ```gitignore\nˇnode_modules/\n```\n",
            &[
                L::Markdown,
                L::Python,
                L::CSharp,
                L::Dockerfile,
                L::Hcl,
                L::Markdown,
            ],
        ),
        // A language with the grammar of another is still itself.
        (L::Jsonc, "{ // ˇc\n}", &[L::Jsonc]),
        (L::CudaCpp, "ˇvoid add(float *a) {}\n", &[L::CudaCpp]),
    ];
    for (language, source, want) in cases {
        let source = marked(source);
        let (_, tree) = parse(language, &source.text);
        let got: Vec<L> = source
            .places
            .iter()
            .map(|at| tree.language_at(*at))
            .collect();
        assert_eq!(got, want, "{language}");
    }
}
