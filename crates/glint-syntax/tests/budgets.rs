//! Performance budgets from the glint-syntax contract, measured on realistic text:
//!
//! * highlights for ~80 visible lines: < 1 ms
//! * incremental reparse after one keystroke in a 10k-line file: < 2 ms
//!
//! `cargo perf-test -p glint-syntax` times the `#[perf]` tests below against them; `cargo test`
//! runs each once and holds no time.

use std::cell::RefCell;
use std::collections::HashMap;

use glint_syntax::{LanguageId, Rope, SyntaxTree, TextEdit};

const VISIBLE_LINES: usize = 80;
const TARGET_LINES: usize = 10_000;

/// Real code from this crate, repeated up to `TARGET_LINES` lines.
fn rust_10k() -> String {
    let sources = [
        include_str!("../src/syntax.rs"),
        include_str!("../src/highlight.rs"),
        include_str!("../src/language.rs"),
        include_str!("../src/outline.rs"),
        include_str!("../src/structure.rs"),
        include_str!("../src/grammar.rs"),
        include_str!("adversarial.rs"),
    ];
    repeat_to_lines(&sources)
}

fn typescript_10k() -> String {
    let block = r#"export interface Item<T> { id: number; value: T; tags?: string[] }
/** Stores items. */
export class Store<T> {
  private items: Map<number, Item<T>> = new Map();
  constructor(private readonly name: string) {}
  add(item: Item<T>): void {
    if (this.items.has(item.id)) { throw new Error(`duplicate ${item.id}`); }
    this.items.set(item.id, item);
  }
  find(predicate: (item: Item<T>) => boolean): Item<T> | undefined {
    for (const item of this.items.values()) { if (predicate(item)) return item; }
    return undefined;
  }
}
export const toLabel = (n: number): string => `#${n.toString(16)}`;
"#;
    repeat_to_lines(&[block])
}

fn markdown_10k() -> String {
    let block = r#"## Section

Some *emphasis*, **strong** text with `inline code` and a [link](https://example.com).
Another line of the same paragraph.

- item one with `code`
- item two

```rust
fn example(x: u32) -> u32 { println!("{x}"); x * 2 }
```

> A quote with *style*.

"#;
    repeat_to_lines(&[block])
}

fn repeat_to_lines(sources: &[&str]) -> String {
    let mut text = String::new();
    let mut lines = 0;
    'outer: loop {
        for source in sources {
            for line in source.lines() {
                text.push_str(line);
                text.push('\n');
                lines += 1;
                if lines == TARGET_LINES {
                    break 'outer;
                }
            }
        }
    }
    text
}

fn line_starts(text: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect()
}

/// A parsed 10,000-line text of each language, made once a process: a `#[perf]` test's
/// iterations then time the work, not the parse.
struct Parsed {
    text: String,
    rope: Rope,
    tree: SyntaxTree,
}

thread_local! {
    static PARSED: RefCell<HashMap<&'static str, Parsed>> = RefCell::new(HashMap::new());
}

/// The 10,000-line text of `language` these budgets are measured on.
fn text_10k(language: LanguageId) -> String {
    match language {
        LanguageId::TypeScript => typescript_10k(),
        LanguageId::Markdown => markdown_10k(),
        _ => rust_10k(),
    }
}

/// Runs `work` on `text` parsed as `language`, kept under `name` for the rest of the
/// process.
fn with_parsed<T>(
    name: &'static str,
    language: LanguageId,
    text: impl FnOnce() -> String,
    work: impl FnOnce(&mut Parsed) -> T,
) -> T {
    PARSED.with(|parsed| {
        let mut parsed = parsed.borrow_mut();
        let entry = parsed.entry(name).or_insert_with(|| {
            let text = text();
            let rope = Rope::from_str(&text);
            let tree = SyntaxTree::parse(language, &rope).expect("parse");
            Parsed { text, rope, tree }
        });
        work(entry)
    })
}

const KEYWORDS: &[&str] = &[
    "fn",
    "let",
    "pub",
    "use",
    "impl",
    "struct",
    "enum",
    "const",
    "static",
    "export",
    "interface",
    "class",
    "private",
    "readonly",
    "constructor",
    "return",
    "for",
    "if",
    "else",
    "new",
    "throw",
    "this",
    "void",
    "string",
    "number",
    "boolean",
    "undefined",
    "type",
    "async",
    "await",
    "match",
    "mod",
    "self",
    "Self",
    "true",
    "false",
    "while",
    "loop",
    "break",
    "continue",
    "where",
    "trait",
    "dyn",
    "mut",
    "ref",
    "as",
    "in",
    "of",
    "typeof",
    "function",
    "crate",
    "super",
    "unsafe",
    "extern",
    "move",
    "map",
];

