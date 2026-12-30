//! [`EditorOptions`]: every behavior knob of the editor as a plain value.
//!
//! The app shell maps settings (`editor.fontSize`, `editor.cursorBlinking`, …) onto these
//! fields and calls [`crate::Editor::set_options`]. Field names follow the VS Code settings
//! they mirror; the defaults equal Glint's defaults in `glint-settings`.

use gpui_kit::SharedString;

/// Default size above which syntax highlighting is turned off (4 MiB: a tree-sitter
/// tree takes about 30× the source in memory and a full parse ~100 ms per MiB).
pub const DEFAULT_SYNTAX_SIZE_LIMIT: usize = 4 * 1024 * 1024;

/// `editor.cursorStyle`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CursorStyle {
    /// A vertical bar, [`EditorOptions::cursor_width`] wide.
    #[default]
    Line,
    /// A filled block behind the character.
    Block,
    /// A bar under the character.
    Underline,
    /// A 1px vertical bar.
    LineThin,
    /// An outlined block.
    BlockOutline,
    /// A 1px bar under the character.
    UnderlineThin,
}

/// `editor.cursorBlinking`. Blinking always pauses while typing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CursorBlinking {
    /// Hard on/off.
    Blink,
    /// Fade out and in (Glint's default).
    #[default]
    Smooth,
    /// A softer fade that never fully disappears.
    Phase,
    /// Shrinks to nothing and grows back.
    Expand,
    /// No blinking.
    Solid,
}

/// `editor.cursorSmoothCaretAnimation`: the 60 ms caret glide.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SmoothCaret {
    /// The caret jumps.
    Off,
    /// Glide for explicit moves (clicks, navigation keys), not while typing.
    Explicit,
    /// Always glide.
    #[default]
    On,
}

/// `editor.renderWhitespace`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RenderWhitespace {
    /// Never.
    None,
    /// All whitespace except single spaces between words.
    Boundary,
    /// Only inside selections (default).
    #[default]
    Selection,
    /// Only trailing whitespace.
    Trailing,
    /// Every space and tab.
    All,
}

/// `editor.lineNumbers`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LineNumbers {
    /// Absolute numbers.
    #[default]
    On,
    /// No numbers (the gutter keeps folding and change bars).
    Off,
    /// Distance to the caret line; the caret line shows its absolute number.
    Relative,
}

/// Soft wrap: long lines continue on the next screen row instead of running past the
/// right edge (`editor.wordWrap`; ⌥Z toggles it). The text itself never changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SoftWrap {
    /// Lines never wrap; the view scrolls sideways.
    #[default]
    Off,
    /// Wrap at the width of the view.
    Viewport,
    /// Wrap at this column (`wordWrapColumn`).
    Column(u32),
    /// Wrap at the view width or this column, whichever comes first (`bounded`).
    Bounded(u32),
}

/// Which rows show their problem at the end of the line (`errorLens.followCursor`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FollowCursor {
    /// Every row with a problem.
    #[default]
    AllLines,
    /// Every row but those with a caret.
    AllLinesExceptActive,
    /// Only the rows with a caret.
    ActiveLine,
    /// Only the problem nearest the caret, in the whole file.
    ClosestProblem,
}

/// Problems at the end of the line, as Error Lens shows them (`errorLens.*`).
#[derive(Clone, Debug, PartialEq)]
pub struct InlineDiagnosticsOptions {
    /// `errorLens.enabled`.
    pub enabled: bool,
    /// `errorLens.enabledDiagnosticLevels`: errors, warnings, information, hints.
    pub levels: [bool; 4],
    /// `errorLens.messageTemplate`: `$message`, `$source` and `$code` are filled in.
    pub template: String,
    /// `errorLens.messageMaxChars`: longer messages are cut with "…" (0: never).
    pub max_chars: usize,
    /// `errorLens.delay`: ms from the last change of a row's problems to its note.
    pub delay: u32,
    /// `errorLens.followCursor`.
    pub follow_cursor: FollowCursor,
}

