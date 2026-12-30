//! A problem's message as the hover card draws it.
//!
//! The host reads a message into lines of words and types, and gives who says
//! it and its code apart, in a [`DiagnosticDetail`] on the [`Diagnostic`]. The
//! card draws each line on a row of its own, two cells further in for each
//! level of TypeScript's chain of reasons; a type without its quotes, coloured
//! as the editor colours TypeScript, on the fill the card's Markdown gives
//! inline code; an elision TypeScript made in a long type in the comment
//! colour; and, after the last line, who says it and the code, muted, the code
//! underlined and a link to its explanation. An `https://` address in the
//! words is a link too.
//!
//! [`Diagnostic`]: crate::Diagnostic

use std::ops::Range;

use glint_syntax::{HighlightKind, LanguageId, SyntaxTree};
use gpui_kit::{
    AnyElement, ElementId, HighlightStyle, InteractiveElement as _, InteractiveText,
    IntoElement as _, ParentElement as _, SharedString, Styled as _, StyledText, UnderlineStyle,
    div, prelude::FluentBuilder as _, px,
};

/// What the hover card draws for a problem in place of its plain message: the message's lines, who
/// says it and its code.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiagnosticDetail {
    /// The message's lines, without who says it.
    pub lines: Vec<DetailLine>,
    /// Who says it: `typescript`, `eslint`, `rustc`.
    pub source: Option<SharedString>,
    /// Its code: `TS2322`, `no-unused-vars`, `E0308`.
    pub code: Option<SharedString>,
    /// The page that explains the code. Only an `https://` address is drawn
    /// as a link.
    pub link: Option<SharedString>,
}

/// One line of a message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DetailLine {
    /// How deep in TypeScript's chain of reasons it is: the card draws it two
    /// cells further in per level.
    pub depth: usize,
    /// Its words and types, in order.
    pub parts: Vec<DetailPart>,
}

/// A piece of a line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DetailPart {
    /// Words, drawn as they are.
    Text(SharedString),
    /// A TypeScript type, without the quotes TypeScript put around it.
    Type {
        /// The type: `{ a: number; }`.
        text: SharedString,
        /// Byte ranges of `text` TypeScript left out of a long type
        /// (`... 23 more ...`).
        elided: Vec<Range<usize>>,
    },
}

impl DiagnosticDetail {
    /// A detail of these lines.
    pub fn new(lines: Vec<DetailLine>) -> Self {
        Self {
            lines,
            ..Self::default()
        }
    }

    /// A message as written: each of its lines as it is, at depth 0.
    pub fn plain(message: &str) -> Self {
        Self::new(
            message
                .lines()
                .map(|line| DetailLine {
                    depth: 0,
                    parts: if line.is_empty() {
                        Vec::new()
                    } else {
                        vec![DetailPart::Text(line.to_string().into())]
                    },
                })
                .collect(),
        )
    }

    /// Who says it.
    pub fn source(mut self, source: impl Into<SharedString>) -> Self {
        self.source = Some(source.into());
        self
    }

    /// Its code.
    pub fn code(mut self, code: impl Into<SharedString>) -> Self {
        self.code = Some(code.into());
        self
    }

    /// The page that explains the code.
    pub fn link(mut self, link: impl Into<SharedString>) -> Self {
        self.link = Some(link.into());
        self
    }
}

/// A line as the card draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ShownLine {
    /// Its depth: two cells of indentation a level.
    pub depth: usize,
    /// The text drawn.
    pub text: SharedString,
    /// The styled stretches of `text`, in order, none overlapping.
    pub spans: Vec<Span>,
    /// The stretches of `text` that are links, and where each goes.
    pub links: Vec<(Range<usize>, SharedString)>,
}

/// A styled stretch of a shown line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Span {
    pub range: Range<usize>,
    /// Its colour; `None` is the card's text colour.
    pub ink: Option<Ink>,
    /// On the fill of inline code (a type).
    pub fill: bool,
    /// Underlined (a link).
    pub underline: bool,
}

/// The colour of a stretch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ink {
    /// The editor's colour for this kind of TypeScript.
    Syntax(HighlightKind),
    /// What TypeScript left out of a long type: the comment colour.
    Elided,
    /// Who says it and the code: `text.muted`.
    Muted,
}

