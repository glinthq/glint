//! How the hover card draws a problem: its message read into lines and code, who says it and its
//! code apart, and where the code is explained.
//!
//! TypeScript's messages, from `tsc` and from the TypeScript server alike, are
//! read with [`glint_lint::typescript_message`]: their chain of reasons keeps
//! its depth and their types become code. Every other problem keeps its lines
//! as written. Who says it and the code are drawn muted after the message, the
//! code a link when there is a page for it: typescript.tv's for TypeScript, a
//! language server's own `codeDescription` (rust-analyzer's for rustc's
//! codes) for any server, so every linter and server gets the same frame.

use glint_editor::{DetailLine, DetailPart, DiagnosticDetail};
use glint_lint::typescript_message::{self, Part};
use glint_lint::{Finding, Linter};

/// A linter's finding: `tsc`'s read as TypeScript's, its code linked to its
/// page; another linter's as written, with its rule.
pub fn of_finding(finding: &Finding) -> DiagnosticDetail {
    let code = finding.code.as_deref().filter(|code| !code.is_empty());
    let detail = match (finding.linter, code) {
        (Linter::TypeScript, Some(code)) => typescript(&finding.message, code),
        _ => DiagnosticDetail::plain(&finding.message),
    }
    .source(finding.linter.id());
    match code {
        Some(code) => detail.code(code.to_string()),
        None => detail,
    }
}

/// A language server's diagnostic: TypeScript's (its source `typescript` or
/// `ts`, its code a number) read as TypeScript's; any other as written. The
/// server's own page for the code (`codeDescription`, `https://` only) is the
/// link; for TypeScript without one, typescript.tv's.
pub fn of_server(d: &glint_lsp::Diagnostic, server: &str) -> DiagnosticDetail {
    let source = d.source.as_deref().unwrap_or(server);
    let code = d.code.as_deref().filter(|code| !code.is_empty());
    let typescripts = matches!(source, "typescript" | "ts")
        && code.is_some_and(|code| code.bytes().all(|b| b.is_ascii_digit()));
    let mut detail = match code {
        Some(code) if typescripts => typescript(&d.message, code),
        _ => DiagnosticDetail::plain(&d.message),
    }
    .source(source.to_string());
    if let Some(code) = code {
        detail = detail.code(code.to_string());
    }
    let described = d.raw["codeDescription"]["href"]
        .as_str()
        .filter(|href| href.starts_with("https://"));
    detail.link = described
        .map(|href| href.to_string().into())
        .or(detail.link);
    detail
}

/// TypeScript's `message` read into lines and types, and the page that
/// explains `code` when typescript.tv has one.
fn typescript(message: &str, code: &str) -> DiagnosticDetail {
    let lines = typescript_message::read(message)
        .into_iter()
        .map(|line| DetailLine {
            depth: line.depth,
            parts: line
                .parts
                .into_iter()
                .map(|part| match part {
                    Part::Text(text) => DetailPart::Text(text.into()),
                    Part::Type { text, elided } => DetailPart::Type {
                        text: text.into(),
                        elided,
                    },
                })
                .collect(),
        })
        .collect();
    let detail = DiagnosticDetail::new(lines);
    match typescript_message::explanation(code) {
        Some(page) => detail.link(page),
        None => detail,
    }
}

#[cfg(test)]
mod tests {
    use glint_lint::{Position, Severity};

    use super::*;

    /// TypeScript's message is read into lines and types, whether `tsc` or a server says it; any
    /// other stays as written. The code leads to typescript.tv's page or, before it, to the one the
    /// server gives, over `https` only.
    #[test]
    fn a_problem_in_the_card_by_who_says_it() {
        const MESSAGE: &str = "Type 'A' is not assignable to type 'B'.\n  Property 'b' is missing.";
        // Here `>` is a step down in the chain and what is between backticks is a type.
        let read = "Type `A` is not assignable to type `B`.\n> Property 'b' is missing.";
        let finding = |linter, code: Option<&str>| {
            of_finding(&Finding {
                path: "src/a.ts".into(),
                start: Position::new(9, 6),
                end: Position::new(9, 11),
                severity: Severity::Error,
                message: MESSAGE.into(),
                linter,
                code: code.map(Into::into),
                fixable: false,
            })
        };
        let server = |source: Option<&str>, code: &str, page: &str| {
            let diagnostic = glint_lsp::Diagnostic {
                range: glint_text::Point::new(9, 6)..glint_text::Point::new(9, 11),
                severity: glint_lsp::Severity::Error,
                message: MESSAGE.into(),
                source: source.map(Into::into),
                code: Some(code.into()),
                unnecessary: false,
                deprecated: false,
                raw: serde_json::json!({ "codeDescription": { "href": page } }),
            };
            of_server(&diagnostic, "gopls")
        };
        let typescript_tv = "https://typescript.tv/errors/ts2345";
        for (detail, lines, who, link) in [
            (
                finding(Linter::TypeScript, Some("TS2345")),
                read,
                "typescript TS2345",
                typescript_tv,
            ),
            // Nothing there explains it.
            (
                finding(Linter::TypeScript, Some("TS9999")),
                read,
                "typescript TS9999",
                "",
            ),
            (
                finding(Linter::Eslint, Some("eqeqeq")),
                MESSAGE,
                "eslint eqeqeq",
                "",
            ),
            (finding(Linter::Ruff, None), MESSAGE, "ruff ", ""),
            (
                server(Some("typescript"), "2345", ""),
                read,
                "typescript 2345",
                typescript_tv,
            ),
            // vtsls and VS Code say `ts`.
            (
                server(Some("ts"), "2345", ""),
                read,
                "ts 2345",
                typescript_tv,
            ),
            (server(Some("ts"), "x2345", ""), MESSAGE, "ts x2345", ""),
            (
                server(Some("Pyright"), "2345", ""),
                MESSAGE,
                "Pyright 2345",
                "",
            ),
            (server(None, "W1", ""), MESSAGE, "gopls W1", ""),
            (
                server(Some("ts"), "2345", "https://example.com/2345"),
                read,
                "ts 2345",
                "https://example.com/2345",
            ),
            (
                server(Some("rustc"), "E0308", "https://example.com/E0308"),
                MESSAGE,
                "rustc E0308",
                "https://example.com/E0308",
            ),
            (
                server(Some("rustc"), "E0308", "http://example.com/E0308"),
                MESSAGE,
                "rustc E0308",
                "",
            ),
        ] {
            let shown = detail.lines.iter().map(|line| {
                let parts = line.parts.iter().map(|part| match part {
                    DetailPart::Text(text) => text.to_string(),
                    DetailPart::Type { text, .. } => format!("`{text}`"),
                });
                "> ".repeat(line.depth) + &parts.collect::<String>()
            });
            assert_eq!(shown.collect::<Vec<_>>().join("\n"), lines, "{who}");
            let source = detail.source.unwrap_or_default();
            assert_eq!(format!("{source} {}", detail.code.unwrap_or_default()), who);
            assert_eq!(detail.link.unwrap_or_default(), link, "{who}");
        }
    }
}
