//! Broken and odd text, offsets outside of it, documents far longer than usual, many threads at
//! once: a parse ends whatever comes in, and every question about the tree has an answer.

use std::sync::Barrier;
use std::thread;

use glint_syntax::{
    HighlightKind, LanguageId as L, ParseControl, ParseError, Point, Rope, SyntaxTree, TextEdit,
};

use crate::common::{self, ask, colors, colors_in, sample};

/// A document is opened empty, filled at once, reloaded as something else, emptied.
#[test]
fn every_language_answers_on_any_text_and_offset() {
    for language in L::ALL.iter().copied() {
        if !language.has_grammar() {
            let error = SyntaxTree::parse(language, &Rope::from_str("text")).err();
            assert_eq!(error, Some(ParseError::NoGrammar(language)));
            continue;
        }
        let (mut rope, mut tree) = common::parse(language, "");
        let sample = sample(language);
        for text in [
            "",
            &sample,
            "}}}{{{ ((( \"unterminated",
            "\u{feff}ünï😀\r\n\t",
            "",
        ] {
            let edit = TextEdit::replace(&rope, 0..rope.len(), text);
            rope = Rope::from_str(text);
            tree.edit(&[edit]);
            tree.reparse(&rope);
            let (_, fresh) = common::parse(language, text);
            assert_eq!(tree.to_sexp(), fresh.to_sexp(), "{language}: {text:?}");
            assert_eq!(colors(&tree, &rope), colors(&fresh, &rope), "{language}");
            if text.is_empty() {
                assert_eq!(tree.layer_count(), 1, "{language}");
                assert_eq!(tree.language_at(0), language);
            }

            let len = text.len();
            let middle = text.floor_char_boundary(len / 2);
            let last = text.floor_char_boundary(len.saturating_sub(1));
            let offsets = [0, middle, last, len, len + 1, usize::MAX];
            for start in offsets {
                for end in offsets {
                    if start <= end {
                        ask(&rope, &tree, start..end);
                    } else {
                        // Nothing, or the same as the right way round.
                        tree.highlights(&rope, start..end);
                        tree.links(&rope, start..end);
                        tree.expand_selection(start..end);
                        tree.shrink_selection(start..end);
                    }
                }
            }
            let symbols = tree.outline(&rope);
            assert!(symbols.iter().all(|symbol| symbol.range.end <= len));
            let rows = text.split('\n').count();
            let folds = tree.folding_ranges();
            assert!(folds.iter().all(|fold| fold.end_row < rows), "{folds:?}");
        }
    }
}

/// The editor asks for the lines on the screen only.
#[test]
fn spans_are_well_formed_for_every_language_and_every_window() {
    for language in common::languages_with_grammar() {
        let text = sample(language);
        let (rope, tree) = common::parse(language, &text);
        let whole = colors(&tree, &rope);
        for start in (0..text.len()).step_by(11) {
            for len in [1, 5, 60, 400] {
                let start = text.floor_char_boundary(start);
                let window = start..text.floor_char_boundary(start + len);
                assert_eq!(
                    colors_in(&rope, &tree, window.clone()),
                    whole[window.clone()],
                    "{language}: {window:?}"
                );
            }
        }
    }
}

/// Windows line ends: the same colors, outline and folds.
#[test]
fn crlf_documents_highlight_like_lf_documents() {
    for language in common::languages_with_grammar() {
        let read = |text: &str| {
            let (rope, tree) = common::parse(language, text);
            let colors = text.bytes().zip(colors(&tree, &rope));
            let colors = colors.filter(|(byte, _)| !byte.is_ascii_whitespace());
            let symbols = tree.outline(&rope).into_iter();
            let symbols = symbols.map(|symbol| (symbol.depth, symbol.kind, symbol.name));
            let folds = tree.folding_ranges().into_iter();
            let folds = folds.map(|fold| (fold.start_row, fold.end_row));
            (
                colors.collect::<Vec<_>>(),
                symbols.collect::<Vec<_>>(),
                folds.collect::<Vec<_>>(),
            )
        };
        let text = sample(language);
        assert_eq!(read(&text.replace('\n', "\r\n")), read(&text), "{language}");
    }
}

#[test]
fn long_documents_keep_injections_to_the_end() {
    // Every paragraph is a layer.
    let source = "para *em* text\n\n".repeat(20_000);
    let (rope, tree) = common::parse(L::Markdown, &source);
    let last = source.rfind("em").expect("em");
    assert_eq!(
        colors_in(&rope, &tree, last..last + 2),
        [HighlightKind::Emphasis; 2]
    );
    assert_eq!(tree.layer_count(), 20_001);
}

