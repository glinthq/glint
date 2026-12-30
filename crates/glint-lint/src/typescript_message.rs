//! TypeScript's messages read into lines and types.
//!
//! TypeScript writes the same message for a problem through `tsc` and through
//! its language server: the first line says what is wrong, and each further
//! line, two spaces deeper per level, says why the line above it holds
//! (`Type 'Big' is not assignable to …` → `Types of property 'a' are
//! incompatible.` → `Type 'string' is not assignable to type 'number'.`).
//! Types and names are in single quotes. [`read`] gives each line's depth and
//! tells the types from the rest of its words, so the editor can draw a type as
//! code; [`explanation`] gives the page that explains an error code.
//!
//! The words are read as English: a message `tsc --locale` wrote in another
//! language has no types here, only its words, quotes and all.
//!
//! ```
//! use glint_lint::typescript_message::{Part, read};
//! let lines = read("Type 'string' is not assignable to type 'number'.\n  Types of property 'a' differ.");
//! assert_eq!(lines[1].depth, 1);
//! assert!(matches!(&lines[0].parts[1], Part::Type { text, .. } if text == "string"));
//! ```

use std::ops::Range;
use std::sync::LazyLock;

/// One line of a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// How deep in the chain of reasons it is: 0 for the first line, one more
    /// for each two spaces TypeScript put before it.
    pub depth: usize,
    /// Its words and types, in order. Put back together (a type inside single
    /// quotes) they are the line as TypeScript wrote it, without its
    /// indentation.
    pub parts: Vec<Part>,
}

/// A piece of a line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    /// Words as TypeScript wrote them; a quoted name (`'value'`, a module, a
    /// signature) keeps its quotes.
    Text(String),
    /// A type, without the quotes around it.
    Type {
        /// The type as TypeScript printed it: `{ a: number; }`.
        text: String,
        /// Byte ranges of `text` that TypeScript left out of a long type:
        /// `... 23 more ...`, and the `...` of `{ ...; }`.
        elided: Vec<Range<usize>>,
    },
}

/// The error codes typescript.tv explains, sorted: each has a page at
/// `https://typescript.tv/errors/ts<code>`. TypeScript has no page of its
/// own per code. The list is the site's (`typescript_codes.txt`), refreshed by
/// hand, so a code without a page is not offered as a link.
static EXPLAINED_CODES: LazyLock<Vec<u32>> = LazyLock::new(|| {
    let mut codes: Vec<u32> = include_str!("typescript_codes.txt")
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| line.parse().ok())
        .collect();
    codes.sort_unstable();
    codes.dedup();
    codes
});

/// The page that explains `code`, written as `tsc` writes it (`TS2322`) or as
/// a language server sends it (`2322`), when typescript.tv has one.
pub fn explanation(code: &str) -> Option<String> {
    let digits = code
        .strip_prefix("TS")
        .or_else(|| code.strip_prefix("ts"))
        .unwrap_or(code);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let number: u32 = digits.parse().ok()?;
    EXPLAINED_CODES.binary_search(&number).ok()?;
    Some(format!("https://typescript.tv/errors/ts{number}"))
}

/// `message` read into its lines: each line's depth in the chain, and its
/// types told from its other words.
///
/// A quoted fragment is a type when the word just before it is `type` or
/// `types` (`Argument of type '…'`, `the types '1' and …`), when the word
/// just after it is `type` (`has an 'any' type`), or when it follows a type
/// through `and` or `or` (`types '1' and '2'`). Every other fragment is a
/// name, a module, a signature or a keyword, and stays as written.
pub fn read(message: &str) -> Vec<Line> {
    message
        .lines()
        .map(|line| {
            let text = line.trim_start_matches(' ');
            Line {
                depth: (line.len() - text.len()) / 2,
                parts: parts(text.trim_end()),
            }
        })
        .collect()
}

