//! `dropdown-menu`: a menu that a button opens.
//!
//! ```ignore
//! use glint_kit::dropdown_menu::DropdownMenu as _;
//! Button::new("more").dropdown_menu(|menu, _, _| {
//!     menu.item(PopupMenuItem::new("Rename").on_click(rename))
//! })
//! ```
//!
//! Ported from gpui-component 0.13.0 (`menu/dropdown_menu.rs`), Apache-2.0, Copyright
//! Longbridge: a menu is made as it opens and dropped as it closes. Opening it, its place and
//! the focus are gpui-base's `Popover`.

use std::rc::Rc;

use gpui_kit::base::{Popover, Selectable};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Anchor, App, Context, DismissEvent, ElementId, Entity, Focusable as _, InteractiveElement,
    IntoElement, Pixels, RenderOnce, SharedString, Styled, Window, px,
};

pub use crate::menu::{
    MenuContent, MenuItem, MenuItemVariant, MenuLabel, MenuSeparator, MenuShortcut, PopupMenu,
    PopupMenuItem,
};

/// Between the trigger and the menu (`sideOffset = 4`).
const SIDE_OFFSET: Pixels = px(4.);

type OpenChange = Box<dyn Fn(&bool, &mut Window, &mut App)>;
type Fill = Rc<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

/// Opens a menu from an element that shows whether it is open: a button.
///
/// shadcn: `DropdownMenuTrigger`.
pub trait DropdownMenu: Styled + Selectable + InteractiveElement + IntoElement + 'static {
    /// A menu under the element, along its left edge.
    fn dropdown_menu(
        self,
        fill: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) -> DropdownMenuPopover<Self> {
        self.dropdown_menu_with_anchor(Anchor::TopLeft, fill)
    }

    /// A menu whose corner `anchor` is at the element: `TopRight` opens under it along its right
    /// edge, `BottomLeft` over it along its left one.
    fn dropdown_menu_with_anchor(
        mut self,
        anchor: impl Into<Anchor>,
        fill: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) -> DropdownMenuPopover<Self> {
        let id = self.interactivity().element_id.clone().unwrap_or(0.into());
        DropdownMenuPopover {
            id: SharedString::from(format!("dropdown-menu:{id:?}")).into(),
            anchor: anchor.into(),
            trigger: self,
            fill: Rc::new(fill),
            on_open_change: None,
        }
    }
}

impl<E: Styled + Selectable + InteractiveElement + IntoElement + 'static> DropdownMenu for E {}

/// An element with its menu.
///
/// shadcn: `DropdownMenuTrigger` with its `DropdownMenu`.
#[derive(IntoElement)]
pub struct DropdownMenuPopover<T: Selectable + IntoElement + 'static> {
    id: ElementId,
    anchor: Anchor,
    trigger: T,
    fill: Fill,
    on_open_change: Option<OpenChange>,
}

impl<T: Selectable + IntoElement + 'static> DropdownMenuPopover<T> {
    /// Told `true` as the menu opens and `false` as it closes.
    pub fn on_open_change(
        mut self,
        handler: impl Fn(&bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Box::new(handler));
        self
    }
}

/// The menu while it is open.
#[derive(Default)]
struct Opened(Option<Entity<PopupMenu>>);

impl<T: Selectable + IntoElement + 'static> RenderOnce for DropdownMenuPopover<T> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let opened = window.use_keyed_state(self.id.clone(), cx, |_, _| Opened::default());
        let fill = self.fill;
        Popover::new(SharedString::from(format!("popover:{}", self.id)))
            .overlay_closable(false)
            .anchor(self.anchor)
            .offset(SIDE_OFFSET)
            .trigger(self.trigger)
            .when_some(self.on_open_change, |popover, changed| {
                popover.on_open_change(move |open, window, cx| changed(open, window, cx))
            })
            .content(move |_, window, cx| {
                // Drawn every frame, made once: the menu keeps its selection.
                if let Some(menu) = opened.read(cx).0.clone() {
                    return menu;
                }
                let menu = PopupMenu::build(window, cx, |menu, window, cx| fill(menu, window, cx));
                opened.update(cx, |opened, _| opened.0 = Some(menu.clone()));
                menu.focus_handle(cx).focus(window, cx);
                // Weak: the subscription lives as long as the menu, which `opened` holds, so
                // strong handles would keep each other when the trigger goes with its menu open.
                let (popover, opened) = (cx.weak_entity(), opened.downgrade());
                window
                    .subscribe(&menu, cx, move |_, _: &DismissEvent, window, cx| {
                        if let Some(popover) = popover.upgrade() {
                            popover.update(cx, |popover, cx| popover.dismiss(window, cx));
                        }
                        if let Some(opened) = opened.upgrade() {
                            opened.update(cx, |opened, _| opened.0 = None);
                        }
                    })
                    .detach();
                menu
            })
    }
}