/// A type is highlighted as the type of this declaration, which TypeScript's
/// grammar reads as a type wherever the text came from.
const TYPE_PREFIX: &str = "type _ = ";

/// `detail` as the card draws it. With `readable` off
/// (`glint.typescript.readableErrors`), a type is drawn as TypeScript wrote it,
/// in its quotes and without colours.
pub(crate) fn shown_lines(detail: &DiagnosticDetail, readable: bool) -> Vec<ShownLine> {
    let mut lines: Vec<Builder> = detail
        .lines
        .iter()
        .map(|line| {
            let mut out = Builder::new(line.depth);
            for part in &line.parts {
                match part {
                    DetailPart::Text(words) => out.words(words),
                    DetailPart::Type { text, elided } if readable => out.ty(text, elided),
                    DetailPart::Type { text, .. } => {
                        out.plain("'");
                        out.plain(text);
                        out.plain("'");
                    }
                }
            }
            out
        })
        .collect();
    let source = detail.source.as_deref().filter(|s| !s.is_empty());
    let code = detail.code.as_deref().filter(|c| !c.is_empty());
    if source.is_some() || code.is_some() {
        if lines.is_empty() {
            lines.push(Builder::new(0));
        }
        let Some(last) = lines.last_mut() else {
            unreachable!("a line was just pushed")
        };
        let start = last.text.len();
        if start > 0 {
            last.text.push(' ');
        }
        last.text.push_str(source.unwrap_or_default());
        if let Some(code) = code {
            last.text.push('(');
            let at = last.text.len();
            last.text.push_str(code);
            let code_range = at..at + code.len();
            last.text.push(')');
            let link = detail.link.as_ref().filter(|link| is_web_link(link));
            last.muted(start..code_range.start);
            last.spans.push(Span {
                range: code_range.clone(),
                ink: Some(Ink::Muted),
                fill: false,
                underline: link.is_some(),
            });
            if let Some(link) = link {
                last.links.push((code_range.clone(), link.clone()));
            }
            last.muted(code_range.end..last.text.len());
        } else {
            last.muted(start..last.text.len());
        }
    }
    lines.into_iter().map(Builder::finish).collect()
}

