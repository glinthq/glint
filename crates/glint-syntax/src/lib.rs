//! # glint-syntax
//!
//! UI-independent syntax layer of Glint: a language registry, tree-sitter parsing straight
//! from a [`Rope`] (no full-text copies), incremental reparsing, highlighting with injected
//! languages, document outline and structural helpers. Nothing here depends on GPUI.
//!
//! ## Languages
//!
//! [`LanguageId`] uses VS Code language ids (`rust`, `typescriptreact`, `csharp`,
//! `shellscript`, `dockerfile`, `git-commit`, `objective-c`, ...; [`LanguageId::ALL`] lists
//! all of them). [`detect`] maps a path to a language the way VS Code does (file names such
//! as `Dockerfile` or `CMakeLists.txt`, patterns such as `.env.*`, extensions);
//! [`LanguageId::info`] gives the display name, file associations, comment tokens, bracket
//! pairs and auto-closing pairs.
//!
//! Most languages have a tree-sitter grammar. The others (`ignore`, `log`, `csv`, `fsharp`,
//! `latex`, ... — [`LanguageId::has_grammar`] is `false`) are still detected and named, and
//! get comment toggling, brackets and auto-pairs; [`SyntaxTree::parse`] fails for them with
//! [`ParseError::NoGrammar`]. Some languages share a grammar: `hlsl` and `cuda-cpp` parse as
//! C++, `dotenv` as Java properties, `terraform` as HCL, `vue` as HTML with Vue-specific
//! injections (`<script lang="ts">`, directive attribute values).
//!
//! ## Syntax state
//!
//! [`SyntaxTree`] holds the document tree plus one layer per injection (Markdown inline
//! content and fenced code blocks, `<script>`/`<style>` in HTML, Rust macro arguments,
//! tagged template literals in JS/TS, front matter). The HTML of a PHP file is one layer
//! over all the text between its PHP code, so `<p><?= $a ?></p>` is one element; edits
//! rebuild it from its old ranges and the edited text, not from a query of the whole file. It is `Send + Sync + Clone`; clones
//! share tree nodes, so a snapshot can be re-parsed on a background thread.
//!
//! Typical flow per change set:
//!
//! 1. UI thread: apply the change to the text, call [`SyntaxTree::edit`] with the
//!    [`TextEdit`]s (cheap; highlights stay usable, positions are already correct).
//! 2. Background (or inline for small files): [`SyntaxTree::reparse`] with the new rope —
//!    an incremental parse that reuses the old tree and only re-discovers injections in the
//!    changed regions. [`SyntaxTree::reparse_with`] takes a [`ParseControl`] with a time limit;
//!    an interrupted reparse keeps the injection layers it finished, so retrying with the
//!    same time slice converges.
//! 3. If more edits arrived while a background reparse ran, apply them to the parsed tree
//!    with [`SyntaxTree::edit`] and reparse again.
//!
//! ## Queries
//!
//! * [`SyntaxTree::highlights`] — sorted, non-overlapping [`HighlightSpan`]s for a byte
//!   range; the innermost capture wins and injected languages win over their host.
//!   [`HighlightKind`] mirrors `glint_theme::SyntaxColors` one to one; use [`fill_gaps`]
//!   to get contiguous runs.
//! * [`SyntaxTree::outline`] — [`Symbol`]s with kind, ranges and nesting depth (for the
//!   Structure island and the info-bar breadcrumbs: the symbols whose `range` contains the
//!   cursor).
//! * [`SyntaxTree::folding_ranges`] — [`FoldRange`]s for the gutter fold chevrons.
//! * [`SyntaxTree::expand_selection`] / [`SyntaxTree::shrink_selection`],
//!   [`SyntaxTree::matching_bracket`],
//!   [`SyntaxTree::scope_at`] (string / comment, for auto-pairs `notIn`; the end of a line
//!   comment counts as inside it) and [`SyntaxTree::language_at`] (comment tokens inside
//!   injections).
//! * [`SyntaxTree::tag_pair`] — the opening and closing tag names ([`TagPair`]) of the
//!   element whose tag holds an offset, in HTML, XML, Vue, Svelte and JSX, also in
//!   injected layers (the HTML of a PHP file).
//!
//! * [`SyntaxTree::links`] — the [`LinkSpan`]s of a range that may name a file or a web address
//!   (module specifiers, CSS and HTML references, Markdown links), and [`web_addresses`] for any
//!   text, as VS Code's link providers find them. Whether a path names a file is for the resolver
//!   to say.
//! ## Example
//!
//! ```
//! use glint_syntax::{HighlightKind, LanguageId, Rope, SymbolKind, SyntaxTree, TextEdit, detect};
//! use std::path::Path;
//! let language = detect(Path::new("src/main.rs")).unwrap();
//! assert_eq!(language, LanguageId::Rust);
//! assert_eq!(language.line_comment(), Some("//"));
//! let mut text = Rope::from_str("fn main() {\n    let answer = 42;\n}\n");
//! let mut syntax = SyntaxTree::parse(language, &text).unwrap();
//! // Highlight the first line.
//! let spans = syntax.highlights(&text, 0..12);
//! assert_eq!(spans[0].range, 0..2); // `fn`
//! assert_eq!(spans[0].kind, HighlightKind::Keyword);
//! // Type `_value` after `answer`: edit the text, then the tree, then reparse.
//! let at = 26;
//! let edit = TextEdit::insert(&text, at, "_value");
//! text.insert(at, "_value");
//! syntax.edit(&[edit]);
//! syntax.reparse(&text);
//! // Outline and structural selection.
//! let outline = syntax.outline(&text);
//! assert_eq!(outline[0].name, "main");
//! assert_eq!(outline[0].kind, SymbolKind::Function);
//! let word = syntax.expand_selection(at..at).unwrap();
//! assert_eq!(&text.to_string()[word], "answer_value");
//! // Auto-pairs: no closing quote inside a comment, even at the end of the line.
//! let comment = Rope::from_str("let x = 1; // don");
//! let tree = SyntaxTree::parse(LanguageId::Rust, &comment).unwrap();
//! assert_eq!(tree.scope_at(&comment, comment.len()), Some(glint_syntax::PairScope::Comment));
//! // Folding: rows 1..=1 hide behind row 0, the closing brace stays visible.
//! let fold = &syntax.folding_ranges()[0];
//! assert_eq!((fold.start_row, fold.end_row), (0, 1));
//! ```
//!
//! ## Highlight queries
//!
//! Each grammar uses the queries bundled with its crate plus Glint supplements in
//! `queries/<grammar>/` (attributes, lifetimes, macros, `self`, control-flow keywords,
//! literals, parameters, ...). TOML, Kotlin, HCL, Perl, Groovy, GraphQL and Julia use only
//! Glint's queries (their crates export none). Capture names map onto [`HighlightKind`] by
//! longest dotted prefix ([`HighlightKind::from_capture_name`]). When several patterns
//! capture the same node, the convention the query was written for decides (last pattern
//! wins for most grammars, first for Go, JSON, CSS and Nix). Neovim-style `#lua-match?`
//! predicates in bundled queries are translated to `#match?`; patterns with other
//! predicates the Rust binding cannot evaluate are disabled. Comments are opaque: nothing
//! nested in a comment capture shows through. [`query_errors`] compiles every query (a test
//! keeps it empty).
//!
//! ## Performance
//!
//! The `#[perf]` tests of `tests/budgets.rs` do this on 10k-line files, and `cargo perf-test -p
//! glint-syntax` times them. Typical medians on an M-series Mac, dev profile (dependencies at
//! `opt-level = 3`):
//!
//! | 10k lines  | highlights, 80 lines | reparse after a keystroke | full parse |
//! |------------|----------------------|---------------------------|------------|
//! | Rust       | 0.22 ms              | 0.45 ms                   | ~41 ms     |
//! | TypeScript | 0.40 ms              | 1.2 ms                    | ~51 ms     |
//! | Markdown   | 0.18 ms              | 5.5 ms (*)                | ~120 ms    |
//!
//! (*) tree-sitter-md's block scanner defeats incremental reuse (plain tree-sitter needs
//! ~6 ms for a one-byte edit in this file), so Markdown reparses cost a large part of a full
//! parse; run them on a background thread (positions stay correct after
//! [`SyntaxTree::edit`] in the meantime). Its inline grammar also mis-parses when re-parsed
//! from a shifted old tree, so inline layers are always parsed fresh.
//!
//! Limits: at most 262 144 injection layers are parsed per (re)parse (a guard against
//! pathological input; a Markdown paragraph is one layer) and injections nest at most four
//! levels deep. tree-sitter addresses bytes with `u32`, so documents must stay below 4 GiB.

#![warn(missing_docs)]
#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used)]

mod edit;
mod fold;
mod grammar;
mod highlight;
mod kind;
mod language;
mod links;
mod outline;
#[cfg(test)]
#[path = "../../glint-platform/src/seeds.rs"]
#[allow(dead_code)]
mod seeds;
mod structure;
mod syntax;
mod tags;
mod text;
pub mod textmate;

pub use edit::{Point, TextEdit};
pub use fold::FoldRange;
pub use grammar::query_errors;
pub use highlight::{HighlightSpan, fill_gaps};
pub use kind::HighlightKind;
pub use language::{
    AutoPair, BracketPair, EnterRuleSet, LanguageId, LanguageInfo, PairScope, UnknownLanguage,
    detect, detect_shebang, detect_with_content,
};
pub use links::{LinkKind, LinkSpan, web_addresses};
pub use outline::{MAX_OUTLINE_SYMBOLS, Symbol, SymbolKind};
pub use ropey::Rope;
pub use structure::BracketMatch;
pub use syntax::{ParseControl, ParseError, SyntaxTree};
pub use tags::TagPair;
/// The tree-sitter version this crate is built on (for [`SyntaxTree::tree`]).
pub use tree_sitter;
