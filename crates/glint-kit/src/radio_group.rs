//! `radio-group`.
//!
//! ```ignore
//! RadioGroup::new("scope")
//!     .child(RadioGroupItem::new("user").label("Every project").checked(!project))
//!     .child(RadioGroupItem::new("project").label("This project").checked(project))
//! ```
//!
//! The press, Space, the arrows and the one stop for Tab are gpui-base's.

use gpui_kit::base::{Radio as BaseRadio, RadioGroup as BaseRadioGroup};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Axis, ElementId, FocusHandle, IntoElement, ParentElement as _, Pixels, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled as _, Window, div, px, transparent_black,
};

use crate::part::{Words, dressed, part, with_label};
use crate::tokens::{self, colors, rem};

/// `size-4`
const SIZE: Pixels = rem(1.);
/// `size-2`
const DOT: Pixels = rem(0.5);

/// A few answers, one of them picked. The arrows go from one to the next and pick it.
///
/// shadcn: `RadioGroup`.
#[derive(IntoElement)]
pub struct RadioGroup {
    base: BaseRadioGroup,
    axis: Axis,
}
part!(RadioGroup);
impl StatefulInteractiveElement for RadioGroup {}

impl RadioGroup {
    /// An empty group.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: BaseRadioGroup::new(id),
            axis: Axis::Vertical,
        }
    }

    /// How the answers stand: under one another, or side by side.
    pub fn axis(mut self, axis: Axis) -> Self {
        self.axis = axis;
        self.base = self.base.axis(axis);
        self
    }
}

impl RenderOnce for RadioGroup {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `grid w-full gap-2`
        dressed(self.base, |base| {
            base.flex()
                .w_full()
                .gap(rem(0.5))
                .map(|base| match self.axis {
                    Axis::Vertical => base.flex_col().items_start(),
                    Axis::Horizontal => base.items_center(),
                })
        })
    }
}

/// One of the answers, with its words or without.
///
/// shadcn: `RadioGroupItem`.
#[derive(IntoElement)]
pub struct RadioGroupItem {
    base: BaseRadio,
    checked: bool,
    disabled: bool,
    invalid: bool,
    words: Words,
}
part!(RadioGroupItem, styled);
impl StatefulInteractiveElement for RadioGroupItem {}

impl RadioGroupItem {
    /// An answer that is not picked.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: BaseRadio::new(id),
            checked: false,
            disabled: false,
            invalid: false,
            words: Words::default(),
        }
    }

    /// Whether it is the one that is picked.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self.base = self.base.checked(checked);
        self
    }

    /// Words beside it: pressing them picks it too, and assistive technology reads them.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        let label = label.into();
        self.words.label = Some(label.clone());
        self.accessibility_label(label)
    }

    /// A line or two under the words, which say what it means.
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.words.description = Some(description.into());
        self
    }

    /// The name assistive technology reads, for an answer without words.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.base = self.base.accessibility_label(label);
        self
    }

    /// It cannot be picked now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self.base = self.base.disabled(disabled);
        self
    }

    /// It was refused (`aria-invalid`).
    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    /// Whether Tab comes to it.
    pub fn tab_stop(mut self, tab_stop: bool) -> Self {
        self.base = self.base.tab_stop(tab_stop);
        self
    }

    /// The focus the caller keeps, in place of its own.
    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.base = self.base.track_focus(focus);
        self
    }

    /// What picking it does. One that is picked already does nothing.
    pub fn on_change(mut self, handler: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.base = self
            .base
            .on_change(move |on, _, window, cx| handler(&on, window, cx));
        self
    }
}

impl RenderOnce for RadioGroupItem {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx).clone();
        let dark = tokens::is_dark(cx);
        let (refused_border, refused) = tokens::refused(cx);
        // Faded as a checkbox is: shadcn's own class for it does not reach a `span`.
        let faded = if self.disabled { 0.5 } else { 1. };
        // `border-input dark:bg-input/30 data-checked:border-primary data-checked:bg-primary`
        let (fill, border) = match self.checked {
            true => (c.primary, c.primary),
            false if dark => (c.input.opacity(0.3), c.input),
            false => (transparent_black(), c.input),
        };
        // `aria-invalid:aria-checked:border-primary dark:aria-invalid:border-destructive/50`
        let border = match self.invalid {
            true if self.checked && !dark => c.primary,
            true => refused_border,
            false => border,
        };
        // Faded with the fill under it, a border of the same color would show twice.
        let border = match self.disabled && border == fill {
            true => transparent_black(),
            false => border.opacity(faded),
        };
        // `rounded-full`
        let corner = SIZE / 2.;
        // `relative flex aspect-square size-4 shrink-0 rounded-full border`
        let control = div()
            .relative()
            .flex()
            .flex_none()
            .size(SIZE)
            .items_center()
            .justify_center()
            .rounded(corner)
            .border_1()
            .bg(fill.opacity(faded))
            // `size-2 rounded-full bg-primary-foreground`
            .when(self.checked, |control| {
                control.child(
                    div()
                        .flex_none()
                        .size(DOT)
                        .rounded(DOT / 2.)
                        .bg(tokens::mixed(
                            c.primary_foreground,
                            c.background,
                            1. - faded,
                        )),
                )
            })
            .when(self.invalid, |control| {
                control.child(tokens::ring_line(px(3.), refused, corner))
            })
            // `focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50`
            .child(tokens::focus_lines(
                corner,
                vec![(px(3.), c.ring.opacity(0.5))],
                Some((border, c.ring)),
                cx,
            ));
        let row = with_label(self.base, control, SIZE, self.words, self.disabled, cx);
        tokens::focus_mark(row, cx, |style| style)
    }
}
