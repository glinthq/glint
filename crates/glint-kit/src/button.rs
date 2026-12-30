//! `button`.
//!
//! ```ignore
//! Button::new("save").child("Save").on_click(save)
//! Button::new("close")
//!     .variant(ButtonVariant::Ghost)
//!     .size(ButtonSize::IconSm)
//!     .icon(IconName::X)
//!     .accessibility_label("Close")
//! ```
//!
//! The press, ↵ and Space are gpui-base's. A press leaves the keyboard where it is, as the
//! buttons of a desktop do; Tab gives it to the button.

use gpui_kit::assets::IconName;
use gpui_kit::base::{Button as BaseButton, Selectable, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Axis, ClickEvent, DefiniteLength, ElementId, FocusHandle, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, Length, ParentElement as _, Pixels, RenderOnce,
    SharedString, StatefulInteractiveElement, StyleRefinement, Styled as _, Window, div, px,
    transparent_black,
};
use smallvec::SmallVec;

use crate::Icon;
use crate::part::{dressed, part};
use crate::spinner::Spinner;
use crate::tokens::{self, Outline, TEXT_SM, TEXT_XS, colors, focus_ring_of, rem};

/// The key context of a button that has the keyboard. ↵ and Space press it: a binding of these
/// keys for what is around it leaves it out with `!Button`.
pub const KEY_CONTEXT: &str = "Button";

/// The group of a button, which its fill follows the pointer by.
const GROUP: &str = "button";

/// What a button looks like.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonVariant {
    /// Filled with the accent: the one action a place is for.
    #[default]
    Default,
    /// A border.
    Outline,
    /// Filled with gray.
    Secondary,
    /// Nothing until the pointer comes.
    Ghost,
    /// Red: what cannot be taken back.
    Destructive,
    /// A link's words.
    Link,
}

/// How big a button is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonSize {
    /// 28 px high.
    #[default]
    Default,
    /// 21 px high.
    Xs,
    /// 24.5 px high.
    Sm,
    /// 31.5 px high.
    Lg,
    /// A square of 28 px for an icon.
    Icon,
    /// A square of 21 px.
    IconXs,
    /// A square of 24.5 px.
    IconSm,
    /// A square of 31.5 px.
    IconLg,
}

impl ButtonSize {
    /// `h-8`, `h-6`, `h-7`, `h-9`.
    pub(crate) fn height(self) -> Pixels {
        match self {
            Self::Default | Self::Icon => rem(2.),
            Self::Xs | Self::IconXs => rem(1.5),
            Self::Sm | Self::IconSm => rem(1.75),
            Self::Lg | Self::IconLg => rem(2.25),
        }
    }

    fn is_square(self) -> bool {
        matches!(
            self,
            Self::Icon | Self::IconXs | Self::IconSm | Self::IconLg
        )
    }

    /// `size-4`; `[&_svg:not([class*='size-'])]:size-3`; `size-3.5`.
    fn icon(self) -> Pixels {
        match self {
            Self::Xs | Self::IconXs => rem(0.75),
            Self::Sm => rem(0.875),
            _ => rem(1.),
        }
    }

    /// `rounded-lg`; `rounded-[min(var(--radius-md),10px)]`; `…12px`.
    pub(crate) fn corner(self, cx: &App) -> Pixels {
        match self {
            Self::Xs | Self::IconXs => tokens::rounded_md(cx).min(px(10.)),
            Self::Sm | Self::IconSm => tokens::rounded_md(cx).min(px(12.)),
            _ => tokens::rounded_lg(cx),
        }
    }
}

/// A variant's colors.
struct Look {
    fill: Hsla,
    /// Under the pointer, and while what it opens is open.
    hover: Hsla,
    open: Hsla,
    border: Hsla,
    text: Option<Hsla>,
    hover_text: Option<Hsla>,
}

