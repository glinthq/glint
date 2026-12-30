//! shadcn/ui's components in Rust, one to one.
//!
//! The original is shadcn's `base-nova` style with the preset `b2BVC6P0i`; its files, and the
//! numbers a browser reads from them, are in `shadcn/`. `tests/shadcn.rs` draws every component
//! here and compares it with those numbers. What is different on purpose is in
//! `shadcn/exceptions.txt`, what has not come yet in `shadcn/to_come.txt`.
//!
//! One file for each component, named as in shadcn's registry:
//!
//! | Component | shadcn |
//! | --- | --- |
//! | [`dropdown_menu::DropdownMenu`] | `dropdown-menu`: a menu that a button opens |
//! | [`context_menu::ContextMenuExt`] | `context-menu`: a menu at the pointer |
//! | [`menu`] | what the two share: the menu's surface, its rows, submenus and keys |
//! | [`command`] | `command`: a field over a list to search and pick from |
//! | [`tabs`] | `tabs` |
//! | [`button`] | `button` |
//! | [`button_group`] | `button-group`: buttons that stand against each other as one |
//! | [`toggle`] | `toggle`: a button that stays pressed |
//! | [`input`] | `input`: a line to type in |
//! | [`textarea`] | `textarea`: a few lines to type in |
//! | [`input_group`] | `input-group`: a field with words, icons and buttons in its frame |
//! | [`label`] | `label`: the name of a control |
//! | [`field`] | `field`: a control with its label, its help and its error; a form of them |
//! | [`select`] | `select`: a button that opens a list to pick one from |
//! | [`checkbox`] | `checkbox` |
//! | [`switch`] | `switch` |
//! | [`radio_group`] | `radio-group`: a few answers, one of them picked |
//! | [`link`] | a button's variant `link`, and an `<a>` in a text |
//! | [`badge`] | `badge`: a word or a number about what it stands beside |
//! | [`avatar`] | `avatar`: a picture or letters in a circle |
//! | [`kbd`] | `kbd`: a key |
//! | [`separator`] | `separator`: a thin line |
//! | [`progress`] | `progress`: how far something has come |
//! | [`spinner`] | `spinner`: a wheel that turns |
//! | [`card`] | `card`: things that belong together, on a surface of their own |
//! | [`alert`] | `alert`: a box that says something in the place it is about |
//! | [`empty`] | `empty`: what a place says while there is nothing in it |
//! | [`dialog`] | `dialog`: a form or a question over the darkened window |
//! | [`alert_dialog`] | `alert-dialog`: a question that has to be answered |
//! | [`toast`] | `toast`: what the application says, a stack in a corner |
//! | [`tooltip`] | `tooltip`: a few words about what is under the pointer |
//! | [`popover`] | `popover`: a small surface that a button opens |
//! | [`hover_card`] | `hover-card`: a card about what the pointer rests on |
//! | [`message`] | `message`: who says something, and what |
//! | [`bubble`] | `bubble`: the words of a message on a ground of their own |
//! | [`attachment`] | `attachment`: a file or a picture that goes with a message |
//! | [`marker`] | `marker`: a line between messages that says what happened |
//! | [`message_scroller`] | `message-scroller`: a conversation that keeps to its end |
//! | [`collapsible`] | `collapsible`: something that opens under what one presses |
//! | [`table`] | `table`: rows of cells under a head |
//! | [`breadcrumb`] | `breadcrumb`: the way to where one is |
//! | [`scroll_area`] | `scroll-area`: a place for more than fits in it, and every bar of the kit |
//! | [`trace`] | `trace`: what an agent does, a line for each step |
//! | [`code_block`] | `code-block`: code in a frame, with what can be done with it |
//! | [`questionnaire`] | `questionnaire`: questions that are asked one at a time |
//! | [`accordion`] | `accordion`: headings, and what opens under each |
//! | [`aspect_ratio`] | `aspect-ratio`: a place whose sides keep one ratio |
//! | [`direction`] | `direction`: whether the interface reads from the left or the right |
//! | [`calendar`] | `calendar`: a month of days to pick from |
//! | [`carousel`] | `carousel`: slides in a row, of which one sees one or a few |
//! | [`chart`] | `chart`: numbers as areas, bars, lines, pies, radars and rings |
//! | [`input_otp`] | `input-otp`: a code, a box for each character |
//! | [`item`] | `item`: a row that says what something is and what can be done with it |
//! | [`native_select`] | `native-select`: a select that looks like the browser's own |
//! | [`pagination`] | `pagination`: the pages of a long list |
//! | [`resizable`] | `resizable`: panels with a line between them that one drags |
//! | [`skeleton`] | `skeleton`: the shape of what is still on its way |
//! | [`slider`] | `slider`: a value picked by moving a thumb along a line |
//! | [`toggle_group`] | `toggle-group`: toggles that belong together |
//! | [`combobox`] | `combobox`: a field that finds one or many out of a list |
//! | [`drawer`] | `drawer`: a panel that comes from an edge, and is dragged back |
//! | [`menubar`] | `menubar`: the names of menus in a row |
//! | [`navigation_menu`] | `navigation-menu`: names of places, and one surface that shows what is in each |
//! | [`sheet`] | `sheet`: a panel along an edge, over the darkened window |
//! | [`sidebar`] | `sidebar`: the panel beside a page, and all that stands in it |
//! | [`sonner`] | `sonner`: toasts as the package Sonner draws them |
//! | [`shimmer`] | the class `shimmer`: a light that passes over words |
//!
//! Sizes are written as shadcn writes them, in rem, through [`tokens::rem`]: 1 rem is 14 px here
//! and 16 on the web. Colors and corners come from the theme through [`tokens`]; `base_theme` gives
//! gpui-base the same theme, for the text, the fields and the bars that it draws. Nothing else reads
//! the theme. Behavior is gpui-base's, or ported from gpui-component where gpui-base has none
//! (`NOTICE`).
//!
//! Nothing of Glint itself is here: no commands, no keymap, no settings.
//!
//! ```ignore
//! gpui_kit::init(cx);
//! glint_theme::init(cx);
//! glint_kit::init(cx);
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

