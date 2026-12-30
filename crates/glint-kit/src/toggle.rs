//! `toggle`.
//!
//! ```ignore
//! Toggle::new("match-case")
//!     .size(ToggleSize::Sm)
//!     .pressed(self.match_case)
//!     .icon(IconName::CaseSensitive)
//!     .accessibility_label("Match Case")
//! ```
//!
//! The press, ↵ and Space are gpui-base's. A press leaves the keyboard where it is, as a button's
//! does: what is typed in a field goes on under a filter that was turned.

use gpui_kit::base::StyledExt as _;
use gpui_kit::base::Toggle as BaseToggle;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Edges, ElementId, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement,
    StyleRefinement, Styled as _, Window, px,
};
use smallvec::SmallVec;

use crate::Icon;
use crate::button::Joined;
use crate::part::{dressed, part};
use crate::tokens::{self, Outline, TEXT_SM, colors, focus_ring_of, rem};

/// What a toggle looks like.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToggleVariant {
    /// Nothing until the pointer comes or it is on.
    #[default]
    Default,
    /// A border.
    Outline,
}

/// How big a toggle is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToggleSize {
    /// 28 px high.
    #[default]
    Default,
    /// 24.5 px high.
    Sm,
    /// 31.5 px high.
    Lg,
}

/// A button that stays pressed.
///
/// shadcn: `Toggle`.
#[derive(IntoElement)]
pub struct Toggle {
    base: BaseToggle,
    variant: ToggleVariant,
    size: ToggleSize,
    icon: Option<Icon>,
    icon_start: Option<Icon>,
    icon_end: Option<Icon>,
    children: SmallVec<[AnyElement; 1]>,
    pressed: bool,
    disabled: bool,
    invalid: bool,
    hover: StyleRefinement,
    joined: Joined,
}
part!(Toggle, children);
impl StatefulInteractiveElement for Toggle {}

impl Toggle {
    /// A toggle with nothing in it.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: BaseToggle::new(id),
            variant: ToggleVariant::Default,
            size: ToggleSize::Default,
            icon: None,
            icon_start: None,
            icon_end: None,
            children: SmallVec::new(),
            pressed: false,
            disabled: false,
            invalid: false,
            hover: StyleRefinement::default(),
            joined: Joined::default(),
        }
    }

    /// What it looks like.
    pub fn variant(mut self, variant: ToggleVariant) -> Self {
        self.variant = variant;
        self
    }

    /// `outline`.
    pub fn outline(self) -> Self {
        self.variant(ToggleVariant::Outline)
    }

    /// How big it is.
    pub fn size(mut self, size: ToggleSize) -> Self {
        self.size = size;
        self
    }

    /// Whether it is on.
    pub fn pressed(mut self, pressed: bool) -> Self {
        self.pressed = pressed;
        self.base = self.base.pressed(pressed);
        self
    }

    /// It cannot be pressed now.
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

    /// Its only content.
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// An icon before its words (`data-icon="inline-start"`).
    pub fn icon_start(mut self, icon: impl Into<Icon>) -> Self {
        self.icon_start = Some(icon.into());
        self
    }

    /// An icon after its words (`data-icon="inline-end"`).
    pub fn icon_end(mut self, icon: impl Into<Icon>) -> Self {
        self.icon_end = Some(icon.into());
        self
    }

    /// How it looks under the pointer, over what shadcn gives it there.
    pub fn hover(mut self, style: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self {
        // GPUI takes one hover style for an element, and this one has its own.
        self.hover = style(self.hover);
        self
    }

    /// Its place in a group whose toggles stand against each other.
    pub(crate) fn joined(mut self, joined: Joined) -> Self {
        self.joined = joined;
        self
    }

    /// The name assistive technology reads, for a toggle without words.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.base = self.base.accessibility_label(label);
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

    /// What pressing it does: it is given whether the toggle is to be on.
    pub fn on_change(mut self, handler: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.base = self
            .base
            .on_change(move |on, _, window, cx| handler(&on, window, cx));
        self
    }
}

