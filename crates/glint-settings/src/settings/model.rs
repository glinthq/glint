//! The typed settings model.
//!
//! Every field is one settings key. Keys reuse VS Code names wherever an equivalent
//! exists, so a VS Code `settings.json` mostly "just works"; Glint-only keys live under
//! `glint.`. Field doc comments become the descriptions of the generated JSON Schema,
//! so they are written for users.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};

use glint_platform::Platform;

use crate::keymap::KeymapPreset;

/// All Glint settings, already layered (defaults < user < project < language block).
///
/// Serialized form is a flat JSON object with dotted keys (`"editor.fontSize": 13`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Settings {
    /// `editor.*`
    #[serde(flatten)]
    pub editor: EditorSettings,
    /// `files.*`
    #[serde(flatten)]
    pub files: FilesSettings,
    /// `search.*`
    #[serde(flatten)]
    pub search: SearchSettings,
    /// `workbench.*`, `window.*`, `update.*` and `locale`
    #[serde(flatten)]
    pub workbench: WorkbenchSettings,
    /// `explorer.*` and `git.*`
    #[serde(flatten)]
    pub explorer: ExplorerSettings,
    /// `terminal.integrated.*`
    #[serde(flatten)]
    pub terminal: TerminalSettings,
    /// `glint.*`
    #[serde(flatten)]
    pub glint: GlintSettings,
    /// `markdown.preview.*`
    #[serde(flatten)]
    pub markdown: MarkdownSettings,
    /// `github-actions.*` and `glint.github.*`
    #[serde(flatten)]
    pub github: GitHubSettings,
    /// `prettier.*` and `glint.format.*`
    #[serde(flatten)]
    pub format: FormatSettings,
    /// `eslint.codeAction.*`
    #[serde(flatten)]
    pub eslint: EslintSettings,
    /// `extensions.*`
    #[serde(flatten)]
    pub extensions: ExtensionsSettings,
    /// `errorLens.*`
    #[serde(flatten)]
    pub error_lens: ErrorLensSettings,
}

// ---------------------------------------------------------------------------------------
// extensions.*
// ---------------------------------------------------------------------------------------

/// Glint's extension store, under VS Code's own keys and defaults.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ExtensionsSettings {
    /// Install a newer version of an extension from Glint's store without asking, when it
    /// asks for nothing new. An update that asks for more waits for you either way. Off,
    /// the Extensions window shows Update, and "Extensions: Update All Extensions" updates
    /// them all. A running language server keeps its version until it next starts.
    #[serde(rename = "extensions.autoUpdate")]
    pub auto_update: bool,
    /// Look for updates and withdrawn versions once a day while an extension from Glint's
    /// store is installed. Language packs are checked separately when a file opens.
    #[serde(rename = "extensions.autoCheckUpdates")]
    pub auto_check_updates: bool,
    /// No offers to install an extension, such as the TypeScript extension when a
    /// TypeScript or JavaScript file opens with no language server, and no automatic
    /// installation of language extensions. A project can turn them off for its folder, never
    /// back on for you.
    #[serde(rename = "extensions.ignoreRecommendations")]
    pub ignore_recommendations: bool,
}

impl Default for ExtensionsSettings {
    fn default() -> Self {
        Self {
            auto_update: true,
            auto_check_updates: true,
            ignore_recommendations: false,
        }
    }
}

// ---------------------------------------------------------------------------------------
// github-actions.*, glint.github.*
// ---------------------------------------------------------------------------------------

/// GitHub Actions: which remote names the repository, the title bar's status dot and how often the
/// runs are asked for again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct GitHubSettings {
    /// The git remote whose repository on github.com GitHub Actions shows. When it is not on
    /// GitHub, the first remote that is. The key of VS Code's GitHub Actions extension.
    #[serde(rename = "github-actions.remote-name")]
    pub remote_name: String,
    /// Show the status of the current branch's latest workflow runs as a dot after the
    /// branch in the title bar.
    #[serde(rename = "glint.github.titleBarStatus")]
    pub title_bar_status: bool,
    /// How often, in seconds, GitHub Actions asks GitHub for the runs again while the window
    /// is active. An unchanged answer costs nothing against GitHub's hourly limit.
    #[serde(rename = "glint.github.refreshSeconds")]
    #[schemars(range(min = 15))]
    pub refresh_seconds: f32,
    /// Ask before cancelling a workflow run. A cancelled run cannot be resumed, only re-run
    /// from the start.
    #[serde(rename = "glint.github.confirmCancelRun")]
    pub confirm_cancel_run: bool,
    /// How often, in seconds, GitHub Actions asks about a run it just re-ran, cancelled or
    /// started, until the change shows, for a minute at most.
    #[serde(rename = "glint.github.followSeconds")]
    #[schemars(range(min = 1))]
    pub follow_seconds: f32,
}

impl Default for GitHubSettings {
    fn default() -> Self {
        GitHubSettings {
            remote_name: "origin".into(),
            title_bar_status: true,
            refresh_seconds: 30.0,
            confirm_cancel_run: true,
            follow_seconds: 2.0,
        }
    }
}

// ---------------------------------------------------------------------------------------
// prettier.*, glint.format.*
// ---------------------------------------------------------------------------------------

/// Formatting: the project's Prettier (read under the Prettier extension's own keys)
/// and how long a format on save may take. Which formatter a language uses is
/// `editor.defaultFormatter`; whether saving formats is `editor.formatOnSave`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct FormatSettings {
    /// Format with Prettier, where a project has it (its configuration or its
    /// `node_modules/.bin/prettier`). Off: Prettier is never chosen.
    #[serde(rename = "prettier.enable")]
    pub prettier_enable: bool,
    /// Format with Prettier only files that have a Prettier configuration (a
    /// `.prettierrc*`, a `prettier.config.*`, or `"prettier"` in a `package.json`).
    #[serde(rename = "prettier.requireConfig")]
    pub prettier_require_config: bool,
    /// The Prettier program to run, instead of the project's own
    /// `node_modules/.bin/prettier` or the one on your `PATH`. A path relative to the
    /// project, or the folder of the `prettier` package. Only your own settings can
    /// set this.
    #[serde(rename = "prettier.prettierPath")]
    pub prettier_path: Option<String>,
    /// A Prettier configuration file to use instead of the one Prettier finds
    /// (`--config`), relative to the project.
    #[serde(rename = "prettier.configPath")]
    pub prettier_config_path: Option<String>,
    /// The file of paths Prettier leaves alone (`--ignore-path`), relative to the
    /// project. `null`: Prettier's own (`.prettierignore` where it runs).
    #[serde(rename = "prettier.ignorePath")]
    pub prettier_ignore_path: Option<String>,
    /// How long a formatter may take when a file is saved, in milliseconds. One that
    /// has not answered by then is stopped, and the file is saved as it was.
    #[serde(rename = "glint.format.saveTimeout")]
    #[schemars(range(min = 100, max = 60000))]
    pub save_timeout: u64,
}

impl Default for FormatSettings {
    fn default() -> Self {
        Self {
            prettier_enable: true,
            prettier_require_config: false,
            prettier_path: None,
            prettier_config_path: None,
            prettier_ignore_path: None,
            save_timeout: 5000,
        }
    }
}

// ---------------------------------------------------------------------------------------
// eslint.codeAction.*
// ---------------------------------------------------------------------------------------

/// A program a terminal chat can run (`glint.agent.terminalCommands`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TerminalChatCommand {
    /// The name the menu shows, and the chat's title until the program names itself.
    pub name: String,
    /// The program: a name looked up in `PATH`, or a path.
    pub command: String,
    /// Its arguments, each passed on its own.
    #[serde(default)]
    pub args: Vec<String>,
}

impl TerminalChatCommand {
    /// A command with no arguments whose name is the program's.
    pub fn named(name: &str) -> Self {
        TerminalChatCommand {
            name: name.to_string(),
            command: name.to_string(),
            args: Vec::new(),
        }
    }
}

/// What a new terminal chat offers to run when the person has not said: Claude Code, Codex,
/// OpenCode and Amp. Each is shown only when found.
pub fn default_terminal_commands() -> Vec<TerminalChatCommand> {
    ["claude", "codex", "opencode", "amp"]
        .into_iter()
        .map(TerminalChatCommand::named)
        .collect()
}

/// One run of a request sent to several agents (`glint.agent.runs`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentRun {
    /// The agent's id: `claude`, `codex`, `cursor` or an added agent's.
    pub agent: String,
    /// Its model, as the agent's model key takes it; `default` or empty: the agent's own.
    #[serde(default)]
    pub model: String,
}

/// ESLint's quick fixes, under the VS Code ESLint extension's own keys and defaults.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct EslintSettings {
    /// The quick fixes that turn an ESLint rule off with a comment: "Disable <rule> for
    /// this line" and "… for the entire file".
    #[serde(rename = "eslint.codeAction.disableRuleComment")]
    pub disable_rule_comment: EslintDisableRuleComment,
    /// The quick fix that opens an ESLint rule's page: "Show documentation for <rule>".
    #[serde(rename = "eslint.codeAction.showDocumentation")]
    pub show_documentation: EslintShowDocumentation,
}

/// `eslint.codeAction.disableRuleComment`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct EslintDisableRuleComment {
    /// Show the quick fixes that disable a rule.
    pub enable: bool,
    /// Where the comment for one line goes: `separateLine` (a line above it,
    /// `eslint-disable-next-line`) or `sameLine` (at its end, `eslint-disable-line`).
    pub location: EslintCommentLocation,
    /// `line` (`// …`) or `block` (`/* … */`) comments for one line.
    pub comment_style: EslintCommentStyle,
}

impl Default for EslintDisableRuleComment {
    fn default() -> Self {
        Self {
            enable: true,
            location: EslintCommentLocation::SeparateLine,
            comment_style: EslintCommentStyle::Line,
        }
    }
}

// ---------------------------------------------------------------------------------------
// errorLens.*
// ---------------------------------------------------------------------------------------

/// A row's problem at the end of the line, under the VS Code Error Lens extension's own keys, so a
/// person's settings carry over. Its defaults, except that it starts off in Glint.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ErrorLensSettings {
    /// Show a line's problem after the end of its text. `errorLens.toggle` flips it.
    #[serde(rename = "errorLens.enabled")]
    pub enabled: bool,
    /// Which levels of problem show at the end of the line.
    #[serde(rename = "errorLens.enabledDiagnosticLevels")]
    pub enabled_diagnostic_levels: Vec<ErrorLensLevel>,
    /// What the note says: `$message` (its first line), `$source` (`rustc`, `eslint`) and
    /// `$code` are the problem's.
    #[serde(rename = "errorLens.messageTemplate")]
    pub message_template: String,
    /// Longer messages are cut with "…" (0: never cut).
    #[serde(rename = "errorLens.messageMaxChars")]
    pub message_max_chars: u32,
    /// How long after a line's problems last changed its note shows, in milliseconds.
    #[serde(rename = "errorLens.delay")]
    pub delay: u32,
    /// Which lines show their problem.
    #[serde(rename = "errorLens.followCursor")]
    pub follow_cursor: ErrorLensFollowCursor,
}

impl Default for ErrorLensSettings {
    fn default() -> Self {
        Self {
            // Off, as in Zed: a calm editor until a person turns it on.
            enabled: false,
            enabled_diagnostic_levels: vec![
                ErrorLensLevel::Error,
                ErrorLensLevel::Warning,
                ErrorLensLevel::Info,
            ],
            message_template: "$message".to_string(),
            message_max_chars: 500,
            delay: 0,
            follow_cursor: ErrorLensFollowCursor::AllLines,
        }
    }
}

/// A level of problem in `errorLens.enabledDiagnosticLevels`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum ErrorLensLevel {
    /// Errors.
    Error,
    /// Warnings.
    Warning,
    /// Information.
    Info,
    /// Hints.
    Hint,
}

/// `errorLens.followCursor`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum ErrorLensFollowCursor {
    /// Every line with a problem.
    #[default]
    AllLines,
    /// Every line but the ones with the caret.
    AllLinesExceptActive,
    /// Only the lines with the caret.
    ActiveLine,
    /// Only the problem nearest the caret, in the whole file.
    ClosestProblem,
}

/// Where a comment that disables an ESLint rule for one line goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum EslintCommentLocation {
    /// On a line of its own above it: `// eslint-disable-next-line <rule>`.
    #[default]
    SeparateLine,
    /// At its end: `// eslint-disable-line <rule>`.
    SameLine,
}

/// The kind of comment that disables an ESLint rule for one line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum EslintCommentStyle {
    /// `// eslint-disable-next-line <rule>`.
    #[default]
    Line,
    /// `/* eslint-disable-next-line <rule> */`.
    Block,
}

/// `eslint.codeAction.showDocumentation`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct EslintShowDocumentation {
    /// Show the quick fix that opens a rule's page.
    pub enable: bool,
}

impl Default for EslintShowDocumentation {
    fn default() -> Self {
        Self { enable: true }
    }
}

// ---------------------------------------------------------------------------------------
// markdown.*
// ---------------------------------------------------------------------------------------

/// `markdown.preview.*` settings: VS Code's keys and defaults for the Markdown preview.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct MarkdownSettings {
    /// Font size of the Markdown preview, in pixels.
    #[serde(rename = "markdown.preview.fontSize")]
    #[schemars(range(min = 6, max = 100))]
    pub font_size: f32,
    /// Line height of the Markdown preview, as a multiple of its font size.
    #[serde(rename = "markdown.preview.lineHeight")]
    #[schemars(range(min = 1, max = 4))]
    pub line_height: f32,
    /// Scroll the Markdown preview when its editor scrolls.
    #[serde(rename = "markdown.preview.scrollPreviewWithEditor")]
    pub scroll_preview_with_editor: bool,
    /// Scroll the editor when its Markdown preview scrolls.
    #[serde(rename = "markdown.preview.scrollEditorWithPreview")]
    pub scroll_editor_with_preview: bool,
    /// Mark the block of the editor's caret line in the Markdown preview.
    #[serde(rename = "markdown.preview.markEditorSelection")]
    pub mark_editor_selection: bool,
    /// Double-click in the Markdown preview to go to that line in the editor.
    #[serde(rename = "markdown.preview.doubleClickToSwitchToEditor")]
    pub double_click_to_switch_to_editor: bool,
    /// Where a link to another Markdown file opens: `inPreview` shows it in the same
    /// preview, `inEditor` opens it in an editor.
    #[serde(rename = "markdown.preview.openMarkdownLinks")]
    pub open_markdown_links: OpenMarkdownLinks,
}

impl Default for MarkdownSettings {
    fn default() -> Self {
        MarkdownSettings {
            font_size: 14.0,
            line_height: 1.6,
            scroll_preview_with_editor: true,
            scroll_editor_with_preview: true,
            mark_editor_selection: true,
            double_click_to_switch_to_editor: true,
            open_markdown_links: OpenMarkdownLinks::InPreview,
        }
    }
}

/// Where a link to another Markdown file in the preview opens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum OpenMarkdownLinks {
    /// In the same preview.
    #[default]
    InPreview,
    /// In an editor.
    InEditor,
}

// ---------------------------------------------------------------------------------------
// editor.*
// ---------------------------------------------------------------------------------------

