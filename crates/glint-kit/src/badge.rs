//! `badge`.
//!
//! ```ignore
//! Badge::new().secondary().child("beta")
//! Badge::new().tint(theme(cx).status.warning).child("3 warnings")
//! ```

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, ElementId, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, RenderOnce, Role, StatefulInteractiveElement as _,
    Styled as _, Window, div, px, transparent_black,
};
use smallvec::SmallVec;

use crate::Icon;
use crate::part::{dressed, part};
use crate::tokens::{self, TEXT_XS, colors, focus_ring_of, rem};

/// What a badge looks like.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BadgeVariant {
    /// Filled with the accent.
    #[default]
    Default,
    /// Filled with gray.
    Secondary,
    /// Red.
    Destructive,
    /// A border.
    Outline,
    /// Nothing around its words.
    Ghost,
    /// A link's words.
    Link,
}

type Press = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A word or a number about what it stands beside.
///
/// shadcn: `Badge`.
#[derive(IntoElement)]
pub struct Badge {
    base: Div,
    variant: BadgeVariant,
    tint: Option<Hsla>,
    icon_start: Option<Icon>,
    icon_end: Option<Icon>,
    children: SmallVec<[AnyElement; 1]>,
    invalid: bool,
    press: Option<(ElementId, Press)>,
}
part!(Badge, children);

impl Badge {
    /// A badge with nothing in it.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            variant: BadgeVariant::Default,
            tint: None,
            icon_start: None,
            icon_end: None,
            children: SmallVec::new(),
            invalid: false,
            press: None,
        }
    }

    /// What it looks like.
    pub fn variant(mut self, variant: BadgeVariant) -> Self {
        self.variant = variant;
        self
    }

    /// `secondary`.
    pub fn secondary(self) -> Self {
        self.variant(BadgeVariant::Secondary)
    }

    /// `outline`.
    pub fn outline(self) -> Self {
        self.variant(BadgeVariant::Outline)
    }

    /// `destructive`.
    pub fn danger(self) -> Self {
        self.variant(BadgeVariant::Destructive)
    }

    /// `destructive` in a color of its own, a state's: its words, over a little of it.
    pub fn tint(mut self, color: Hsla) -> Self {
        self.tint = Some(color);
        self.variant(BadgeVariant::Destructive)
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

    /// What it says was refused (`aria-invalid`).
    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    /// It is a link (`render={<a />}`): what pressing it does.
    pub fn on_click(
        mut self,
        id: impl Into<ElementId>,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.press = Some((id.into(), Box::new(handler)));
        self
    }
}

impl RenderOnce for Badge {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx).clone();
        let dark = tokens::is_dark(cx);
        let none = transparent_black();
        let destructive = self.tint.unwrap_or(c.destructive);
        let pressed = self.press.is_some();
        // The fill, the words, the border; under the pointer the fill and the words.
        let (fill, text, border, hover, hover_text) = match self.variant {
            // `bg-primary text-primary-foreground [a]:hover:bg-primary/80`
            BadgeVariant::Default => (
                c.primary,
                Some(c.primary_foreground),
                none,
                c.primary.opacity(0.8),
                None,
            ),
            // `bg-secondary text-secondary-foreground [a]:hover:bg-secondary/80`
            BadgeVariant::Secondary => (
                c.secondary,
                Some(c.secondary_foreground),
                none,
                c.secondary.opacity(0.8),
                None,
            ),
            // `bg-destructive/10 text-destructive dark:bg-destructive/20
            // [a]:hover:bg-destructive/20`
            BadgeVariant::Destructive => (
                destructive.opacity(if dark { 0.2 } else { 0.1 }),
                Some(destructive),
                none,
                destructive.opacity(0.2),
                None,
            ),
            // `border-border text-foreground [a]:hover:bg-muted
            // [a]:hover:text-muted-foreground`
            BadgeVariant::Outline => (
                none,
                Some(c.foreground),
                c.border,
                c.muted,
                Some(c.muted_foreground),
            ),
            // `hover:bg-muted hover:text-muted-foreground dark:hover:bg-muted/50`
            BadgeVariant::Ghost => (
                none,
                None,
                none,
                c.muted.opacity(if dark { 0.5 } else { 1. }),
                Some(c.muted_foreground),
            ),
            // `text-primary underline-offset-4 hover:underline`
            BadgeVariant::Link => (none, Some(c.primary), none, none, None),
        };
        // `aria-invalid:border-destructive`
        let border = if self.invalid { c.destructive } else { border };
        let link = self.variant == BadgeVariant::Link;
        let hovers = pressed || self.variant == BadgeVariant::Ghost || link;
        // `h-5 rounded-4xl`
        let height = rem(1.25);
        let corner = height / 2.;
        let (size, line) = TEXT_XS;
        // `px-2`, and on the side of an icon `pl-1.5`, `pr-1.5`
        let pad = |icon: bool| rem(if icon { 0.375 } else { 0.5 });
        let (start, end) = (self.icon_start.is_some(), self.icon_end.is_some());
        // `[&>svg]:size-3!`
        let icon = |icon: Icon| icon.size(rem(0.75));
        // `inline-flex w-fit shrink-0 items-center justify-center gap-1 overflow-hidden border
        // border-transparent text-xs font-medium whitespace-nowrap`
        let badge = dressed(self.base, |badge| {
            badge
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .gap(rem(0.25))
                .h(height)
                .pl(pad(start))
                .pr(pad(end))
                .rounded(corner)
                .border_1()
                .border_color(border)
                .bg(fill)
                .text_size(size)
                .line_height(line)
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .when_some(text, |badge, color| badge.text_color(color))
        })
        .when(hovers, |badge| {
            badge.hover(move |badge| {
                let badge = if link {
                    badge.underline()
                } else {
                    badge.bg(hover)
                };
                match hover_text {
                    Some(color) => badge.text_color(color),
                    None => badge,
                }
            })
        })
        .children(self.icon_start.map(icon))
        .children(self.children)
        .children(self.icon_end.map(icon));
        let Some((id, press)) = self.press else {
            return badge.into_any_element();
        };
        let focus = window
            .use_keyed_state(id.clone(), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        // `focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50`, and of
        // a red one `ring-destructive/20 dark:ring-destructive/40`; the outline is the browser's.
        let soft = c.ring.opacity(0.5);
        let ring = if self.variant == BadgeVariant::Destructive {
            destructive.opacity(if dark { 0.4 } else { 0.2 })
        } else {
            soft
        };
        let badge = badge
            .id(id)
            .role(Role::Link)
            .track_focus(&focus.tab_stop(true))
            .on_click(press);
        let lines = vec![(px(3.), ring), (px(1.), soft)];
        focus_ring_of(badge, corner, lines, cx, |style| style.border_color(c.ring))
            .into_any_element()
    }
}