impl ButtonVariant {
    fn look(self, cx: &App) -> Look {
        let c = colors(cx);
        let dark = tokens::is_dark(cx);
        let none = transparent_black();
        match self {
            // `bg-primary text-primary-foreground hover:bg-primary/80`
            Self::Default => Look {
                fill: c.primary,
                hover: c.primary.opacity(0.8),
                open: c.primary,
                border: none,
                text: Some(c.primary_foreground),
                hover_text: None,
            },
            // `border-border bg-background hover:bg-muted hover:text-foreground
            // aria-expanded:bg-muted dark:border-input dark:bg-input/30 dark:hover:bg-input/50`
            Self::Outline => Look {
                fill: if dark {
                    c.input.opacity(0.3)
                } else {
                    c.background
                },
                hover: if dark { c.input.opacity(0.5) } else { c.muted },
                // `dark:bg-input/30` holds against `aria-expanded:bg-muted`.
                open: if dark { c.input.opacity(0.3) } else { c.muted },
                border: if dark { c.input } else { c.border },
                text: None,
                hover_text: Some(c.foreground),
            },
            // `bg-secondary text-secondary-foreground
            // hover:bg-[color-mix(in_oklch,var(--secondary),var(--foreground)_5%)]`
            Self::Secondary => Look {
                fill: c.secondary,
                hover: tokens::mixed(c.secondary, c.foreground, 0.05),
                open: c.secondary,
                border: none,
                text: Some(c.secondary_foreground),
                hover_text: None,
            },
            // `hover:bg-muted hover:text-foreground aria-expanded:bg-muted
            // dark:hover:bg-muted/50`
            Self::Ghost => Look {
                fill: none,
                hover: if dark { c.muted.opacity(0.5) } else { c.muted },
                open: c.muted,
                border: none,
                text: None,
                hover_text: Some(c.foreground),
            },
            // `bg-destructive/10 text-destructive hover:bg-destructive/20
            // dark:bg-destructive/20 dark:hover:bg-destructive/30`
            Self::Destructive => {
                let at = if dark { 0.2 } else { 0.1 };
                Look {
                    fill: c.destructive.opacity(at),
                    hover: c.destructive.opacity(at + 0.1),
                    open: c.destructive.opacity(at),
                    border: none,
                    text: Some(c.destructive),
                    hover_text: None,
                }
            }
            // `text-primary underline-offset-4 hover:underline`
            Self::Link => Look {
                fill: none,
                hover: none,
                open: none,
                border: none,
                text: Some(c.primary),
                hover_text: None,
            },
        }
    }
}

/// Which sides of a control stand against another one in a group: there it has no corners, and one
/// border for the two.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Joined {
    pub(crate) axis: Option<Axis>,
    /// Something is before it.
    pub(crate) before: bool,
    /// Something is after it.
    pub(crate) after: bool,
}

impl Joined {
    /// `rounded-r-none`, `rounded-l-none border-l-0`, and the same down a column.
    pub(crate) fn outline(self, corner: Pixels) -> Outline {
        let mut outline = Outline::from(corner);
        let (before, after) = (self.before, self.after);
        let corners = &mut outline.corners;
        match self.axis {
            Some(Axis::Horizontal) => {
                if before {
                    (corners.top_left, corners.bottom_left) = (px(0.), px(0.));
                    outline.borders.left = px(0.);
                }
                if after {
                    (corners.top_right, corners.bottom_right) = (px(0.), px(0.));
                }
            }
            Some(Axis::Vertical) => {
                if before {
                    (corners.top_left, corners.top_right) = (px(0.), px(0.));
                    outline.borders.top = px(0.);
                }
                if after {
                    (corners.bottom_left, corners.bottom_right) = (px(0.), px(0.));
                }
            }
            None => {}
        }
        outline
    }
}

/// A button.
///
/// shadcn: `Button`.
#[derive(IntoElement)]
pub struct Button {
    base: BaseButton,
    variant: ButtonVariant,
    size: ButtonSize,
    icon_start: Option<Icon>,
    icon_end: Option<Icon>,
    children: SmallVec<[AnyElement; 1]>,
    disabled: bool,
    loading: bool,
    open: bool,
    invalid: bool,
    hover: StyleRefinement,
    colors: Option<Colors>,
    joined: Joined,
    fills_border: bool,
    ringless: bool,
}