/// Byte offset in `line` where the keystroke goes: the end of its first name, so that the
/// text stays valid.
fn keystroke_column(line: &str) -> usize {
    let mut start = None;
    for (i, c) in line
        .char_indices()
        .chain(std::iter::once((line.len(), ' ')))
    {
        let word_char = c.is_alphanumeric() || c == '_';
        match (start, word_char) {
            (None, true) => start = Some(i),
            (Some(s), false) => {
                let word = &line[s..i];
                let identifier = word.len() >= 3
                    && !word.starts_with(|c: char| c.is_ascii_digit())
                    && !KEYWORDS.contains(&word);
                if identifier {
                    return i;
                }
                start = None;
            }
            _ => {}
        }
    }
    0
}

/// Highlights for 80 visible lines of a 10,000-line file, 20 places in it, in each of Rust,
/// TypeScript and Markdown.
///
/// Budget (`cargo perf-test`): under 1 ms a place, so under 60 ms an iteration.
#[glint_perf_macros::perf]
fn highlights_of_80_visible_lines() {
    for (name, language) in [
        ("Rust", LanguageId::Rust),
        ("TypeScript", LanguageId::TypeScript),
        ("Markdown", LanguageId::Markdown),
    ] {
        with_parsed(
            name,
            language,
            || text_10k(language),
            |parsed| {
                let starts = line_starts(&parsed.text);
                let windows = starts.len().saturating_sub(VISIBLE_LINES + 1);
                let mut buffer = Vec::new();
                for i in 0..20 {
                    let first = (i * 7919) % windows.max(1);
                    let range = starts[first]..starts[first + VISIBLE_LINES];
                    parsed
                        .tree
                        .highlights_into(&parsed.rope, range, &mut buffer);
                    assert!(!buffer.is_empty());
                }
            },
        );
    }
}

/// A keystroke in an identifier of a 10,000-line file and the reparse after it, then the
/// delete that takes it back and its reparse: 20 places, in Rust and TypeScript.
///
/// Budget (`cargo perf-test`): under 2 ms a reparse, so under 80 ms an iteration for each language.
/// tree-sitter-md's block scanner defeats incremental reuse (a 1-byte edit in a 10k-line document
/// re-parses most of it, ~45 ms in plain tree-sitter), so Markdown is not held to it: its reparses
/// belong on a background thread (see the crate docs).
#[glint_perf_macros::perf]
fn reparse_after_a_keystroke() {
    for (name, language) in [
        ("Rust", LanguageId::Rust),
        ("TypeScript", LanguageId::TypeScript),
    ] {
        with_parsed(
            name,
            language,
            || text_10k(language),
            |parsed| {
                let starts = line_starts(&parsed.text);
                for i in 0..20 {
                    let line = 50 + (i * 4099) % (starts.len() - 100);
                    let at = starts[line]
                        + keystroke_column(&parsed.text[starts[line]..starts[line + 1]]);
                    let insert = TextEdit::insert(&parsed.rope, at, "x");
                    parsed.rope.insert(at, "x");
                    parsed.tree.edit(&[insert]);
                    parsed.tree.reparse(&parsed.rope);
                    let delete = TextEdit::replace(&parsed.rope, at..at + 1, "");
                    parsed.rope.remove(at..at + 1);
                    parsed.tree.edit(&[delete]);
                    parsed.tree.reparse(&parsed.rope);
                }
            },
        );
    }
}

/// All the link spans of a 10,000-line TypeScript file (imports, a web address in a comment, the
/// rest code).
///
/// Budget (`cargo perf-test`): under 5 ms.
#[glint_perf_macros::perf]
fn finding_links_is_fast() {
    let block = r#"import { Store } from "./store";
import type { Item } from "@/lib/item";
// See https://tryglint.dev/docs/links for the rules.
export const load = () => import("./lazy");
"#;
    let text = || repeat_to_lines(&[block, &typescript_10k()[..2000]]);
    let found = with_parsed("links", LanguageId::TypeScript, text, |parsed| {
        parsed.tree.links(&parsed.rope, 0..parsed.rope.len())
    });
    assert!(found.len() > 300, "found {} spans", found.len());
}
