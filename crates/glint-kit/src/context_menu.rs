//! `context-menu`: a menu at the pointer, on a right click, a long press or Shift+F10.
//!
//! ```ignore
//! use glint_kit::context_menu::ContextMenuExt as _;
//! div().id("row").child("lib.rs").context_menu(|menu, _, _| {
//!     menu.item(PopupMenuItem::new("Rename").on_click(rename))
//! })
//! ```
//!
//! Ported from gpui-component 0.13.0 (`menu/context_menu.rs`), Apache-2.0, Copyright Longbridge:
//! which of the elements under the pointer opens its menu, and where the keyboard goes back to.
//! Changed for Glint: it opens the kit's menu, which has shadcn's look.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui_kit::base::{LayoutDirection, POPUP_PRIORITY, TextSelection, logical_anchor};
use gpui_kit::{
    Anchor, AnyElement, App, Bounds, Context, DismissEvent, Element, ElementId, Entity,
    Focusable as _, GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId,
    InteractiveElement, IntoElement, KeyBinding, LayoutId, LongPressEvent, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, Position, Style, StyleRefinement, Styled,
    Subscription, TouchPhase, Window, anchored, deferred, div, px,
};

pub use crate::menu::{
    MenuContent, MenuItem, MenuItemVariant, MenuLabel, MenuSeparator, MenuShortcut, PopupMenu,
    PopupMenuItem,
};

gpui_kit::actions!(
    kit,
    [
        /// Opens the context menu of the element with the keyboard, as a right click on it does.
        ShowContextMenu
    ]
);

pub(crate) fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("shift-f10", ShowContextMenu, None)]);
}

/// What stays clear between a menu and the window's edges.
const WINDOW_MARGIN: Pixels = px(8.);

type Fill = dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu;

/// The element as last painted, for the keyboard to open its menu.
type LastPainted = Rc<RefCell<Option<Rc<Trigger>>>>;

/// Gives an element a context menu.
pub trait ContextMenuExt: InteractiveElement + ParentElement + Styled + Sized {
    /// Opens a menu filled with `fill` on a right click, a long press or Shift+F10. A menu left
    /// empty does not open, and the element around this one is asked for its own.
    #[track_caller]
    fn context_menu(
        mut self,
        fill: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) -> ContextMenu<Self> {
        let painted = LastPainted::default();
        self.interactivity().on_action({
            let painted = painted.clone();
            move |_: &ShowContextMenu, window, cx| {
                let trigger = painted.borrow().clone();
                match trigger {
                    Some(trigger) => {
                        let at = crate::menu::key_position(trigger.hitbox.bounds);
                        open(&trigger, at, window, cx);
                    }
                    None => cx.propagate(),
                }
            }
        });
        // The same in every frame, or the open menu is lost.
        let id = match &self.interactivity().element_id {
            Some(id) => ElementId::Name(format!("context-menu-{id:?}").into()),
            None => ElementId::CodeLocation(*std::panic::Location::caller()),
        };
        ContextMenu {
            id,
            element: Some(self),
            fill: Rc::new(fill),
            painted,
            unused_style: StyleRefinement::default(),
        }
    }
}

impl<E: InteractiveElement + ParentElement + Styled> ContextMenuExt for E {}

/// An element with its context menu.
///
/// shadcn: `ContextMenuTrigger` with its `ContextMenu`.
pub struct ContextMenu<E> {
    id: ElementId,
    /// Taken as the element is laid out.
    element: Option<E>,
    fill: Rc<Fill>,
    painted: LastPainted,
    /// What [`Styled`] gives out once the element is taken; nothing reads it.
    unused_style: StyleRefinement,
}

impl<E: ParentElement> ParentElement for ContextMenu<E> {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        if let Some(element) = &mut self.element {
            element.extend(elements);
        }
    }
}

impl<E: Styled> Styled for ContextMenu<E> {
    fn style(&mut self) -> &mut StyleRefinement {
        match &mut self.element {
            Some(element) => element.style(),
            None => &mut self.unused_style,
        }
    }
}

/// The open menu of an element, kept between frames.
#[derive(Default)]
struct Opened {
    menu: Option<Entity<PopupMenu>>,
    position: Point<Pixels>,
    _closed: Option<Subscription>,
}

type SharedOpened = Rc<RefCell<Opened>>;

/// What an element with a context menu carries from its layout to its paint.
#[doc(hidden)]
pub struct Frame {
    element: AnyElement,
    /// Whether this element draws the open menu. Elements made at one place in the code without
    /// an id share their state, and all see the menu open: only the pressed one draws it.
    draws: Rc<Cell<bool>>,
    opened: SharedOpened,
}

/// The open menu, over everything.
struct Layer {
    draws: Rc<Cell<bool>>,
    menu: Entity<PopupMenu>,
    position: Point<Pixels>,
    drawn: Option<AnyElement>,
}

impl Layer {
    fn build(&self, window: &Window, cx: &App) -> AnyElement {
        // Under the menu the window does not scroll.
        let blocker = div()
            .w(window.bounds().size.width)
            .h(window.bounds().size.height)
            .on_scroll(|_, _, cx| cx.stop_propagation());
        let menu = anchored()
            .position(self.position)
            .snap_to_window_with_margin(WINDOW_MARGIN)
            .anchor(logical_anchor(Anchor::TopLeft, LayoutDirection::global(cx)))
            .child(self.menu.clone());
        deferred(anchored().child(blocker.child(menu)))
            .with_priority(POPUP_PRIORITY)
            .into_any_element()
    }
}

