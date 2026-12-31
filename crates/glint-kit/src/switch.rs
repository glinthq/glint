//! `switch`.
//!
//! ```ignore
//! Switch::new("auto-save")
//!     .checked(on)
//!     .on_change(|on: &bool, _, cx| keep(*on, cx))
//! ```
//!
//! The press, Space and what assistive technology reads are gpui-base's.

use gpui_kit::base::Switch as BaseSwitch;
use gpui_kit::base::motion::{Transition, transition};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ElementId, FocusHandle, IntoElement, ParentElement as _, Pixels, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled as _, Window, div, px, transparent_black,
};

use crate::part::{Words, part, with_label};
use crate::tokens::{self, colors};

/// How big a switch is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SwitchSize {
    /// 32 by 18.4 px.
    #[default]
    Default,
    /// 24 by 14 px.
    Sm,
}

impl SwitchSize {
    /// `w-[32px] h-[18.4px]`, `w-[24px] h-[14px]`: the track, which says all of a switch's size.
    fn sides(self) -> (Pixels, Pixels) {
        match self {
            Self::Default => (px(32.), px(18.4)),
            Self::Sm => (px(24.), px(14.)),
        }
    }
}

/// What is on or off, at once.
///
/// shadcn: `Switch`.
#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    base: BaseSwitch,
    size: SwitchSize,
    checked: bool,
    disabled: bool,
    invalid: bool,
    words: Words,
}
part!(Switch, styled);
impl StatefulInteractiveElement for Switch {}

impl Switch {
    /// A switch that is off.
    pub fn new(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        Self {
            base: BaseSwitch::new(id.clone()),
            id,
            size: SwitchSize::Default,
            checked: false,
            disabled: false,
            invalid: false,
            words: Words::default(),
        }
    }

    /// How big it is.
    pub fn size(mut self, size: SwitchSize) -> Self {
        self.size = size;
        self
    }

    /// `sm`.
    pub fn small(self) -> Self {
        self.size(SwitchSize::Sm)
    }

    /// Whether it is on.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self.base = self.base.checked(checked);
        self
    }

    /// Words beside it: pressing them turns it too, and assistive technology reads them.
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

    /// The name assistive technology reads, for a switch without words.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.base = self.base.accessibility_label(label);
        self
    }

    /// It cannot be turned now.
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

    /// What turning it does: it is given whether the switch is to be on.
    pub fn on_change(mut self, handler: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.base = self
            .base
            .on_change(move |on, _, window, cx| handler(&on, window, cx));
        self
    }
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx).clone();
        let dark = tokens::is_dark(cx);
        let (refused_border, refused) = tokens::refused(cx);
        let (width, height) = self.size.sides();
        // `rounded-full`
        let corner = height / 2.;
        // `data-checked:bg-primary data-unchecked:bg-input dark:data-unchecked:bg-input/80`
        let track = match self.checked {
            true => c.primary,
            false if dark => c.input.opacity(0.8),
            false => c.input,
        };
        // `bg-background dark:data-checked:bg-primary-foreground
        // dark:data-unchecked:bg-foreground`
        let ink = match (dark, self.checked) {
            (false, _) => c.background,
            (true, true) => c.primary_foreground,
            (true, false) => c.foreground,
        };
        // `data-disabled:opacity-50`: the thumb is mixed with the page, as in a button's words.
        let faded = if self.disabled { 0.5 } else { 1. };
        // `transition-transform`: how far along the track the thumb is, 0 at its start and 1 at its
        // end.
        let along = if self.checked { 1. } else { 0. };
        let along = if tokens::animates(cx) {
            let moves = Transition::new(tokens::CHANGE);
            transition(
                ElementId::from((self.id, "thumb")),
                along,
                moves,
                window,
                cx,
            )
        } else {
            along
        };
        // `border border-transparent`
        let border = match self.invalid {
            true => refused_border,
            false => transparent_black(),
        };
        // `relative inline-flex shrink-0 items-center rounded-full`
        let control = div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .w(width)
            .h(height)
            .rounded(corner)
            .border_1()
            .bg(track.opacity(faded))
            // The thumb takes its size and place from the track: it is as high as the track is
            // inside its border, and the room beside it is shared out before and after it. So it
            // comes as near to one end as to the other, whatever the size, the zoom and the screen.
            // shadcn gives it numbers of its own, which fit the track only at 16 px to a rem.
            .child(div().flex_grow(along))
            .child(
                div()
                    .flex_none()
                    .h_full()
                    .aspect_square()
                    .rounded_full()
                    .bg(tokens::mixed(ink, c.background, 1. - faded)),
            )
            .child(div().flex_grow(1. - along))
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
        let row = with_label(self.base, control, height, self.words, self.disabled, cx);
        tokens::focus_mark(row, cx, |style| style)
    }
}
