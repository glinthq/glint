//! `command`: a field over a list, to search and pick from.
//!
//! These are the parts and how they look. What the field finds, which row is selected and what
//! the keys do is the application's: cmdk, which shadcn's component stands on, does that on the
//! web.
//!
//! ```ignore
//! CommandDialog::new().child(
//!     Command::new()
//!         .child(CommandInput::new().child(InputGroupInput::new(&self.query).px_0()))
//!         .child(CommandList::new("results").child(
//!             CommandGroup::new().heading("Files").children(files.map(|file| {
//!                 CommandItem::new(file.id).selected(file.is_selected).child(file.name)
//!             })),
//!         )),
//! )
//! ```

use gpui_kit::assets::IconName;
use gpui_kit::base::LogicalStyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Div, ElementId, FontWeight, InteractiveElement as _, IntoElement, Length,
    ParentElement as _, Pixels, RenderOnce, Role, SharedString, Stateful,
    StatefulInteractiveElement, Styled as _, TestSupportExt as _, Window, div, px,
};

use smallvec::SmallVec;

use crate::Icon;
use crate::input_group::{InputGroup, InputGroupAddon};
use crate::part::{dressed, part};
use crate::tokens::{self, Elevation, TEXT_SM, TEXT_XS, colors, elevation, rem};

/// Around the parts of a [`Command`] and around the rows of a group (`p-1`).
const PAD: Pixels = rem(0.25);

/// The whole of it: the field, and the list under it.
///
/// shadcn: `Command`.
#[derive(IntoElement)]
pub struct Command {
    base: Div,
}
part!(Command);

impl Command {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for Command {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        // `flex size-full flex-col overflow-hidden rounded-xl! bg-popover p-1`
        dressed(self.base, |base| {
            base.flex()
                .flex_col()
                .size_full()
                .overflow_hidden()
                .rounded(tokens::rounded_xl(cx))
                .bg(c.popover)
                .p(PAD)
                .text_color(c.popover_foreground)
        })
    }
}

/// The window a [`Command`] is in when it opens over the page.
///
/// shadcn: `CommandDialog`. Where it stands (`top-1/3`) and what is behind it are the
/// application's.
#[derive(IntoElement)]
pub struct CommandDialog {
    base: Div,
}
part!(CommandDialog);

impl CommandDialog {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for CommandDialog {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        let (size, line) = TEXT_SM;
        // `max-w-sm overflow-hidden rounded-xl! bg-popover p-0 text-sm ring-1`
        dressed(self.base, |base| {
            base.flex()
                .flex_col()
                .w_full()
                .max_w(rem(24.))
                .overflow_hidden()
                .rounded(tokens::rounded_xl(cx))
                .bg(c.popover)
                .text_size(size)
                .line_height(line)
                .text_color(c.popover_foreground)
                .shadow(elevation(Elevation::Ring, cx))
        })
    }
}

/// The frame of the field: a magnifier, then the field itself, which is its child.
///
/// shadcn: `CommandInput`.
#[derive(IntoElement)]
pub struct CommandInput {
    base: Div,
    children: SmallVec<[AnyElement; 1]>,
}
part!(CommandInput, children);

impl CommandInput {
    /// The frame. Styling it styles the frame, not the room around it.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            children: SmallVec::new(),
        }
    }
}

impl RenderOnce for CommandInput {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let faint = colors(cx).muted_foreground.opacity(0.5);
        let field = div()
            .debug_selector(|| "command-input".into())
            .flex_1()
            .min_w_0()
            .ps(rem(0.375), cx)
            .flex()
            .items_center()
            .children(self.children);
        // `h-8! rounded-lg! border-input/30 bg-input/30`, in it `pl-2` and the icon at a half.
        let frame = InputGroup::around(self.base, false)
            .in_command()
            .addon(InputGroupAddon::new().child(Icon::new(IconName::Search).color(faint)))
            .child(field);
        div()
            .debug_selector(|| "command-input-wrapper".into())
            .flex_none()
            .p(PAD)
            .pb_0()
            .child(frame)
    }
}

/// The rows, which scroll when there are more than fit.
///
/// shadcn: `CommandList`.
#[derive(IntoElement)]
pub struct CommandList {
    base: Stateful<Div>,
}
part!(CommandList);
impl StatefulInteractiveElement for CommandList {}

impl CommandList {
    /// An empty list.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self { base: div().id(id) }
    }
}

impl RenderOnce for CommandList {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `max-h-72 overflow-x-hidden overflow-y-auto`
        dressed(self.base, |base| {
            base.flex().flex_col().max_h(rem(18.)).overflow_y_scroll()
        })
        .test_support()
        .role(Role::ListBox)
    }
}

/// What the list says when nothing is found.
///
/// shadcn: `CommandEmpty`.
#[derive(IntoElement)]
pub struct CommandEmpty {
    base: Div,
}
part!(CommandEmpty);

impl CommandEmpty {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for CommandEmpty {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (size, line) = TEXT_SM;
        // `py-6 text-center text-sm`
        dressed(self.base, |base| {
            base.py(rem(1.5))
                .text_center()
                .text_size(size)
                .line_height(line)
        })
    }
}

/// Rows that belong together, under a heading or without one.
///
/// shadcn: `CommandGroup`.
#[derive(IntoElement)]
pub struct CommandGroup {
    base: Div,
    heading: Option<SharedString>,
    children: SmallVec<[AnyElement; 4]>,
}
part!(CommandGroup, children);

impl CommandGroup {
    /// An empty group.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            heading: None,
            children: SmallVec::new(),
        }
    }

    /// Its name, over its rows.
    pub fn heading(mut self, heading: impl Into<SharedString>) -> Self {
        self.heading = Some(heading.into());
        self
    }
}