/// The lines as plain text: each indented two spaces a level (tests).
pub(crate) fn as_text(lines: &[ShownLine]) -> String {
    lines
        .iter()
        .map(|line| format!("{}{}", "  ".repeat(line.depth), line.text))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The problem's lines, as the card draws them under the problem's icon. A
/// click on a link opens it; the pointer over one shows where it goes.
pub(crate) fn render(problem: usize, lines: &[ShownLine], t: &glint_theme::Theme) -> AnyElement {
    // The fill gpui-kit's Markdown gives inline code: its `accent`, which
    // glint-ui's theme bridge sets to `surface.selected`.
    let fill = t.surface.selected;
    let rows = lines.iter().enumerate().map(|(ix, line)| {
        let highlights: Vec<(Range<usize>, HighlightStyle)> = line
            .spans
            .iter()
            .map(|span| {
                (
                    span.range.clone(),
                    HighlightStyle {
                        color: span.ink.map(|ink| match ink {
                            Ink::Syntax(kind) => crate::layout::syntax_color(&t.syntax, kind),
                            Ink::Elided => t.syntax.comment,
                            Ink::Muted => t.text.muted,
                        }),
                        background_color: span.fill.then_some(fill),
                        underline: span.underline.then_some(UnderlineStyle {
                            thickness: px(1.),
                            color: None,
                            wavy: false,
                        }),
                        ..HighlightStyle::default()
                    },
                )
            })
            .collect();
        // What is on the code fill is code: it has the code font too.
        let fonts: Vec<(Range<usize>, SharedString)> = line
            .spans
            .iter()
            .filter(|span| span.fill)
            .map(|span| (span.range.clone(), t.font.code_family.clone()))
            .collect();
        let ranges: Vec<Range<usize>> = line.links.iter().map(|(r, _)| r.clone()).collect();
        let urls: Vec<SharedString> = line.links.iter().map(|(_, url)| url.clone()).collect();
        let tips = line.links.clone();
        let text = InteractiveText::new(
            ElementId::Name(format!("glint-hover-problem-{problem}-text-{ix}").into()),
            StyledText::new(line.text.clone())
                .with_highlights(highlights)
                .with_font_family_overrides(fonts),
        )
        .on_click(ranges, move |link, _, cx| {
            if let Some(url) = urls.get(link) {
                cx.open_url(url);
            }
        })
        .tooltip(move |at, window, cx| {
            tips.iter()
                .find(|(range, _)| range.contains(&at))
                .map(|(_, url)| {
                    glint_ui::tooltip(url.clone())
                        .at_pointer(window)
                        .build(window, cx)
                })
        });
        div()
            .flex()
            .min_w_0()
            // The indentation is the font's own spaces, two a level (two
            // cells of a mono font, less of a proportional one); a wrapped
            // line continues at its own indent.
            .when(line.depth > 0, |row| {
                row.child(
                    div()
                        .flex_none()
                        .child(SharedString::from("  ".repeat(line.depth))),
                )
            })
            .child(
                div()
                    .min_w_0()
                    .debug_selector(move || format!("glint-hover-problem-{problem}-line-{ix}"))
                    .child(text),
            )
    });
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .text_color(t.text.primary)
        .children(rows)
        .into_any_element()
}

/// Whether `link` may be opened from the card: a web page over `https://`.
fn is_web_link(link: &str) -> bool {
    link.starts_with("https://") && link.len() > "https://".len()
}

/// A shown line being put together.
struct Builder {
    depth: usize,
    text: String,
    spans: Vec<Span>,
    links: Vec<(Range<usize>, SharedString)>,
}

impl Builder {
    fn new(depth: usize) -> Self {
        Self {
            depth,
            text: String::new(),
            spans: Vec::new(),
            links: Vec::new(),
        }
    }

    fn plain(&mut self, text: &str) {
        self.text.push_str(text);
    }

    /// Words, an `https://` address in them a link (without the full stop or
    /// bracket that ends the sentence around it).
    fn words(&mut self, words: &str) {
        let mut rest = words;
        while let Some(found) = rest.find("https://") {
            let (before, from) = rest.split_at(found);
            self.plain(before);
            let len = from.find(char::is_whitespace).unwrap_or(from.len());
            let url = from[..len].trim_end_matches(['.', ',', ';', ':', ')', '!', '?', '\'', '"']);
            if is_web_link(url) {
                let at = self.text.len();
                self.plain(url);
                self.spans.push(Span {
                    range: at..at + url.len(),
                    ink: None,
                    fill: false,
                    underline: true,
                });
                self.links
                    .push((at..at + url.len(), url.to_string().into()));
                rest = &from[url.len()..];
            } else {
                self.plain(&from[.."https://".len()]);
                rest = &from["https://".len()..];
            }
        }
        self.plain(rest);
    }

    /// A type: on the fill, in the editor's TypeScript colours.
    fn ty(&mut self, text: &str, elided: &[Range<usize>]) {
        let at = self.text.len();
        self.plain(text);
        for (range, ink) in type_inks(text, elided) {
            self.spans.push(Span {
                range: at + range.start..at + range.end,
                ink,
                fill: true,
                underline: false,
            });
        }
    }

    fn muted(&mut self, range: Range<usize>) {
        if !range.is_empty() {
            self.spans.push(Span {
                range,
                ink: Some(Ink::Muted),
                fill: false,
                underline: false,
            });
        }
    }

    fn finish(self) -> ShownLine {
        ShownLine {
            depth: self.depth,
            text: self.text.into(),
            spans: self.spans,
            links: self.links,
        }
    }
}

/// The colours of `text`, a TypeScript type, as stretches covering all of it:
/// the editor's highlighting of `type _ = <text>;`, and TypeScript's elisions
/// in the comment colour.
fn type_inks(text: &str, elided: &[Range<usize>]) -> Vec<(Range<usize>, Option<Ink>)> {
    let mut inks: Vec<Option<Ink>> = vec![None; text.len()];
    let source = format!("{TYPE_PREFIX}{text};");
    let rope = glint_text::Rope::from_str(&source);
    if let Ok(tree) = SyntaxTree::parse(LanguageId::TypeScript, &rope) {
        let range = TYPE_PREFIX.len()..TYPE_PREFIX.len() + text.len();
        for span in tree.highlights(&rope, range.clone()) {
            if span.kind == HighlightKind::Text {
                continue;
            }
            let start = span.range.start.clamp(range.start, range.end) - range.start;
            let end = span.range.end.clamp(range.start, range.end) - range.start;
            for ink in &mut inks[start..end] {
                *ink = Some(Ink::Syntax(span.kind));
            }
        }
    }
    for range in elided {
        // The host's ranges: only whole characters inside the type, in order.
        if range.start <= range.end
            && range.end <= text.len()
            && text.is_char_boundary(range.start)
            && text.is_char_boundary(range.end)
        {
            for ink in &mut inks[range.clone()] {
                *ink = Some(Ink::Elided);
            }
        }
    }
    let mut out: Vec<(Range<usize>, Option<Ink>)> = Vec::new();
    for (at, ink) in inks.into_iter().enumerate() {
        match out.last_mut() {
            Some((range, last)) if *last == ink => range.end = at + 1,
            _ => out.push((at..at + 1, ink)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> DetailPart {
        DetailPart::Text(text.to_string().into())
    }

    fn ty(text: &str) -> DetailPart {
        DetailPart::Type {
            text: text.to_string().into(),
            elided: Vec::new(),
        }
    }

    /// The recorded TS2345 (`crates/glint-lint/tests/fixtures/typescript`), read.
    fn assignable() -> DiagnosticDetail {
        DiagnosticDetail {
            lines: vec![
                DetailLine {
                    depth: 0,
                    parts: vec![
                        words("Argument of type "),
                        ty("(value: number) => number"),
                        words(" is not assignable to parameter of type "),
                        ty("(value: string, index: number) => Promise<void>"),
                        words("."),
                    ],
                },
                DetailLine {
                    depth: 1,
                    parts: vec![words(
                        "Types of parameters 'value' and 'value' are incompatible.",
                    )],
                },
                DetailLine {
                    depth: 2,
                    parts: vec![
                        words("Type "),
                        ty("string"),
                        words(" is not assignable to type "),
                        ty("number"),
                        words("."),
                    ],
                },
            ],
            source: Some("typescript".into()),
            code: Some("TS2345".into()),
            link: Some("https://typescript.tv/errors/ts2345".into()),
        }
    }

    /// The span that covers byte `at` of a line.
    fn span_at(line: &ShownLine, at: usize) -> Option<&Span> {
        line.spans.iter().find(|span| span.range.contains(&at))
    }

    /// The kind the editor gives each byte of `ty` inside `type _ = <ty>;`,
    /// read from the whole declaration as a TypeScript file.
    fn kinds_in_a_file(ty_text: &str) -> Vec<HighlightKind> {
        let prefix = "type _ = ";
        let source = format!("{prefix}{ty_text};");
        let rope = glint_text::Rope::from_str(&source);
        let tree = glint_syntax::SyntaxTree::parse(glint_syntax::LanguageId::TypeScript, &rope)
            .expect("parsed");
        let range = prefix.len()..prefix.len() + ty_text.len();
        let spans = glint_syntax::fill_gaps(range.clone(), &tree.highlights(&rope, range));
        let mut kinds = vec![HighlightKind::Text; ty_text.len()];
        for span in spans {
            for at in span.range {
                kinds[at - prefix.len()] = span.kind;
            }
        }
        kinds
    }

    /// A type takes the colours the editor gives the same text in a TypeScript file's
    /// `type _ = <the type>;`; TypeScript's elisions take the comment colour.
    #[test]
    fn types_take_typescripts_colours() {
        let long =
            "{ a1: string; a17: string; ... 23 more ...; f(x: (y: { ...; }) => void): void; }";
        let elided = vec![27..42, 55..58];
        assert_eq!(&long[27..42], "... 23 more ...");
        assert_eq!(&long[55..58], "...");
        for (text, elided) in [
            ("(value: number) => number", Vec::new()),
            ("Promise<Big>", Vec::new()),
            ("{ a: number; d: { g: { h: number; }; }; }", Vec::new()),
            ("\"danger\"", Vec::new()),
            ("`pre-${string}`", Vec::new()),
            (long, elided),
        ] {
            let detail = DiagnosticDetail {
                lines: vec![DetailLine {
                    depth: 0,
                    parts: vec![DetailPart::Type {
                        text: text.into(),
                        elided: elided.clone(),
                    }],
                }],
                ..DiagnosticDetail::default()
            };
            let shown = &shown_lines(&detail, true)[0];
            assert_eq!(shown.text.as_ref(), text);
            let expected = kinds_in_a_file(text);
            for at in 0..text.len() {
                let span = span_at(shown, at).unwrap_or_else(|| panic!("{text}: byte {at}"));
                assert!(span.fill, "{text}: a type is on the fill");
                let want = if elided.iter().any(|r| r.contains(&at)) {
                    Some(Ink::Elided)
                } else if expected[at] == HighlightKind::Text {
                    None
                } else {
                    Some(Ink::Syntax(expected[at]))
                };
                assert_eq!(span.ink, want, "{text}: byte {at} ({:?})", &text[at..]);
            }
        }
        // What the grammar says, as a reader of the card sees it.
        let kind = |text: &str, needle: &str| {
            let detail = DiagnosticDetail {
                lines: vec![DetailLine {
                    depth: 0,
                    parts: vec![ty(text)],
                }],
                ..DiagnosticDetail::default()
            };
            let shown = &shown_lines(&detail, true)[0];
            span_at(shown, text.find(needle).expect("needle")).and_then(|s| s.ink)
        };
        let typed = |ink: Option<Ink>| {
            matches!(
                ink,
                Some(Ink::Syntax(
                    HighlightKind::Type | HighlightKind::BuiltinType
                ))
            )
        };
        assert!(typed(kind("Promise<Big>", "Promise")));
        assert!(typed(kind("(value: number) => number", "number")));
        assert_eq!(
            kind("\"danger\"", "danger"),
            Some(Ink::Syntax(HighlightKind::String))
        );
        assert_eq!(
            kind("(value: number) => number", "value"),
            Some(Ink::Syntax(HighlightKind::Parameter))
        );
    }

    /// A detail's lines as drawn: indented by depth, types without quotes on the fill, names in
    /// quotes, and who says it muted after the last line with the code underlined and linked; an
    /// `https://` address in the words is a link too, another scheme is not.
    #[test]
    fn a_problem_reads_as_lines_with_code() {
        let lines = shown_lines(&assignable(), true);
        assert_eq!(lines.iter().map(|l| l.depth).collect::<Vec<_>>(), [0, 1, 2]);
        assert_eq!(
            lines[0].text.as_ref(),
            "Argument of type (value: number) => number is not assignable to parameter of type \
             (value: string, index: number) => Promise<void>."
        );
        assert_eq!(
            lines[1].text.as_ref(),
            "Types of parameters 'value' and 'value' are incompatible."
        );
        let last = &lines[2];
        assert_eq!(
            last.text.as_ref(),
            "Type string is not assignable to type number. typescript(TS2345)"
        );
        assert_eq!(
            as_text(&lines),
            "Argument of type (value: number) => number is not assignable to parameter of type \
             (value: string, index: number) => Promise<void>.\n  \
             Types of parameters 'value' and 'value' are incompatible.\n    \
             Type string is not assignable to type number. typescript(TS2345)"
        );
        // Types are on the fill; words and quoted names are not.
        let string_at = last.text.find("string").expect("string");
        assert!(span_at(last, string_at).is_some_and(|s| s.fill));
        assert!(span_at(last, 0).is_none_or(|s| !s.fill && s.ink.is_none()));
        assert!(lines[1].spans.is_empty(), "{:?}", lines[1].spans);
        // Who says it: muted; the code underlined and a link.
        let source_at = last.text.find("typescript(").expect("source");
        let code = last.text.find("TS2345").expect("code");
        let source = span_at(last, source_at).expect("muted");
        assert_eq!(source.ink, Some(Ink::Muted));
        assert!(!source.underline);
        let linked = span_at(last, code).expect("the code");
        assert_eq!(linked.ink, Some(Ink::Muted));
        assert!(linked.underline);
        assert_eq!(linked.range, code..code + "TS2345".len());
        assert_eq!(
            last.links,
            [(
                code..code + "TS2345".len(),
                SharedString::from("https://typescript.tv/errors/ts2345")
            )]
        );
        assert!(lines[0].links.is_empty() && lines[1].links.is_empty());

        // TS5101's address is a link; its full stop is not part of it.
        let option = DiagnosticDetail {
            lines: vec![
                DetailLine {
                    depth: 0,
                    parts: vec![words("Option 'baseUrl' is deprecated.")],
                },
                DetailLine {
                    depth: 1,
                    parts: vec![words("Visit https://aka.ms/ts6.")],
                },
            ],
            source: Some("typescript".into()),
            code: Some("TS5101".into()),
            link: None,
        };
        let lines = shown_lines(&option, true);
        let url = lines[1].text.find("https").expect("url");
        assert_eq!(
            lines[1].links,
            [(
                url..url + "https://aka.ms/ts6".len(),
                SharedString::from("https://aka.ms/ts6")
            )]
        );
        assert!(span_at(&lines[1], url).is_some_and(|s| s.underline));
        assert!(lines[1].text.ends_with("ts6. typescript(TS5101)"));
        let code = lines[1].text.find("TS5101").expect("code");
        assert!(
            span_at(&lines[1], code).is_some_and(|s| !s.underline),
            "a code without a link is not underlined"
        );

        // Only `https://` links: another scheme is plain.
        let mut odd = assignable();
        odd.link = Some("file:///etc/passwd".into());
        odd.lines[1] = DetailLine {
            depth: 1,
            parts: vec![words("See http://example.com and command:x.")],
        };
        let lines = shown_lines(&odd, true);
        assert!(lines.iter().all(|l| l.links.is_empty()), "{lines:?}");
    }

    /// Off (`glint.typescript.readableErrors`), a type keeps its quotes and
    /// no colour; the depth, who says it and the link stay.
    #[test]
    fn as_written_keeps_the_quotes() {
        let lines = shown_lines(&assignable(), false);
        assert_eq!(
            lines[2].text.as_ref(),
            "Type 'string' is not assignable to type 'number'. typescript(TS2345)"
        );
        assert!(
            lines[0].spans.iter().all(|s| !s.fill && s.ink.is_none()),
            "{:?}",
            lines[0].spans
        );
        assert_eq!(lines[2].links.len(), 1);
        assert_eq!(lines[2].depth, 2);
        // Who says it stays muted, the code underlined.
        let last = &lines[2];
        let source = last.text.find("typescript(").expect("source");
        let code = last.text.find("TS2345").expect("code");
        assert_eq!(
            span_at(last, source).map(|s| (s.ink, s.underline)),
            Some((Some(Ink::Muted), false))
        );
        assert_eq!(
            span_at(last, code).map(|s| (s.ink, s.underline)),
            Some((Some(Ink::Muted), true))
        );
        // The words of the line are not muted.
        assert!(span_at(last, 0).is_none_or(|s| s.ink.is_none()));
    }

    /// The host's elided ranges are checked: one that is reversed, runs past
    /// the type or cuts a character is left out, never a panic.
    #[test]
    fn odd_elisions_are_left_out() {
        let detail = DiagnosticDetail {
            lines: vec![DetailLine {
                depth: 0,
                parts: vec![DetailPart::Type {
                    text: "{ é; }".into(),
                    #[allow(clippy::reversed_empty_ranges)]
                    elided: vec![2..1, 3..99, 2..3],
                }],
            }],
            ..DiagnosticDetail::default()
        };
        let shown = &shown_lines(&detail, true)[0];
        assert!(
            shown.spans.iter().all(|s| s.ink != Some(Ink::Elided)),
            "{:?}",
            shown.spans
        );
    }

    /// A problem from a linter: its lines as written, who says it after them.
    #[test]
    fn a_plain_message_gets_the_same_frame() {
        let detail = DiagnosticDetail::plain("unused\n  twice")
            .source("eslint")
            .code("no-unused-vars");
        let lines = shown_lines(&detail, true);
        assert_eq!(
            lines
                .iter()
                .map(|l| (l.depth, l.text.to_string()))
                .collect::<Vec<_>>(),
            [
                (0, "unused".to_string()),
                (0, "  twice eslint(no-unused-vars)".to_string())
            ]
        );
        // No message at all: who says it alone.
        let lines = shown_lines(&DiagnosticDetail::plain("").source("rustc"), true);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text.as_ref(), "rustc");
    }
}