impl RenderOnce for Toggle {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx).clone();
        // `[&_svg:not([class*='size-'])]:size-4`, `size-3.5`
        let icon = match self.size {
            ToggleSize::Sm => rem(0.875),
            _ => rem(1.),
        };
        // `h-8 min-w-8`, `h-7 min-w-7`, `h-9 min-w-9`
        let height = match self.size {
            ToggleSize::Default => rem(2.),
            ToggleSize::Sm => rem(1.75),
            ToggleSize::Lg => rem(2.25),
        };
        // `rounded-lg`, `rounded-[min(var(--radius-md),12px)]`
        // In a group without room between them they are square, and the ends of the group are
        // `rounded-l-lg` and `rounded-r-lg` in every size.
        let joined = self.joined.axis.is_some();
        let corner = match self.size {
            ToggleSize::Sm if !joined => tokens::rounded_md(cx).min(px(12.)),
            _ => tokens::rounded_lg(cx),
        };
        // `text-sm`, `text-[0.8rem]`
        let (text, line) = match self.size {
            ToggleSize::Sm => (rem(0.8), rem(1.2)),
            _ => TEXT_SM,
        };
        // `px-2.5`, and on the side of an icon `pl-2`, `pl-1.5`; without room between them `px-2`
        // and `pl-1.5`
        let beside_icon = match self.size {
            _ if joined => rem(0.375),
            ToggleSize::Sm => rem(0.375),
            _ => rem(0.5),
        };
        let sides = if joined { rem(0.5) } else { rem(0.625) };
        let pad = |icon: bool| if icon { beside_icon } else { sides };
        let (start, end) = (self.icon_start.is_some(), self.icon_end.is_some());
        let outlined = self.variant == ToggleVariant::Outline;
        // `border border-input`, `aria-invalid:border-destructive`
        let border = if self.invalid { c.destructive } else { c.input };
        let mut outline = self.joined.outline(corner);
        if !outlined {
            outline.borders = Edges::default();
        }
        let Outline { corners, borders } = outline;
        let own_hover = self.hover;
        // `inline-flex items-center justify-center gap-1 text-sm font-medium whitespace-nowrap`
        dressed(self.base, |toggle| {
            toggle
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .gap(rem(0.25))
                .h(height)
                .min_w(height)
                .pl(pad(start))
                .pr(pad(end))
                .rounded_tl(corners.top_left)
                .rounded_tr(corners.top_right)
                .rounded_br(corners.bottom_right)
                .rounded_bl(corners.bottom_left)
                .text_size(text)
                .line_height(line)
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .when(outlined, |toggle| {
                    toggle
                        .border_t(borders.top)
                        .border_r(borders.right)
                        .border_b(borders.bottom)
                        .border_l(borders.left)
                        .border_color(border)
                })
                // `aria-pressed:bg-muted`
                .when(self.pressed, |toggle| toggle.bg(c.muted))
                .when(self.disabled, |toggle| toggle.opacity(0.5))
        })
        .on_any_mouse_down(|_, window, _| window.prevent_default())
        // `hover:bg-muted hover:text-foreground`
        .when(!self.disabled, |toggle| {
            toggle.hover(move |toggle| {
                toggle
                    .bg(c.muted)
                    .text_color(c.foreground)
                    .refine_style(&own_hover)
            })
        })
        .children(self.icon_start.map(|it| it.size_unless_set(icon)))
        .children(self.icon.map(|it| it.size_unless_set(icon)))
        .children(self.children)
        .children(self.icon_end.map(|it| it.size_unless_set(icon)))
        // `focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50`
        .map(|toggle| {
            let ring = vec![(px(3.), c.ring.opacity(0.5))];
            focus_ring_of(toggle, outline, ring, cx, |style| {
                style.border_color(c.ring)
            })
        })
    }
}