impl Element for Layer {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        // Takes no room in the element.
        let style = Style {
            position: Position::Absolute,
            ..Style::default()
        };
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.draws.get() {
            let mut menu = self.build(window, cx);
            menu.prepaint_as_root(bounds.origin, window.viewport_size().into(), window, cx);
            self.drawn = Some(menu);
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(menu) = &mut self.drawn {
            menu.paint(window, cx);
        }
    }
}

impl<E: ParentElement + Styled + IntoElement + 'static> Element for ContextMenu<E> {
    type RequestLayoutState = Frame;
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Frame) {
        let opened = window.with_optional_element_state::<SharedOpened, _>(id, |opened, _| {
            let opened = opened.flatten().unwrap_or_default();
            (opened.clone(), Some(opened))
        });
        let draws = Rc::new(Cell::new(false));
        let layer = {
            let opened = opened.borrow();
            opened.menu.clone().map(|menu| Layer {
                draws: draws.clone(),
                menu,
                position: opened.position,
                drawn: None,
            })
        };
        let mut element = match self.element.take() {
            Some(element) => element.children(layer).into_any_element(),
            None => div().into_any_element(),
        };
        let layout = element.request_layout(window, cx);
        (
            layout,
            Frame {
                element,
                draws,
                opened,
            },
        )
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        frame: &mut Frame,
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        frame
            .draws
            .set(bounds.contains(&frame.opened.borrow().position));
        frame.element.prepaint(window, cx);
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        frame: &mut Frame,
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let trigger = Rc::new(Trigger {
            opened: frame.opened.clone(),
            fill: self.fill.clone(),
            hitbox: hitbox.clone(),
            around: PAINTING.with(|painting| painting.borrow().clone()),
        });

        // Both are listened to before the children are painted: a press comes to the innermost
        // element first, after a field in it had its chance to take the focus.
        //
        // A finger has no right button. Over text that can be selected the long press selects.
        window.on_mouse_event({
            let trigger = trigger.clone();
            move |event: &LongPressEvent, phase, window, cx| {
                if phase.bubble()
                    && event.phase == TouchPhase::Started
                    && !window.default_prevented()
                    && trigger.hitbox.is_hovered(window)
                    && !TextSelection::is_selectable_at(event.start_position, window, cx)
                {
                    window.prevent_default();
                    open(&trigger, event.start_position, window, cx);
                }
            }
        });
        window.on_mouse_event({
            let trigger = trigger.clone();
            move |event: &MouseDownEvent, phase, window, cx| {
                if phase.bubble()
                    && event.button == MouseButton::Right
                    && trigger.hitbox.is_hovered(window)
                {
                    cx.stop_propagation();
                    open(&trigger, event.position, window, cx);
                }
            }
        });

        *self.painted.borrow_mut() = Some(trigger.clone());
        let around = PAINTING.with(|painting| painting.replace(Some(trigger)));
        frame.element.paint(window, cx);
        PAINTING.with(|painting| *painting.borrow_mut() = around);
    }
}

/// An element with a context menu, as painted in the last frame.
struct Trigger {
    opened: SharedOpened,
    fill: Rc<Fill>,
    hitbox: Hitbox,
    /// The one it was painted inside of.
    around: Option<Rc<Trigger>>,
}

thread_local! {
    /// The innermost element whose children are being painted.
    static PAINTING: RefCell<Option<Rc<Trigger>>> = const { RefCell::new(None) };
}

/// Opens the menu of `trigger` at `position`, or when that has nothing in it, of the nearest
/// element around it under the pointer that has.
fn open(trigger: &Rc<Trigger>, position: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let mut asked = vec![trigger.clone()];
    let mut around = trigger.around.clone();
    while let Some(trigger) = around {
        around = trigger.around.clone();
        if trigger.hitbox.is_hovered(window) {
            asked.push(trigger);
        }
    }

    // Where the keyboard goes back to. When it is in a menu of these, where that one's goes.
    let focused = window.focused(cx).and_then(|focused| {
        asked
            .iter()
            .find_map(|trigger| {
                let opened = trigger.opened.borrow();
                let menu = opened.menu.as_ref()?.read(cx);
                (menu.focus_handle(cx) == focused).then(|| menu.focus_goes_back_to())
            })
            .unwrap_or(Some(focused))
    });

    for trigger in &asked {
        *trigger.opened.borrow_mut() = Opened::default();
    }

    // After the press is over: what it focused is drawn by then.
    window.defer(cx, move |window, cx| {
        let found = asked.into_iter().find_map(|trigger| {
            let menu = PopupMenu::build_at_pointer(window, cx, |menu, window, cx| {
                (trigger.fill)(menu, window, cx)
            });
            // An empty menu is not drawn, so nothing would close it.
            (!menu.read(cx).is_empty()).then(|| (trigger.opened.clone(), menu))
        });
        let Some((opened, menu)) = found else {
            return;
        };
        // Nothing had the keyboard: it goes where the menu itself says, if it does.
        if let Some(focused) = focused {
            menu.update(cx, |menu, cx| menu.set_returns_focus_to(Some(focused), cx));
        }
        menu.focus_handle(cx).focus(window, cx);
        let closed = window.subscribe(&menu, cx, {
            // Weak: the subscription is kept in what it closes.
            let opened = Rc::downgrade(&opened);
            move |_, _: &DismissEvent, window, _| {
                if let Some(opened) = opened.upgrade() {
                    opened.borrow_mut().menu = None;
                    window.refresh();
                }
            }
        });
        *opened.borrow_mut() = Opened {
            menu: Some(menu),
            position,
            _closed: Some(closed),
        };
        window.refresh();
    });
}