#[test]
fn deep_nesting_and_long_lines_stay_usable() {
    let deep = "[".repeat(20_000) + &"]".repeat(20_000);
    let (rope, tree) = common::parse(L::Json, &deep);
    assert_eq!(
        colors_in(&rope, &tree, 10_000..10_100),
        [HighlightKind::PunctuationBracket; 100]
    );
    let pair = tree.matching_bracket(0).expect("the outer pair");
    assert_eq!(pair.close, deep.len() - 1..deep.len());
    let mut range = 20_000..20_000;
    for _ in 0..10 {
        range = tree.expand_selection(range).expect("a pair further out");
    }

    let line = "let a = [1, \"x\", foo(bar)]; ".repeat(20_000);
    let (rope, tree) = common::parse(L::JavaScript, &line);
    let middle = line.len() / 2..line.len() / 2 + 300;
    ask(&rope, &tree, middle.clone());
    let string = line[middle.clone()].find("\"x\"").expect("a string");
    let colors = colors_in(&rope, &tree, middle);
    assert_eq!(colors[string..string + 3], [HighlightKind::String; 3]);
}

/// Edits that are not those of the text.
#[test]
fn garbage_edits_never_panic() {
    let far = usize::MAX / 4;
    let garbage = [
        TextEdit {
            start_byte: 10,
            old_end_byte: 2,
            new_end_byte: 0,
            start_point: Point::new(5, 5),
            old_end_point: Point::new(0, 0),
            new_end_point: Point::new(0, 0),
        },
        TextEdit {
            start_byte: far,
            old_end_byte: far,
            new_end_byte: far + 10,
            start_point: Point::new(far, 0),
            old_end_point: Point::new(far, 0),
            new_end_point: Point::new(far, 10),
        },
        TextEdit {
            start_byte: 3,
            old_end_byte: 400,
            new_end_byte: 4,
            start_point: Point::new(0, 3),
            old_end_point: Point::new(9, 0),
            new_end_point: Point::new(0, 4),
        },
    ];
    for language in [L::Rust, L::Markdown, L::Html] {
        let (rope, mut tree) = common::parse(language, &sample(language));
        for edit in garbage {
            tree.edit(&[edit]);
            tree.highlights(&rope, 0..rope.len());
            tree.expand_selection(1..2);
        }
        // Whatever the edits did, a reparse of the real text gives a usable tree.
        tree.reparse(&rope);
        ask(&rope, &tree, 0..rope.len());
        tree.outline(&rope);
    }
}

/// Broken texts on which tree-sitter 0.26.13 never ended: it stepped over a version of its stack
/// that had moved into the place of a removed one (`vendor/README.md`).
#[test]
fn parsing_ends_on_broken_text() {
    for (language, text) in [
        (L::TypeScriptReact, "x></#f x.``**,[}2+f:`"),
        (
            L::TypeScript,
            "::$x;(+[fn   Foo=[\"s\"<div>}_😀,/*b*/=> **/*b*/$x{let ```rust\n  >[.1<div>)2.5",
        ),
        (
            L::TypeScript,
            "- .Foo[`t`> /*b*/2.5</div>let ```\n'c'.}*<div>(> [Foo}1fn =</div>_)</div>##\"s\"//c\n\
             😀;Foo\t```rust\n\t(,'c'> - ,'c'```rust\n2.5//c\n",
        ),
        (
            L::ObjectiveCpp,
            "`t`/*b*/**/*b*/(<`t`{Foo//c\n<div><[`t`1$x}é\"s\"=```\n\"s\"> <div>  é{</div>> - \
             'c'2.5=2.5+<div>",
        ),
    ] {
        common::parse(language, text);
    }
}

/// Several documents are parsed at once. A scanner that keeps its state for the whole process and
/// not for a parse mixes them up: that of Properties then took a token of no width at the end of
/// the text over and over, until the memory was full. Its parses take turns. Without them this test
/// fails in 13 runs of 14: the threads have to meet at one place of the scanner.
#[test]
fn trees_are_usable_from_many_threads() {
    for language in common::languages_with_grammar() {
        // Without a line break the scanner of Properties is asked for one at the end.
        let text = sample(language).trim_end().to_owned();
        let (rope, tree) = common::parse(language, &text);
        let want = tree.to_sexp();
        let times = if language == L::Properties { 10_000 } else { 5 };
        let start = Barrier::new(8);
        let parse = || {
            start.wait();
            let same = |_| {
                // Far more than a parse needs: only one that does not end runs out of them.
                let control = ParseControl::new().looks(10_000);
                let tree = SyntaxTree::parse_with(language, &rope, &control);
                tree.is_ok_and(|tree| tree.to_sexp() == want)
            };
            (0..times).all(same)
        };
        let same = thread::scope(|scope| {
            let threads: Vec<_> = (0..8).map(|_| scope.spawn(parse)).collect();
            threads
                .into_iter()
                .all(|thread| thread.join().is_ok_and(|same| same))
        });
        assert!(same, "{language}");
    }
}