/// Colors a button is given in place of its variant's.
#[derive(Clone, Copy)]
struct Colors {
    fill: Hsla,
    hover: Hsla,
    text: Hsla,
}
part!(Button, children);
impl StatefulInteractiveElement for Button {}

impl Button {
    /// A button with nothing in it.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self::on(BaseButton::new(id))
    }

    /// The look on a button of gpui-base's that already does something.
    pub(crate) fn on(base: BaseButton) -> Self {
        Self {
            base,
            variant: ButtonVariant::Default,
            size: ButtonSize::Default,
            icon_start: None,
            icon_end: None,
            children: SmallVec::new(),
            disabled: false,
            loading: false,
            open: false,
            invalid: false,
            hover: StyleRefinement::default(),
            colors: None,
            joined: Joined::default(),
            fills_border: false,
            ringless: false,
        }
    }

    /// What it looks like.
    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    /// How big it is.
    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    /// `default`: the one action a place is for.
    pub fn primary(self) -> Self {
        self.variant(ButtonVariant::Default)
    }

    /// `outline`.
    pub fn outline(self) -> Self {
        self.variant(ButtonVariant::Outline)
    }

    /// `secondary`.
    pub fn secondary(self) -> Self {
        self.variant(ButtonVariant::Secondary)
    }

    /// `ghost`.
    pub fn ghost(self) -> Self {
        self.variant(ButtonVariant::Ghost)
    }

    /// `destructive`.
    pub fn danger(self) -> Self {
        self.variant(ButtonVariant::Destructive)
    }

    /// `link`.
    pub fn link(self) -> Self {
        self.variant(ButtonVariant::Link)
    }

    /// `sm`.
    pub fn small(self) -> Self {
        self.size(ButtonSize::Sm)
    }

    /// `xs`.
    pub fn xsmall(self) -> Self {
        self.size(ButtonSize::Xs)
    }

    /// `lg`.
    pub fn large(self) -> Self {
        self.size(ButtonSize::Lg)
    }

    /// Its words, which assistive technology reads too.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        let label = label.into();
        // In a button that is held to a width the words give way, and not the icon after them.
        let words = div().min_w_0().truncate().child(label.clone());
        self.children.push(words.into_any_element());
        self.accessibility_label(label)
    }

    /// What it does goes on: a wheel turns before its words, and it cannot be pressed.
    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    /// Its only content, for a square size.
    pub fn icon(self, icon: impl Into<Icon>) -> Self {
        self.icon_start(icon)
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

    /// A chevron after its words: it opens a menu.
    pub fn dropdown_caret(self, caret: bool) -> Self {
        if caret {
            self.icon_end(IconName::ChevronDown)
        } else {
            self
        }
    }

    /// It cannot be pressed now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// What it opens is open (`aria-expanded`).
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// What it holds was refused (`aria-invalid`).
    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    /// How it looks under the pointer, over what shadcn gives it there.
    pub fn hover(mut self, style: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self {
        // GPUI takes one hover style for an element, and this one has its own.
        self.hover = style(self.hover);
        self
    }

    /// Colors of its own, for what no variant has (`bg-foreground text-background
    /// hover:bg-foreground/80`): its fill, the fill under the pointer and what is on them.
    pub fn colors(mut self, fill: Hsla, hover: Hsla, text: Hsla) -> Self {
        self.colors = Some(Colors { fill, hover, text });
        self
    }

    /// Its place in a group.
    pub(crate) fn joined(mut self, joined: Joined) -> Self {
        self.joined = joined;
        self
    }

    /// Its fill goes under its border too, as without `bg-clip-padding`.
    pub(crate) fn fills_border(mut self) -> Self {
        self.fills_border = true;
        self
    }

    /// What it is in draws the keyboard's ring: over what stands beside it.
    pub(crate) fn ringless(mut self) -> Self {
        self.ringless = true;
        self
    }

    /// The name assistive technology reads, for a button without words.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.base = self.base.accessibility_label(label);
        self
    }

    /// Whether Tab comes to it.
    pub fn tab_stop(mut self, tab_stop: bool) -> Self {
        self.base = self.base.tab_stop(tab_stop);
        self
    }

    /// The focus the caller keeps, in place of the button's own.
    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.base = self.base.track_focus(focus);
        self
    }

    /// What pressing it does.
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.base = self.base.on_click(handler);
        self
    }
}