/// `editor.*` settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct EditorSettings {
    /// Font family of code: the editor, diffs and the terminal, and the whole interface
    /// unless `glint.ui.fontFamily` names another. A comma separated list falls back left
    /// to right.
    #[serde(rename = "editor.fontFamily")]
    pub font_family: String,
    /// Font size of the editor, in pixels.
    #[serde(rename = "editor.fontSize")]
    #[schemars(range(min = 6, max = 100))]
    pub font_size: f32,
    /// Line height. `0` computes it from the font size, values below 8 multiply the
    /// font size, larger values are pixels.
    #[serde(rename = "editor.lineHeight")]
    #[schemars(range(min = 0, max = 150))]
    pub line_height: f32,
    /// Font ligatures: `true`/`false`, or a CSS `font-feature-settings` string such as
    /// `"'calt', 'ss01'"`.
    #[serde(rename = "editor.fontLigatures")]
    pub font_ligatures: FontLigatures,
    /// Number of spaces a tab is equal to. Overridden by `editor.detectIndentation` when
    /// the file already has an indentation style.
    #[serde(rename = "editor.tabSize")]
    #[schemars(range(min = 1, max = 32))]
    pub tab_size: u32,
    /// Insert spaces when pressing Tab.
    #[serde(rename = "editor.insertSpaces")]
    pub insert_spaces: bool,
    /// Detect `editor.tabSize` and `editor.insertSpaces` from the file contents.
    #[serde(rename = "editor.detectIndentation")]
    pub detect_indentation: bool,
    /// Shape of the caret.
    #[serde(rename = "editor.cursorStyle")]
    pub cursor_style: CursorStyle,
    /// How the caret blinks. Blinking pauses while typing.
    #[serde(rename = "editor.cursorBlinking")]
    pub cursor_blinking: CursorBlinking,
    /// Animate the caret when it moves (70 ms glide).
    #[serde(rename = "editor.cursorSmoothCaretAnimation")]
    pub cursor_smooth_caret_animation: SmoothCaretAnimation,
    /// Width of the caret in pixels when `editor.cursorStyle` is `line`.
    #[serde(rename = "editor.cursorWidth")]
    #[schemars(range(min = 1, max = 8))]
    pub cursor_width: u32,
    /// Minimum number of visible lines kept above and below the caret.
    #[serde(rename = "editor.cursorSurroundingLines")]
    pub cursor_surrounding_lines: u32,
    /// Show vertical rulers after the given columns. Each entry is a column number or
    /// `{ "column": 80, "color": "#ff0000" }`.
    #[serde(rename = "editor.rulers")]
    pub rulers: Vec<Ruler>,
    /// How lines wrap.
    #[serde(rename = "editor.wordWrap")]
    pub word_wrap: WordWrap,
    /// Column used by `editor.wordWrap` values `wordWrapColumn` and `bounded`.
    #[serde(rename = "editor.wordWrapColumn")]
    #[schemars(range(min = 1))]
    pub word_wrap_column: u32,
    /// How whitespace characters are rendered.
    #[serde(rename = "editor.renderWhitespace")]
    pub render_whitespace: RenderWhitespace,
    /// How the current line is highlighted.
    #[serde(rename = "editor.renderLineHighlight")]
    pub render_line_highlight: RenderLineHighlight,
    /// How line numbers are shown.
    #[serde(rename = "editor.lineNumbers")]
    pub line_numbers: LineNumbers,
    /// Automatically insert the closing bracket after an opening one.
    #[serde(rename = "editor.autoClosingBrackets")]
    pub auto_closing_brackets: AutoClosingMode,
    /// Automatically insert the closing quote after an opening one.
    #[serde(rename = "editor.autoClosingQuotes")]
    pub auto_closing_quotes: AutoClosingMode,
    /// Wrap the selection in brackets or quotes when one is typed.
    #[serde(rename = "editor.autoSurround")]
    pub auto_surround: AutoSurround,
    /// Tab after a snippet's prefix inserts the snippet (`on`, as JetBrains'
    /// live templates and Sublime do; `onlySnippets` is the same while Glint
    /// has no other completions); `off` leaves Tab to indent (VS Code's
    /// default). Snippets come from extensions and `~/.config/glint/snippets/`.
    #[serde(rename = "editor.tabCompletion")]
    pub tab_completion: TabCompletion,
    /// Format the file when saving it.
    #[serde(rename = "editor.formatOnSave")]
    pub format_on_save: bool,
    /// Format pasted text.
    #[serde(rename = "editor.formatOnPaste")]
    pub format_on_paste: bool,
    /// Formatter used for this language: `"prettier"`, or the id of a language server
    /// (`"rust-analyzer"`, `"typescript"`, `"python"`, `"gopls"`). `null`: the
    /// project's Prettier where it has one and Prettier reads the language, else the
    /// language server's formatting.
    #[serde(rename = "editor.defaultFormatter")]
    pub default_formatter: Option<String>,
    /// Animate scrolling for discrete jumps (page up, go to line).
    #[serde(rename = "editor.smoothScrolling")]
    pub smooth_scrolling: bool,
    /// Allow scrolling until the last line is at the top of the viewport.
    #[serde(rename = "editor.scrollBeyondLastLine")]
    pub scroll_beyond_last_line: bool,
    /// Zoom the editor font with Cmd + mouse wheel.
    #[serde(rename = "editor.mouseWheelZoom")]
    pub mouse_wheel_zoom: bool,
    /// Modifier that adds a cursor on click (the other one goes to definition).
    #[serde(rename = "editor.multiCursorModifier")]
    pub multi_cursor_modifier: MultiCursorModifier,
    /// Copying or cutting with an empty selection copies or cuts the whole line.
    #[serde(rename = "editor.emptySelectionClipboard")]
    pub empty_selection_clipboard: bool,
    /// Characters that separate words for word-wise movement and selection.
    #[serde(rename = "editor.wordSeparators")]
    pub word_separators: String,
    /// Show code lens hints such as "3 usages" above declarations.
    #[serde(rename = "editor.codeLens")]
    pub code_lens: bool,
    /// Show inlay hints (inferred types, parameter names).
    #[serde(rename = "editor.inlayHints.enabled")]
    pub inlay_hints: InlayHintsMode,
    /// Show a hover card with documentation when the mouse rests on a symbol.
    #[serde(rename = "editor.hover.enabled")]
    pub hover_enabled: bool,
    /// Delay in milliseconds before the hover card appears.
    #[serde(rename = "editor.hover.delay")]
    pub hover_delay: u32,
    /// Make paths and web addresses in code links: an import's path, a CSS `@import` or
    /// `url()`, an HTML `src` or `href`, a Markdown link, an `https://` address. ⌘-click
    /// (Ctrl-click off macOS) opens one; paths in CSS, HTML and Markdown and web
    /// addresses are underlined.
    #[serde(rename = "editor.links")]
    pub links: bool,
    /// Show completion suggestions automatically after trigger characters.
    #[serde(rename = "editor.suggestOnTriggerCharacters")]
    pub suggest_on_trigger_characters: bool,
    /// Accept the selected completion with Enter (in addition to Tab).
    #[serde(rename = "editor.acceptSuggestionOnEnter")]
    pub accept_suggestion_on_enter: AcceptSuggestionOnEnter,
    /// Render vertical indentation guides.
    #[serde(rename = "editor.guides.indentation")]
    pub guides_indentation: bool,
    /// Color matching bracket pairs in different colors.
    #[serde(rename = "editor.bracketPairColorization.enabled")]
    pub bracket_pair_colorization: bool,
    /// Rename the paired tag while a tag name is edited: typing in `<div>` changes its
    /// `</div>` too (HTML, XML, Vue, Svelte, JSX). On by default in Glint; VS Code's
    /// default is off.
    #[serde(rename = "editor.linkedEditing")]
    pub linked_editing: bool,
    /// Draw a box around the tag paired with the one at the caret, like the matching
    /// bracket's (the key of VS Code's Highlight Matching Tag extension).
    #[serde(rename = "highlight-matching-tag.enabled")]
    pub highlight_matching_tag: bool,
    /// Keep the headers of the enclosing scopes pinned at the top while scrolling.
    #[serde(rename = "editor.stickyScroll.enabled")]
    pub sticky_scroll: bool,
    /// Allow folding regions in the gutter.
    #[serde(rename = "editor.folding")]
    pub folding: bool,
    /// Highlight other occurrences of the symbol under the caret.
    #[serde(rename = "editor.occurrencesHighlight")]
    pub occurrences_highlight: OccurrencesHighlight,
}

impl Default for EditorSettings {
    fn default() -> Self {
        EditorSettings {
            font_family: "JetBrains Mono".into(),
            font_size: 13.0,
            line_height: 22.0,
            font_ligatures: FontLigatures::Enabled(false),
            tab_size: 4,
            insert_spaces: true,
            detect_indentation: true,
            cursor_style: CursorStyle::Line,
            cursor_blinking: CursorBlinking::Smooth,
            cursor_smooth_caret_animation: SmoothCaretAnimation::On,
            cursor_width: 2,
            cursor_surrounding_lines: 0,
            rulers: Vec::new(),
            word_wrap: WordWrap::Off,
            word_wrap_column: 80,
            render_whitespace: RenderWhitespace::Selection,
            render_line_highlight: RenderLineHighlight::Line,
            line_numbers: LineNumbers::On,
            auto_closing_brackets: AutoClosingMode::LanguageDefined,
            auto_closing_quotes: AutoClosingMode::LanguageDefined,
            auto_surround: AutoSurround::LanguageDefined,
            tab_completion: TabCompletion::On,
            format_on_save: false,
            format_on_paste: false,
            default_formatter: None,
            smooth_scrolling: true,
            scroll_beyond_last_line: true,
            mouse_wheel_zoom: false,
            multi_cursor_modifier: MultiCursorModifier::Alt,
            empty_selection_clipboard: true,
            word_separators: "`~!@#$%^&*()-=+[{]}\\|;:'\",.<>/?".into(),
            code_lens: true,
            inlay_hints: InlayHintsMode::On,
            hover_enabled: true,
            hover_delay: 300,
            links: true,
            suggest_on_trigger_characters: true,
            accept_suggestion_on_enter: AcceptSuggestionOnEnter::On,
            guides_indentation: true,
            bracket_pair_colorization: false,
            linked_editing: true,
            highlight_matching_tag: true,
            sticky_scroll: false,
            folding: true,
            occurrences_highlight: OccurrencesHighlight::SingleFile,
        }
    }
}

impl EditorSettings {
    /// Effective line height in pixels, with VS Code semantics for `editor.lineHeight`
    /// (`0` = automatic, `< 8` = multiplier of the font size, otherwise pixels).
    pub fn line_height_px(&self) -> f32 {
        let font = self.font_size.clamp(6.0, 100.0);
        let h = if self.line_height <= 0.0 {
            font * 1.5
        } else if self.line_height < 8.0 {
            font * self.line_height
        } else {
            self.line_height
        };
        h.round().max(8.0)
    }

    /// Columns of all rulers.
    pub fn ruler_columns(&self) -> impl Iterator<Item = u32> + '_ {
        self.rulers.iter().map(Ruler::column)
    }
}

/// `editor.fontLigatures`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum FontLigatures {
    /// Ligatures on or off.
    Enabled(bool),
    /// A `font-feature-settings` list.
    Features(String),
}

/// One vertical ruler.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Ruler {
    /// A plain column number.
    Column(u32),
    /// A column with its own color.
    Styled {
        /// Column number.
        column: u32,
        /// CSS color of the ruler.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
}

impl Ruler {
    /// The ruler's column.
    pub fn column(&self) -> u32 {
        match self {
            Ruler::Column(c) | Ruler::Styled { column: c, .. } => *c,
        }
    }
}

/// `editor.cursorStyle`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CursorStyle {
    /// A vertical bar (`editor.cursorWidth` wide).
    Line,
    /// A filled block.
    Block,
    /// A horizontal bar under the character.
    Underline,
    /// A 1px vertical bar.
    LineThin,
    /// An outlined block.
    BlockOutline,
    /// A thin underline.
    UnderlineThin,
}

/// `editor.cursorBlinking`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum CursorBlinking {
    /// Classic on/off blinking.
    Blink,
    /// Smooth fade in and out.
    Smooth,
    /// Soft pulse.
    Phase,
    /// Grows and shrinks.
    Expand,
    /// No blinking.
    Solid,
}

/// `editor.cursorSmoothCaretAnimation`. Also accepts the legacy booleans.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum SmoothCaretAnimation {
    /// Never animate the caret.
    Off,
    /// Animate only for explicit moves (clicks, keyboard navigation), not while typing.
    Explicit,
    /// Always animate the caret.
    On,
}

impl<'de> Deserialize<'de> for SmoothCaretAnimation {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        enum Named {
            Off,
            Explicit,
            On,
        }
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Bool(bool),
            Named(Named),
        }
        match Repr::deserialize(deserializer).map_err(|_| {
            serde::de::Error::custom("expected one of \"off\", \"explicit\", \"on\" (or a boolean)")
        })? {
            Repr::Bool(true) | Repr::Named(Named::On) => Ok(SmoothCaretAnimation::On),
            Repr::Bool(false) | Repr::Named(Named::Off) => Ok(SmoothCaretAnimation::Off),
            Repr::Named(Named::Explicit) => Ok(SmoothCaretAnimation::Explicit),
        }
    }
}

/// `editor.occurrencesHighlight`. Also accepts the booleans that VS Code took before.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum OccurrencesHighlight {
    /// No highlights.
    Off,
    /// In the file with the caret.
    SingleFile,
    /// Accepted from VS Code. Glint highlights the file with the caret.
    MultiFile,
}

impl<'de> Deserialize<'de> for OccurrencesHighlight {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        enum Named {
            Off,
            SingleFile,
            MultiFile,
        }
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Bool(bool),
            Named(Named),
        }
        match Repr::deserialize(deserializer).map_err(|_| {
            serde::de::Error::custom(
                "expected one of \"off\", \"singleFile\", \"multiFile\" (or a boolean)",
            )
        })? {
            Repr::Bool(false) | Repr::Named(Named::Off) => Ok(OccurrencesHighlight::Off),
            Repr::Bool(true) | Repr::Named(Named::SingleFile) => {
                Ok(OccurrencesHighlight::SingleFile)
            }
            Repr::Named(Named::MultiFile) => Ok(OccurrencesHighlight::MultiFile),
        }
    }
}

/// `editor.wordWrap`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum WordWrap {
    /// Lines never wrap.
    Off,
    /// Lines wrap at the viewport width.
    On,
    /// Lines wrap at `editor.wordWrapColumn`.
    WordWrapColumn,
    /// Lines wrap at the smaller of the viewport width and `editor.wordWrapColumn`.
    Bounded,
}

/// `editor.renderWhitespace`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum RenderWhitespace {
    /// Never render whitespace.
    None,
    /// Render whitespace except single spaces between words.
    Boundary,
    /// Render whitespace only inside the selection.
    Selection,
    /// Render only trailing whitespace.
    Trailing,
    /// Render all whitespace.
    All,
}

/// `editor.renderLineHighlight`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum RenderLineHighlight {
    /// No highlight.
    None,
    /// Highlight the line number only.
    Gutter,
    /// Highlight the line background.
    Line,
    /// Highlight both the line number and the line.
    All,
}

/// `editor.lineNumbers`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum LineNumbers {
    /// Absolute line numbers.
    On,
    /// No line numbers.
    Off,
    /// Distance from the caret line.
    Relative,
    /// Every 10th line number.
    Interval,
}

/// `editor.autoClosingBrackets` and `editor.autoClosingQuotes`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum AutoClosingMode {
    /// Always auto-close.
    Always,
    /// Use the pairs defined by the language.
    LanguageDefined,
    /// Auto-close only when the caret is followed by whitespace.
    BeforeWhitespace,
    /// Never auto-close.
    Never,
}

/// `editor.autoSurround`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum AutoSurround {
    /// Use the pairs defined by the language.
    LanguageDefined,
    /// Surround with quotes only.
    Quotes,
    /// Surround with brackets only.
    Brackets,
    /// Never surround.
    Never,
}

/// `editor.tabCompletion`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum TabCompletion {
    /// Tab inserts the snippet whose prefix is before the caret.
    On,
    /// Tab leaves snippets alone.
    Off,
    /// Tab inserts snippets only (the same as `on` while Glint has no other
    /// completions).
    OnlySnippets,
}

/// `editor.multiCursorModifier`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum MultiCursorModifier {
    /// Option-click adds a cursor; Cmd-click goes to definition.
    Alt,
    /// Cmd-click adds a cursor; Option-click goes to definition.
    CtrlCmd,
}

/// `editor.inlayHints.enabled`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum InlayHintsMode {
    /// Inlay hints are shown.
    On,
    /// Inlay hints are hidden.
    Off,
    /// Shown, hidden while Ctrl+Option is held.
    OnUnlessPressed,
    /// Hidden, shown while Ctrl+Option is held.
    OffUnlessPressed,
}

/// `editor.acceptSuggestionOnEnter`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum AcceptSuggestionOnEnter {
    /// Enter accepts the suggestion.
    On,
    /// Enter accepts only when the suggestion makes a textual change.
    Smart,
    /// Only Tab accepts suggestions.
    Off,
}

// ---------------------------------------------------------------------------------------
// files.*
// ---------------------------------------------------------------------------------------

/// `files.*` settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct FilesSettings {
    /// When dirty files are saved automatically.
    #[serde(rename = "files.autoSave")]
    pub auto_save: AutoSave,
    /// Delay in milliseconds for `files.autoSave` = `afterDelay`.
    #[serde(rename = "files.autoSaveDelay")]
    pub auto_save_delay: u32,
    /// Glob patterns of files and folders hidden from the file tree, Go to File and
    /// search. A value of `false` re-includes a pattern excluded by an earlier layer.
    #[serde(rename = "files.exclude")]
    pub exclude: BTreeMap<String, ExcludeRule>,
    /// Glob patterns excluded from file watching.
    #[serde(rename = "files.watcherExclude")]
    pub watcher_exclude: BTreeMap<String, ExcludeRule>,
    /// Map glob patterns to language ids, e.g. `{ "*.jsonl": "json" }`.
    #[serde(rename = "files.associations")]
    pub associations: BTreeMap<String, String>,
    /// Remove trailing whitespace when saving.
    #[serde(rename = "files.trimTrailingWhitespace")]
    pub trim_trailing_whitespace: bool,
    /// Ensure the file ends with exactly one newline when saving.
    #[serde(rename = "files.insertFinalNewline")]
    pub insert_final_newline: bool,
    /// Remove extra newlines at the end of the file when saving.
    #[serde(rename = "files.trimFinalNewlines")]
    pub trim_final_newlines: bool,
    /// Line ending for new files. `auto` uses the platform default (`\n` on macOS).
    #[serde(rename = "files.eol")]
    pub eol: Eol,
    /// Default character encoding when reading and writing files.
    #[serde(rename = "files.encoding")]
    pub encoding: String,
    /// Remember unsaved files between sessions instead of asking on quit.
    #[serde(rename = "files.hotExit")]
    pub hot_exit: HotExit,
}

impl Default for FilesSettings {
    fn default() -> Self {
        let rules = |globs: &[&str]| {
            globs
                .iter()
                .map(|g| ((*g).to_string(), ExcludeRule::Enabled(true)))
                .collect::<BTreeMap<_, _>>()
        };
        FilesSettings {
            auto_save: AutoSave::Off,
            auto_save_delay: 1000,
            exclude: rules(&[
                "**/.git",
                "**/.svn",
                "**/.hg",
                "**/CVS",
                "**/.DS_Store",
                "**/Thumbs.db",
            ]),
            watcher_exclude: rules(&[
                "**/.git/objects/**",
                "**/.git/subtree-cache/**",
                "**/node_modules/*/**",
                "**/.hg/store/**",
            ]),
            associations: BTreeMap::new(),
            trim_trailing_whitespace: false,
            insert_final_newline: false,
            trim_final_newlines: false,
            eol: Eol::Auto,
            encoding: "utf8".into(),
            hot_exit: HotExit::OnExit,
        }
    }
}

impl FilesSettings {
    /// Glob patterns that are currently excluded (value `true`; `when` rules included).
    pub fn excluded_globs(&self) -> impl Iterator<Item = &str> {
        self.exclude
            .iter()
            .filter(|(_, rule)| rule.is_enabled())
            .map(|(glob, _)| glob.as_str())
    }
}

/// `glint.theme.baseColor`: the grays of the Nova themes, as shadcn/ui's base
/// colors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ThemeBaseColor {
    /// Achromatic grays.
    #[default]
    Neutral,
    /// Warm grays.
    Stone,
    /// Cool grays, faintly blue.
    Zinc,
    /// Cool grays.
    Gray,
    /// Blue grays.
    Slate,
}

