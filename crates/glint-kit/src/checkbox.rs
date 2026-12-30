//! `checkbox`.
//!
//! ```ignore
//! Checkbox::new("stage-all")
//!     .label("Stage every change")
//!     .checked(self.stage_all)
//!     .on_change(cx.listener(|this, checked: &bool, _, cx| this.set_stage_all(*checked, cx)))
//! ```
//!
//! The press, Space and what assistive technology reads are gpui-base's.

use gpui_kit::assets::IconName;
use gpui_kit::base::Checkbox as BaseCheckbox;
use gpui_kit::base::CheckboxState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ElementId, FocusHandle, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled as _, Window, div, px,
    transparent_black,
};

use crate::Icon;
use crate::part::{Words, part, with_label};
use crate::tokens::{self, colors, rem};

/// `rounded-[4px]`
const CORNER: Pixels = px(4.);

/// The key context of a box that has the keyboard, as [`crate::button::KEY_CONTEXT`]: ↵ and Space
/// tick it.
pub const KEY_CONTEXT: &str = "Checkbox";

/// `size-4`
const SIZE: Pixels = rem(1.);

/// A box to tick, with words beside it or without.
///
/// shadcn: `Checkbox`.
#[derive(IntoElement)]
pub struct Checkbox {
    base: BaseCheckbox,
    checked: bool,
    disabled: bool,
    invalid: bool,
    words: Words,
}
part!(Checkbox, styled);
impl StatefulInteractiveElement for Checkbox {}

impl Checkbox {
    /// An empty box.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: BaseCheckbox::new(id),
            checked: false,
            disabled: false,
            invalid: false,
            words: Words::default(),
        }
    }

    /// Whether it is ticked.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self.base = self.base.checked(checked);
        self
    }

    /// Words beside it: pressing them ticks it too, and assistive technology reads them.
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

    /// The name assistive technology reads, for a box without words.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.base = self.base.accessibility_label(label);
        self
    }

    /// It cannot be ticked now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self.base = self.base.disabled(disabled);
        self
    }

    /// What it says was refused (`aria-invalid`).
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

    /// What ticking it does: it is given whether the box is to be ticked.
    pub fn on_change(mut self, handler: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.base = self.base.on_change(move |state, _, window, cx| {
            handler(&(state == CheckboxState::Checked), window, cx);
        });
        self
    }
}

impl RenderOnce for Checkbox {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx).clone();
        let (refused_border, refused) = tokens::refused(cx);
        // `disabled:opacity-50`: the tick is mixed with the page, as in a button (`button.rs`).
        let faded = if self.disabled { 0.5 } else { 1. };
        // `border-input dark:bg-input/30 data-checked:border-primary data-checked:bg-primary`
        let (fill, border) = match self.checked {
            true => (c.primary, c.primary),
            false if tokens::is_dark(cx) => (c.input.opacity(0.3), c.input),
            false => (transparent_black(), c.input),
        };
        // `aria-invalid:aria-checked:border-primary dark:aria-invalid:border-destructive/50`
        let border = match self.invalid {
            true if self.checked && !tokens::is_dark(cx) => c.primary,
            true => refused_border,
            false => border,
        };
        // Faded with the fill under it, a border of the same color would show twice.
        let border = match self.disabled && border == fill {
            true => transparent_black(),
            false => border.opacity(faded),
        };
        // `relative flex size-4 shrink-0 items-center justify-center rounded-[4px] border`
        let control = div()
            .relative()
            .flex()
            .flex_none()
            .size(SIZE)
            .items_center()
            .justify_center()
            .rounded(CORNER)
            .border_1()
            .bg(fill.opacity(faded))
            // `data-checked:text-primary-foreground [&>svg]:size-3.5`
            .when(self.checked, |control| {
                let tick = tokens::mixed(c.primary_foreground, c.background, 1. - faded);
                control.child(Icon::new(IconName::Check).size(rem(0.875)).color(tick))
            })
            .when(self.invalid, |control| {
                control.child(tokens::ring_line(px(3.), refused, CORNER))
            })
            // `focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50`
            .child(tokens::focus_lines(
                CORNER,
                vec![(px(3.), c.ring.opacity(0.5))],
                Some((border, c.ring)),
                cx,
            ));
        let base = self.base.key_context(KEY_CONTEXT);
        let row = with_label(base, control, SIZE, self.words, self.disabled, cx);
        tokens::focus_mark(row, cx, |style| style)
    }
}
