//! `breadcrumb`: the way to where one is.
//!
//! ```ignore
//! Breadcrumb::new().child(
//!     BreadcrumbList::new()
//!         .child(BreadcrumbItem::new().child(
//!             BreadcrumbLink::new("home").on_click(go_home).child("Home"),
//!         ))
//!         .child(BreadcrumbSeparator::new())
//!         .child(BreadcrumbItem::new().child(BreadcrumbPage::new().child("Settings"))),
//! )
//! ```

use gpui_kit::assets::IconName;
use gpui_kit::base::Link as BaseLink;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, RenderOnce, Role, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window, div,
};

use crate::Icon;
use crate::part::{dressed, part};
use crate::tokens::{TEXT_SM, colors, rem};

/// The way to where one is.
///
/// shadcn: `Breadcrumb`.
#[derive(IntoElement)]
pub struct Breadcrumb {
    base: Stateful<Div>,
}
part!(Breadcrumb);

impl Breadcrumb {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div().id("breadcrumb"),
        }
    }

    /// The name assistive technology reads.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.base = self.base.aria_label(label);
        self
    }
}

impl RenderOnce for Breadcrumb {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.base.role(Role::Navigation)
    }
}

/// The places on the way, with a [`BreadcrumbSeparator`] between any two.
///
/// shadcn: `BreadcrumbList`.
#[derive(IntoElement)]
pub struct BreadcrumbList {
    base: Div,
}
part!(BreadcrumbList);

impl BreadcrumbList {
    /// No places.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for BreadcrumbList {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `flex flex-wrap items-center gap-1.5 text-sm wrap-break-word text-muted-foreground`
        dressed(self.base, |base| {
            base.flex()
                .flex_wrap()
                .items_center()
                .gap(rem(0.375))
                .text_size(TEXT_SM.0)
                .line_height(TEXT_SM.1)
                .text_color(colors(cx).muted_foreground)
        })
    }
}

/// A place on the way.
///
/// shadcn: `BreadcrumbItem`.
#[derive(IntoElement)]
pub struct BreadcrumbItem {
    base: Div,
}
part!(BreadcrumbItem);

impl BreadcrumbItem {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for BreadcrumbItem {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `inline-flex items-center gap-1`
        dressed(self.base, |base| base.flex().items_center().gap(rem(0.25)))
    }
}

/// A place one can go back to.
///
/// shadcn: `BreadcrumbLink`.
#[derive(IntoElement)]
pub struct BreadcrumbLink {
    base: BaseLink,
}
part!(BreadcrumbLink);

impl BreadcrumbLink {
    /// A link that leads nowhere yet.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: BaseLink::new(id),
        }
    }

    /// What pressing it does.
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.base = self.base.on_activate(handler);
        self
    }
}

impl RenderOnce for BreadcrumbLink {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = colors(cx).foreground;
        // `transition-colors hover:text-foreground`
        self.base
            .cursor_pointer()
            .hover(move |style| style.text_color(color))
            // A press leaves the keyboard where it is.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
    }
}

/// The place where one is.
///
/// shadcn: `BreadcrumbPage`.
#[derive(IntoElement)]
pub struct BreadcrumbPage {
    base: Div,
}
part!(BreadcrumbPage);

impl BreadcrumbPage {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for BreadcrumbPage {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `font-normal text-foreground`
        dressed(self.base, |base| {
            base.font_weight(FontWeight::NORMAL)
                .text_color(colors(cx).foreground)
        })
    }
}

/// What stands between two places: an arrow, or what it is given.
///
/// shadcn: `BreadcrumbSeparator`.
#[derive(IntoElement)]
pub struct BreadcrumbSeparator {
    base: Div,
    children: Vec<AnyElement>,
}
part!(BreadcrumbSeparator, children);

impl BreadcrumbSeparator {
    /// An arrow to the right.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            children: Vec::new(),
        }
    }
}

impl RenderOnce for BreadcrumbSeparator {
    fn render(mut self, _: &mut Window, _: &mut App) -> impl IntoElement {
        if self.children.is_empty() {
            // `[&>svg]:size-3.5`
            let arrow = Icon::new(IconName::ChevronRight).size(rem(0.875));
            self.children.push(arrow.into_any_element());
        }
        dressed(self.base, |base| base.flex_none()).children(self.children)
    }
}

/// In place of the places that are left out.
///
/// shadcn: `BreadcrumbEllipsis`.
#[derive(IntoElement)]
pub struct BreadcrumbEllipsis {
    base: Div,
}
part!(BreadcrumbEllipsis, styled);

impl BreadcrumbEllipsis {
    /// Three dots.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for BreadcrumbEllipsis {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `flex size-5 items-center justify-center [&>svg]:size-4`
        dressed(self.base, |base| {
            base.flex()
                .size(rem(1.25))
                .flex_none()
                .items_center()
                .justify_center()
        })
        .child(Icon::new(IconName::Ellipsis).size(rem(1.)))
    }
}