/// `glint.theme.style`: the shape of the interface, as shadcn/ui's styles:
/// corners, density and elevation (the colors stay the theme's).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ThemeStyle {
    /// Clean, neutral, and familiar: the classic shadcn/ui look.
    Vega,
    /// Reduced padding and margins.
    #[default]
    Nova,
    /// Rounded, with generous spacing.
    Maia,
    /// Boxy and sharp, for mono fonts.
    Lyra,
    /// Made for compact interfaces.
    Mira,
    /// Fluid, luminous, and soft.
    Luma,
    /// Square corners, the most room.
    Sera,
    /// Like Luma, but compact.
    Rhea,
}

/// `glint.lint.run`: when linters check a file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum LintRun {
    /// As it is opened, saved and, for linters that read unsaved text (ESLint,
    /// Ruff), a moment after typing stops.
    #[default]
    OnType,
    /// As it is opened and saved.
    OnSave,
}

/// One language server's settings (`glint.lsp.servers.<id>`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct LspServerSettings {
    /// `false` turns this server off.
    pub enabled: Option<bool>,
    /// Its program: a path, or a name on `PATH`. `null`: the project's own
    /// install (`node_modules/.bin`, `.venv`), then your `PATH`.
    pub path: Option<String>,
    /// Its arguments, instead of the usual ones (`["--stdio"]`).
    pub args: Option<Vec<String>>,
    /// What it reads as its configuration, by section:
    /// `{"rust-analyzer": {"check": {"command": "clippy"}}}`,
    /// `{"python": {"analysis": {"typeCheckingMode": "strict"}}}`.
    pub settings: Option<serde_json::Value>,
    /// Its `initializationOptions` (read once, when it starts).
    pub initialization_options: Option<serde_json::Value>,
}

/// The ACP registry the agent chat reads by default (`glint.agent.registry`).
pub const AGENT_REGISTRY: &str =
    "https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json";

/// The agents Glint has built in, by id, and the key that names each one's
/// program: `glint.agent.servers` cannot take their ids.
pub const BUILT_IN_AGENTS: [(&str, &str); 3] = [
    ("claude", "glint.agent.claudePath"),
    ("codex", "glint.agent.codexPath"),
    ("cursor", "glint.agent.cursorPath"),
];

/// Whether `id` can name an agent in `glint.agent.servers`: lower-case letters,
/// digits and `-`, not starting with `-` (the ACP registry's own rule for its
/// ids, which also keeps an id usable as a folder's name).
pub fn is_agent_id(id: &str) -> bool {
    !id.starts_with('-')
        && !id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// Why `glint.agent.servers` leaves out the entry `id`, if it does.
pub fn agent_id_problem(id: &str) -> Option<String> {
    if let Some((_, key)) = BUILT_IN_AGENTS.iter().find(|(built_in, _)| *built_in == id) {
        return Some(format!(
            "`{id}` is one of Glint's own agents: set its program with `{key}`; this entry is ignored"
        ));
    }
    (!is_agent_id(id)).then(|| {
        format!(
            "`{id}` is not an agent id (lower-case letters, digits and `-`); this entry is ignored"
        )
    })
}

/// One agent of `glint.agent.servers.<id>`: an agent from the ACP registry (no
/// `command`: it runs as the registry says), the same agent from your own
/// install, or one that is not in the registry.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct AgentServerSettings {
    /// The name the chat shows. `null`: the registry's name, else the id.
    pub name: Option<String>,
    /// Its program: a path (`~/…` is your home folder), or a name on `PATH`.
    /// `null`: the agent with this id in the ACP registry, run as the registry
    /// says (npx, uvx, or a build Glint downloads).
    pub command: Option<String>,
    /// Its arguments. With `command`, all of them, as written (`null`: none).
    /// Without, they replace the registry's (`["acp"]`), and the registry's
    /// `npx -y <package>` stays (`null`: the registry's).
    pub args: Option<Vec<String>>,
    /// Variables of its environment, as written: with `command`, the only
    /// ones added; without, set over the registry's.
    pub env: BTreeMap<String, String>,
}

/// Which agent a profile of `glint.agent.profiles` is an account of: only Claude Code and Codex
/// have a config folder Glint can point at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ProfileAgent {
    /// Claude Code: the folder is its `CLAUDE_CONFIG_DIR`.
    #[default]
    Claude,
    /// Codex: the folder is its `CODEX_HOME`.
    Codex,
}

impl ProfileAgent {
    /// The agent's id, as settings write it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }
}

/// One profile of `glint.agent.profiles`: an account of Claude Code or Codex, kept apart from the
/// others by a config folder of its own.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct AgentProfileSettings {
    /// A stable id: lower-case letters, digits and `-`, never an agent's id. Settings,
    /// tasks and chats name the profile by it.
    pub id: String,
    /// The name every picker shows ("Claude · work"). Empty: the id.
    pub name: String,
    /// `claude` or `codex`.
    pub agent: ProfileAgent,
    /// The config folder (`~/…` is your home folder). `null`: Glint's own
    /// `profiles/<id>` folder, made on first use.
    pub folder: Option<String>,
    /// The model a new chat of this profile starts with. `null`: the agent's default.
    pub model: Option<String>,
    /// Paused: a switch on a usage limit never goes on with this profile; it can still be picked by
    /// hand. An entry with only `"id": "claude"` (or `"codex"`) and `"paused": true` pauses that
    /// agent's default profile; with `"name"` it also names that profile.
    pub paused: bool,
}

impl AgentProfileSettings {
    /// Whether this entry only pauses an agent's default profile (`"id": "claude"` or `"codex"`):
    /// it is no profile of its own.
    pub fn is_default_pause(&self) -> bool {
        default_pause_agent(&self.id).is_some()
    }

    /// The name to show: `name`, or the id when it has none.
    pub fn shown_name(&self) -> &str {
        if self.name.trim().is_empty() {
            &self.id
        } else {
            self.name.trim()
        }
    }
}

/// The agent whose default profile an entry of `glint.agent.profiles` with the id `id` pauses:
/// Claude Code's for `claude`, Codex's for `codex`.
fn default_pause_agent(id: &str) -> Option<ProfileAgent> {
    match id {
        "claude" => Some(ProfileAgent::Claude),
        "codex" => Some(ProfileAgent::Codex),
        _ => None,
    }
}

/// The agent whose default profile `entry` stands for, when it is such an entry: an agent's id with
/// `paused`, `name` (its own name for that profile), or both, nothing else. Anything more names a
/// profile, which an agent's id cannot.
fn default_pause_of(entry: &serde_json::Value) -> Option<ProfileAgent> {
    let entry = entry.as_object()?;
    let mine = |key: &String| key == "id" || key == "paused" || key == "name";
    if !(entry.contains_key("paused") || entry.contains_key("name"))
        || entry.keys().any(|key| !mine(key))
    {
        return None;
    }
    default_pause_agent(entry.get("id")?.as_str()?)
}

/// Why `glint.agent.profiles` leaves out the profile `id`, given the ids before it in the
/// list (`earlier`), if it does: an id that is no id, one of an agent's, or one taken.
pub fn profile_id_problem(id: &str, earlier: &[&str]) -> Option<String> {
    if BUILT_IN_AGENTS.iter().any(|(agent, _)| *agent == id) {
        return Some(format!(
            "`{id}` is one of Glint's own agents and cannot name a profile; this profile is ignored"
        ));
    }
    if !is_agent_id(id) {
        return Some(format!(
            "`{id}` is not a profile id (lower-case letters, digits and `-`); this profile is ignored"
        ));
    }
    earlier
        .contains(&id)
        .then(|| format!("`{id}` names an earlier profile already; this profile is ignored"))
}

/// Every problem of a `glint.agent.profiles` value, by the entry's index (the settings'
/// diagnostics name them).
pub fn profile_problems(value: &serde_json::Value) -> Vec<(usize, String)> {
    let Some(entries) = value.as_array() else {
        return Vec::new();
    };
    let mut seen: Vec<&str> = Vec::new();
    let mut problems = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        // An entry that is not a profile (an agent other than Claude Code and Codex, a
        // field of the wrong type) is left out alone; the others keep working.
        if let Err(error) = AgentProfileSettings::deserialize(entry) {
            problems.push((index, format!("{error}; this profile is ignored")));
            continue;
        }
        let id = entry
            .get("id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        // An agent's default profile, paused: no profile of its own.
        if default_pause_of(entry).is_some() && !seen.contains(&id) {
            seen.push(id);
            continue;
        }
        if let Some(problem) = entry
            .get("folder")
            .and_then(serde_json::Value::as_str)
            .and_then(folder_problem)
        {
            problems.push((index, problem));
            continue;
        }
        match profile_id_problem(id, &seen) {
            Some(problem) => problems.push((index, problem)),
            None => seen.push(id),
        }
    }
    problems
}

/// Why a profile cannot have `folder`, if it cannot: a relative folder would be read
/// against whichever folder the agent starts in, a different one per project.
fn folder_problem(folder: &str) -> Option<String> {
    let folder = folder.trim();
    let absolute = folder.is_empty()
        || folder == "~"
        || folder.starts_with("~/")
        || folder.starts_with("~\\")
        || std::path::Path::new(folder).is_absolute();
    (!absolute).then(|| {
        format!(
            "`{folder}` is not a full path (start it with `/` or `~/`); this profile is ignored"
        )
    })
}

/// `glint.agent.profiles`, without the entries it cannot take ([`profile_problems`] says
/// why): one wrong entry leaves the others working.
fn agent_profiles<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<AgentProfileSettings>, D::Error> {
    let entries = Vec::<serde_json::Value>::deserialize(deserializer)?;
    let mut kept: Vec<AgentProfileSettings> = Vec::with_capacity(entries.len());
    for entry in entries {
        let Ok(mut profile) = AgentProfileSettings::deserialize(&entry) else {
            continue;
        };
        // An agent's default profile, paused: kept, its agent the id's, for
        // [`GlintSettings::default_paused`]; [`GlintSettings::agent_profiles`] leaves it out.
        if let Some(agent) = default_pause_of(&entry) {
            if !kept.iter().any(|kept| kept.id == profile.id) {
                profile.agent = agent;
                kept.push(profile);
            }
            continue;
        }
        if profile.folder.as_deref().and_then(folder_problem).is_some() {
            continue;
        }
        let earlier: Vec<&str> = kept.iter().map(|kept| kept.id.as_str()).collect();
        if profile_id_problem(&profile.id, &earlier).is_none() {
            kept.push(profile);
        }
    }
    Ok(kept)
}

/// One machine of `glint.machines`: another computer reached over SSH where task chats can run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct MachineSettings {
    /// A stable id: lower-case letters, digits and `-`, never `local` (this machine).
    /// `glint.work.runOn` and tasks name the machine by it.
    pub id: String,
    /// The name the cards and chats show ("Home PC"). Empty: the id.
    pub name: String,
    /// The target as `ssh` takes it: `pc`, `anna@100.64.0.7`, an alias from
    /// `~/.ssh/config`. Keys or Tailscale SSH only: Glint never answers a password prompt.
    pub ssh: String,
    /// Where projects live there (`D:/glint-work`): a project goes to `{folder}/{repo name}`,
    /// or is this folder itself when it is already a checkout of the project.
    /// Empty: the home folder there.
    pub folder: String,
    /// How many task chats run there at once.
    #[schemars(range(min = 1))]
    pub max_agents: u32,
    /// Claude Code there, when it is not on that machine's `PATH`.
    pub claude_path: String,
    /// Codex there, when it is not on that machine's `PATH`.
    pub codex_path: String,
    /// How Glint reaches it: `ssh` (the default) or `link` (paired by a code).
    pub kind: MachineKind,
    /// A `link` machine's key, from pairing (64 hex digits).
    pub key: String,
    /// Where a `link` machine was found (`100.64.0.7:47107`), tried first.
    pub addresses: Vec<String>,
}

impl Default for MachineSettings {
    fn default() -> Self {
        MachineSettings {
            id: String::new(),
            name: String::new(),
            ssh: String::new(),
            folder: String::new(),
            max_agents: 2,
            claude_path: String::new(),
            codex_path: String::new(),
            kind: MachineKind::Ssh,
            key: String::new(),
            addresses: Vec::new(),
        }
    }
}

impl MachineSettings {
    /// The name to show: `name`, or the id when it has none.
    pub fn shown_name(&self) -> &str {
        if self.name.trim().is_empty() {
            &self.id
        } else {
            self.name.trim()
        }
    }
}

/// The id of the machine Glint runs on, in `glint.work.runOn`.
pub const LOCAL_MACHINE: &str = "local";

/// Where the host keeps sessions' output unless `glint.host.sessionLog` says otherwise.
pub const HOST_SESSION_LOG: &str = "~/GlintWork/.glint-sessions";

/// How busy a machine may be before Auto skips it (`glint.work.busyAt`).
pub const WORK_BUSY_AT: u32 = 85;

/// Where the host keeps projects unless `glint.host.folder` says otherwise.
pub const HOST_FOLDER: &str = "~/GlintWork";

/// The port the host listens on unless `glint.host.port` says otherwise.
pub const HOST_PORT: u16 = 47107;

/// How Glint reaches a machine of `glint.machines`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum MachineKind {
    /// Over SSH: `ssh` names the target.
    #[default]
    Ssh,
    /// Through Glint on that machine, paired by a code: `key` names it.
    Link,
}

/// Why `glint.machines` leaves out the machine at `entry`, given the ids before it, if it
/// does: no id, `local`, an id taken, no SSH target, or a link machine with no key.
fn machine_problem(entry: &MachineSettings, earlier: &[&str]) -> Option<String> {
    let id = entry.id.as_str();
    if id == LOCAL_MACHINE {
        return Some(
            "`local` is this machine and cannot name another; this machine is ignored".into(),
        );
    }
    if !is_agent_id(id) {
        return Some(format!(
            "`{id}` is not a machine id (lower-case letters, digits and `-`); this machine is ignored"
        ));
    }
    if earlier.contains(&id) {
        return Some(format!(
            "`{id}` names an earlier machine already; this machine is ignored"
        ));
    }
    if entry.kind == MachineKind::Link {
        let key = entry.key.trim();
        if key.len() != 64 || !key.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(format!(
                "`{id}` has no key (`key`: 64 hex digits from pairing); connect it by code again"
            ));
        }
        return None;
    }
    let target = entry.ssh.trim();
    if target.is_empty() || target.starts_with('-') || target.contains(char::is_whitespace) {
        return Some(format!(
            "`{id}` has no SSH target (`ssh`: a host, `user@host` or an alias); this machine is ignored"
        ));
    }
    None
}

/// Every problem of a `glint.machines` value, by the entry's index.
pub fn machine_problems(value: &serde_json::Value) -> Vec<(usize, String)> {
    let Some(entries) = value.as_array() else {
        return Vec::new();
    };
    let mut seen: Vec<String> = Vec::new();
    let mut problems = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let machine = match MachineSettings::deserialize(entry) {
            Ok(machine) => machine,
            Err(error) => {
                problems.push((index, format!("{error}; this machine is ignored")));
                continue;
            }
        };
        let earlier: Vec<&str> = seen.iter().map(String::as_str).collect();
        match machine_problem(&machine, &earlier) {
            Some(problem) => problems.push((index, problem)),
            None => seen.push(machine.id),
        }
    }
    problems
}

/// `glint.machines`, without the entries it cannot take ([`machine_problems`] says why).
fn machines<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<MachineSettings>, D::Error> {
    let entries = Vec::<serde_json::Value>::deserialize(deserializer)?;
    let mut kept: Vec<MachineSettings> = Vec::with_capacity(entries.len());
    for entry in entries {
        let Ok(machine) = MachineSettings::deserialize(&entry) else {
            continue;
        };
        let earlier: Vec<&str> = kept.iter().map(|kept| kept.id.as_str()).collect();
        if machine_problem(&machine, &earlier).is_none() {
            kept.push(MachineSettings {
                max_agents: machine.max_agents.max(1),
                ..machine
            });
        }
    }
    Ok(kept)
}

/// `glint.agent.servers`, without the entries whose id it cannot take (the
/// settings' diagnostics name them: [`agent_id_problem`]).
fn agent_servers<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, AgentServerSettings>, D::Error> {
    let mut servers = BTreeMap::<String, AgentServerSettings>::deserialize(deserializer)?;
    servers.retain(|id, _| agent_id_problem(id).is_none());
    Ok(servers)
}

/// Whether `address` can be `glint.agent.registry`: empty (off), `https://`, or
/// `http://` on this machine (`127.0.0.1`, `localhost`, `::1`), which is how
/// tests serve one, as for the update feed.
pub fn is_registry_address(address: &str) -> bool {
    if address.is_empty() {
        return true;
    }
    if let Some(rest) = address.strip_prefix("https://") {
        return url_host(rest).is_some_and(|host| !host.is_empty());
    }
    address
        .strip_prefix("http://")
        .and_then(url_host)
        .is_some_and(|host| matches!(host, "127.0.0.1" | "localhost" | "::1"))
}

/// The host of what follows `scheme://` (no user, no port, no brackets).
fn url_host(rest: &str) -> Option<&str> {
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority.rsplit('@').next()?;
    match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next(),
        None => authority.split(':').next(),
    }
}

/// `glint.agent.registry`, refused when it is an address Glint does not read
/// from.
fn registry_address<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let address = String::deserialize(deserializer)?;
    if is_registry_address(address.trim()) {
        Ok(address.trim().to_string())
    } else {
        Err(serde::de::Error::custom(format!(
            "`{address}` is neither https:// nor an address on this machine"
        )))
    }
}

/// `glint.agent.worktreeFolder` when it is not set: inside the project.
pub const AGENT_WORKTREE_FOLDER: &str = ".glint/worktrees";

/// `glint.work.folder` when it is not set: with Glint's other files in `.glint`, out of git.
pub const WORK_FOLDER: &str = ".glint/tasks";

