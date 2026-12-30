//! `button-group`.
//!
//! ```ignore
//! ButtonGroup::new("commit")
//!     .child(Button::new("commit").child("Commit"))
//!     .child(ButtonGroupSeparator::new())
//!     .child(Button::new("more").size(ButtonSize::Icon).icon(IconName::ChevronDown))
//! ```

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Axis, Div, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, Role, Stateful, StatefulInteractiveElement as _, Styled as _,
    Window, div, px,
};
use smallvec::SmallVec;

use crate::Icon;
use crate::button::{Button, Joined};
use crate::part::{dressed, part};
use crate::tokens::{self, TEXT_SM, colors, rem};

/// What stands in a group: a button, words, a line, or a group of its own.
pub enum ButtonGroupItem {
    /// A button.
    Button(Box<Button>),
    /// Words that look as a button does.
    Text(ButtonGroupText),
    /// A line between two buttons without a border.
    Separator(ButtonGroupSeparator),
    /// Buttons that belong closer together than the rest.
    Group(ButtonGroup),
}

impl From<Button> for ButtonGroupItem {
    fn from(button: Button) -> Self {
        Self::Button(Box::new(button))
    }
}

impl From<ButtonGroupText> for ButtonGroupItem {
    fn from(text: ButtonGroupText) -> Self {
        Self::Text(text)
    }
}

impl From<ButtonGroupSeparator> for ButtonGroupItem {
    fn from(separator: ButtonGroupSeparator) -> Self {
        Self::Separator(separator)
    }
}

impl From<ButtonGroup> for ButtonGroupItem {
    fn from(group: ButtonGroup) -> Self {
        Self::Group(group)
    }
}

/// Which way the buttons of a group go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonGroupOrientation {
    /// Side by side.
    #[default]
    Horizontal,
    /// One under another.
    Vertical,
}

/// Buttons that stand against each other as one.
///
/// shadcn: `ButtonGroup`.
#[derive(IntoElement)]
pub struct ButtonGroup {
    base: Stateful<Div>,
    orientation: ButtonGroupOrientation,
    items: Vec<ButtonGroupItem>,
}
part!(ButtonGroup, styled);

impl ButtonGroup {
    /// An empty group.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div().id(id),
            orientation: ButtonGroupOrientation::Horizontal,
            items: Vec::new(),
        }
    }

    /// Which way its buttons go.
    pub fn orientation(mut self, orientation: ButtonGroupOrientation) -> Self {
        self.orientation = orientation;
        self
    }

    /// One more after the others.
    pub fn child(mut self, item: impl Into<ButtonGroupItem>) -> Self {
        self.items.push(item.into());
        self
    }
}

impl RenderOnce for ButtonGroup {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let axis = match self.orientation {
            ButtonGroupOrientation::Horizontal => Axis::Horizontal,
            ButtonGroupOrientation::Vertical => Axis::Vertical,
        };
        let last = self.items.len().saturating_sub(1);
        // `has-[>[data-slot=button-group]]:gap-2`
        let apart = self
            .items
            .iter()
            .any(|item| matches!(item, ButtonGroupItem::Group(_)));
        let items = self.items.into_iter().enumerate().map(|(ix, item)| {
            let joined = Joined {
                axis: Some(axis),
                before: ix > 0,
                after: ix < last,
            };
            match item {
                ButtonGroupItem::Button(button) => button.joined(joined).into_any_element(),
                ButtonGroupItem::Text(text) => text.joined(joined).into_any_element(),
                ButtonGroupItem::Separator(line) => line.across(axis).into_any_element(),
                ButtonGroupItem::Group(group) => group.into_any_element(),
            }
        });
        // `flex w-fit items-stretch`, `flex-col`
        dressed(self.base, |base| {
            base.flex()
                .flex_none()
                .items_stretch()
                .when(axis == Axis::Vertical, |base| base.flex_col())
                .when(apart, |base| base.gap(rem(0.5)))
        })
        .role(Role::Group)
        .children(items)
    }
}

/// Words in a group, on gray.
///
/// shadcn: `ButtonGroupText`.
#[derive(IntoElement)]
pub struct ButtonGroupText {
    base: Div,
    icon: Option<Icon>,
    children: SmallVec<[AnyElement; 1]>,
    joined: Joined,
}
part!(ButtonGroupText, children);

impl ButtonGroupText {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            icon: None,
            children: SmallVec::new(),
            joined: Joined::default(),
        }
    }

    /// An icon before its words.
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// Its place in the group.
    fn joined(mut self, joined: Joined) -> Self {
        self.joined = joined;
        self
    }
}

impl RenderOnce for ButtonGroupText {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx);
        let (fill, border) = (c.muted, c.border);
        let (size, line) = TEXT_SM;
        let outline = self.joined.outline(tokens::rounded_lg(cx));
        let (corners, borders) = (outline.corners, outline.borders);
        // `flex items-center gap-2 rounded-lg border bg-muted px-2.5 text-sm font-medium`
        dressed(self.base, |base| {
            base.flex()
                .items_center()
                .gap(rem(0.5))
                .rounded_tl(corners.top_left)
                .rounded_tr(corners.top_right)
                .rounded_br(corners.bottom_right)
                .rounded_bl(corners.bottom_left)
                .border_t(borders.top)
                .border_r(borders.right)
                .border_b(borders.bottom)
                .border_l(borders.left)
                .border_color(border)
                .bg(fill)
                .px(rem(0.625))
                .text_size(size)
                .line_height(line)
                .font_weight(FontWeight::MEDIUM)
        })
        // `[&_svg:not([class*='size-'])]:size-4`
        .children(self.icon)
        .children(self.children)
    }
}

/// A line between two buttons of a group that have no border.
///
/// shadcn: `ButtonGroupSeparator`.
#[derive(IntoElement)]
pub struct ButtonGroupSeparator {
    base: Div,
    across: Axis,
}
part!(ButtonGroupSeparator, styled);

impl ButtonGroupSeparator {
    /// A line across the way the group goes.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            across: Axis::Horizontal,
        }
    }

    /// Which way the group goes.
    fn across(mut self, axis: Axis) -> Self {
        self.across = axis;
        self
    }
}

impl RenderOnce for ButtonGroupSeparator {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = colors(cx).input;
        // `relative self-stretch bg-input`
        dressed(self.base, |line| {
            let line = line.relative().flex_none().self_stretch().bg(color);
            match self.across {
                // `data-vertical:my-px data-vertical:h-auto`
                Axis::Horizontal => line.w(px(1.)).my(px(1.)),
                // `data-horizontal:mx-px data-horizontal:w-auto`
                Axis::Vertical => line.h(px(1.)).mx(px(1.)),
            }
        })
    }
}
