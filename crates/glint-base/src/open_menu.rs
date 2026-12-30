//! An open menu of the window: the kit's [`PopupMenu`], and where the keyboard was before it.
//!
//! The kit opens a menu from its own button or right-click area. Glint's open from a command,
//! from an event of the editor and from tests too, so the view that owns a menu holds it here
//! and draws it itself.

use glint_kit::menu::PopupMenu;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, DismissEvent, Entity, FocusHandle, Focusable as _,
    IntoElement as _, ParentElement as _, Pixels, Point, Subscription, WeakEntity, Window,
    anchored, deferred, px,
};

/// What stays clear between a menu and the window's edges.
pub const MARGIN: Pixels = px(8.);

/// What had the keyboard when a menu opened: a chosen row's command acts there.
#[derive(Clone)]
pub struct Before(Option<FocusHandle>);

impl Before {
    /// Gives the keyboard back. With nothing to give it to, nothing keeps it: a menu that is
    /// gone must not.
    fn restore(&self, window: &mut Window, cx: &mut App) {
        match &self.0 {
            Some(focus) => window.focus(focus, cx),
            None => window.blur(cx),
        }
    }

    /// A row's click: the keyboard goes back first, so that the command finds the focus it
    /// would have found without the menu, then `run`.
    pub fn then<T: 'static>(
        &self,
        view: &WeakEntity<T>,
        run: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let (before, view) = (self.clone(), view.clone());
        move |_, window, cx| {
            before.restore(window, cx);
            view.update(cx, |view, cx| run(view, window, cx)).ok();
        }
    }
}

/// An open menu. Dropping it closes it.
pub struct OpenMenu {
    menu: Entity<PopupMenu>,
    /// The menu's own, kept here: a chosen row runs while the menu cannot be read.
    focus: FocusHandle,
    before: Before,
    _closed: Subscription,
}

impl OpenMenu {
    /// Builds the menu. `closed` runs when the menu closes itself (Esc, a click outside, a
    /// chosen row). The keyboard stays where it is until [`Self::take_keyboard`].
    pub fn new<T: 'static>(
        window: &mut Window,
        cx: &mut Context<T>,
        build: impl FnOnce(PopupMenu, &Before, &mut Window, &mut Context<PopupMenu>) -> PopupMenu,
        closed: impl Fn(&mut T, &mut Context<T>) + 'static,
    ) -> Self {
        let before = Before(window.focused(cx));
        let menu = PopupMenu::build(window, cx, |menu, window, cx| {
            let menu = match &before.0 {
                Some(focus) => menu.returns_focus_to(focus.clone()),
                None => menu,
            };
            build(menu, &before, window, cx)
        });
        let _closed = cx.subscribe(&menu, move |view, _, _: &DismissEvent, cx| {
            closed(view, cx);
            cx.notify();
        });
        Self {
            focus: menu.focus_handle(cx),
            menu,
            before,
            _closed,
        }
    }

    /// Gives the menu the keyboard: ↑ ↓ ↵ and Esc are its own now.
    pub fn take_keyboard(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    /// Closes the menu; the keyboard goes back if the menu, or its submenu, still has it.
    pub fn close(self, window: &mut Window, cx: &mut App) {
        if self.focus.contains_focused(window, cx) {
            self.before.restore(window, cx);
        }
    }

    /// The menu, for a view that places it itself.
    pub fn view(&self) -> Entity<PopupMenu> {
        self.menu.clone()
    }

    /// The menu over everything, with its corner at `position` (window coordinates), moved to
    /// stay inside the window.
    pub fn at(&self, position: Point<Pixels>) -> AnyElement {
        deferred(
            anchored()
                .position(position)
                .snap_to_window_with_margin(MARGIN)
                .child(self.menu.clone()),
        )
        .with_priority(1)
        .into_any_element()
    }
}

/// How high a menu opened at the pointer can be in this window.
pub fn room(window: &Window) -> Pixels {
    window.viewport_size().height - MARGIN * 2.
}