/// Whether `folder` can hold a project's tasks: a relative folder that stays inside the project.
/// Unlike worktrees, tasks are files of the project, so an absolute folder, `~/…` or a way out with
/// `..` is refused.
pub fn is_work_folder(folder: &str) -> bool {
    if folder.starts_with('~') {
        return false;
    }
    let path = std::path::Path::new(folder);
    let mut parts = 0;
    for component in path.components() {
        match component {
            std::path::Component::Normal(_) => parts += 1,
            std::path::Component::CurDir => {}
            _ => return false,
        }
    }
    parts > 0
}

/// `glint.agent.worktreeBranchPrefix` when it is not set.
pub const AGENT_WORKTREE_BRANCH_PREFIX: &str = "glint/";

/// Whether `folder` can hold agent chats' worktrees: a folder relative to the project that stays
/// inside it, an absolute folder, or `~/…`.
pub fn is_worktree_folder(folder: &str) -> bool {
    if folder == "~" || folder.starts_with("~/") || folder.starts_with("~\\") {
        return true;
    }
    let path = std::path::Path::new(folder);
    if path.is_absolute() {
        return true;
    }
    let mut parts = 0;
    for component in path.components() {
        match component {
            std::path::Component::Normal(_) => parts += 1,
            std::path::Component::CurDir => {}
            _ => return false,
        }
    }
    parts > 0
}

/// Whether `prefix` can start a branch name, by git's rules for ref names
/// (`git check-ref-format`): no space, `~`, `^`, `:`, `?`, `*`, `[`, `\` or
/// control character, no `..` or `@{`, no part that starts with `.` or ends with `.`
/// or `.lock`, no empty part, and not starting with `-` or `/`. Empty is a valid start.
pub fn is_branch_prefix(prefix: &str) -> bool {
    if prefix
        .chars()
        .any(|c| c.is_control() || matches!(c, ' ' | '~' | '^' | ':' | '?' | '*' | '[' | '\\'))
        || prefix.contains("..")
        || prefix.contains("@{")
        || prefix.starts_with(['-', '/'])
    {
        return false;
    }
    let parts: Vec<&str> = prefix.split('/').collect();
    let last = parts.len() - 1;
    parts.iter().enumerate().all(|(index, part)| {
        if index < last {
            !part.is_empty()
                && !part.starts_with('.')
                && !part.ends_with('.')
                && !part.ends_with(".lock")
        } else {
            // The name follows this part.
            !part.starts_with('.')
        }
    })
}

/// `glint.agent.worktreeFolder`, refused when it is no folder that can hold worktrees.
fn worktree_folder<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let folder = String::deserialize(deserializer)?;
    if is_worktree_folder(folder.trim()) {
        Ok(folder.trim().to_string())
    } else {
        Err(serde::de::Error::custom(format!(
            "`{folder}` is neither a folder inside the project, an absolute folder nor ~/…"
        )))
    }
}

/// `glint.work.folder`, refused when it is not a folder inside the project.
fn work_folder<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let folder = String::deserialize(deserializer)?;
    if is_work_folder(folder.trim()) {
        Ok(folder.trim().to_string())
    } else {
        Err(serde::de::Error::custom(format!(
            "`{folder}` is not a folder inside the project"
        )))
    }
}

/// `glint.agent.worktreeBranchPrefix`, refused when no branch name can start with it.
fn branch_prefix<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let prefix = String::deserialize(deserializer)?;
    if is_branch_prefix(&prefix) {
        Ok(prefix)
    } else {
        Err(serde::de::Error::custom(format!(
            "`{prefix}` cannot start a git branch name"
        )))
    }
}

/// `glint.agent.defaultAgent`: the coding agent a new chat talks to.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum AgentChoice {
    /// Claude Code.
    #[default]
    Claude,
    /// OpenAI Codex.
    Codex,
    /// Cursor's agent (`cursor-agent`).
    Cursor,
    /// An agent of `glint.agent.servers`, by its id. One that is not an entry
    /// there reads as Claude Code ([`GlintSettings::default_agent`]).
    Added(String),
}

impl AgentChoice {
    /// The value as the settings file writes it.
    pub fn as_str(&self) -> &str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Cursor => "cursor",
            Self::Added(id) => id,
        }
    }
}

impl Serialize for AgentChoice {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for AgentChoice {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Ok(match value.as_str() {
            "claude" => Self::Claude,
            "codex" => Self::Codex,
            "cursor" => Self::Cursor,
            id if is_agent_id(id) => Self::Added(id.to_string()),
            _ => {
                return Err(serde::de::Error::custom(format!(
                    "`{value}` is neither \"claude\", \"codex\", \"cursor\" nor an agent id (lower-case letters, digits and `-`)"
                )));
            }
        })
    }
}

impl JsonSchema for AgentChoice {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "AgentChoice".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "anyOf": [
                { "enum": ["claude", "codex", "cursor"] },
                {
                    "pattern": "^[a-z0-9][a-z0-9-]*$",
                    "description": "The id of an agent of glint.agent.servers."
                }
            ]
        })
    }
}

/// `glint.git.messageAgent`: who writes a commit message.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum MessageAgent {
    /// `glint.git.messageCommand` when it is set; else the agent of the chat used last; else
    /// the first installed of Claude Code, Codex and Cursor.
    #[default]
    Auto,
    /// Claude Code, with Haiku.
    Claude,
    /// Codex, with its default model.
    Codex,
    /// Cursor's agent, in a throwaway chat.
    Cursor,
    /// `glint.git.messageCommand`.
    Command,
    /// No sparkle.
    Off,
    /// An agent of `glint.agent.servers`, by its id, in a throwaway chat. The named values
    /// above win over an id that is spelled the same.
    Added(String),
}

impl MessageAgent {
    /// The value as the settings file writes it.
    pub fn as_str(&self) -> &str {
        match self {
            Self::Auto => "auto",
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Cursor => "cursor",
            Self::Command => "command",
            Self::Off => "off",
            Self::Added(id) => id,
        }
    }
}

impl Serialize for MessageAgent {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for MessageAgent {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Ok(match value.as_str() {
            "auto" => Self::Auto,
            "claude" => Self::Claude,
            "codex" => Self::Codex,
            "cursor" => Self::Cursor,
            "command" => Self::Command,
            "off" => Self::Off,
            id if is_agent_id(id) => Self::Added(id.to_string()),
            _ => {
                return Err(serde::de::Error::custom(format!(
                    "`{value}` is neither \"auto\", \"claude\", \"codex\", \"cursor\", \"command\", \"off\" nor an agent id (lower-case letters, digits and `-`)"
                )));
            }
        })
    }
}

impl JsonSchema for MessageAgent {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "MessageAgent".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "anyOf": [
                { "enum": ["auto", "claude", "codex", "cursor", "command", "off"] },
                {
                    "pattern": "^[a-z0-9][a-z0-9-]*$",
                    "description": "The id of an agent of glint.agent.servers."
                }
            ]
        })
    }
}

/// `files.autoSave`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum AutoSave {
    /// Never save automatically.
    Off,
    /// Save after `files.autoSaveDelay` milliseconds.
    AfterDelay,
    /// Save when the editor loses focus.
    OnFocusChange,
    /// Save when the window loses focus.
    OnWindowChange,
}

/// A `files.exclude`-style rule.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ExcludeRule {
    /// `true` excludes the pattern, `false` re-includes it.
    Enabled(bool),
    /// Exclude only when a sibling matches, e.g. `{ "when": "$(basename).ts" }`.
    When {
        /// Sibling pattern; `$(basename)` is the matched file name without extension.
        when: String,
    },
}

impl ExcludeRule {
    /// `true` unless the rule is an explicit `false`.
    pub fn is_enabled(&self) -> bool {
        !matches!(self, ExcludeRule::Enabled(false))
    }
}

/// `files.eol`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum Eol {
    /// Platform default.
    #[serde(rename = "auto")]
    Auto,
    /// LF (`\n`).
    #[serde(rename = "\n")]
    Lf,
    /// CRLF (`\r\n`).
    #[serde(rename = "\r\n")]
    Crlf,
}

/// `files.hotExit`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum HotExit {
    /// Always ask about unsaved files.
    Off,
    /// Keep unsaved files when quitting.
    OnExit,
    /// Keep unsaved files when quitting or closing a window.
    OnExitAndWindowClose,
}

// ---------------------------------------------------------------------------------------
// search.*
// ---------------------------------------------------------------------------------------

/// `search.*` settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct SearchSettings {
    /// Glob patterns excluded from text search (in addition to `files.exclude`).
    #[serde(rename = "search.exclude")]
    pub exclude: BTreeMap<String, ExcludeRule>,
    /// Respect `.gitignore` and `.ignore` files when searching.
    #[serde(rename = "search.useIgnoreFiles")]
    pub use_ignore_files: bool,
    /// Search case-insensitively unless the query contains an uppercase letter.
    #[serde(rename = "search.smartCase")]
    pub smart_case: bool,
}

impl Default for SearchSettings {
    fn default() -> Self {
        SearchSettings {
            exclude: ["**/node_modules", "**/bower_components", "**/*.code-search"]
                .iter()
                .map(|g| ((*g).to_string(), ExcludeRule::Enabled(true)))
                .collect(),
            use_ignore_files: true,
            smart_case: false,
        }
    }
}

// ---------------------------------------------------------------------------------------
// workbench.* / window.*
// ---------------------------------------------------------------------------------------

/// `workbench.*`, `window.*`, `update.*`, `glint.crashReports.*` and `locale` settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct WorkbenchSettings {
    /// The language of Glint's interface. `auto` follows the system: the first of
    /// its preferred languages that Glint has, else English. Russian covers the
    /// command palette and the menus so far; what is not translated yet shows in
    /// English. Applies at once. User settings only, as VS Code keeps its display
    /// language in `argv.json`.
    #[serde(rename = "locale")]
    pub locale: DisplayLanguage,
    /// Color theme: `Nova <Accent> Dark|Light` (Amber, Blue, Cyan, Emerald,
    /// Fuchsia, Green, Indigo, Lime, Orange, Pink, Purple, Red, Rose, Sky,
    /// Teal, Violet, Yellow), or a shadcn/ui theme from a CSS file in
    /// `~/.config/glint/themes/` ("Catppuccin Dark" for `catppuccin.css`), or a
    /// color theme of an extension installed in Glint or in VS Code, Cursor,
    /// VSCodium or Windsurf, by its name ("Dracula Theme", "One Dark Pro").
    #[serde(rename = "workbench.colorTheme")]
    #[schemars(extend("examples" = ["Nova Emerald Dark", "Nova Emerald Light", "Nova Blue Dark"]))]
    pub color_theme: String,
    /// Theme used by "Toggle Light/Dark Theme" and auto-detection for dark appearance.
    #[serde(rename = "workbench.preferredDarkColorTheme")]
    pub preferred_dark_color_theme: String,
    /// Theme used by "Toggle Light/Dark Theme" and auto-detection for light appearance.
    #[serde(rename = "workbench.preferredLightColorTheme")]
    pub preferred_light_color_theme: String,
    /// File icon theme: `vs-seti` (the built-in Seti icons), or the id of a file
    /// icon theme an extension contributes, installed in Glint or in VS Code,
    /// Cursor, VSCodium or Windsurf (`material-icon-theme`, `vscode-icons`).
    #[serde(rename = "workbench.iconTheme")]
    #[schemars(extend("examples" = ["vs-seti", "material-icon-theme"]))]
    pub icon_theme: String,
    /// Font family of the interface: tabs, menus, the file tree, chats and dialogs. A
    /// comma separated list falls back left to right; `system-ui` is the system's own
    /// font. Empty, or with none of them installed, the interface uses the code font
    /// (`editor.fontFamily`).
    #[serde(rename = "glint.ui.fontFamily")]
    #[schemars(extend("examples" = ["system-ui", "Inter, system-ui"]))]
    pub ui_font_family: String,
    /// Follow the macOS appearance, switching between the preferred dark and light
    /// themes.
    #[serde(rename = "window.autoDetectColorScheme")]
    pub auto_detect_color_scheme: bool,
    /// Reduce animations (popups, caret glide, smooth scrolling). `auto` follows the
    /// macOS "Reduce motion" accessibility setting.
    #[serde(rename = "workbench.reduceMotion")]
    pub reduce_motion: ReduceMotion,
    /// Open files from the tree in a reusable preview tab until they are edited.
    #[serde(rename = "workbench.editor.enablePreview")]
    pub enable_preview: bool,
    /// Which view a file opens in, by its name: `{"*.excalidraw": "default"}` opens it as text, and
    /// a view's id (`excalidraw.drawing`) opens it in that view of an installed extension. A
    /// pattern with a `/` is matched with the whole path; the longest pattern that fits wins. A file
    /// that none fits opens in the view the first installed extension has for it.
    #[serde(rename = "workbench.editorAssociations")]
    pub editor_associations: BTreeMap<String, String>,
    /// Zoom level of the whole window, as in VS Code: each step is 20% (1.2^level), `0`
    /// is 100%. ⌘+ / ⌘− change it for the session and ⌘0 returns here.
    #[serde(rename = "window.zoomLevel")]
    #[schemars(range(min = -8, max = 8))]
    pub zoom_level: f32,
    /// Show diffs side by side (two panes, each with its own line numbers) instead of
    /// inline with a single number column.
    #[serde(rename = "diffEditor.renderSideBySide")]
    pub diff_side_by_side: bool,
    /// How Glint updates itself, as in VS Code. `default` looks for a new version
    /// in the background, downloads it and offers to restart; `start` looks only
    /// when Glint starts; `manual` only with "Check for Updates…"; `none` never.
    #[serde(rename = "update.mode")]
    pub update_mode: UpdateMode,
    /// Open the release notes in a tab after Glint updates.
    #[serde(rename = "update.showReleaseNotes")]
    pub update_show_release_notes: bool,
    /// Show Glint's version at the right end of the status bar; a click opens the
    /// release notes.
    #[serde(rename = "workbench.statusBar.version")]
    pub status_bar_version: bool,
    /// Show each signed-in Claude Code and Codex account's plan limits at the left end of the
    /// status bar; a click opens the usage popover.
    #[serde(rename = "workbench.statusBar.usage")]
    pub status_bar_usage: bool,
    /// The tools whose tab in a side or bottom panel shows only its icon while another
    /// tab is in front, its name in a tooltip (`"files"`, `"git"`, `"work"`, `"chats"`,
    /// …; `"*"`: every tool). Every other tab shows its name, shortened with "…" when the
    /// panel is narrow. A panel tab's menu adds or takes away its own tool: Show Icon
    /// Only, Show Name.
    #[serde(rename = "glint.panelTabs.iconOnly")]
    pub panel_tabs_icon_only: Vec<String>,
    /// When Glint panics, write a report into the crash reports folder: version, system,
    /// the panic's message, where it happened, a backtrace and the log's last lines, with
    /// the home folder as `~`. Nothing is sent anywhere.
    #[serde(rename = "glint.crashReports.write")]
    pub crash_reports_write: bool,
    /// On the start after a crash, offer its report: open it, or file an issue on GitHub
    /// that you see and edit before sending.
    #[serde(rename = "glint.crashReports.offerOnStart")]
    pub crash_reports_offer_on_start: bool,
}

impl Default for WorkbenchSettings {
    fn default() -> Self {
        WorkbenchSettings {
            locale: DisplayLanguage::Auto,
            color_theme: DEFAULT_DARK_THEME.into(),
            preferred_dark_color_theme: DEFAULT_DARK_THEME.into(),
            preferred_light_color_theme: DEFAULT_LIGHT_THEME.into(),
            icon_theme: DEFAULT_ICON_THEME.into(),
            ui_font_family: String::new(),
            auto_detect_color_scheme: false,
            reduce_motion: ReduceMotion::Auto,
            enable_preview: true,
            editor_associations: BTreeMap::new(),
            zoom_level: 0.0,
            diff_side_by_side: false,
            update_mode: UpdateMode::Default,
            update_show_release_notes: true,
            status_bar_version: true,
            status_bar_usage: true,
            panel_tabs_icon_only: Vec::new(),
            crash_reports_write: true,
            crash_reports_offer_on_start: true,
        }
    }
}

impl WorkbenchSettings {
    /// Whether the panel tab of `tool` (a tool id) shows only its icon while another tab
    /// is in front (`glint.panelTabs.iconOnly`).
    pub fn panel_tab_icon_only(&self, tool: &str) -> bool {
        self.panel_tabs_icon_only
            .iter()
            .any(|id| id == "*" || id == tool)
    }

    /// `glint.panelTabs.iconOnly` with `tool` added (`icon_only`) or taken away, out of
    /// `all` (every tool id, which `"*"` stands for). Taking one tool out of `"*"` lists
    /// the others by name.
    pub fn panel_tabs_icon_only_with(
        &self,
        tool: &str,
        icon_only: bool,
        all: &[&str],
    ) -> Vec<String> {
        let mut ids: Vec<String> = if self.panel_tabs_icon_only.iter().any(|id| id == "*") {
            all.iter().map(|id| (*id).to_string()).collect()
        } else {
            self.panel_tabs_icon_only.clone()
        };
        ids.retain(|id| id != tool);
        if icon_only {
            ids.push(tool.to_string());
        }
        ids
    }
}

/// The default (dark) theme name.
pub const DEFAULT_DARK_THEME: &str = "Nova Emerald Dark";
/// The default light theme name.
pub const DEFAULT_LIGHT_THEME: &str = "Nova Emerald Light";
/// The default file icon theme: the built-in Seti icons (VS Code's id).
pub const DEFAULT_ICON_THEME: &str = "vs-seti";

/// `locale`: the interface language.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum DisplayLanguage {
    /// As the system: the first of its preferred languages that Glint has, else
    /// English.
    #[default]
    Auto,
    /// English.
    En,
    /// Russian («Русский»).
    Ru,
}

