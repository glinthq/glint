//! `toggle-group`: toggles that belong together, one of them pressed or a few.
//!
//! ```ignore
//! ToggleGroup::new("align")
//!     .variant(ToggleVariant::Outline)
//!     .spacing(0.)
//!     .default_value(["left"])
//!     .child(ToggleGroupItem::new("left").icon(IconName::AlignLeft).accessibility_label("Left"))
//!     .child(ToggleGroupItem::new("right").icon(IconName::AlignRight).accessibility_label("Right"))
//! ```
//!
//! Tab comes to the group once. The arrow keys go from one toggle to the next and from the last to
//! the first, Home and End to the ends, and ↵ and Space press.

use gpui_kit::base::{LayoutDirection, LogicalStyledExt as _, ToggleGroup as BaseToggleGroup};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Axis, ElementId, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, RenderOnce, SharedString, StyleRefinement, Styled as _,
    Window,
};

use crate::Icon;
use crate::button::Joined;
use crate::chosen::{Chosen, chooses};
use crate::part::{dressed, part};
use crate::toggle::{Toggle, ToggleSize, ToggleVariant};
use crate::tokens::{self, rem};

/// Which way the toggles of a group go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToggleGroupOrientation {
    /// Side by side.
    #[default]
    Horizontal,
    /// One under another.
    Vertical,
}

/// Toggles that belong together. Its values are those of the pressed ones.
///
/// shadcn: `ToggleGroup`.
#[derive(IntoElement)]
pub struct ToggleGroup {
    base: BaseToggleGroup,
    id: ElementId,
    chosen: Chosen,
    variant: ToggleVariant,
    size: ToggleSize,
    spacing: f32,
    orientation: ToggleGroupOrientation,
    disabled: bool,
    items: Vec<ToggleGroupItem>,
}
part!(ToggleGroup, styled);
chooses!(ToggleGroup);

impl ToggleGroup {
    /// An empty group.
    pub fn new(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        Self {
            base: BaseToggleGroup::new(id.clone()),
            id,
            chosen: Chosen::default(),
            variant: ToggleVariant::Default,
            size: ToggleSize::Default,
            spacing: 2.,
            orientation: ToggleGroupOrientation::Horizontal,
            disabled: false,
            items: Vec::new(),
        }
    }

    /// What its toggles look like.
    pub fn variant(mut self, variant: ToggleVariant) -> Self {
        self.variant = variant;
        self
    }

    /// How big its toggles are.
    pub fn size(mut self, size: ToggleSize) -> Self {
        self.size = size;
        self
    }

    /// How far apart they stand, in quarters of a rem: 2 if nothing else is said. At 0 they stand
    /// against each other as one.
    pub fn spacing(mut self, spacing: f32) -> Self {
        self.spacing = spacing;
        self
    }

    /// Which way its toggles go.
    pub fn orientation(mut self, orientation: ToggleGroupOrientation) -> Self {
        self.orientation = orientation;
        self
    }

    /// None of them can be pressed now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// One more after the others.
    pub fn child(mut self, item: ToggleGroupItem) -> Self {
        self.items.push(item);
        self
    }

    /// More after the others.
    pub fn children(mut self, items: impl IntoIterator<Item = ToggleGroupItem>) -> Self {
        self.items.extend(items);
        self
    }
}

/// Where the keyboard goes by `key` from the toggle `from`: to one of those that can be pressed.
/// `next` is the arrow that goes on, `back` the other one.
fn gone_to(key: &str, from: usize, can: &[bool], [back, next]: [&str; 2]) -> Option<usize> {
    let count = can.len();
    let free = |ix: &usize| can[*ix];
    match key {
        "home" => (0..count).find(free),
        "end" => (0..count).rfind(free),
        _ if key == next => (1..count).map(|by| (from + by) % count).find(free),
        _ if key == back => (1..count).map(|by| (from + count - by) % count).find(free),
        _ => None,
    }
}