impl RenderOnce for CommandGroup {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `overflow-hidden p-1 text-foreground`
        dressed(self.base, |base| {
            base.flex()
                .flex_col()
                .flex_none()
                .overflow_hidden()
                .p(PAD)
                .text_color(colors(cx).foreground)
        })
        .children(
            self.heading
                .map(|heading| CommandHeading::new().child(heading)),
        )
        .children(self.children)
    }
}

/// The name of a group. [`CommandGroup`] draws its own; a list that builds only the rows in sight
/// draws it as a row.
///
/// shadcn: `CommandGroup`'s `heading`.
#[derive(IntoElement)]
pub struct CommandHeading {
    base: Div,
}
part!(CommandHeading);

impl CommandHeading {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for CommandHeading {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (size, line) = TEXT_XS;
        // `px-2 py-1.5 text-xs font-medium text-muted-foreground`
        dressed(self.base, |base| {
            base.px(rem(0.5))
                .py(rem(0.375))
                // The sum, as for a row.
                .min_h(rem(1.75))
                .text_size(size)
                .line_height(line)
                .font_weight(FontWeight::MEDIUM)
                .text_color(colors(cx).muted_foreground)
                .whitespace_nowrap()
        })
    }
}

/// A line between two groups.
///
/// shadcn: `CommandSeparator`.
#[derive(IntoElement)]
pub struct CommandSeparator {
    base: Div,
}
part!(CommandSeparator);

impl CommandSeparator {
    /// The line.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for CommandSeparator {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `-mx-1 h-px bg-border`
        dressed(self.base, |base| {
            base.flex_none().mx(-PAD).h(px(1.)).bg(colors(cx).border)
        })
    }
}

/// A row to pick.
///
/// shadcn: `CommandItem`.
#[derive(IntoElement)]
pub struct CommandItem {
    base: Stateful<Div>,
    selected: bool,
    disabled: bool,
    checked: bool,
    in_dialog: bool,
    shortcut: Option<AnyElement>,
    has_shortcut: bool,
}
part!(CommandItem);
impl StatefulInteractiveElement for CommandItem {}

impl CommandItem {
    /// An empty row.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div().id(id),
            selected: false,
            disabled: false,
            checked: false,
            in_dialog: false,
            shortcut: None,
            has_shortcut: false,
        }
    }

    /// The row ↵ picks.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// It cannot be picked now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// It is what is chosen already: a tick at the right.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    /// It is in a [`CommandDialog`], where rows have rounder corners.
    pub fn in_dialog(mut self, in_dialog: bool) -> Self {
        self.in_dialog = in_dialog;
        self
    }

    /// The key that does the same, at the right, where the tick would be.
    pub fn shortcut(mut self, key: impl IntoElement) -> Self {
        self.shortcut = Some(key.into_any_element());
        self
    }

    /// One of its children ends in a [`CommandShortcut`], or in something else that stands where
    /// the tick would: no room is kept for that
    /// (`group-has-data-[slot=command-shortcut]/command-item:hidden`).
    pub fn has_shortcut(mut self, has_shortcut: bool) -> Self {
        self.has_shortcut = has_shortcut;
        self
    }
}

impl RenderOnce for CommandItem {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        let (size, line) = TEXT_SM;
        let lit = self.selected && !self.disabled;
        // `relative flex items-center gap-2 rounded-sm px-2 py-1.5 text-sm data-selected:bg-muted
        // data-[disabled=true]:opacity-50`, in a dialog `rounded-lg!`
        dressed(self.base, |base| {
            base.relative()
                .flex()
                .flex_none()
                .flex_row_dir(cx)
                .items_center()
                .gap(rem(0.5))
                .rounded(if self.in_dialog {
                    tokens::rounded_lg(cx)
                } else {
                    tokens::rounded_sm(cx)
                })
                .px(rem(0.5))
                .py(rem(0.375))
                // What these add up to: GPUI rounds each of them to the screen's pixels, and at
                // two pixels to a point a row would be half a point short.
                .min_h(rem(2.))
                .text_size(size)
                .line_height(line)
                .text_color(c.foreground)
                .cursor_default()
                .when(lit, |row| row.bg(c.muted))
                .when(self.disabled, |row| row.opacity(0.5))
        })
        .test_support()
        .role(Role::ListBoxOption)
        .aria_selected(self.selected)
        .map(|row| match self.shortcut {
            Some(key) => row.child(CommandShortcut::new().selected(lit).child(key)),
            None if self.has_shortcut => row,
            // Its room is there without the tick too.
            None => row.child(
                div()
                    .debug_selector(|| "command-tick".into())
                    .flex_none()
                    .ms(Length::Auto, cx)
                    .child(Icon::new(IconName::Check).color(if self.checked {
                        c.foreground
                    } else {
                        c.foreground.opacity(0.)
                    })),
            ),
        })
    }
}

/// The key of a row.
///
/// shadcn: `CommandShortcut`.
#[derive(IntoElement)]
pub struct CommandShortcut {
    base: Div,
    selected: bool,
}
part!(CommandShortcut);

impl CommandShortcut {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            selected: false,
        }
    }

    /// Whether its row is.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }
}

impl RenderOnce for CommandShortcut {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        let (size, line) = TEXT_XS;
        // `ml-auto text-xs text-muted-foreground group-data-selected:text-foreground`
        dressed(self.base, |base| {
            base.flex_none()
                .ms(Length::Auto, cx)
                .text_size(size)
                .line_height(line)
                .whitespace_nowrap()
                .text_color(if self.selected {
                    c.foreground
                } else {
                    c.muted_foreground
                })
        })
    }
}
