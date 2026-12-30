//! `pagination`: the pages of a long list.
//!
//! ```ignore
//! Pagination::new().accessibility_label("Pages").child(
//!     PaginationContent::new()
//!         .child(PaginationItem::new().child(
//!             PaginationPrevious::new("previous").on_click(back),
//!         ))
//!         .child(PaginationItem::new().child(
//!             PaginationLink::new("one").active(true).label("1").on_click(first),
//!         ))
//!         .child(PaginationItem::new().child(PaginationEllipsis::new())),
//! )
//! ```
//!
//! The words are shadcn's, in English: an application with another language gives its own.

use gpui_kit::assets::IconName;
use gpui_kit::base::{LayoutDirection, LogicalStyledExt as _};
use gpui_kit::{
    App, ClickEvent, Div, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    RenderOnce, Role, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Window,
    div,
};

use crate::Icon;
use crate::button::{Button, ButtonSize, ButtonVariant};
use crate::part::{dressed, part};
use crate::tokens::rem;

/// The pages of a long list.
///
/// shadcn: `Pagination`.
#[derive(IntoElement)]
pub struct Pagination {
    base: Stateful<Div>,
}
part!(Pagination);

impl Pagination {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div().id("pagination"),
        }
    }

    /// The name assistive technology reads.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.base = self.base.aria_label(label);
        self
    }
}

impl RenderOnce for Pagination {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `mx-auto flex w-full justify-center`
        dressed(self.base, |base| base.flex().w_full().justify_center()).role(Role::Navigation)
    }
}

/// The pages in a row.
///
/// shadcn: `PaginationContent`.
#[derive(IntoElement)]
pub struct PaginationContent {
    base: Stateful<Div>,
}
part!(PaginationContent);

impl PaginationContent {
    /// None.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div().id("pages"),
        }
    }
}

impl RenderOnce for PaginationContent {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `flex items-center gap-0.5`
        dressed(self.base, |base| {
            base.flex().flex_row_dir(cx).items_center().gap(rem(0.125))
        })
        .role(Role::List)
    }
}

/// A place in the row: a page, or what leads to the one before or after.
///
/// shadcn: `PaginationItem`.
#[derive(IntoElement)]
pub struct PaginationItem {
    base: Div,
}
part!(PaginationItem);

impl PaginationItem {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for PaginationItem {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        dressed(self.base, |base| base.flex_none())
    }
}

/// What every link of a pagination can do: it is a button.
macro_rules! link {
    ($name:ty) => {
        part!($name);

        impl $name {
            /// The name assistive technology reads, where the words say less than the place does.
            pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
                self.base = self.base.accessibility_label(label);
                self
            }

            /// There is nothing to go to from here.
            pub fn disabled(mut self, disabled: bool) -> Self {
                self.base = self.base.disabled(disabled);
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
    };
}

/// A page.
///
/// shadcn: `PaginationLink`.
#[derive(IntoElement)]
pub struct PaginationLink {
    base: Button,
}
link!(PaginationLink);

impl PaginationLink {
    /// One that is not shown now.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: Button::new(id)
                .variant(ButtonVariant::Ghost)
                .size(ButtonSize::Icon),
        }
    }

    /// Its number, which assistive technology reads too.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.base = self.base.label(label);
        self
    }

    /// It is the one that is shown now.
    pub fn active(mut self, active: bool) -> Self {
        self.base = self.base.variant(if active {
            ButtonVariant::Outline
        } else {
            ButtonVariant::Ghost
        });
        self
    }

    /// How big it is: a square of 28 px, if nothing else is said.
    pub fn size(mut self, size: ButtonSize) -> Self {
        self.base = self.base.size(size);
        self
    }
}

impl RenderOnce for PaginationLink {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.base
    }
}

/// `button` with the arrow it has on the web: at its start for the page before, at its end for the
/// page after. `cn-rtl-flip` turns it where the interface reads from the right.
fn with_arrow(button: Button, text: SharedString, back: bool, cx: &App) -> Button {
    let button = button.children((!text.is_empty()).then_some(text));
    // `pl-1.5!`, `pr-1.5!`
    let near = rem(0.375);
    if back != LayoutDirection::global(cx).is_rtl() {
        dressed(button, |button| button.pl(near)).icon_start(IconName::ChevronLeft)
    } else {
        dressed(button, |button| button.pr(near)).icon_end(IconName::ChevronRight)
    }
}

/// The page before.
///
/// shadcn: `PaginationPrevious`.
#[derive(IntoElement)]
pub struct PaginationPrevious {
    base: Button,
    text: SharedString,
}
link!(PaginationPrevious);

impl PaginationPrevious {
    /// An arrow with shadcn's word beside it.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: Button::new(id)
                .variant(ButtonVariant::Ghost)
                .accessibility_label("Go to previous page"),
            text: "Previous".into(),
        }
    }

    /// The word beside the arrow: "Previous", unless said in another language. With an empty one the
    /// arrow stands alone.
    pub fn text(mut self, text: impl Into<SharedString>) -> Self {
        self.text = text.into();
        self
    }
}

impl RenderOnce for PaginationPrevious {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        with_arrow(self.base, self.text, true, cx)
    }
}

/// The page after.
///
/// shadcn: `PaginationNext`.
#[derive(IntoElement)]
pub struct PaginationNext {
    base: Button,
    text: SharedString,
}
link!(PaginationNext);

impl PaginationNext {
    /// An arrow with shadcn's word beside it.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: Button::new(id)
                .variant(ButtonVariant::Ghost)
                .accessibility_label("Go to next page"),
            text: "Next".into(),
        }
    }

    /// The word beside the arrow: "Next", unless said in another language. With an empty one the
    /// arrow stands alone.
    pub fn text(mut self, text: impl Into<SharedString>) -> Self {
        self.text = text.into();
        self
    }
}

impl RenderOnce for PaginationNext {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        with_arrow(self.base, self.text, false, cx)
    }
}

/// Pages that are left out.
///
/// shadcn: `PaginationEllipsis`.
#[derive(IntoElement)]
pub struct PaginationEllipsis {
    base: Div,
}
part!(PaginationEllipsis, styled);

impl PaginationEllipsis {
    /// Three dots.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for PaginationEllipsis {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `flex size-8 items-center justify-center [&_svg:not([class*='size-'])]:size-4`
        dressed(self.base, |base| {
            base.flex()
                .flex_none()
                .size(rem(2.))
                .items_center()
                .justify_center()
        })
        .child(Icon::new(IconName::Ellipsis))
    }
}
