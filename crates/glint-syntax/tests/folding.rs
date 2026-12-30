//! Syntax-based folding ranges.

use glint_syntax::LanguageId as L;

use crate::common::parse;

/// The first and the last row of every fold.
fn folds(language: L, source: &str) -> Vec<(usize, usize)> {
    let (_, tree) = parse(language, source);
    let folds = tree.folding_ranges();
    let sorted = folds
        .windows(2)
        .all(|pair| pair[0].start_row < pair[1].start_row);
    assert!(sorted, "two folds of one row, or out of order: {folds:?}");
    for fold in &folds {
        assert!(fold.end_row > fold.start_row, "{fold:?}");
        let node = &fold.node;
        assert!(
            node.start < node.end && node.end <= source.len(),
            "{fold:?}"
        );
    }
    folds.iter().map(|f| (f.start_row, f.end_row)).collect()
}

/// A fold hides the rows after its first up to its last: a closing bracket or `end` on a row of
/// its own stays in sight.
#[test]
fn each_language_folds_its_blocks() {
    type Rows = [(usize, usize)];
    let cases: [(L, &str, &Rows); 9] = [
        (
            L::Rust,
            "fn main() {\n    let v = vec![\n        1,\n        2,\n    ];\n    if v.is_empty() {\n        \
             return;\n    }\n}\n/* a\n   b */\nfn empty() {\n}\nfn one_line() { x(); }\n",
            &[(0, 7), (1, 3), (5, 6), (9, 10)],
        ),
        (
            L::Python,
            "class A:\n    def f(self):\n        return [\n            1,\n        ]\n\nx = 1\n",
            &[(0, 4), (1, 4), (2, 3)],
        ),
        (
            L::Yaml,
            "jobs:\n  build:\n    steps:\n      - run: x\n      - run: y\nname: z\n",
            &[(0, 4), (1, 4), (2, 4)],
        ),
        (
            L::Lua,
            "local function f(x)\n  if x then\n    return 1\n  end\nend\n",
            &[(0, 3), (1, 2)],
        ),
        (
            L::ShellScript,
            "for f in *; do\n  echo $f\ndone\n",
            &[(0, 1)],
        ),
        // Sections, and a fence with its closing line.
        (
            L::Markdown,
            "# A\n\ntext\n\n```rust\nfn f() {\n}\n```\n\n## B\n\nmore\n",
            &[(0, 11), (4, 7), (9, 11)],
        ),
        (
            L::Json,
            "{\n  \"a\": [\n    1\n  ],\n  \"b\": {}\n}\n",
            &[(0, 4), (1, 2)],
        ),
        (
            L::Html,
            "<ul>\n  <li>a</li>\n  <li>b</li>\n</ul>\n",
            &[(0, 2)],
        ),
        (
            L::Go,
            "func f() {\n\tswitch x {\n\tcase 1:\n\t\tg()\n\t}\n}\n",
            &[(0, 4), (1, 3), (2, 3)],
        ),
    ];
    for (language, source, want) in cases {
        assert_eq!(folds(language, source), want, "{language}");
    }
    // The parameters and the body are two folds, though the body begins where they end.
    let source = "interface A {\n  x: number;\n}\nexport function f(\n  a: A,\n): void {\n  call({\n    \
                  k: 1,\n  });\n}\n";
    let want = [(0, 1), (3, 4), (5, 8), (6, 7)];
    assert_eq!(folds(L::TypeScript, source), want);
}

/// Broken text whose tree has tokens of no width where text is missing: stepping back from one
/// of them could come to the same token again, and folding never ended. A fold is looked for
/// on the main thread, so the window stood still.
#[test]
fn folding_ends_beside_missing_tokens() {
    for text in [
        "```\n</div>,//c\né\n=fn {'c'```rust\n=- ::\t*$x\"s\")```rust\n;",
        "{*::1.//c\nx> 😀`t`<div>  \"s\"  /*b*/`t`<div>//c\n/*b*/\n::😀.\t</div>é*fn \
         {```rust\n,$x\n>/*b*/let **\t$x'c'/*b*/</div>x::(> 12.5<div>`t`\"s\"```\n,",
    ] {
        folds(L::Lua, text);
    }
}

/// Folding ranges of ten copies of `syntax.rs`.
///
/// Budget (`cargo perf-test`): under 100 ms (one run took 22–33 ms alone).
#[glint_perf_macros::perf]
fn folding_is_fast_on_large_files() {
    let source = include_str!("../src/syntax.rs").repeat(10);
    let (_, tree) = parse(L::Rust, &source);
    let folds = tree.folding_ranges();
    assert!(folds.len() > 1000);
}