impl Selectable for Button {
    fn selected(self, selected: bool) -> Self {
        self.open(selected)
    }

    fn is_selected(&self) -> bool {
        self.open
    }
}

/// `translate-y-px`: a pressed button is 1 px lower than its owner's `top` and `bottom` say. GPUI
/// has no translation, and one that stands by its `bottom` would go to the top with a `top` of 1.
fn pressed(top: Option<Length>, bottom: Option<Length>, rem: Pixels) -> Edge {
    let by = |edge: Option<Length>, by: Pixels| match edge {
        Some(Length::Definite(DefiniteLength::Absolute(length))) => {
            Some((length.to_pixels(rem) + by).into())
        }
        other => other,
    };
    match (by(top, px(1.)), by(bottom, px(-1.))) {
        (None, None) => (Some(px(1.).into()), None),
        both => both,
    }
}

/// A `top` and a `bottom`.
type Edge = (Option<Length>, Option<Length>);

impl RenderOnce for Button {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.disabled |= self.loading;
        let c = colors(cx).clone();
        let dark = tokens::is_dark(cx);
        let mut look = self.variant.look(cx);
        if let Some(own) = self.colors {
            look = Look {
                fill: own.fill,
                hover: own.hover,
                open: own.hover,
                border: transparent_black(),
                text: Some(own.text),
                hover_text: None,
            };
        }
        let mut outline = self.joined.outline(self.size.corner(cx));
        let own = self.base.style().border_widths.left;
        let width = if own == Some(px(0.).into()) {
            px(0.)
        } else {
            px(1.)
        };
        // Corners it was given: its fill and its ring follow them.
        let own = &self.base.style().corner_radii;
        for (corner, own) in [
            (&mut outline.corners.top_left, own.top_left),
            (&mut outline.corners.top_right, own.top_right),
            (&mut outline.corners.bottom_right, own.bottom_right),
            (&mut outline.corners.bottom_left, own.bottom_left),
        ] {
            if let Some(own) = own {
                *corner = own.to_pixels(window.rem_size());
            }
        }
        let (corners, borders) = (outline.corners, outline.borders);
        let icon = self.size.icon();
        let (text, line) = match self.size {
            ButtonSize::Xs => TEXT_XS,
            // `text-[0.8rem]`
            ButtonSize::Sm => (rem(0.8), rem(1.2)),
            _ => TEXT_SM,
        };
        // `px-2.5`, `px-2`, and on the side of an icon `pl-2`, `pl-1.5`
        let (pad, beside_icon) = match self.size {
            ButtonSize::Xs => (rem(0.5), rem(0.375)),
            ButtonSize::Sm => (rem(0.625), rem(0.375)),
            _ => (rem(0.625), rem(0.5)),
        };
        let gap = match self.size {
            ButtonSize::Xs | ButtonSize::Sm => rem(0.25),
            _ => rem(0.375),
        };
        let (start, end) = (
            self.icon_start.is_some() || self.loading,
            self.icon_end.is_some(),
        );
        let square = self.size.is_square();
        let fill = if self.open { look.open } else { look.fill };
        // The one variant whose fill is far from the page's color: over half of any other the words
        // look as they do in the browser.
        let full = self.variant == ButtonVariant::Default;
        let fill = if self.disabled && full {
            fill.opacity(0.5)
        } else {
            fill
        };
        let hover_fill = look.hover;
        let link = self.variant == ButtonVariant::Link;
        let (refused_border, refused) = tokens::refused(cx);
        let border = if self.invalid {
            refused_border
        } else {
            look.border
        };
        // `focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50`, and of a
        // red one `border-destructive/40 ring-destructive/20 dark:ring-destructive/40`
        let (ring, ring_border) = if self.variant == ButtonVariant::Destructive {
            (refused, c.destructive.opacity(0.4))
        } else if dark && self.variant == ButtonVariant::Outline {
            // `dark:border-input`
            (c.ring.opacity(0.5), c.input)
        } else {
            (c.ring.opacity(0.5), c.ring)
        };
        let own_hover = self.hover;
        let own = &self.base.style().inset;
        let lower = pressed(own.top, own.bottom, window.rem_size());