impl DisplayLanguage {
    /// The value as the settings file writes it (`"auto"`, `"en"`, `"ru"`).
    pub const fn setting(self) -> &'static str {
        match self {
            DisplayLanguage::Auto => "auto",
            DisplayLanguage::En => "en",
            DisplayLanguage::Ru => "ru",
        }
    }
}

/// `workbench.reduceMotion`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum ReduceMotion {
    /// Follow the operating system.
    Auto,
    /// Always reduce motion.
    On,
    /// Never reduce motion.
    Off,
}

/// `update.mode`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum UpdateMode {
    /// Look for updates in the background, download them, offer to restart.
    #[default]
    Default,
    /// Look once, when Glint starts.
    Start,
    /// Look only when asked ("Check for Updates…").
    Manual,
    /// Never update.
    None,
}

// ---------------------------------------------------------------------------------------
// explorer.* / git.*
// ---------------------------------------------------------------------------------------

/// `git.blame.editorDecoration.template`'s default (VS Code's).
pub const BLAME_EDITOR_DECORATION_TEMPLATE: &str = "${subject}, ${authorName} (${authorDateAgo})";

/// `git.blame.statusBarItem.template`'s default (VS Code's).
pub const BLAME_STATUS_BAR_ITEM_TEMPLATE: &str = "${authorName} (${authorDateAgo})";

/// `explorer.*` and `git.*` settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ExplorerSettings {
    /// Ask for confirmation before moving a file to the trash.
    #[serde(rename = "explorer.confirmDelete")]
    pub confirm_delete: bool,
    /// Ask for confirmation before moving files by drag and drop.
    #[serde(rename = "explorer.confirmDragAndDrop")]
    pub confirm_drag_and_drop: bool,
    /// Show chains of single-child folders as one row (`src/main/java`).
    #[serde(rename = "explorer.compactFolders")]
    pub compact_folders: bool,
    /// Reveal the active file in the tree when switching editors.
    #[serde(rename = "explorer.autoReveal")]
    pub auto_reveal: bool,
    /// Hide the files git ignores (`.env`, `node_modules`) from the Files tree. Off, as in
    /// VS Code: the tree lists them dimmed. Go to File and search leave them out either
    /// way.
    #[serde(rename = "explorer.excludeGitIgnore")]
    pub exclude_git_ignore: bool,
    /// List in the Files tree, dimmed, what is hidden everywhere else: `.git`, what
    /// `files.exclude` names (`.DS_Store`) and the folder of agents' worktrees. On: the tree
    /// hides nothing. Go to File and search leave these out either way.
    #[serde(rename = "explorer.showExcluded")]
    pub show_excluded: bool,
    /// Enable git integration (status colors, gutter diff, Git island).
    #[serde(rename = "git.enabled")]
    pub git_enabled: bool,
    /// Periodically run `git fetch` in the background.
    #[serde(rename = "git.autofetch")]
    pub git_autofetch: bool,
    /// The folder Git: Clone puts a clone into without asking (`~` for the home folder).
    /// Empty: the folder chosen last time, else the system's folder dialog.
    #[serde(rename = "git.defaultCloneDirectory")]
    pub default_clone_directory: String,
    /// Show who last changed the line with the caret, faint, after the end of its text.
    #[serde(rename = "git.blame.editorDecoration.enabled")]
    pub blame_editor_decoration_enabled: bool,
    /// What the note after the line says: `${subject}`, `${authorName}`,
    /// `${authorDateAgo}` and `${hash}` are the commit's.
    #[serde(rename = "git.blame.editorDecoration.template")]
    pub blame_editor_decoration_template: String,
    /// Show who last changed the line with the caret in the info bar.
    #[serde(rename = "git.blame.statusBarItem.enabled")]
    pub blame_status_bar_item_enabled: bool,
    /// What the info bar item says: `${subject}`, `${authorName}`, `${authorDateAgo}` and
    /// `${hash}` are the commit's.
    #[serde(rename = "git.blame.statusBarItem.template")]
    pub blame_status_bar_item_template: String,
    /// Show who made each commit in a file's history.
    #[serde(rename = "git.timeline.showAuthor")]
    pub timeline_show_author: bool,
    /// Which date a file's history shows: when the commit was made, or when its
    /// change was written.
    #[serde(rename = "git.timeline.date")]
    pub timeline_date: TimelineDate,
    /// Show an "Uncommitted changes" row first in a file's history when the file
    /// differs from HEAD.
    #[serde(rename = "git.timeline.showUncommitted")]
    pub timeline_show_uncommitted: bool,
    /// Show git changes in the gutter and the scrollbar.
    #[serde(rename = "scm.diffDecorations")]
    pub diff_decorations: DiffDecorations,
    /// The number of changes on the Git tab.
    #[serde(rename = "scm.countBadge")]
    pub count_badge: CountBadge,
}

impl Default for ExplorerSettings {
    fn default() -> Self {
        ExplorerSettings {
            confirm_delete: true,
            confirm_drag_and_drop: true,
            compact_folders: true,
            auto_reveal: true,
            exclude_git_ignore: false,
            // The product owner wants to see everything in the Files tree.
            show_excluded: true,
            git_enabled: true,
            git_autofetch: false,
            default_clone_directory: String::new(),
            // VS Code's defaults: the note after the line off, the info bar item on.
            blame_editor_decoration_enabled: false,
            blame_editor_decoration_template: BLAME_EDITOR_DECORATION_TEMPLATE.to_string(),
            blame_status_bar_item_enabled: true,
            blame_status_bar_item_template: BLAME_STATUS_BAR_ITEM_TEMPLATE.to_string(),
            // VS Code's Timeline defaults.
            timeline_show_author: true,
            timeline_date: TimelineDate::Committed,
            timeline_show_uncommitted: false,
            diff_decorations: DiffDecorations::All,
            count_badge: CountBadge::All,
        }
    }
}

/// `glint.agent.usageLimits`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum UsageLimits {
    /// No meter, no popover, no limit card.
    Off,
    /// What Claude Code and Codex say while a chat runs.
    FromChats,
    /// Also every account's numbers between turns: Anthropic's for each Claude Code profile,
    /// Codex's own server for each Codex profile. The default.
    Ask,
}

/// `glint.agent.switchOnLimit`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum SwitchOnLimit {
    /// Go on with the next profile by itself.
    #[default]
    On,
    /// Offer "Continue on <profile>" on the limit's card.
    Ask,
    /// Only the limit's card.
    Off,
}

/// `scm.countBadge`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum CountBadge {
    /// Every change of the repository (staged and unstaged, as VS Code counts them).
    All,
    /// The changes of the repository in focus (Glint has one per window: as `all`).
    Focused,
    /// No count.
    Off,
}

/// `git.timeline.date`: which date a file's history shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum TimelineDate {
    /// When the commit was made (the committer's date).
    Committed,
    /// When the change was written (the author's date).
    Authored,
}

/// `scm.diffDecorations`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum DiffDecorations {
    /// Gutter and scrollbar.
    All,
    /// Gutter only.
    Gutter,
    /// Scrollbar only.
    Overview,
    /// No decorations.
    None,
}

// ---------------------------------------------------------------------------------------
// terminal.integrated.*
// ---------------------------------------------------------------------------------------

/// `terminal.integrated.*` settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct TerminalSettings {
    /// Terminal font family. Empty uses `editor.fontFamily`.
    #[serde(rename = "terminal.integrated.fontFamily")]
    pub font_family: String,
    /// Terminal font size in pixels.
    #[serde(rename = "terminal.integrated.fontSize")]
    #[schemars(range(min = 6, max = 100))]
    pub font_size: f32,
    /// Terminal line height as a multiple of the font size.
    #[serde(rename = "terminal.integrated.lineHeight")]
    #[schemars(range(min = 1, max = 3))]
    pub line_height: f32,
    /// Shape of the terminal cursor.
    #[serde(rename = "terminal.integrated.cursorStyle")]
    pub cursor_style: TerminalCursorStyle,
    /// Blink the terminal cursor.
    #[serde(rename = "terminal.integrated.cursorBlinking")]
    pub cursor_blinking: bool,
    /// Number of lines kept in the scrollback buffer.
    #[serde(rename = "terminal.integrated.scrollback")]
    pub scrollback: u32,
    /// Copy the selection to the clipboard as soon as it is made.
    #[serde(rename = "terminal.integrated.copyOnSelection")]
    pub copy_on_selection: bool,
    /// Extra environment variables for terminals on macOS. `null` removes a variable.
    #[serde(rename = "terminal.integrated.env.osx")]
    pub env_osx: BTreeMap<String, Option<String>>,
    /// Shells a new terminal can run on macOS, by the name they are offered
    /// under: `"fish": { "path": "/opt/homebrew/bin/fish", "args": ["-l"] }`.
    /// They add to the shells Glint finds by itself (zsh, bash, fish, …);
    /// `null` hides one of those.
    #[serde(rename = "terminal.integrated.profiles.osx")]
    pub profiles_osx: BTreeMap<String, Option<TerminalProfile>>,
    /// The profile a new terminal starts with on macOS (a name among the
    /// profiles). `null`: `glint.terminal.shell`, else your login shell.
    #[serde(rename = "terminal.integrated.defaultProfile.osx")]
    pub default_profile_osx: Option<String>,
    /// Extra environment variables for terminals on Linux. `null` removes a variable.
    #[serde(rename = "terminal.integrated.env.linux")]
    pub env_linux: BTreeMap<String, Option<String>>,
    /// Shells a new terminal can run on Linux, by the name they are offered under:
    /// `"fish": { "path": "/usr/bin/fish", "args": ["-l"] }`. They add to the shells
    /// Glint finds by itself; `null` hides one of those.
    #[serde(rename = "terminal.integrated.profiles.linux")]
    pub profiles_linux: BTreeMap<String, Option<TerminalProfile>>,
    /// The profile a new terminal starts with on Linux (a name among the
    /// profiles). `null`: `glint.terminal.shell`, else your login shell.
    #[serde(rename = "terminal.integrated.defaultProfile.linux")]
    pub default_profile_linux: Option<String>,
    /// Extra environment variables for terminals on Windows. `null` removes a variable.
    #[serde(rename = "terminal.integrated.env.windows")]
    pub env_windows: BTreeMap<String, Option<String>>,
    /// Shells a new terminal can run on Windows, by the name they are offered
    /// under: `"Git Bash": { "path": "C:\\Program Files\\Git\\bin\\bash.exe", "args": ["--login"] }`.
    /// They add to the ones Glint finds by itself (PowerShell, Command Prompt, Git
    /// Bash); `null` hides one of those.
    #[serde(rename = "terminal.integrated.profiles.windows")]
    pub profiles_windows: BTreeMap<String, Option<TerminalProfile>>,
    /// The profile a new terminal starts with on Windows (a name among the
    /// profiles). `null`: `glint.terminal.shell`, else PowerShell.
    #[serde(rename = "terminal.integrated.defaultProfile.windows")]
    pub default_profile_windows: Option<String>,
}

impl TerminalSettings {
    /// `terminal.integrated.env.*` of `platform`.
    pub fn env(&self, platform: Platform) -> &BTreeMap<String, Option<String>> {
        match platform {
            Platform::Mac => &self.env_osx,
            Platform::Linux => &self.env_linux,
            Platform::Windows => &self.env_windows,
        }
    }

    /// `terminal.integrated.profiles.*` of `platform`.
    pub fn profiles(&self, platform: Platform) -> &BTreeMap<String, Option<TerminalProfile>> {
        match platform {
            Platform::Mac => &self.profiles_osx,
            Platform::Linux => &self.profiles_linux,
            Platform::Windows => &self.profiles_windows,
        }
    }

    /// `terminal.integrated.defaultProfile.*` of `platform`.
    pub fn default_profile(&self, platform: Platform) -> Option<&str> {
        match platform {
            Platform::Mac => self.default_profile_osx.as_deref(),
            Platform::Linux => self.default_profile_linux.as_deref(),
            Platform::Windows => self.default_profile_windows.as_deref(),
        }
    }
}

/// One of `terminal.integrated.profiles.osx` (`.linux`, `.windows`): a shell to run.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct TerminalProfile {
    /// The program: a path, a name looked up in `PATH`, or a list of them
    /// (the first one that is there runs).
    pub path: TerminalProfilePath,
    /// Its arguments (`["-l"]` makes it a login shell).
    pub args: Vec<String>,
}

/// The `path` of a [`TerminalProfile`]: one program, or the first of several.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum TerminalProfilePath {
    /// One program.
    One(String),
    /// The first of these that exists.
    Any(Vec<String>),
}

impl Default for TerminalProfilePath {
    fn default() -> Self {
        TerminalProfilePath::One(String::new())
    }
}

impl TerminalProfilePath {
    /// The candidates, in order.
    pub fn candidates(&self) -> Vec<&str> {
        match self {
            TerminalProfilePath::One(path) => vec![path.as_str()],
            TerminalProfilePath::Any(paths) => paths.iter().map(String::as_str).collect(),
        }
    }
}

impl Default for TerminalSettings {
    fn default() -> Self {
        TerminalSettings {
            font_family: String::new(),
            font_size: 13.0,
            line_height: 1.2,
            cursor_style: TerminalCursorStyle::Block,
            cursor_blinking: false,
            scrollback: 10_000,
            copy_on_selection: false,
            env_osx: BTreeMap::new(),
            profiles_osx: BTreeMap::new(),
            default_profile_osx: None,
            env_linux: BTreeMap::new(),
            profiles_linux: BTreeMap::new(),
            default_profile_linux: None,
            env_windows: BTreeMap::new(),
            profiles_windows: BTreeMap::new(),
            default_profile_windows: None,
        }
    }
}

/// `terminal.integrated.cursorStyle`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum TerminalCursorStyle {
    /// Filled block.
    Block,
    /// Vertical bar.
    Line,
    /// Underline.
    Underline,
}

// ---------------------------------------------------------------------------------------
// glint.mcp.*
// ---------------------------------------------------------------------------------------

/// How an MCP server is reached: `type` of an entry of `glint.mcp.servers` or `.mcp.json`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum McpTransport {
    /// A local program, spoken to over its standard input and output.
    #[serde(rename = "stdio")]
    Stdio,
    /// A remote server over streamable HTTP.
    #[serde(rename = "http", alias = "streamable-http")]
    Http,
    /// A remote server over server-sent events (the older HTTP transport).
    #[serde(rename = "sse")]
    Sse,
}

impl McpTransport {
    /// Whether the server is remote (`http` or `sse`).
    pub fn is_remote(self) -> bool {
        !matches!(self, McpTransport::Stdio)
    }
}

/// `signIn` of an MCP server: how it is signed in to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum McpSignIn {
    /// The agent signs in with OAuth, and keeps the sign-in in its own store.
    Oauth,
    /// A header carries a token Glint keeps in the system keychain.
    Token,
    /// The server needs no sign-in.
    None,
}

/// One MCP server of `glint.mcp.servers.<name>` or of a project's `.mcp.json`. The shape is
/// the one `.mcp.json` and Claude Desktop use, so a snippet from a README pastes as it is;
/// Glint's own fields sit beside it. Fields Glint does not know are kept out, not refused,
/// so a snippet that carries some still loads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct McpServerSettings {
    /// `"stdio"`, `"http"` (also read as `"streamable-http"`) or `"sse"`. `null`: `stdio`
    /// with a `command`, `http` with a `url`.
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub transport: Option<McpTransport>,
    /// A local server's program: a path, or a name on `PATH` (`npx`, `uvx`, `docker`, …).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// A local server's arguments. They end on the server's command line, so they cannot
    /// hold `${secret:…}`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// Variables of a local server's environment.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// A remote server's address.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Headers sent to a remote server.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// `"oauth"` (the agent signs in), `"token"` (a header carries it) or `"none"`.
    /// `null`: Glint goes by what the agents report.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sign_in: Option<McpSignIn>,
    /// `false`: the server goes to no agent and shows as off.
    pub enabled: bool,
    /// Tools switched off, as the server names them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub disabled_tools: Vec<String>,
    /// Where the entry came from, written by Glint (`"import:claude-code"`, …). Shown,
    /// never acted on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

impl Default for McpServerSettings {
    fn default() -> Self {
        McpServerSettings {
            transport: None,
            command: None,
            args: Vec::new(),
            env: BTreeMap::new(),
            url: None,
            headers: BTreeMap::new(),
            sign_in: None,
            enabled: true,
            disabled_tools: Vec::new(),
            from: None,
        }
    }
}

/// Why an entry of MCP servers cannot be used.
#[derive(Debug, thiserror::Error)]
pub enum McpServerError {
    /// The entry is not a JSON object.
    #[error("an MCP server is an object")]
    NotAnObject,
    /// One of its keys has a value of another kind.
    #[error("{0}")]
    Value(#[from] serde_json::Error),
    /// A local server without a `command`.
    #[error("a local server needs a `command`")]
    NoCommand,
    /// A local server with a `url`.
    #[error("a local server has no `url`; give `type` `http` or `sse` for a remote one")]
    LocalWithUrl,
    /// A remote server without a `url`.
    #[error("a remote server needs a `url`")]
    NoUrl,
    /// A remote server with a `command`.
    #[error("a remote server has no `command`")]
    RemoteWithCommand,
}

impl McpServerSettings {
    /// How the server is reached: its `type`, or `stdio` with a `command` and `http` with
    /// a `url` when it has none (as in VS Code and Cursor).
    pub fn transport(&self) -> McpTransport {
        match self.transport {
            Some(transport) => transport,
            None if self.command.is_none() && self.url.is_some() => McpTransport::Http,
            None => McpTransport::Stdio,
        }
    }

    /// Whether the entry only changes a server an installed connector gives: it has no `type`,
    /// `command`, `args` or `url`, only what the person changes (`enabled`, `disabledTools`, a
    /// header, a variable, `signIn`). The app merges it over the connector's server, and notes it
    /// when no installed connector gives that server.
    pub fn is_partial(&self) -> bool {
        self.transport.is_none()
            && self.command.is_none()
            && self.url.is_none()
            && self.args.is_empty()
    }

