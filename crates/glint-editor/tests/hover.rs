//! A problem in the hover card drawn as lines of words and code, with who says it muted after it
//! and its code a link.
//!
//! The details here are what glint-app builds from the TypeScript messages
//! recorded in `crates/glint-lint/tests/fixtures/typescript/` (that crate
//! reads them; this one draws what it read).

extern crate gpui_kit as gpui;

use glint_editor::{DetailLine, DetailPart, Diagnostic, DiagnosticDetail, Editor, Severity};
use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext, point};

use crate::common::*;

const SOURCE: &str = "takes((value: number) => value);";

fn words(text: &str) -> DetailPart {
    DetailPart::Text(text.to_string().into())
}

fn ty(text: &str) -> DetailPart {
    DetailPart::Type {
        text: text.to_string().into(),
        elided: elisions(text),
    }
}

/// Where TypeScript left a type out, found by hand in the recorded text.
fn elisions(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    if let Some(at) = text.find("... 23 more ...") {
        out.push(at..at + "... 23 more ...".len());
    }
    if let Some(at) = text.find("{ ...; }") {
        out.push(at + 2..at + 5);
    }
    out
}

fn line(depth: usize, parts: Vec<DetailPart>) -> DetailLine {
    DetailLine { depth, parts }
}

/// The recorded TS2345, as `tsc` and the TypeScript server wrote it, read.
fn assignable() -> DiagnosticDetail {
    DiagnosticDetail {
        lines: vec![
            line(
                0,
                vec![
                    words("Argument of type "),
                    ty("(value: number) => number"),
                    words(" is not assignable to parameter of type "),
                    ty("(value: string, index: number) => Promise<void>"),
                    words("."),
                ],
            ),
            line(
                1,
                vec![words(
                    "Types of parameters 'value' and 'value' are incompatible.",
                )],
            ),
            line(
                2,
                vec![
                    words("Type "),
                    ty("string"),
                    words(" is not assignable to type "),
                    ty("number"),
                    words("."),
                ],
            ),
        ],
        source: Some("typescript".into()),
        code: Some("TS2345".into()),
        link: Some("https://typescript.tv/errors/ts2345".into()),
    }
}

/// The recorded four-level TS2322.
fn promise() -> DiagnosticDetail {
    DiagnosticDetail {
        lines: vec![
            line(
                0,
                vec![
                    words("Type "),
                    ty("Promise<Big>"),
                    words(" is not assignable to type "),
                    ty("Promise<{ a: number; d: { g: { h: number; }; }; }>"),
                    words("."),
                ],
            ),
            line(
                1,
                vec![
                    words("Type "),
                    ty("Big"),
                    words(" is not assignable to type "),
                    ty("{ a: number; d: { g: { h: number; }; }; }"),
                    words("."),
                ],
            ),
            line(2, vec![words("Types of property 'a' are incompatible.")]),
            line(
                3,
                vec![
                    words("Type "),
                    ty("string"),
                    words(" is not assignable to type "),
                    ty("number"),
                    words("."),
                ],
            ),
        ],
        source: Some("typescript".into()),
        code: Some("TS2322".into()),
        link: Some("https://typescript.tv/errors/ts2322".into()),
    }
}

/// The recorded TS2322 about a 280-character type TypeScript cut short.
fn long() -> DiagnosticDetail {
    let recorded = include_str!("../../glint-lint/tests/fixtures/typescript/tsc-6.0.3.txt");
    let message = recorded
        .lines()
        .find(|l| l.starts_with("src/errors.ts(21,7)"))
        .expect("the long TS2322");
    let ty_text = message
        .split_once("Type '")
        .and_then(|(_, rest)| rest.split_once("' is not assignable"))
        .map(|(ty_text, _)| ty_text)
        .expect("its type");
    assert!(ty_text.len() > 250, "{ty_text}");
    DiagnosticDetail {
        lines: vec![line(
            0,
            vec![
                words("Type "),
                ty(ty_text),
                words(" is not assignable to type "),
                ty("number"),
                words("."),
            ],
        )],
        source: Some("typescript".into()),
        code: Some("TS2322".into()),
        link: Some("https://typescript.tv/errors/ts2322".into()),
    }
}