/// The words and types of one line (without its indentation).
fn parts(line: &str) -> Vec<Part> {
    let bytes = line.as_bytes();
    let mut parts = Vec::new();
    // Where the words not yet pushed start.
    let mut words_from = 0;
    // Where the last fragment ended, when it was a type.
    let mut last_type_end: Option<usize> = None;
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'\'' || !opens(bytes, at) {
            at += 1;
            continue;
        }
        let Some(close) = closing(bytes, at) else {
            at += 1;
            continue;
        };
        let inner = &line[at + 1..close];
        let after_type =
            last_type_end.is_some_and(|end| matches!(line[end..at].trim(), "and" | "or"));
        let is_type = !inner.is_empty()
            && (after_type
                || is_type_word(last_word(&line[..at]))
                || first_word(&line[close + 1..]).eq_ignore_ascii_case("type"));
        if is_type {
            if words_from < at {
                parts.push(Part::Text(line[words_from..at].to_string()));
            }
            parts.push(Part::Type {
                text: inner.to_string(),
                elided: elisions(inner),
            });
            words_from = close + 1;
            last_type_end = Some(close + 1);
        } else {
            last_type_end = None;
        }
        // A quote inside a fragment that is not a type opens nothing.
        at = close + 1;
    }
    if words_from < line.len() {
        parts.push(Part::Text(line[words_from..].to_string()));
    }
    parts
}

/// Whether the `'` at `at` opens a fragment: it starts the line or follows a
/// space, `(` or `,` (an apostrophe inside a word, `can't`, does not).
fn opens(bytes: &[u8], at: usize) -> bool {
    at == 0 || matches!(bytes[at - 1], b' ' | b'(' | b',')
}

/// The `'` that closes the fragment opened at `open`: the first one followed
/// by the end of the line, a space or `.,:;?)`. The `'` of `'"it's"'` that sits
/// inside the type is followed by a letter, so it does not close it.
fn closing(bytes: &[u8], open: usize) -> Option<usize> {
    (open + 1..bytes.len()).find(|&at| {
        bytes[at] == b'\''
            && bytes
                .get(at + 1)
                .is_none_or(|next| matches!(next, b' ' | b'.' | b',' | b':' | b';' | b'?' | b')'))
    })
}

/// The last word of `text`, without the punctuation around it.
fn last_word(text: &str) -> &str {
    text.split_whitespace()
        .next_back()
        .unwrap_or_default()
        .trim_matches(|c: char| !c.is_alphanumeric())
}

/// The first word of `text`: its first run of letters after any spaces.
fn first_word(text: &str) -> &str {
    let text = text.trim_start();
    let end = text
        .find(|c: char| !c.is_alphabetic())
        .unwrap_or(text.len());
    &text[..end]
}

fn is_type_word(word: &str) -> bool {
    word.eq_ignore_ascii_case("type") || word.eq_ignore_ascii_case("types")
}

/// Where TypeScript left part of a long type out: `... 23 more ...`, and a
/// lone `...` (`{ ...; }`). A rest parameter or a spread (`...args`, `[...T]`)
/// is part of the type.
fn elisions(ty: &str) -> Vec<Range<usize>> {
    let bytes = ty.as_bytes();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(found) = ty[from..].find("...") {
        let start = from + found;
        let after = start + 3;
        if let Some(count) = ty[after..].strip_prefix(' ') {
            let digits = count.bytes().take_while(u8::is_ascii_digit).count();
            if digits > 0 && count[digits..].starts_with(" more ...") {
                let end = after + 1 + digits + " more ...".len();
                out.push(start..end);
                from = end;
                continue;
            }
        }
        let spreads = bytes.get(after).is_some_and(|next| {
            next.is_ascii_alphanumeric() || matches!(next, b'_' | b'$' | b'[' | b'(' | b'{' | b'.')
        });
        if !spreads {
            out.push(start..after);
        }
        from = after;
    }
    out
}
