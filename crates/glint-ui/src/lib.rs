//! Glint's design-system components on GPUI, styled from [`glint_theme`].
//!
//! Everything here reads colors, fonts and metrics from the active
//! `glint_theme::Theme` (never hard-coded), and follows the Fleet-style mockups
//! in `docs/design/mockups/`.
//!
//! | Component | What it is |
//! | --- | --- |
//! | [`Island`], [`IslandTab`] | Rounded panels with a tab-pill header, "+", focused state |
//! | [`IconButton`], [`IconMenuButton`], [`IconButtonSize`], [`PanelSide`] | icon buttons in named sizes only (Toolbar, Small, TitleBar, Large) with toggled / accent / indicator states; one that opens a menu or a popover; panel toggles |
//! | [`ToolHeader`], [`action_group`], [`filter_row`], [`row_field`] | a tool's header row (one height, padding, title type and icon gap in every tool), a group of icon actions, a filter row, the field a row is renamed in |
//! | [`ToolRow`] | a row of a tool's list: one line or two, its mark in one place, its words on one vertical |
//! | [`TitleBar`], [`WorkspaceTitle`] | 38px title bar with traffic-light space and slots |
//! | [`FitRow`], [`RowAction`], [`fit`] | a summary and its buttons on one line that narrows by one rule: shorter text, icons, then a "…" menu |
//! | [`InfoBar`], [`InfoItem`], [`Breadcrumbs`] | 28px bottom bar with the way to the file on the left |
//! | [`Rating`] | One to five stars, to read or to click |
//! | [`TreeRow`], [`GitStatus`] | File-tree rows |
//! | [`FileIcon`], [`FileType`] | Seti file-type glyphs (VS Code's default icons) |
//! | [`KindBadge`], [`SymbolKind`] | Symbol kind squares (`f`, `S`, `I`…) |
//! | [`Kbd`], [`KeyChord`] | Keyboard shortcut chips |
//! | [`Chip`], [`Tone`] | Tinted counters (`▲ 2`) |
//! | [`SegmentedControl`] | Mutually exclusive options |
//! | [`DialogCard`] | Every modal dialog: the scrim and the card with a title, a body that scrolls and the buttons |
//! | [`EmptyState`] | Centered title, help line and key hints (plain or clickable) |
//! | [`Logo`] | The wordmark + gem cursor (artwork from `assets/brand/`) |
//! | [`HighlightedLabel`] | Match-highlighted text |
//! | [`markdown::view`], [`markdown::view_of`] | Markdown, its pictures as links: nothing in it is fetched |
//! | [`picker::Picker`] | The ⌘K popup shell over a [`picker::PickerDelegate`] |
//! | [`tooltip()`], [`tooltip_element`] | Every tooltip: the kit's, at most [`TOOLTIP_MAX_WIDTH`] wide, longer text wraps |
//! | [`locale`], [`set_locale`] | The interface language the views draw in |
//!
//! # Setup
//!
//! ```ignore
//! gpui_kit::application().with_assets(glint_ui::Assets).run(|cx| {
//!     gpui_kit::init(cx);
//!     glint_theme::init(cx);
//!     glint_ui::init(cx);
//!     let options =
//!         glint_ui::TitleBar::window_options(glint_theme::theme(cx), glint_ui::platform(cx));
//!     // The window opens on a later turn of the event loop.
//!     gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(window, cx)))
//!         .detach();
//! });
//! ```
//!
//! # Example
//!
//! ```ignore
//! use glint_ui::*;
//! div().flex().gap(px(6.))
//!     .child(
//!         Island::new("files").w(px(272.))
//!             .tab(IslandTab::new("files", "Files").selected(true))
//!             .show_add(true)
//!             .child(TreeRow::file("lib", "lib.rs", 1).git(GitStatus::Modified)),
//!     )
//!     .child(
//!         Island::new("editor").flex_1().focused(true)
//!             .tab(IslandTab::new("t", "lib.rs").icon(FileIcon::for_path("lib.rs")).selected(true))
//!             .child(EmptyState::new("No open editors").hint("Go to file", "cmd-p")),
//!     )
//! ```
//!
//! Headless PNGs of every component: `cargo run -p glint-ui --example gallery -- <out-dir>`.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

// GPUI derive macros (`IntoElement`, `Action`) emit `gpui::` paths.
extern crate gpui_kit as gpui;

pub mod agent_mark;
pub mod assets;
mod card;
mod chip;
mod clock;
mod code_frame;
mod dialog;
mod empty_state;
pub mod escape;
mod file_icon;
mod fit_row;
mod highlight;
mod icon;
mod icon_button;
mod info_bar;
mod island;
mod kbd;
mod kind_badge;
mod locale;
pub mod logo;
pub mod markdown;
pub mod menu;
pub mod motion;
pub mod picker;
mod pieces;
mod rating;
mod segmented;
mod spinner;
pub mod style;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
mod title_bar;
mod tool_header;
mod tool_row;
mod tooltip;
mod tree_row;