/// Sets the file's problems: each over `value` on the first line.
fn set_problems(editor: &Entity<Editor>, cx: &mut VisualTestContext, problems: Vec<Diagnostic>) {
    cx.update(|_, cx| {
        let doc = editor.read(cx).document().clone();
        doc.update(cx, |d, cx| d.set_diagnostics(problems, cx));
    });
}

fn value() -> std::ops::Range<usize> {
    let at = SOURCE.find("value").expect("value");
    at..at + "value".len()
}

/// The problems in the card over `value`, as the text they are drawn as.
fn card(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Vec<String> {
    editor.update(cx, |editor, cx| editor.hover_at(value().start + 1, cx));
    frame(cx);
    let problems = editor.read_with(cx, |editor, _| editor.hover_problem_text());
    problems.expect("the card")
}

/// Clicks `line`, the last one of the first problem, on its first word or on the code in it; the
/// page that is open then.
fn click(line: &str, word: &str, cx: &mut VisualTestContext) -> Option<String> {
    let bounds = cx
        .debug_bounds("glint-hover-problem-0-line-2")
        .expect("the line is drawn");
    // Every character is as wide as the next in the test's text system.
    let cell = bounds.size.width / line.chars().count() as f32;
    let column = line.find(word).expect("the word") + 1;
    let at = point(cell * (column as f32 + 0.5), bounds.size.height / 2.);
    cx.simulate_click(bounds.origin + at, Modifiers::none());
    cx.opened_url()
}

/// The card draws a problem with a detail as its lines (indented by depth, types without quotes,
/// names with them) and `typescript(TS2345)` after them, a link to the code's page. With
/// `glint.typescript.readableErrors` off the types stay in TypeScript's quotes. A problem without a
/// detail is drawn as it came.
#[gpui::test]
fn a_typescript_problem_in_the_card(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, SOURCE, None);
    let plain = "unused eslint(no-unused-vars)";
    let mut opened = None;
    for (readable, page, lines) in [
        (
            true,
            "https://typescript.tv/errors/ts2345",
            [
                "Argument of type (value: number) => number is not assignable to parameter of \
                 type (value: string, index: number) => Promise<void>.",
                "  Types of parameters 'value' and 'value' are incompatible.",
                "    Type string is not assignable to type number. typescript(TS2345)",
            ],
        ),
        (
            false,
            "https://typescript.tv/errors/ts2345/as-written",
            [
                "Argument of type '(value: number) => number' is not assignable to parameter of \
                 type '(value: string, index: number) => Promise<void>'.",
                "  Types of parameters 'value' and 'value' are incompatible.",
                "    Type 'string' is not assignable to type 'number'. typescript(TS2345)",
            ],
        ),
    ] {
        set_options(
            &editor,
            |options| options.readable_typescript_errors = readable,
            cx,
        );
        let detail = DiagnosticDetail {
            link: Some(page.into()),
            ..assignable()
        };
        let problems = vec![
            Diagnostic::new(value(), Severity::Error, "Argument of type …").with_detail(detail),
            Diagnostic::new(value(), Severity::Warning, plain),
        ];
        set_problems(&editor, cx, problems);
        assert_eq!(card(&editor, cx), [&lines.join("\n"), plain]);
        let last = lines[2].trim_start();
        assert_eq!(click(last, "Type", cx), opened, "the words are no link");
        opened = click(last, "TS2345", cx);
        assert_eq!(opened.as_deref(), Some(page));
    }
}

/// Opening the card on the long TS2322 (a 280-character type cut short) and the four-level chain,
/// highlighting every type in them.
///
/// Budget (`cargo perf-test`): under 5 ms an opening; each iteration opens it 20 times, so under
/// 100 ms. One iteration a process: the window is the test's own.
#[glint_perf_macros::perf(iterations = 1)]
#[gpui::test]
fn highlighting_a_card_is_quick(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, SOURCE, None);
    set_problems(
        &editor,
        cx,
        vec![
            Diagnostic::new(value(), Severity::Error, "Type … typescript(TS2322)")
                .with_detail(long()),
            Diagnostic::new(value(), Severity::Error, "Type … typescript(TS2322)")
                .with_detail(promise()),
        ],
    );
    for _ in 0..20 {
        editor.update(cx, |editor, cx| {
            editor.hide_hover(cx);
            editor.hover_at(value().start + 1, cx);
        });
    }
    let shown = card(&editor, cx);
    assert!(
        shown[0].contains("... 23 more ...") && shown[1].lines().count() == 4,
        "{shown:?}"
    );
}
