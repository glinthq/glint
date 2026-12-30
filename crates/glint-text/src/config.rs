//! Editing configuration.

use std::time::Duration;

use crate::buffer::DEFAULT_UNDO_GROUP_INTERVAL;
use crate::chars::DEFAULT_WORD_SEPARATORS;
use crate::indent::IndentStyle;

/// A pair of characters that auto-close and match (`(`/`)`, `"`/`"`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AutoPair {
    /// Opening character.
    pub open: char,
    /// Closing character (equal to `open` for quotes).
    pub close: char,
}

impl AutoPair {
    /// Creates a pair.
    pub const fn new(open: char, close: char) -> Self {
        Self { open, close }
    }

    /// Whether this is a quote-like pair (`open == close`).
    pub const fn is_symmetric(&self) -> bool {
        self.open == self.close
    }
}

/// What Enter does beyond keeping the indentation and the bracket rules: a small,
/// regex-free form of VS Code's per-language `indentationRules` and `onEnterRules`.
/// Comes from the syntax layer (`glint_syntax::LanguageId::enter_rules`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EnterRules {
    /// Indent after a line whose code ends with `:` (Python blocks, YAML maps).
    pub indent_after_colon: bool,
    /// Indent after a line with one of these words that is not closed on the same
    /// line by one of [`EnterRules::block_closers`] (Lua `then`, `do`, `function`).
    pub block_openers: Vec<String>,
    /// Words that close a block opened on the same line (`end`, `until`).
    pub block_closers: Vec<String>,
    /// Outdent after a line starting with one of these statements (Python `return`,
    /// `pass`, `break`, `continue`, `raise`).
    pub outdent_after: Vec<String>,
    /// Line comment prefixes continued on the next line (Rust `///`, `//!`).
    pub continued_line_comments: Vec<String>,
    /// Continue `/** … */` doc comments with ` * ` (C-like languages).
    pub doc_block_comments: bool,
    /// The line comment token, so a trailing comment does not hide a `:`.
    pub line_comment: Option<String>,
}

/// Editing behavior knobs. Field names follow the VS Code settings they
/// mirror (`editor.tabSize` → `tab_size`, ...). Language-specific values
/// (`brackets`, `auto_pairs`) come from the syntax layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditConfig {
    /// `editor.tabSize`: width of a tab stop in columns.
    pub tab_size: usize,
    /// `editor.insertSpaces`: Tab inserts spaces instead of `\t`.
    pub insert_spaces: bool,
    /// `editor.autoClosingBrackets != "never"`: typing an opening bracket
    /// inserts its closer.
    pub auto_closing_brackets: bool,
    /// `editor.autoClosingQuotes != "never"`.
    pub auto_closing_quotes: bool,
    /// `editor.autoClosingOvertype`: typing a closer that was auto-inserted
    /// moves over it.
    pub auto_closing_overtype: bool,
    /// `editor.autoClosingDelete`: Backspace between an auto-inserted pair
    /// deletes both characters.
    pub auto_closing_delete: bool,
    /// `editor.autoSurround`: typing an opener with a selection wraps it.
    pub auto_surround: bool,
    /// Characters before which auto-closing happens (besides whitespace and
    /// end of line); VS Code's `autoCloseBefore` default.
    pub auto_close_before: String,
    /// `editor.autoIndent != "keep"`: Enter after an opening bracket adds a
    /// level, `{|}` splits onto three lines, and a closer typed as the first
    /// character of a line is outdented to its opener. Enter always keeps the
    /// current indentation.
    pub auto_indent: bool,
    /// `editor.useTabStops`: Backspace in leading spaces removes to the
    /// previous tab stop.
    pub use_tab_stops: bool,
    /// `editor.wordSeparators`.
    pub word_separators: String,
    /// `editor.emptySelectionClipboard`: copy/cut without a selection takes
    /// the whole line.
    pub empty_selection_clipboard: bool,
    /// `editor.multiCursorPaste == "spread"`: when the pasted text has one
    /// line per cursor, each cursor gets one line.
    pub multi_cursor_paste_spread: bool,
    /// Bracket pairs used for auto-indent and bracket matching.
    pub brackets: Vec<AutoPair>,
    /// Pairs that auto-close (brackets and quotes).
    pub auto_pairs: Vec<AutoPair>,
    /// Typing coalescing window for undo.
    pub undo_group_interval: Duration,
    /// Maximum bytes scanned in each direction by bracket matching.
    pub bracket_scan_limit: usize,
    /// Language rules for Enter (see [`EnterRules`]).
    pub enter_rules: EnterRules,
}

impl Default for EditConfig {
    fn default() -> Self {
        let brackets = vec![
            AutoPair::new('(', ')'),
            AutoPair::new('[', ']'),
            AutoPair::new('{', '}'),
        ];
        let mut auto_pairs = brackets.clone();
        auto_pairs.extend([
            AutoPair::new('"', '"'),
            AutoPair::new('\'', '\''),
            AutoPair::new('`', '`'),
        ]);
        Self {
            tab_size: 4,
            insert_spaces: true,
            auto_closing_brackets: true,
            auto_closing_quotes: true,
            auto_closing_overtype: true,
            auto_closing_delete: true,
            auto_surround: true,
            auto_close_before: ";:.,=}])> \n\t".to_string(),
            auto_indent: true,
            use_tab_stops: true,
            word_separators: DEFAULT_WORD_SEPARATORS.to_string(),
            empty_selection_clipboard: true,
            multi_cursor_paste_spread: true,
            brackets,
            auto_pairs,
            undo_group_interval: DEFAULT_UNDO_GROUP_INTERVAL,
            bracket_scan_limit: 100_000,
            enter_rules: EnterRules::default(),
        }
    }
}

impl EditConfig {
    /// Applies a detected indentation style (keeps `tab_size` for tabs).
    pub fn with_indent(mut self, style: IndentStyle) -> Self {
        match style {
            IndentStyle::Tabs => self.insert_spaces = false,
            IndentStyle::Spaces(n) => {
                self.insert_spaces = true;
                self.tab_size = n.max(1);
            }
        }
        self
    }

    /// One indentation unit (`\t` or `tab_size` spaces).
    pub fn indent_unit(&self) -> String {
        if self.insert_spaces {
            " ".repeat(self.tab_size.max(1))
        } else {
            "\t".to_string()
        }
    }

    /// The tab size, never zero.
    pub fn tab(&self) -> usize {
        self.tab_size.max(1)
    }

    /// The auto-pair whose opener is `ch`.
    pub fn pair_for_open(&self, ch: char) -> Option<AutoPair> {
        self.auto_pairs.iter().copied().find(|p| p.open == ch)
    }

    /// The auto-pair whose closer is `ch`.
    pub fn pair_for_close(&self, ch: char) -> Option<AutoPair> {
        self.auto_pairs.iter().copied().find(|p| p.close == ch)
    }

    /// Whether auto-closing is enabled for `pair`.
    pub fn auto_close_enabled(&self, pair: AutoPair) -> bool {
        if pair.is_symmetric() {
            self.auto_closing_quotes
        } else {
            self.auto_closing_brackets
        }
    }
}