pub use agent_mark::AgentMark;
pub use assets::{Assets, IconName, IconNamed};
pub use card::Card;
pub use chip::Chip;
pub use clock::Clock;
pub use dialog::DialogCard;
pub use empty_state::EmptyState;
pub use file_icon::{
    FileIcon, FileIconTheme, FileType, file_icon_theme, set_file_icon_theme, set_language_detector,
};
pub use fit_row::{FIT_GAP, Fit, FitRow, FitWidths, RowAction, fit, text_width};
pub use glint_theme::{Platform, platform, set_platform};
pub use highlight::{
    HighlightedLabel, MatchStyle, char_indices_to_ranges, match_highlight, normalize_ranges,
    ranges_are_valid,
};
pub use icon::icon;
pub use icon_button::{IconButton, IconButtonSize, IconMenuButton, PanelSide};
pub use info_bar::{Breadcrumbs, InfoBar, InfoItem};
pub use island::{
    Island, IslandTab, TAB_DETAIL_CHARS, TAB_TITLE_CHARS, island_inner_radius, middle_ellipsis,
    tab_can_shrink,
};
pub use kbd::{
    Kbd, KeyChord, KeyStyle, KeyText, command_key, command_key_text, format_keystroke,
    has_command_key_lookup, key_label, key_text, keystroke_parts, resolve_keys,
    set_command_key_lookup,
};
pub use kind_badge::{KindBadge, SymbolKind};
pub use locale::{Locale, locale, set_locale};
pub use logo::Logo;
pub use pieces::{
    ProgressRing, avatar, avatar_of, count_badge, count_tag, initials, separator,
    vertical_separator,
};
pub use rating::Rating;
pub use segmented::SegmentedControl;
pub use spinner::spinner;
pub use style::Tone;
pub use title_bar::{
    LinuxControls, TitleBar, TrafficLights, WindowChrome, WindowControl, WorkspaceTitle,
};
pub use tool_header::{ToolHeader, action_group, filter_row, row_field};
pub use tool_row::ToolRow;
pub use tooltip::{Says, TOOLTIP_MAX_WIDTH, tooltip, tooltip_element};
pub use tree_row::{GitStatus, TreeRow};

use glint_kit::{FieldWord, FieldWords};
use glint_l10n::tr;
use gpui_kit::{App, KeyBinding};

/// Makes the kit ready ([`glint_kit::init`]) and registers Glint UI's key bindings (picker
/// navigation in the `GlintPicker` context). A change of the theme needs nothing more.
///
/// Call after `gpui_kit::init(cx)` and `glint_theme::init(cx)`, before a window opens.
pub fn init(cx: &mut App) {
    glint_kit::init(cx);
    glint_kit::set_field_words(field_words, cx);
    bind_keys(cx);
}

/// What a field's own menu says, in the interface's language, with the platform's keys.
fn field_words(cx: &App) -> FieldWords {
    let locale = locale(cx);
    let word = |label: &'static str, letter: &str| FieldWord {
        label: label.into(),
        key: Some(
            key_text(
                &format!("{}-{letter}", platform(cx).pick("cmd", "ctrl")),
                cx,
            )
            .into(),
        ),
    };
    FieldWords {
        cut: word(tr!(locale, "Cut"), "x"),
        copy: word(tr!(locale, "Copy"), "c"),
        paste: word(tr!(locale, "Paste"), "v"),
        select_all: word(tr!(locale, "Select All"), "a"),
        clear: tr!(locale, "Clear", in "field").into(),
    }
}

/// Default key bindings for Glint UI actions (VS Code-like), with the keys of the
/// application's platform: ⌘↵ confirms "the other way" on macOS, Ctrl+Enter elsewhere;
/// the Emacs keys Ctrl+P / Ctrl+N move through a list only on macOS, where Ctrl is not
/// the modifier of the everyday shortcuts.
pub fn bind_keys(cx: &mut App) {
    use picker::*;
    let platform = platform(cx);
    let ctx = Some(KEY_CONTEXT);
    let mut bindings = vec![
        KeyBinding::new("up", SelectPrevious, ctx),
        KeyBinding::new("down", SelectNext, ctx),
        KeyBinding::new("pageup", SelectPageUp, ctx),
        KeyBinding::new("pagedown", SelectPageDown, ctx),
        KeyBinding::new("enter", Confirm, ctx),
        KeyBinding::new(
            platform.pick("cmd-enter", "ctrl-enter"),
            SecondaryConfirm,
            ctx,
        ),
        KeyBinding::new("escape", Dismiss, ctx),
        KeyBinding::new("tab", NextMode, ctx),
        KeyBinding::new("shift-tab", PreviousMode, ctx),
        KeyBinding::new("ctrl-tab", NextMode, ctx),
        KeyBinding::new("ctrl-shift-tab", PreviousMode, ctx),
    ];
    if platform.is_mac() {
        bindings.push(KeyBinding::new("ctrl-p", SelectPrevious, ctx));
        bindings.push(KeyBinding::new("ctrl-n", SelectNext, ctx));
    }
    cx.bind_keys(bindings);
}

/// Whether the everyday modifier is held: ⌘ on macOS, Ctrl on Windows and Linux
/// (⌘-click there is Ctrl-click).
pub fn primary_modifier(modifiers: &gpui_kit::Modifiers, cx: &App) -> bool {
    if platform(cx).is_mac() {
        modifiers.platform
    } else {
        modifiers.control
    }
}