// GPUI derive macros (`IntoElement`, `Action`) emit `gpui::` paths.
extern crate gpui_kit as gpui;

pub mod accordion;
pub mod alert;
pub mod alert_dialog;
pub mod aspect_ratio;
pub mod attachment;
pub mod avatar;
pub mod badge;
mod base_theme;
pub mod breadcrumb;
pub mod bubble;
pub mod button;
pub mod button_group;
pub mod calendar;
pub mod card;
pub mod carousel;
mod carousel_engine;
pub mod chart;
mod chart_cartesian;
mod chart_data;
mod chart_frame;
mod chart_marks;
mod chart_math;
mod chart_pie;
mod chart_plot;
mod chart_polar;
pub mod checkbox;
mod chosen;
pub mod code_block;
pub mod collapsible;
pub mod combobox;
pub mod command;
mod context;
pub mod context_menu;
pub mod dialog;
pub mod direction;
pub mod drawer;
pub mod dropdown_menu;
pub mod empty;
mod fade;
pub mod field;
pub mod hover_card;
mod icon;
pub mod input;
pub mod input_group;
pub mod input_otp;
pub mod item;
pub mod kbd;
pub mod label;
mod layer;
pub mod link;
pub mod marker;
pub mod menu;
pub mod menubar;
pub mod message;
pub mod message_scroller;
mod moving;
pub mod native_select;
pub mod navigation_menu;
pub mod pagination;
mod part;
pub mod popover;
pub mod progress;
pub mod questionnaire;
pub mod radio_group;
pub mod resizable;
mod root;
pub mod scroll_area;
pub mod select;
pub mod separator;
pub mod sheet;
pub mod shimmer;
pub mod sidebar;
pub mod skeleton;
pub mod slider;
pub mod sonner;
pub mod spinner;
pub mod switch;
pub mod table;
pub mod tabs;
pub mod textarea;
pub mod toast;
pub mod toggle;
pub mod toggle_group;
pub mod tokens;
pub mod tooltip;
pub mod trace;
mod typing;
mod window_frame;

pub use icon::Icon;
pub use typing::{FieldWord, FieldWords, set_field_words};

/// Makes the kit ready: the keys of its components, the theme for what gpui-base draws, and how
/// every window begins (its rem, its font, its ground). Call it once, after `gpui_kit::init` and
/// `glint_theme::init` and before a window opens.
pub fn init(cx: &mut gpui_kit::App) {
    menu::init(cx);
    menubar::init(cx);
    context_menu::init(cx);
    navigation_menu::init(cx);
    base_theme::init(cx);
    root::init(cx);
}
