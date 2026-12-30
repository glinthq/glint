//! TypeScript's messages read into lines and types, on the text real TypeScript wrote.
//! `fixtures/typescript/tsc-6.0.3.txt` is what `tsc --noEmit --pretty false` printed for the
//! fixture project (its app's project, then its legacy one), and `lsp-6.1.0.json` what
//! typescript-language-server 6.1.0 published for `src/errors.ts`; both were made with the
//! TypeScript `fixtures/tools` pins.

use glint_lint::typescript_message::{Part, explanation, read};

const TSC: &str = include_str!("fixtures/typescript/tsc-6.0.3.txt");
const LSP: &str = include_str!("fixtures/typescript/lsp-6.1.0.json");

/// The recorded `tsc` messages, as (line in the file, code, message): a
/// message's further lines are the indented ones under it.
fn tsc_messages() -> Vec<(u32, String, String)> {
    let mut out: Vec<(u32, String, String)> = Vec::new();
    for line in TSC.lines() {
        if line.starts_with(' ') {
            let last = out.last_mut().expect("a first line");
            last.2.push('\n');
            last.2.push_str(line);
            continue;
        }
        let (place, rest) = line.split_once("): ").expect("a place");
        let row = place
            .rsplit_once('(')
            .and_then(|(_, at)| at.split_once(','))
            .and_then(|(row, _)| row.parse().ok())
            .expect("a row");
        let rest = rest.split_once(' ').expect("a severity").1;
        let (code, message) = rest.split_once(": ").expect("a code");
        out.push((row, code.to_string(), message.to_string()));
    }
    out
}

/// The recorded `tsc` message for `code` on `row` of its file.
fn tsc(row: u32, code: &str) -> String {
    tsc_messages()
        .into_iter()
        .find(|(r, c, _)| *r == row && c == code)
        .map(|(_, _, message)| message)
        .unwrap_or_else(|| panic!("no {code} on line {row}"))
}

/// The types of a message, in order.
fn types(message: &str) -> Vec<String> {
    read(message)
        .into_iter()
        .flat_map(|line| line.parts)
        .filter_map(|part| match part {
            Part::Type { text, .. } => Some(text),
            Part::Text(_) => None,
        })
        .collect()
}

/// Every recorded message, put back together from the depth and the parts of its lines, is what
/// TypeScript wrote, so its names keep their quotes and nothing is lost; a server's text reads as
/// `tsc`'s.
#[test]
fn a_messages_lines_keep_their_words_and_depth() {
    for (row, _, message) in tsc_messages() {
        let again: Vec<String> = read(&message)
            .iter()
            .map(|line| {
                let words = line.parts.iter().map(|part| match part {
                    Part::Text(text) => text.clone(),
                    Part::Type { text, .. } => format!("'{text}'"),
                });
                "  ".repeat(line.depth) + &words.collect::<String>()
            })
            .collect();
        assert_eq!(again.join("\n"), message, "line {row}");
    }
    let server: serde_json::Value = serde_json::from_str(LSP).expect("json");
    let sent = server.as_array().expect("a list").iter().find_map(|sent| {
        (sent["code"] == 2345).then(|| sent["message"].as_str().expect("its text"))
    });
    assert_eq!(read(sent.expect("sent")), read(&tsc(10, "TS2345")));
    // An indentation no TypeScript writes, and an empty line.
    let odd = read("a\n   b\n\n    c");
    let depths: Vec<usize> = odd.iter().map(|line| line.depth).collect();
    assert_eq!(depths, [0, 1, 0, 2]);
    assert!(odd[2].parts.is_empty());
}

/// A fragment next to `type` or `types` (or joined to one by `and` or `or`) is a type, whatever
/// quotes it has inside; a name, a module, a signature and a keyword are not, and an apostrophe
/// inside a word is no quote.
#[test]
fn types_and_names() {
    for (message, expected) in [
        (
            tsc(10, "TS2345"),
            vec![
                "(value: number) => number",
                "(value: string, index: number) => Promise<void>",
                "string",
                "number",
            ],
        ),
        (
            tsc(12, "TS2322"),
            vec![
                r#""danger""#,
                r#""link" | "outline" | "primary" | "secondary" | "ghost" | "destructive""#,
            ],
        ),
        (tsc(14, "TS2339"), vec!["{ a: number; }"]),
        // A module, names and an option.
        (tsc(15, "TS2307"), vec![]),
        (tsc(16, "TS2552"), vec![]),
        (tsc(3, "TS5101"), vec![]),
        // An overload's signature is not one.
        (
            tsc(17, "TS2769"),
            vec!["number", "string", "number", "boolean"],
        ),
        // `has an 'any' type`, `the types '1' and '2'`.
        (tsc(18, "TS7006"), vec!["any"]),
        (tsc(19, "TS2367"), vec!["1", "2"]),
        // `can't be used to index type`.
        (
            tsc(20, "TS7053"),
            vec!["any", r#""x""#, "{ a: number; }", "{ a: number; }"],
        ),
        (tsc(22, "TS2322"), vec![r#""nope""#, r#""it's""#]),
        (tsc(23, "TS2322"), vec!["`pre-${string}`", "() => void"]),
        (tsc(24, "TS2739"), vec!["{ a: string; b: number; }", "Big"]),
        // A fragment that ends its line, and a quote that never closes.
        (
            "Type 'A' is not assignable to type 'B'".into(),
            vec!["A", "B"],
        ),
        ("Type 'A is odd".into(), vec![]),
    ] {
        assert_eq!(types(&message), expected, "{message}");
    }
}

/// TypeScript's elisions in a type are marked; the rest of the type is type.
#[test]
fn elisions_are_marked() {
    let long = tsc(21, "TS2322");
    let lines = read(&long);
    let Part::Type { text, elided } = lines[0]
        .parts
        .iter()
        .find(|part| matches!(part, Part::Type { text, .. } if text.starts_with("{ a1")))
        .expect("the long type")
    else {
        unreachable!()
    };
    let marked: Vec<&str> = elided.iter().map(|range| &text[range.clone()]).collect();
    assert_eq!(marked, ["... 23 more ...", "..."], "{text}");
    assert!(text[elided[1].end..].starts_with("; }) => void"));
    // A rest parameter or a spread is not an elision.
    let Part::Type { elided, .. } =
        &read("Type '(...args: string[]) => [...T]' is wrong.")[0].parts[1]
    else {
        panic!("a type")
    };
    assert!(elided.is_empty());
}

/// A code typescript.tv explains links to its page, written as `tsc` writes it or as a server sends
/// it; others do not link.
#[test]
fn explanation_links() {
    let page = Some("https://typescript.tv/errors/ts2322");
    for (code, link) in [
        ("TS2322", page),
        ("ts2322", page),
        ("2322", page),
        ("TS9999", None),
        ("abc", None),
        ("", None),
    ] {
        assert_eq!(explanation(code).as_deref(), link, "{code}");
    }
}