    /// Why the entry cannot be used, if it cannot: a local server needs a `command`, a
    /// remote one a `url`, and an entry is one or the other.
    pub fn problem(&self) -> Option<McpServerError> {
        let has_command = self
            .command
            .as_deref()
            .is_some_and(|c| !c.trim().is_empty());
        let has_url = self.url.as_deref().is_some_and(|u| !u.trim().is_empty());
        match self.transport() {
            McpTransport::Stdio if !has_command => Some(McpServerError::NoCommand),
            McpTransport::Stdio if self.url.is_some() => Some(McpServerError::LocalWithUrl),
            McpTransport::Http | McpTransport::Sse if !has_url => Some(McpServerError::NoUrl),
            McpTransport::Http | McpTransport::Sse if self.command.is_some() => {
                Some(McpServerError::RemoteWithCommand)
            }
            _ => None,
        }
    }

    /// Reads one entry, or says why it cannot be read or used.
    pub fn from_value(value: &serde_json::Value) -> Result<Self, McpServerError> {
        if !value.is_object() {
            return Err(McpServerError::NotAnObject);
        }
        let entry = McpServerSettings::deserialize(value)?;
        match entry.problem() {
            Some(problem) => Err(problem),
            None => Ok(entry),
        }
    }
}

impl McpServerSettings {
    /// Reads one entry of the person's `glint.mcp.servers`, where a partial entry
    /// ([`Self::is_partial`]) is taken too: it changes a connector's server. A project's
    /// `.mcp.json` and Import take only whole servers ([`Self::from_value`]).
    pub fn from_user_value(value: &serde_json::Value) -> Result<Self, McpServerError> {
        if !value.is_object() {
            return Err(McpServerError::NotAnObject);
        }
        let entry = McpServerSettings::deserialize(value)?;
        match entry.problem() {
            Some(_) if entry.is_partial() => Ok(entry),
            Some(problem) => Err(problem),
            None => Ok(entry),
        }
    }
}

/// Why `glint.mcp.servers` leaves out the entry `name` with the value `value`, if it does.
pub fn mcp_server_problem(name: &str, value: &serde_json::Value) -> Option<String> {
    McpServerSettings::from_user_value(value)
        .err()
        .map(|problem| format!("MCP server `{name}`: {problem}; this entry is ignored"))
}

/// `glint.mcp.servers`, without the entries it cannot use (the settings' diagnostics name
/// them: [`mcp_server_problem`]): one wrong entry leaves the others working.
fn mcp_servers<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, McpServerSettings>, D::Error> {
    let entries = BTreeMap::<String, serde_json::Value>::deserialize(deserializer)?;
    Ok(entries
        .into_iter()
        .filter_map(|(name, value)| {
            McpServerSettings::from_user_value(&value)
                .ok()
                .map(|entry| (name, entry))
        })
        .collect())
}

// ---------------------------------------------------------------------------------------
// glint.*
// ---------------------------------------------------------------------------------------

/// Glint-only settings (`glint.*`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct GlintSettings {
    /// Tools shown as tabs in the left island, in order.
    #[serde(rename = "glint.layout.left")]
    pub layout_left: Vec<Tool>,
    /// Tools shown as tabs in the bottom island, in order.
    #[serde(rename = "glint.layout.bottom")]
    pub layout_bottom: Vec<Tool>,
    /// Tools shown as tabs in the right island, in order.
    #[serde(rename = "glint.layout.right")]
    pub layout_right: Vec<Tool>,
    /// Keyboard shortcut preset that `keymap.json` is applied on top of.
    #[serde(rename = "glint.keymap.preset")]
    pub keymap_preset: KeymapPreset,
    /// Smart mode: language servers, code lens and semantic features (the ⚡ toggle).
    #[serde(rename = "glint.smartMode")]
    pub smart_mode: bool,
    /// The grays of the Nova themes, as shadcn/ui's base colors: `neutral`,
    /// `stone`, `zinc`, `gray` or `slate`. A theme from a file has its own.
    #[serde(rename = "glint.theme.baseColor")]
    pub theme_base_color: ThemeBaseColor,
    /// The shape of the interface, as shadcn/ui's styles: `vega`, `nova`,
    /// `maia`, `lyra`, `mira`, `luma`, `sera` or `rhea`. Corners, the height
    /// of rows and tabs, and the islands' shadow; colors stay the theme's.
    #[serde(rename = "glint.theme.style")]
    pub theme_style: ThemeStyle,
    /// Linters: Glint runs the ones the project already uses (its ESLint,
    /// Biome, Ruff, Clippy or TypeScript configuration, with the project's own install)
    /// and shows what they report in the editor and in Problems. Off with
    /// `glint.smartMode`, and in a folder that is not trusted.
    #[serde(rename = "glint.lint.enabled")]
    pub lint_enabled: bool,
    /// When linters check a file: `onType` (opened, saved, and a moment after
    /// typing stops for ESLint and Ruff) or `onSave` (opened and saved).
    /// Biome, Clippy and TypeScript read the saved files either way.
    #[serde(rename = "glint.lint.run")]
    pub lint_run: LintRun,
    /// Apply the linters' safe fixes when a file is saved (the same as "Lint:
    /// Fix All Auto-Fixable Problems").
    #[serde(rename = "glint.lint.fixOnSave")]
    pub lint_fix_on_save: bool,
    /// ESLint, where a project configures it (`eslint.config.js`, `.eslintrc*`).
    #[serde(rename = "glint.lint.eslint")]
    pub lint_eslint: bool,
    /// Biome, where a project configures it (`biome.json`).
    #[serde(rename = "glint.lint.biome")]
    pub lint_biome: bool,
    /// Ruff, where a project configures it (`ruff.toml`, `[tool.ruff]`).
    #[serde(rename = "glint.lint.ruff")]
    pub lint_ruff: bool,
    /// Clippy (`cargo clippy`) in a Cargo project, when a Rust file is opened
    /// or saved. It builds the workspace.
    #[serde(rename = "glint.lint.clippy")]
    pub lint_clippy: bool,
    /// Language servers: completion, hover, go to definition and problems from
    /// the server a project or you have installed (rust-analyzer,
    /// typescript-language-server, Pyright, gopls). Off with `glint.smartMode`,
    /// and in a folder that is not trusted.
    #[serde(rename = "glint.lsp.enabled")]
    pub lsp_enabled: bool,
    /// Each language server's settings, by id: `rust-analyzer`, `typescript`,
    /// `python` (Pyright) or `gopls`. Only your own settings can set this.
    #[serde(rename = "glint.lsp.servers")]
    pub lsp_servers: BTreeMap<String, LspServerSettings>,
    /// Glint extensions that give nothing, by id: no language servers, color
    /// themes, file icon themes or snippets. In your settings they are off
    /// everywhere; in a project's `.glint/settings.json` they are off in that
    /// project too, added to yours (and for everyone who opens it, if the file
    /// is committed). Their files stay, so turning one on again needs no
    /// network.
    #[serde(rename = "glint.extensions.disabled")]
    pub extensions_disabled: Vec<String>,
    /// Automatically install matching language packs and language servers published by Glint
    /// when you open files in a trusted folder. Only your user settings can change this key.
    /// `extensions.ignoreRecommendations` turns it off too.
    #[serde(rename = "glint.extensions.autoInstallLanguages")]
    pub extensions_auto_install_languages: bool,
    /// The number of extension updates waiting, on the Extensions tool's tab.
    #[serde(rename = "glint.extensions.countBadge")]
    pub extensions_count_badge: bool,
    /// Extension ids you chose not to install automatically, by removing a language pack
    /// or answering Don't Show Again to its offer (`typescript`).
    #[serde(rename = "glint.extensions.ignoredRecommendations")]
    pub extensions_ignored_recommendations: Vec<String>,
    /// TypeScript's type checks (the project's own `tsc --noEmit`) in a project
    /// with a `tsconfig.json`, when a TypeScript file is opened or saved: what
    /// the project's build would report, its configuration's errors included.
    #[serde(rename = "glint.lint.typescript")]
    pub lint_typescript: bool,
    /// TypeScript's problems in the hover card: its types drawn as code, in
    /// the editor's colours, its chain of reasons indented. Off, a message is
    /// drawn as TypeScript wrote it.
    #[serde(rename = "glint.typescript.readableErrors")]
    pub typescript_readable_errors: bool,
    /// Shell for new terminals. `null` uses the login shell (`$SHELL`); on Windows,
    /// PowerShell.
    #[serde(rename = "glint.terminal.shell")]
    pub terminal_shell: Option<String>,
    /// Who writes a commit message from the diff when the sparkle in the Git tool's message field
    /// is clicked: `auto` (`glint.git.messageCommand` when it is set, else the agent of the chat
    /// used last, else the first installed of Claude Code, Codex and Cursor), `claude`, `codex`,
    /// `cursor`, the id of an agent of `glint.agent.servers`, `command`
    /// (`glint.git.messageCommand`), or `off` (no sparkle).
    #[serde(rename = "glint.git.messageAgent")]
    pub git_message_agent: MessageAgent,
    /// A command line that writes commit messages, run by the system's shell in the project folder,
    /// only in a trusted folder: it gets the prompt and the diff on stdin and prints the message,
    /// e.g. `llm -m gpt-4o-mini` or `ollama run llama3.2`.
    #[serde(rename = "glint.git.messageCommand")]
    pub git_message_command: Option<String>,
    /// The project's rules for commit messages, given to the agent that writes one with the
    /// branch's last subjects, e.g. "Subjects are `Area: what changed`".
    #[serde(rename = "glint.git.messageInstructions")]
    pub git_message_instructions: Option<String>,
    /// The Claude Code binary the agent chat runs. `null` finds `claude` (your
    /// `PATH`, the usual install places, then your login shell).
    #[serde(rename = "glint.agent.claudePath")]
    pub agent_claude_path: Option<String>,
    /// The Codex binary the agent chat runs (as `codex app-server`). `null`
    /// finds `codex` (your `PATH`, the usual install places, the ChatGPT and
    /// Codex apps, then your login shell).
    #[serde(rename = "glint.agent.codexPath")]
    pub agent_codex_path: Option<String>,
    /// The Cursor agent binary the agent chat runs (as `cursor-agent acp`).
    /// `null` finds `cursor-agent` (your `PATH`, `~/.local/bin` where Cursor's
    /// installer puts it, then your login shell).
    #[serde(rename = "glint.agent.cursorPath")]
    pub agent_cursor_path: Option<String>,
    /// The agent a new chat talks to: `"claude"` (Claude Code), `"codex"`
    /// (OpenAI Codex), `"cursor"` (Cursor's agent), the id of an agent of
    /// `glint.agent.servers` or of a profile of `glint.agent.profiles` (that account);
    /// an id that is not there reads as `"claude"`. A chat opened from another one takes
    /// that one's.
    #[serde(rename = "glint.agent.defaultAgent")]
    pub agent_default: AgentChoice,
    /// The model a Claude Code chat starts with: an alias or an id (`"opus"`,
    /// `"sonnet"`, …). The chat's model menu keeps the one picked last here.
    /// `null`: Claude Code's own default.
    #[serde(rename = "glint.agent.claudeModel")]
    pub agent_claude_model: Option<String>,
    /// The effort a Claude Code chat starts with (`"low"`, `"medium"`,
    /// `"high"`, …), kept as the model is. `null`: the model's default.
    #[serde(rename = "glint.agent.claudeEffort")]
    pub agent_claude_effort: Option<String>,
    /// Ultracode for new Claude Code chats: `true`, `false`, or `null` to follow Claude
    /// Code's own settings. The model menu writes the last choice.
    #[serde(rename = "glint.agent.claudeUltracode")]
    pub agent_claude_ultracode: Option<bool>,
    /// The model a Codex chat starts with (an id Codex lists), kept as Claude
    /// Code's is. `null`: Codex's own default.
    #[serde(rename = "glint.agent.codexModel")]
    pub agent_codex_model: Option<String>,
    /// The effort a Codex chat starts with. `null`: the model's default.
    #[serde(rename = "glint.agent.codexEffort")]
    pub agent_codex_effort: Option<String>,
    /// The model a Cursor chat starts with (one Cursor lists), kept as Claude
    /// Code's is. `null`: Cursor's own default.
    #[serde(rename = "glint.agent.cursorModel")]
    pub agent_cursor_model: Option<String>,
    /// The effort a Cursor chat starts with, where Cursor offers one. `null`:
    /// the model's default.
    #[serde(rename = "glint.agent.cursorEffort")]
    pub agent_cursor_effort: Option<String>,
    /// The mode a new Claude Code chat starts in: `"default"` (ask), `"acceptEdits"`,
    /// `"plan"`, `"auto"` or `"bypassPermissions"`. The chat's mode menu keeps the one
    /// picked last here, all but Bypass permissions, which each chat picks again.
    /// `null`: ask.
    #[serde(rename = "glint.agent.claudeMode")]
    pub agent_claude_mode: Option<String>,
    /// The mode a new Codex chat starts in, kept as Claude Code's is. `null`: ask.
    #[serde(rename = "glint.agent.codexMode")]
    pub agent_codex_mode: Option<String>,
    /// The mode a new Cursor chat starts in, kept as Claude Code's is. `null`: ask.
    #[serde(rename = "glint.agent.cursorMode")]
    pub agent_cursor_mode: Option<String>,
    /// Agents the agent chat talks to besides Claude Code, Codex and Cursor, by
    /// id: `{}` for an agent of the ACP registry, run as the registry says;
    /// `command`, `args` and `env` for your own install of one, or for an agent
    /// that is not in the registry. Only your own settings can set this.
    #[serde(rename = "glint.agent.servers", deserialize_with = "agent_servers")]
    pub agent_servers: BTreeMap<String, AgentServerSettings>,
    /// Accounts of Claude Code and Codex used side by side: each profile has a config folder of its
    /// own, which every process Glint starts for it is given (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`).
    /// Each agent also has its default profile, the account its CLI uses, which is not listed here.
    /// Only your own settings can set this.
    #[serde(rename = "glint.agent.profiles", deserialize_with = "agent_profiles")]
    pub agent_profiles: Vec<AgentProfileSettings>,
    /// Other machines task chats can run on: each with its `id`, `name`, the `folder` projects live
    /// in there, `maxAgents`, and `claudePath` and `codexPath` when the CLIs are not on its `PATH`;
    /// reached over SSH (`kind: "ssh"`, the default, with its `ssh` target) or through Glint there,
    /// paired by a code (`kind: "link"`, with its `key` and `addresses`). Only your own settings
    /// can set this.
    #[serde(rename = "glint.machines", deserialize_with = "machines")]
    pub machines: Vec<MachineSettings>,
    /// The `ssh` program that reaches `glint.machines`. Empty: `ssh` on the `PATH`. Only
    /// your own settings can set this.
    #[serde(rename = "glint.sshPath")]
    pub ssh_path: String,
    /// Let agents of another Glint use this computer: Glint here is the host it runs programs and
    /// keeps files through, paired by a one-time code. Only your own settings can set this.
    #[serde(rename = "glint.host.enabled")]
    pub host_enabled: bool,
    /// Where projects of the paired Glints go on this computer. Only your own settings can set
    /// this.
    #[serde(rename = "glint.host.folder")]
    pub host_folder: String,
    /// Keep hosting after Glint is closed: the host starts at sign-in with no window, through the
    /// system's own login items. Only your own settings can set this.
    #[serde(rename = "glint.host.background")]
    pub host_background: bool,
    /// The TCP port the host listens on. Only your own settings can set this.
    #[serde(rename = "glint.host.port")]
    pub host_port: u16,
    /// Take new tasks only when nobody has used this computer for 10 minutes: the paired Glints see
    /// it as "in use" meanwhile, and Auto sends them elsewhere. Tasks already running go on. Only
    /// your own settings can set this.
    #[serde(rename = "glint.host.onlyWhenIdle")]
    pub host_only_when_idle: bool,
    /// Where the host keeps what an agent writes while the Glint it runs for is away, one file per
    /// session, removed once that Glint has it. Only your own settings can set this.
    #[serde(rename = "glint.host.sessionLog")]
    pub host_session_log: String,
    /// The ACP registry the agent chat offers agents from (`https://`). `""`
    /// turns it off: no request is made, and only agents with a `command` start.
    /// Only your own settings can set this.
    #[serde(rename = "glint.agent.registry", deserialize_with = "registry_address")]
    pub agent_registry: String,
    /// The model a chat with an added agent starts with, by the agent's id (one
    /// the agent lists), kept as Claude Code's is.
    #[serde(rename = "glint.agent.models")]
    pub agent_models: BTreeMap<String, String>,
    /// The effort a chat with an added agent starts with, by the agent's id,
    /// where the agent offers one.
    #[serde(rename = "glint.agent.efforts")]
    pub agent_efforts: BTreeMap<String, String>,
    /// The language the agent chat's dictation listens in (`"ru-RU"`, `"en-US"`,
    /// …; the chat's language button sets it). `null`: the first of your
    /// preferred languages that speech recognition knows.
    #[serde(rename = "glint.agent.dictationLanguage")]
    pub agent_dictation_language: Option<String>,
    /// New agent chats work in a git worktree of their own: a copy of the project on a
    /// branch of its own, which you review and merge when the chat is done. Each
    /// chat's Local / Worktree menu sets it for the chats after it.
    #[serde(rename = "glint.agent.worktree")]
    pub agent_worktree: bool,
    /// The machine new agent chats work on, in a worktree of their own there: the id of one paired
    /// by code in `glint.machines`. Empty: this computer. Each chat's Local menu sets it for the
    /// chats after it. Only your own settings can set this.
    #[serde(rename = "glint.agent.machine")]
    pub agent_machine: String,
    /// Where agent chats' worktrees go: a folder relative to the project (left out of
    /// Files, search and git status), or an absolute or `~/…` folder, which keeps each
    /// project's worktrees in a folder named after the project. Only your own settings
    /// can set this.
    #[serde(
        rename = "glint.agent.worktreeFolder",
        deserialize_with = "worktree_folder"
    )]
    pub agent_worktree_folder: String,
    /// What the branch of an agent chat's worktree starts with; the rest of its name
    /// comes from the chat's first message (`glint/fix-the-caret-blink`).
    #[serde(
        rename = "glint.agent.worktreeBranchPrefix",
        deserialize_with = "branch_prefix"
    )]
    pub agent_worktree_branch_prefix: String,
    /// Commands run once in a chat's new worktree before its agent starts: a list (`["npm ci"]`),
    /// or one list per kind of system (`{"unix": [...], "windows": [...]}`). `[]` runs nothing. Not
    /// set: Grok Build's `.cursor/worktrees.json`, Codex's `.codex/environments/environment.toml`,
    /// `orca.yaml`, `t3.json` or `conductor.json`, if the project has one. They run only in a
    /// folder you trust.
    #[serde(rename = "glint.agent.worktreeSetup")]
    pub agent_worktree_setup: Option<super::worktree_setup::WorktreeCommands>,
    /// Commands run in a chat's worktree before Remove Worktree removes it, as
    /// `glint.agent.worktreeSetup`. Not set: `orca.yaml`'s or `conductor.json`'s `scripts.archive`,
    /// if the project has one. They run only in a folder you trust.
    #[serde(rename = "glint.agent.worktreeCleanup")]
    pub agent_worktree_cleanup: Option<super::worktree_setup::WorktreeCommands>,
    /// Folders of the project, relative to its repository, that a new worktree links to
    /// instead of starting without them (`node_modules`, `.venv`). Only folders git ignores
    /// are shared. `orca.yaml`'s `worktree.sharedDirectories` wins when the project has it.
    #[serde(rename = "glint.agent.worktreeSharedFolders")]
    pub agent_worktree_shared_folders: Vec<String>,
    /// How much of a Claude or Codex plan's limits is used, beside a chat's model menu and in the
    /// status bar: `off` shows nothing; `fromChats` shows what the agents say while they work;
    /// `ask`, the default, also asks every account between turns, at most every 15 minutes: each
    /// Claude Code profile's sign-in token goes to Anthropic, and each Codex profile's own server
    /// is asked. Only your own settings can set this.
    #[serde(rename = "glint.agent.usageLimits")]
    pub agent_usage_limits: UsageLimits,
    /// What a chat does when a turn of Claude Code or Codex ends on a usage limit and another
    /// profile of the same agent has room: `on` goes on with it, with the whole conversation; `ask`
    /// offers a button on the limit's card; `off` only shows the card.
    #[serde(rename = "glint.agent.switchOnLimit")]
    pub agent_switch_on_limit: SwitchOnLimit,
    /// The folder of the project's tasks, relative to the project: one folder `NNN-slug` with a
    /// `task.md` per task. It stays inside the project. The Work tool lists them.
    #[serde(rename = "glint.work.folder", deserialize_with = "work_folder")]
    pub work_folder: String,
    /// Folders scanned by Import Specs. The old shared counter is retired.
    /// Only task directories reserve numbers, including tasks made by the import.
    #[serde(rename = "glint.work.alsoNumbered")]
    pub work_also_numbered: Vec<String>,
    /// Whether the Work tool lists this project's chats that belong to no task, under its tasks.
    #[serde(rename = "glint.work.looseChats")]
    pub work_loose_chats: bool,
    /// Whether New Task starts with Autostart on: the agent starts the task by itself once its plan
    /// is approved.
    #[serde(rename = "glint.work.autostart")]
    pub work_autostart: bool,
    /// How many tasks' agents work at once. Further tasks wait in the board's order until one
    /// reaches a gate.
    #[serde(rename = "glint.work.maxAgents")]
    #[schemars(range(min = 1))]
    pub work_max_agents: u32,
    /// The machines that Auto may start tasks on, by id: `local` is this machine, the others are
    /// `glint.machines`. A task goes to the one with the smallest share of its agents at work, of
    /// those as free to the first in this order, and stays there for all its roles.
    #[serde(rename = "glint.work.runOn")]
    pub work_run_on: Vec<String>,
    /// How busy another machine may be, in percent of its CPU or memory, and still take a new task
    /// whose Where is Auto. Tasks already there go on.
    #[serde(rename = "glint.work.busyAt")]
    #[schemars(range(min = 1, max = 100))]
    pub work_busy_at: u32,
    /// The first message of a task's plan agent. `{task}` is the task's folder, `{number}` its
    /// number, `{title}` its title, `{spec}` its spec's path, `{lessons}` the project's lessons
    /// file, `{base}` the branch it merges into and `{round}` the review round.
    #[serde(rename = "glint.work.planPrompt")]
    pub work_plan_prompt: String,
    /// The first message of a task's build agent, once its plan is approved, with the same
    /// `{task}`, `{number}`, `{title}`, `{spec}`, `{lessons}`, `{base}` and `{round}`.
    #[serde(rename = "glint.work.buildPrompt")]
    pub work_build_prompt: String,
    /// Whether a task that reaches review pushes its branch and opens a pull request on GitHub.
    /// Without a GitHub remote the merge is local either way.
    #[serde(rename = "glint.work.pullRequest")]
    pub work_pull_request: WorkPullRequest,
    /// When a task's worktree is removed with its build folders. Files that are not committed
    /// always keep it, and commits that are not merged stay on the branch. "Work: Remove Done
    /// Worktrees" removes them whatever this says.
    #[serde(rename = "glint.work.removeWorktree")]
    pub work_remove_worktree: WorkRemoveWorktree,
    /// Whether Find Issues runs on a task's changes when it reaches review.
    #[serde(rename = "glint.work.findIssuesOnReview")]
    pub work_find_issues_on_review: bool,
    /// The agent that writes a task's plan when the task names none: an agent's id (`claude`,
    /// `codex`, an ACP agent's). Empty: `glint.agent.defaultAgent`.
    #[serde(rename = "glint.work.planAgent")]
    pub work_plan_agent: String,
    /// The agent that builds a task when the task names none. Empty: `glint.agent.defaultAgent`.
    #[serde(rename = "glint.work.buildAgent")]
    pub work_build_agent: String,
    /// The agent that reviews a task when the task names none. Empty: `glint.agent.defaultAgent`.
    #[serde(rename = "glint.work.reviewAgent")]
    pub work_review_agent: String,
    /// Whether a task that reaches review is reviewed by an agent in a new chat of its own, which
    /// has not seen the build chat: it fixes what is small, sends the rest back to the builder, and
    /// only then is the pull request opened. `false`: Find Issues runs in the build chat, as
    /// before.
    #[serde(rename = "glint.work.reviewer")]
    pub work_reviewer: bool,
    /// The first message of a task's reviewer, with the placeholders of `glint.work.planPrompt`.
    #[serde(rename = "glint.work.reviewPrompt")]
    pub work_review_prompt: String,
    /// How many review rounds may send a task back to its builder before the reviewer stops and the
    /// task waits for you.
    #[serde(rename = "glint.work.reviewRounds")]
    #[schemars(range(min = 1))]
    pub work_review_rounds: u32,
    /// The project's lessons file, a path from the project's root. Every task agent reads it first;
    /// the reviewer adds a line to it on the task's branch when a mistake could happen again.
    #[serde(rename = "glint.work.lessons")]
    pub work_lessons: String,
    /// What happens when a step Glint runs for a task fails: `auto` opens a fixer chat on the same
    /// machine at once, `ask` offers Fix… on the task, `off` only says why. The fixer always asks
    /// before it acts.
    #[serde(rename = "glint.work.fixer")]
    pub work_fixer: WorkFixer,
    /// How many times a fixer may retry one failed step before the task waits for you.
    #[serde(rename = "glint.work.fixerRounds")]
    #[schemars(range(min = 1, max = 5))]
    pub work_fixer_rounds: u32,
    /// Whether templates (tasks with `every:`) make their runs on their schedule. `false` stops
    /// every schedule in every project on this machine; Run Now still works.
    #[serde(rename = "glint.work.schedules")]
    pub work_schedules: bool,
    /// Seconds a template's `gate:` command may run before it counts as failed and the template is
    /// paused.
    #[serde(rename = "glint.work.gateTimeout")]
    #[schemars(range(min = 5, max = 600))]
    pub work_gate_timeout: u32,
    /// How many rounds a task that works until its check passes gets before it stops and waits for
    /// you; Continue gives it as many again. `0`: no limit. A task's own number is set in its
    /// panel.
    #[serde(rename = "glint.work.loopRounds")]
    pub work_loop_rounds: u32,
    /// How many rounds in a row without progress stop such a task: no new commit, or a check that
    /// said the same as the round before.
    #[serde(rename = "glint.work.loopStuckRounds")]
    #[schemars(range(min = 2, max = 10))]
    pub work_loop_stuck_rounds: u32,
    /// Seconds the check of such a task may run before it is ended and counts as not passed.
    #[serde(rename = "glint.work.loopCheckTimeout")]
    #[schemars(range(min = 10, max = 14400))]
    pub work_loop_check_timeout: u32,
    /// The first message of every round of such a task, with the placeholders of
    /// `glint.work.planPrompt`, where `{round}` is the round of the loop, and `{check}` (the
    /// command) and `{output}` (the last lines it printed).
    #[serde(rename = "glint.work.loopPrompt")]
    pub work_loop_prompt: String,
    /// The YouTrack server issues are taken from: its address, with a path when it has one
    /// (`https://example.com/youtrack`). Only your own settings may set it. Work: Connect YouTrack…
    /// writes it and keeps the token in the system's keychain. Empty: not connected.
    #[serde(rename = "glint.youtrack.url")]
    pub youtrack_url: String,
    /// The issues Work: Take from YouTrack… lists, as a search in YouTrack's own words, for example
    /// `project: ADM for: me #Unresolved`.
    #[serde(rename = "glint.youtrack.query")]
    pub youtrack_query: String,
    /// How many minutes pass at least between two questions to YouTrack about the issues this
    /// project's tasks were taken from, while Work is visible. `0`: only when you press Update.
    #[serde(rename = "glint.youtrack.refreshMinutes")]
    #[schemars(range(max = 1440))]
    pub youtrack_refresh_minutes: u32,
    /// The runs picked last for a request sent to several agents: the agent's id and its model for
    /// each. Written when they are picked.
    #[serde(rename = "glint.agent.runs")]
    pub agent_runs: Vec<AgentRun>,
    /// The programs a terminal chat can run: each is `{ "name", "command", "args"? }`, and the menu
    /// shows it only when its command is found. A terminal chat is the program's own screen in the
    /// list of chats, with its title, the bell as "needs you" and its exit as finished. Only your
    /// own settings can set this.
    #[serde(rename = "glint.agent.terminalCommands")]
    pub agent_terminal_commands: Vec<TerminalChatCommand>,
    /// Whether a terminal chat that runs Claude Code says above its terminal that Claude Code rings
    /// the bell only with its Local Notifications set to Terminal Bell. Don't Show Again sets it to
    /// `false`.
    #[serde(rename = "glint.agent.terminalBellHint")]
    pub agent_terminal_bell_hint: bool,
    /// Whether a pull request opened from an agent chat's worktree starts as a draft: the
    /// Draft box of the pull-request card starts ticked. Create writes the choice back.
    #[serde(rename = "glint.agent.pullRequestDraft")]
    pub agent_pull_request_draft: bool,
    /// Whether Past Chats and the Agents window's list find chats by what they say, not only by
    /// their titles. Glint reads every chat of your projects in the background and keeps their text
    /// in its data folder; `false` finds by titles only, reads nothing, and deletes what was kept.
    /// Only your own settings can set this.
    #[serde(rename = "glint.agent.searchChatText")]
    pub agent_search_chat_text: bool,
    /// Whether Glint keeps a snapshot of an agent chat's worktree before each message, which going
    /// back to that message (Rewind, Edit) puts back. The message waits for its snapshot: the
    /// worktree's files, added to an index of Glint's own and kept under `refs/glint/checkpoints/`
    /// in the repository, without touching the branch, the index or the stash; the snapshots go
    /// with the worktree. `false`: messages go at once, and going back puts back the conversation
    /// only.
    #[serde(rename = "glint.agent.worktreeSnapshots")]
    pub agent_worktree_snapshots: bool,
    /// Whether a message that calls a skill, such as `/implement`, goes with the skill's text
    /// when the agent does not know that command itself, so that skills work in every agent.
    /// Skills are read from `.claude/skills`, `.agents/skills`, `.codex/skills` and
    /// `.cursor/skills` of the project (once it is trusted) and of your home folder, and the
    /// chat's `/` list shows them. `false`: messages go as typed.
    #[serde(rename = "glint.agent.skills")]
    pub agent_skills: bool,
    /// Whether a new agent chat starts with Auto-Fix CI on: when the checks of its pull request
    /// fail, Glint asks the agent to fix them, then commits and pushes the fix, at most three times
    /// in a row. Each chat turns it on or off for itself, and that choice is written back here.
    #[serde(rename = "glint.agent.pullRequestAutoFix")]
    pub agent_pull_request_auto_fix: bool,
    /// How Glint merges an agent chat's pull request on GitHub: `merge` (a merge commit), `squash`
    /// (one commit) or `rebase`. The merge card starts with it, or with the first method the
    /// repository allows, and writes the one used back here.
    #[serde(rename = "glint.agent.pullRequestMergeMethod")]
    pub agent_pull_request_merge_method: PullRequestMergeMethod,
    /// When a chat that starts waiting for you, or finishes, posts a system notification naming its
    /// agent and the chat: `off`, `whenHidden` (when the chat is not drawn in the window in front)
    /// or `always`. A click on it shows the chat.
    #[serde(rename = "glint.agents.notifications")]
    pub agents_notifications: AgentNotifications,
    /// When a chat plays a sound: one when it starts waiting for you (a permission, a question),
    /// another when its turn ends. `off`, `whenHidden` (when the chat is not drawn in the window in
    /// front) or `always`. Sounds within 1.5 seconds of one another play once.
    #[serde(rename = "glint.agents.sound")]
    pub agents_sound: AgentSound,
    /// Whether the app's icon shows how many chats wait for you, the title bar's count: the Dock
    /// icon's badge on macOS, an overlay on the taskbar button on Windows, the launcher's count on
    /// Linux.
    #[serde(rename = "glint.agents.badge")]
    pub agents_badge: bool,
    /// Whether the computer stays awake while an agent's turn runs in any chat, so a long turn
    /// finishes when you step away. Only idle sleep is held back: the display still turns off and
    /// the screen locks, and closing the lid still sleeps. A chat that waits for your answer does
    /// not keep it awake. `false` lets the computer sleep as usual.
    #[serde(rename = "glint.agent.preventSleep")]
    pub agent_prevent_sleep: bool,
    /// Whether quitting Glint, or restarting it to update, asks first while agents work in
    /// your chats: their turns stop with it. Claude Code on a paired computer goes on
    /// without Glint, so it is not asked about. `false` quits at once.
    #[serde(rename = "glint.agent.confirmQuit")]
    pub agent_confirm_quit: bool,
    /// Whether an agent in a chat can start other chats, of any agent Glint has, and hear what came
    /// of them. It does so when you ask it to: "have Codex review this diff". Each stands under its
    /// chat in the Chats list, asks you for its own permissions, and may do no more without asking
    /// than the chat that started it. `false` gives agents no such tools.
    #[serde(rename = "glint.agent.childChats")]
    pub agent_child_chats: bool,
    /// How many of the chats one chat started may work at once, from 1 to 16. The agent is told to
    /// wait for one to end before it starts another.
    #[serde(rename = "glint.agent.maxChildChats")]
    #[schemars(range(min = 1, max = 16))]
    pub agent_max_child_chats: u32,
    /// Whether each project has a main chat: the first row of the Chats list, a chat that hands
    /// your requests out to other chats and to tasks, hears what came of them and keeps the
    /// project's memory in `.glint/memory.md`. It starts with your first message. `false` takes the
    /// row and its commands away and leaves the chat and the memory as they are.
    #[serde(rename = "glint.agents.mainChat")]
    pub agents_main_chat: bool,
    /// What Enter does with a message typed while the agent works: `queue` keeps it under the field
    /// and sends it as the next turn once this one ends; `steer` sends it into the running turn at
    /// once. ⌘Enter (Ctrl+Enter on Windows and Linux) does the other one. An agent that cannot take
    /// a message mid-turn queues on both keys.
    #[serde(rename = "glint.agent.followUp")]
    pub agent_follow_up: AgentFollowUp,
    /// Whether a new agent chat starts following the agent: while on, Glint opens each file the
    /// agent reads or edits, as a preview tab at the lines it is about. Each chat turns it on or
    /// off for itself with the crosshair under its field, and keeps that across restarts.
    #[serde(rename = "glint.agent.followByDefault")]
    pub agent_follow_by_default: bool,
    /// How wide a chat's messages and replies are at most, in pixels: in a wider panel they stand
    /// in the middle, with the message field under them. `0` takes the whole panel, and any other
    /// number is at least 320.
    #[serde(rename = "glint.agent.maxWidth")]
    #[schemars(range(min = 0))]
    pub agent_max_width: f32,
    /// Your MCP servers, by name, handed to every agent chat: the shape of `.mcp.json` and Claude
    /// Desktop (`command`, `args`, `env`; or `type`, `url`, `headers`), with `signIn`, `enabled`,
    /// `disabledTools` and `from` beside it. `${env:NAME}`, `${secret:NAME}` and
    /// `${workspaceFolder}` are replaced when a chat starts. Only your own settings can set this.
    #[serde(rename = "glint.mcp.servers", deserialize_with = "mcp_servers")]
    pub mcp_servers: BTreeMap<String, McpServerSettings>,
    /// Whether a project's `.mcp.json` adds its servers to the project's chats, each once
    /// you allow it, and only in a folder you trust. Only your own settings can set this.
    #[serde(rename = "glint.mcp.projectServers")]
    pub mcp_project_servers: bool,
    /// Whether the Extensions view asks the MCP Registry under `@registry` and `@mcp`. Off, it is
    /// never asked: `@registry` says so and `@mcp` shows no MCP Registry group.
    #[serde(rename = "glint.mcp.registry")]
    pub mcp_registry: bool,
    /// The copy of the MCP Registry Glint reads: another subregistry with the registry's list API
    /// (a company's own) may stand here. Only your own settings can set this.
    #[serde(rename = "glint.mcp.registryUrl")]
    pub mcp_registry_url: String,
    /// Whether Glint refreshes its sign-ins to remote MCP servers in the background, 5 minutes
    /// before they expire and after the computer wakes. Off, a sign-in is refreshed only when an
    /// agent asks for it.
    #[serde(rename = "glint.mcp.refreshSignIns")]
    pub mcp_refresh_sign_ins: bool,
    /// What Send does with the comments on changed lines: `chat` gives the agent's chat the message
    /// at once, as if you typed it; `field` puts it in the chat's message field, after what is
    /// typed there, and nothing goes until you send it.
    #[serde(rename = "glint.review.send")]
    pub review_send: ReviewSend,
    /// Whether Preview opens a dev server in the system browser once it answers: `whenReady` (once
    /// for each start) or `never`.
    #[serde(rename = "glint.preview.openBrowser")]
    pub preview_open_browser: PreviewOpenBrowser,
}