        // `inline-flex shrink-0 items-center justify-center rounded-lg border
        // border-transparent text-sm font-medium whitespace-nowrap`
        dressed(self.base, |button| {
            button
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded_tl(corners.top_left)
                .rounded_tr(corners.top_right)
                .rounded_br(corners.bottom_right)
                .rounded_bl(corners.bottom_left)
                .border_t(borders.top)
                .border_r(borders.right)
                .border_b(borders.bottom)
                .border_l(borders.left)
                .border_color(border)
                .h(self.size.height())
                .text_size(text)
                .line_height(line)
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .map(|button| {
                    if square {
                        button.w(self.size.height())
                    } else {
                        button
                            .gap(gap)
                            .pl(if start { beside_icon } else { pad })
                            .pr(if end { beside_icon } else { pad })
                    }
                })
                .when_some(
                    look.text.or(self.open.then_some(c.foreground)),
                    |button, color| button.text_color(color),
                )
                // `disabled:opacity-50`. GPUI has no opacity of a group: it lays half of the words
                // over half of the fill, and white ones on a black fill in light are lost. On a
                // full fill the words are therefore mixed with the page, as the browser shows them.
                .map(|button| match (self.disabled, look.text) {
                    (true, Some(text)) if full => {
                        button.text_color(tokens::mixed(text, c.background, 0.5))
                    }
                    (true, _) => button.opacity(0.5),
                    _ => button,
                })
        })
        .group(GROUP)
        .key_context(KEY_CONTEXT)
        .disabled(self.disabled)
        // `aria-expanded`
        .selected(self.open)
        .on_any_mouse_down(|_, window, _| window.prevent_default())
        .when(!self.disabled, |button| {
            button
                .hover(move |mut button| {
                    if let Some(color) = look.hover_text {
                        button = button.text_color(color);
                    }
                    if link {
                        button = button.underline();
                    }
                    button.refine_style(&own_hover)
                })
                // `active:not-aria-[haspopup]:translate-y-px`
                .active(move |mut button| {
                    (button.inset.top, button.inset.bottom) = lower;
                    button
                })
        })
        // `bg-clip-padding`: the fill ends where the border starts.
        .when(fill.a > 0. || hover_fill.a > 0., |button| {
            let (beyond, cut) = if self.fills_border {
                (width, px(0.))
            } else {
                (px(0.), width)
            };
            let inside = corners.map(|corner| (*corner - cut).max(px(0.)));
            button.child(
                div()
                    .absolute()
                    .inset(-beyond)
                    .rounded_tl(inside.top_left)
                    .rounded_tr(inside.top_right)
                    .rounded_br(inside.bottom_right)
                    .rounded_bl(inside.bottom_left)
                    .bg(fill)
                    .when(!self.disabled, |ground| {
                        ground.group_hover(GROUP, move |ground| ground.bg(hover_fill))
                    }),
            )
        })
        // `<Spinner data-icon="inline-start" />`, in the place of its icon.
        .when(self.loading, |button| {
            button.child(Spinner::new().size(icon))
        })
        .children(
            self.icon_start
                .filter(|_| !self.loading)
                .map(|it| it.size_unless_set(icon)),
        )
        .children(self.children)
        .children(self.icon_end.map(|it| it.size_unless_set(icon)))
        // `aria-invalid:ring-3 aria-invalid:ring-destructive/20 dark:…/40`
        .when(self.invalid, |button| {
            button.child(tokens::ring_line(px(3.), refused, outline))
        })
        .when(!self.ringless, |button| {
            focus_ring_of(button, outline, vec![(px(3.), ring)], cx, move |style| {
                style.border_color(ring_border)
            })
        })
    }
}