impl Default for InlineDiagnosticsOptions {
    fn default() -> Self {
        Self {
            // Off in Glint; the rest are Error Lens's own defaults.
            enabled: false,
            levels: [true, true, true, false],
            template: "$message".to_string(),
            max_chars: 500,
            delay: 0,
            follow_cursor: FollowCursor::AllLines,
        }
    }
}

/// Look and behavior of an editor view (and the editing config of its document).
#[derive(Clone, Debug, PartialEq)]
pub struct EditorOptions {
    /// `editor.fontFamily`; `None` uses the theme's code font.
    pub font_family: Option<SharedString>,
    /// `editor.fontSize` in logical pixels.
    pub font_size: f32,
    /// Effective `editor.lineHeight` in pixels.
    pub line_height: f32,
    /// `editor.fontLigatures`.
    pub font_ligatures: bool,
    /// `editor.tabSize`.
    pub tab_size: usize,
    /// `editor.insertSpaces`.
    pub insert_spaces: bool,
    /// `editor.detectIndentation`: tab size and spaces come from the file when it has a
    /// clear style.
    pub detect_indentation: bool,
    /// `editor.cursorStyle`.
    pub cursor_style: CursorStyle,
    /// `editor.cursorBlinking`.
    pub cursor_blinking: CursorBlinking,
    /// `editor.cursorSmoothCaretAnimation`.
    pub smooth_caret: SmoothCaret,
    /// `editor.cursorWidth` (for [`CursorStyle::Line`]).
    pub cursor_width: f32,
    /// `editor.cursorSurroundingLines`: rows kept visible around the caret.
    pub cursor_surrounding_lines: usize,
    /// `editor.renderWhitespace`.
    pub render_whitespace: RenderWhitespace,
    /// `editor.renderLineHighlight != "none"`.
    pub highlight_current_line: bool,
    /// `editor.lineNumbers`.
    pub line_numbers: LineNumbers,
    /// `editor.rulers` (columns).
    pub rulers: Vec<usize>,
    /// `editor.autoClosingBrackets != "never"`.
    pub auto_closing_brackets: bool,
    /// `editor.autoClosingQuotes != "never"`.
    pub auto_closing_quotes: bool,
    /// `editor.autoSurround != "never"`.
    pub auto_surround: bool,
    /// `editor.autoIndent != "none"`.
    pub auto_indent: bool,
    /// `editor.wordSeparators`.
    pub word_separators: String,
    /// `editor.emptySelectionClipboard`.
    pub empty_selection_clipboard: bool,
    /// `editor.guides.indentation`.
    pub indent_guides: bool,
    /// `editor.folding`.
    pub folding: bool,
    /// `editor.occurrencesHighlight`.
    pub occurrences_highlight: bool,
    /// `editor.linkedEditing`: editing a tag's name renames its paired tag.
    pub linked_editing: bool,
    /// `highlight-matching-tag.enabled`: the names of the tag pair at the caret get the
    /// matching bracket's box.
    pub highlight_matching_tag: bool,
    /// `editor.smoothScrolling`: animate discrete scroll jumps.
    pub smooth_scrolling: bool,
    /// `editor.scrollBeyondLastLine`.
    pub scroll_beyond_last_line: bool,
    /// `files.trimTrailingWhitespace` (applied on save).
    pub trim_trailing_whitespace: bool,
    /// `files.insertFinalNewline` (applied on save).
    pub insert_final_newline: bool,
    /// `files.trimFinalNewlines` (applied on save).
    pub trim_final_newlines: bool,
    /// Documents larger than this many bytes are not highlighted (no tree-sitter parse).
    pub syntax_size_limit: usize,
    /// Read-only view: navigation and copy work, edits are ignored.
    pub read_only: bool,
    /// Show the problems chip at the top right (fleet-ux-spec §2.3) while the file has
    /// problems; a clean file shows none.
    pub problems_widget: bool,
    /// `editor.wordWrap` / `editor.wordWrapColumn` (see [`SoftWrap`]).
    pub soft_wrap: SoftWrap,
    /// `editor.tabCompletion`: Tab after a snippet's prefix inserts it.
    pub tab_completion: bool,
    /// `editor.hover.enabled`: the hover card when the pointer rests on code.
    pub hover: bool,
    /// `editor.hover.delay`: how long the pointer rests first, in ms.
    pub hover_delay: u32,
    /// `editor.links`: the host's links are underlined, open on ⌘-click and are named in the hover
    /// card.
    pub links: bool,
    /// `glint.typescript.readableErrors`: a TypeScript problem's types are drawn as highlighted
    /// code in the hover card; off, its message is drawn as TypeScript wrote it.
    pub readable_typescript_errors: bool,
    /// `editor.acceptSuggestionOnEnter`: Enter accepts a completion (Tab
    /// always does).
    pub accept_suggestion_on_enter: bool,
    /// The Glint extensions (ids) whose snippets this editor does not offer:
    /// those its window's project turns off (`glint.extensions.disabled`).
    pub hidden_snippet_extensions: Vec<String>,
    /// `errorLens.*`: a row's problem after its text.
    pub inline_diagnostics: InlineDiagnosticsOptions,
}