/// The copy of the MCP Registry Glint reads unless `glint.mcp.registryUrl` names another (the
/// worker in `infra/extensions-worker`).
pub const MCP_REGISTRY_URL: &str = "https://extensions.tryglint.dev/mcp";

/// `glint.preview.openBrowser`: whether a dev server opens in the browser when it answers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum PreviewOpenBrowser {
    /// Once for each start, when its port first answers.
    #[default]
    WhenReady,
    /// Never: Open in Browser opens it.
    Never,
}

/// `glint.work.planPrompt` when it is not set.
pub const WORK_PLAN_PROMPT: &str = r#"Read {lessons} first if it exists. Read {task} with `"$GLINT" task show`. Write research.md and spec.md with checkable acceptance criteria there. List steps with `"$GLINT" task step add "text"`. Ask me when a choice is mine. Record decisions and pain points with `"$GLINT" task decision "text"` or `"$GLINT" task note "text"`. When ready, run `"$GLINT" task ready` and stop. Never edit task.json directly."#;

/// `glint.work.buildPrompt` when it is not set.
pub const WORK_BUILD_PROMPT: &str = r#"Read {lessons} first if it exists. Do task {number} in {task}. Read {spec} and run `"$GLINT" task show`. Test first. Use `"$GLINT" task step N done`, `"$GLINT" task decision "text"` and `"$GLINT" task note "text"` as you go. When the work is committed and the project checks pass, run `"$GLINT" task status review` and stop. Never edit task.json directly."#;