impl RenderOnce for ToggleGroup {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let count = self.items.len();
        let (chosen, choose) = self.chosen.resolve(&self.id, window, cx);
        let kept = window.use_keyed_state((self.id.clone(), "focus"), cx, |_, _| {
            Vec::<FocusHandle>::new()
        });
        let focus = kept.update(cx, |kept, cx| {
            while kept.len() < count {
                kept.push(cx.focus_handle());
            }
            kept.truncate(count);
            kept.clone()
        });
        let can: Vec<bool> = self
            .items
            .iter()
            .map(|item| !self.disabled && !item.disabled)
            .collect();
        // The one place Tab comes to: the toggle that has the keyboard, else a pressed one, else
        // the first.
        let stop = (0..count)
            .find(|ix| focus[*ix].is_focused(window))
            .or_else(|| (0..count).find(|ix| can[*ix] && chosen.contains(&self.items[*ix].value)))
            .or_else(|| (0..count).find(|ix| can[*ix]));

        let axis = match self.orientation {
            ToggleGroupOrientation::Horizontal => Axis::Horizontal,
            ToggleGroupOrientation::Vertical => Axis::Vertical,
        };
        let from_right = axis == Axis::Horizontal && LayoutDirection::global(cx).is_rtl();
        let close = self.spacing <= 0.;
        let last = count.saturating_sub(1);
        let toggles: Vec<AnyElement> = self
            .items
            .into_iter()
            .enumerate()
            .map(|(ix, item)| {
                let (before, after) = (ix > 0, ix < last);
                let joined = Joined {
                    axis: close.then_some(axis),
                    before: if from_right { after } else { before },
                    after: if from_right { before } else { after },
                };
                let (value, choose) = (item.value, choose.clone());
                item.base
                    .variant(self.variant)
                    .size(self.size)
                    .joined(joined)
                    .pressed(chosen.contains(&value))
                    .disabled(!can[ix])
                    .track_focus(&focus[ix])
                    .tab_stop(stop == Some(ix))
                    .on_change(move |_, window, cx| choose(&value, window, cx))
                    .into_any_element()
            })
            .collect();

        let arrows = match axis {
            Axis::Vertical => ["up", "down"],
            Axis::Horizontal if from_right => ["right", "left"],
            Axis::Horizontal => ["left", "right"],
        };
        let corner = match self.size {
            ToggleSize::Sm => tokens::rounded_md(cx).min(gpui_kit::px(10.)),
            _ => tokens::rounded_lg(cx),
        };
        // `flex w-fit flex-row items-center gap-[--spacing(var(--gap))] rounded-lg
        // data-[size=sm]:rounded-[min(var(--radius-md),10px)] data-vertical:flex-col
        // data-vertical:items-stretch`
        dressed(self.base.axis(axis), |base| {
            base.flex()
                .flex_none()
                .gap(rem(self.spacing.max(0.) / 4.))
                .rounded(corner)
                .map(|base| match axis {
                    Axis::Horizontal => base.flex_row_dir(cx).items_center(),
                    Axis::Vertical => base.flex_col().items_stretch(),
                })
        })
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers.modified() {
                return;
            }
            let Some(from) = focus.iter().position(|focus| focus.is_focused(window)) else {
                return;
            };
            if let Some(to) = gone_to(&event.keystroke.key, from, &can, arrows) {
                focus[to].focus(window, cx);
                cx.stop_propagation();
            }
        })
        .children(toggles)
    }
}

/// A toggle of a group. How it looks, how big it is and whether it is pressed is the group's.
///
/// shadcn: `ToggleGroupItem`.
pub struct ToggleGroupItem {
    base: Toggle,
    value: SharedString,
    disabled: bool,
}
part!(ToggleGroupItem);

impl ToggleGroupItem {
    /// An empty one with a value of its own, by which the group knows whether it is pressed.
    pub fn new(value: impl Into<SharedString>) -> Self {
        let value = value.into();
        Self {
            base: Toggle::new(value.clone()),
            value,
            disabled: false,
        }
    }

    /// Its only content.
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.base = self.base.icon(icon);
        self
    }

    /// An icon before its words (`data-icon="inline-start"`).
    pub fn icon_start(mut self, icon: impl Into<Icon>) -> Self {
        self.base = self.base.icon_start(icon);
        self
    }

    /// An icon after its words (`data-icon="inline-end"`).
    pub fn icon_end(mut self, icon: impl Into<Icon>) -> Self {
        self.base = self.base.icon_end(icon);
        self
    }

    /// The name assistive technology reads, for a toggle without words.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.base = self.base.accessibility_label(label);
        self
    }

    /// How it looks under the pointer, over what shadcn gives it there.
    pub fn hover(mut self, style: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self {
        self.base = self.base.hover(style);
        self
    }

    /// It cannot be pressed now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}