impl Default for EditorOptions {
    fn default() -> Self {
        Self {
            font_family: None,
            font_size: 13.0,
            line_height: 22.0,
            font_ligatures: false,
            tab_size: 4,
            insert_spaces: true,
            detect_indentation: true,
            cursor_style: CursorStyle::Line,
            cursor_blinking: CursorBlinking::Smooth,
            smooth_caret: SmoothCaret::On,
            cursor_width: 2.0,
            cursor_surrounding_lines: 0,
            render_whitespace: RenderWhitespace::Selection,
            highlight_current_line: true,
            line_numbers: LineNumbers::On,
            rulers: Vec::new(),
            auto_closing_brackets: true,
            auto_closing_quotes: true,
            auto_surround: true,
            auto_indent: true,
            word_separators: glint_text::DEFAULT_WORD_SEPARATORS.to_string(),
            empty_selection_clipboard: true,
            indent_guides: true,
            folding: true,
            occurrences_highlight: true,
            linked_editing: true,
            highlight_matching_tag: true,
            smooth_scrolling: true,
            scroll_beyond_last_line: true,
            trim_trailing_whitespace: false,
            insert_final_newline: false,
            trim_final_newlines: false,
            syntax_size_limit: DEFAULT_SYNTAX_SIZE_LIMIT,
            read_only: false,
            problems_widget: true,
            soft_wrap: SoftWrap::Off,
            tab_completion: true,
            hover: true,
            hover_delay: 300,
            links: true,
            readable_typescript_errors: true,
            accept_suggestion_on_enter: true,
            hidden_snippet_extensions: Vec::new(),
            inline_diagnostics: InlineDiagnosticsOptions::default(),
        }
    }
}

impl EditorOptions {
    /// Font size clamped to a sane range.
    pub fn font_size_px(&self) -> f32 {
        if self.font_size.is_finite() {
            self.font_size.clamp(6.0, 100.0)
        } else {
            13.0
        }
    }

    /// Line height in whole pixels, at least the font size.
    pub fn line_height_px(&self) -> f32 {
        let font = self.font_size_px();
        let h = if self.line_height.is_finite() && self.line_height > 0.0 {
            self.line_height
        } else {
            font * 1.5
        };
        h.max(font).round().max(8.0)
    }

    /// The tab size, never zero.
    pub fn tab(&self) -> usize {
        self.tab_size.clamp(1, 32)
    }

    /// The save-time transforms these options ask for.
    pub fn save_options(&self) -> crate::SaveOptions {
        crate::SaveOptions {
            trim_trailing_whitespace: self.trim_trailing_whitespace,
            insert_final_newline: self.insert_final_newline,
            trim_final_newlines: self.trim_final_newlines,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metrics_are_sane() {
        let mut o = EditorOptions::default();
        assert_eq!(o.line_height_px(), 22.0);
        o.line_height = 0.0;
        assert_eq!(o.line_height_px(), 20.0);
        o.font_size = f32::NAN;
        assert_eq!(o.font_size_px(), 13.0);
        o.line_height = 4.0;
        o.font_size = 13.0;
        assert_eq!(o.line_height_px(), 13.0);
        o.tab_size = 0;
        assert_eq!(o.tab(), 1);
    }
}