/// `glint.work.reviewPrompt` when it is not set.
pub const WORK_REVIEW_PROMPT: &str = r#"Review task {number} in {task} with a fresh eye. Read {lessons} if it exists, run `"$GLINT" task show`, then read {spec} and `git diff {base}...HEAD`. Run the project checks. Commit small fixes. Record each finding with `"$GLINT" task finding open "text"`, fixed or owner. Add repeatable lessons to {lessons} with ({number}). If fixes remain, run `"$GLINT" task status in-progress`. Otherwise run `"$GLINT" task reviewed`. Stop. Never edit task.json directly."#;

/// `glint.work.loopPrompt` when it is not set.
pub const WORK_LOOP_PROMPT: &str = r#"This is round {round} of task {number}, which goes on until `{check}` passes. You start fresh: earlier rounds worked in this checkout before you. Read {lessons} if it exists, run `"$GLINT" task show`, then read {spec}, the task's notes and the last commits to see what was done and what did not work. The last lines the check printed:

{output}

Do one piece of what is left. Do not weaken tests, lints, limits or the check itself to make it pass. Commit your work. Record with `"$GLINT" task note "text"` what you did and what did not work, so the next round does not repeat it. If only the person can help, such as with a missing key or a decision, run `"$GLINT" task blocked "why"`. Do not change the task's stage: Glint runs the check when you stop. Never edit task.json directly. Then stop."#;

/// `glint.work.lessons` when it is not set.
pub const WORK_LESSONS: &str = ".glint/tasks/LESSONS.md";

/// `glint.work.pullRequest`: whether a task in review gets a pull request.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum WorkPullRequest {
    /// Push the branch and open a pull request when the task reaches review.
    #[default]
    OnReview,
    /// Never push: the merge is local.
    Never,
}

/// `glint.work.fixer`: whether a failed step of a task opens a fixer chat.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum WorkFixer {
    /// The fixer opens at once.
    #[default]
    Auto,
    /// Fix… on the task opens it.
    Ask,
    /// No fixer: the task only says why.
    Off,
}

/// `glint.work.removeWorktree`: when a done task's worktree is removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum WorkRemoveWorktree {
    /// When the task moves to Done, merged or not.
    #[default]
    OnDone,
    /// When the task is done and its branch is merged, in Glint or elsewhere.
    OnMerge,
    /// Never by itself.
    Never,
}

/// `glint.agent.pullRequestMergeMethod`: how Glint merges a pull request, as GitHub's
/// `merge_method` names it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum PullRequestMergeMethod {
    /// A merge commit ("Create a merge commit").
    Merge,
    /// The pull request's commits as one ("Squash and merge").
    #[default]
    Squash,
    /// Each commit rebased onto the base ("Rebase and merge").
    Rebase,
}

impl PullRequestMergeMethod {
    /// The value as the settings and GitHub's API write it.
    pub fn as_str(self) -> &'static str {
        match self {
            PullRequestMergeMethod::Merge => "merge",
            PullRequestMergeMethod::Squash => "squash",
            PullRequestMergeMethod::Rebase => "rebase",
        }
    }
}

/// `glint.review.send`: where Send puts the comments on changed lines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum ReviewSend {
    /// The chat gets the message at once, as the person's.
    #[default]
    Chat,
    /// The message goes into the chat's field; the person sends it.
    Field,
}

/// `glint.agents.notifications`: when a chat posts a system notification.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum AgentNotifications {
    /// Never.
    Off,
    /// When the chat is not drawn in the window in front.
    #[default]
    WhenHidden,
    /// Whenever a chat starts waiting or finishes, even in sight.
    Always,
}

/// `glint.agent.followUp`: what Enter does with a message typed while a turn runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum AgentFollowUp {
    /// It waits under the field and goes as the next turn.
    #[default]
    Queue,
    /// It goes into the running turn at once.
    Steer,
}

/// `glint.agents.sound`: when a chat plays a sound.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum AgentSound {
    /// Never.
    Off,
    /// When the chat is not drawn in the window in front.
    #[default]
    WhenHidden,
    /// Whenever a chat starts waiting or its turn ends, even in sight.
    Always,
}

impl Default for GlintSettings {
    fn default() -> Self {
        GlintSettings {
            // fleet-ux-spec §2.2: Files · Git, Terminal · Problems. Search lives in ⇧⌘F and Tools;
            // Run joins once run configurations exist. Work after them and the task panel in front
            // of the right island. Chats in every window, after Work.
            layout_left: vec![Tool::Files, Tool::Git, Tool::Work, Tool::Chats],
            layout_bottom: vec![Tool::Terminal, Tool::Problems],
            layout_right: vec![Tool::Task, Tool::Outline],
            keymap_preset: KeymapPreset::Vscode,
            smart_mode: true,
            theme_base_color: ThemeBaseColor::Neutral,
            theme_style: ThemeStyle::Nova,
            lint_enabled: true,
            lint_run: LintRun::OnType,
            lint_fix_on_save: false,
            lint_eslint: true,
            lint_biome: true,
            lint_ruff: true,
            lint_clippy: true,
            lsp_enabled: true,
            lsp_servers: BTreeMap::new(),
            extensions_disabled: Vec::new(),
            extensions_auto_install_languages: true,
            extensions_count_badge: true,
            extensions_ignored_recommendations: Vec::new(),
            lint_typescript: true,
            typescript_readable_errors: true,
            terminal_shell: None,
            git_message_agent: MessageAgent::Auto,
            git_message_command: None,
            git_message_instructions: None,
            agent_claude_path: None,
            agent_codex_path: None,
            agent_cursor_path: None,
            agent_default: AgentChoice::Claude,
            agent_claude_model: None,
            agent_claude_effort: None,
            agent_claude_ultracode: None,
            agent_codex_model: None,
            agent_codex_effort: None,
            agent_cursor_model: None,
            agent_cursor_effort: None,
            agent_claude_mode: None,
            agent_codex_mode: None,
            agent_cursor_mode: None,
            agent_servers: BTreeMap::new(),
            agent_profiles: Vec::new(),
            machines: Vec::new(),
            ssh_path: String::new(),
            host_enabled: false,
            host_folder: HOST_FOLDER.to_string(),
            host_background: false,
            host_port: HOST_PORT,
            host_only_when_idle: false,
            host_session_log: HOST_SESSION_LOG.to_string(),
            agent_registry: AGENT_REGISTRY.to_string(),
            agent_models: BTreeMap::new(),
            agent_efforts: BTreeMap::new(),
            agent_dictation_language: None,
            agent_worktree: false,
            agent_machine: String::new(),
            agent_worktree_folder: AGENT_WORKTREE_FOLDER.to_string(),
            agent_worktree_branch_prefix: AGENT_WORKTREE_BRANCH_PREFIX.to_string(),
            agent_worktree_setup: None,
            agent_worktree_cleanup: None,
            agent_worktree_shared_folders: Vec::new(),
            agent_usage_limits: UsageLimits::Ask,
            agent_switch_on_limit: SwitchOnLimit::On,
            work_folder: WORK_FOLDER.to_string(),
            work_also_numbered: Vec::new(),
            work_loose_chats: true,
            work_autostart: true,
            work_max_agents: 2,
            work_run_on: vec![LOCAL_MACHINE.to_string()],
            work_busy_at: WORK_BUSY_AT,
            work_plan_prompt: WORK_PLAN_PROMPT.to_string(),
            work_build_prompt: WORK_BUILD_PROMPT.to_string(),
            work_pull_request: WorkPullRequest::OnReview,
            work_remove_worktree: WorkRemoveWorktree::OnDone,
            work_find_issues_on_review: true,
            work_plan_agent: String::new(),
            work_build_agent: String::new(),
            work_review_agent: String::new(),
            work_reviewer: true,
            work_review_prompt: WORK_REVIEW_PROMPT.to_string(),
            work_review_rounds: 3,
            work_lessons: WORK_LESSONS.to_string(),
            work_fixer: WorkFixer::default(),
            work_fixer_rounds: 2,
            work_schedules: true,
            work_gate_timeout: 60,
            work_loop_rounds: 20,
            work_loop_stuck_rounds: 3,
            work_loop_check_timeout: 1800,
            work_loop_prompt: WORK_LOOP_PROMPT.to_string(),
            youtrack_url: String::new(),
            youtrack_query: "for: me #Unresolved".to_string(),
            youtrack_refresh_minutes: 10,
            agent_runs: Vec::new(),
            agent_terminal_commands: default_terminal_commands(),
            agent_terminal_bell_hint: true,
            agent_pull_request_draft: false,
            agent_search_chat_text: true,
            agent_worktree_snapshots: true,
            agent_skills: true,
            agent_pull_request_auto_fix: false,
            agent_pull_request_merge_method: PullRequestMergeMethod::Squash,
            agents_notifications: AgentNotifications::WhenHidden,
            agents_sound: AgentSound::WhenHidden,
            agents_badge: true,
            agent_prevent_sleep: true,
            agent_confirm_quit: true,
            agent_child_chats: true,
            agent_max_child_chats: 4,
            agents_main_chat: true,
            agent_follow_up: AgentFollowUp::Queue,
            agent_follow_by_default: false,
            agent_max_width: 720.0,
            mcp_servers: BTreeMap::new(),
            mcp_project_servers: true,
            mcp_registry: true,
            mcp_registry_url: MCP_REGISTRY_URL.to_string(),
            mcp_refresh_sign_ins: true,
            review_send: ReviewSend::Chat,
            preview_open_browser: PreviewOpenBrowser::WhenReady,
        }
    }
}

impl GlintSettings {
    /// The agent a new chat talks to: `glint.agent.defaultAgent`, with an id
    /// that is not an entry of `glint.agent.servers` read as Claude Code.
    pub fn default_agent(&self) -> AgentChoice {
        match &self.agent_default {
            AgentChoice::Added(id)
                if !self.agent_servers.contains_key(id) && self.profile(id).is_none() =>
            {
                AgentChoice::Claude
            }
            choice => choice.clone(),
        }
    }

    /// The profile of `glint.agent.profiles` with this id. One whose id an agent of
    /// `glint.agent.servers` has is not one: the agent wins.
    pub fn profile(&self, id: &str) -> Option<&AgentProfileSettings> {
        self.agent_profiles()
            .into_iter()
            .find(|profile| profile.id == id)
    }

    /// The machine of `glint.machines` with this id.
    pub fn machine(&self, id: &str) -> Option<&MachineSettings> {
        self.machines.iter().find(|machine| machine.id == id)
    }

    /// The profiles of `glint.agent.profiles` in their order, without one whose id an
    /// agent of `glint.agent.servers` has.
    pub fn agent_profiles(&self) -> Vec<&AgentProfileSettings> {
        self.agent_profiles
            .iter()
            .filter(|profile| {
                !profile.is_default_pause() && !self.agent_servers.contains_key(&profile.id)
            })
            .collect()
    }

    /// The name `agent`'s default profile goes by, when one was given: an entry of
    /// `glint.agent.profiles` with its id and `"name"`. `None`: the agent's product name.
    pub fn default_name(&self, agent: ProfileAgent) -> Option<&str> {
        self.agent_profiles
            .iter()
            .find(|entry| entry.is_default_pause() && entry.agent == agent)
            .map(|entry| entry.name.trim())
            .filter(|name| !name.is_empty())
    }

    /// Whether `agent`'s default profile is paused: an entry of `glint.agent.profiles` with its id
    /// and `"paused": true`.
    pub fn default_paused(&self, agent: ProfileAgent) -> bool {
        self.agent_profiles
            .iter()
            .any(|entry| entry.is_default_pause() && entry.agent == agent && entry.paused)
    }

    /// The island layout with every tool at most once. `glint.layout.*` are three
    /// independent lists, so a user can list a tool twice or in two islands; the first
    /// place wins, in left, bottom, right order.
    pub fn island_layout(&self) -> IslandLayout {
        let mut seen = Vec::with_capacity(8);
        let mut take = |tools: &[Tool]| -> Vec<Tool> {
            tools
                .iter()
                .copied()
                .filter(|tool| {
                    let first = !seen.contains(tool);
                    if first {
                        seen.push(*tool);
                    }
                    first
                })
                .collect()
        };
        IslandLayout {
            left: take(&self.layout_left),
            bottom: take(&self.layout_bottom),
            right: take(&self.layout_right),
        }
    }
}

/// Tools per island, each tool at most once (see [`GlintSettings::island_layout`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IslandLayout {
    /// Tabs of the left island, in order.
    pub left: Vec<Tool>,
    /// Tabs of the bottom island, in order.
    pub bottom: Vec<Tool>,
    /// Tabs of the right island, in order.
    pub right: Vec<Tool>,
}

/// A tool that can live in any island (`glint.layout.*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Tool {
    /// File tree.
    Files,
    /// Project-wide text search.
    Search,
    /// Git changes and history.
    Git,
    /// Structure of the current file.
    Outline,
    /// Integrated terminal.
    Terminal,
    /// Diagnostics of the project.
    Problems,
    /// Run configurations and output.
    Run,
    /// Debugger.
    Debug,
    /// The project's tasks with their documents and chats.
    Work,
    /// The task of the tab in front.
    Task,
    /// Every project's chats.
    Chats,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::store::{LayerKind, SettingsStore};

    /// `glint.panelTabs.iconOnly`: no tool by default; `"*"` is every tool, and taking one
    /// out of it lists the others by name.
    #[test]
    fn panel_tabs_icon_only() {
        let mut store = SettingsStore::new();
        let none = store.settings().workbench.clone();
        assert!(!none.panel_tab_icon_only("git"));
        assert_eq!(none.panel_tabs_icon_only_with("git", true, &[]), ["git"]);
        store.set_text(LayerKind::User, r#"{ "glint.panelTabs.iconOnly": ["*"] }"#);
        let every = store.settings().workbench.clone();
        assert!(every.panel_tab_icon_only("files") && every.panel_tab_icon_only("chats"));
        assert_eq!(
            every.panel_tabs_icon_only_with("git", false, &["files", "git", "work"]),
            ["files", "work"]
        );
        let some = WorkbenchSettings {
            panel_tabs_icon_only: vec!["git".into(), "work".into()],
            ..WorkbenchSettings::default()
        };
        assert_eq!(
            some.panel_tabs_icon_only_with("git", true, &[]),
            ["work", "git"],
            "once each"
        );
    }

    /// Every setting with a Russian description is a setting: a renamed key does not leave its
    /// translation behind. The keys below were promised one.
    #[test]
    fn translated_descriptions_are_settings() {
        let properties = &crate::settings::schema::settings_schema()["properties"];
        let translated = glint_l10n::check::setting_keys(glint_l10n::Locale::Ru);
        for key in &translated {
            assert!(properties.get(key).is_some(), "{key} is not a setting");
        }
        for key in [
            "editor.fontFamily",
            "glint.agent.childChats",
            "glint.agent.followUp",
            "glint.agent.maxChildChats",
            "glint.agent.maxWidth",
            "glint.agent.preventSleep",
            "glint.agent.skills",
            "glint.agents.mainChat",
            "glint.ui.fontFamily",
        ] {
            assert!(translated.contains(&key), "{key} is in English only");
        }
    }
}
