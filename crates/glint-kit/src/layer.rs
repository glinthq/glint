//! What `sheet`, `drawer` and a narrow window's `sidebar` share: a surface that comes in from an
//! edge over the darkened window, keeps the keyboard while it is there, and goes the way it came.
//!
//! The keyboard's trap and a press beside it are gpui-base's `Sheet`; whether it is open, and its
//! way in and out, are here.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::accesskit::Role;
use gpui_kit::base::Sheet as Host;
use gpui_kit::base::actions::Cancel;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, ElementId, Entity, FocusHandle, HitboxBehavior,
    InteractiveElement as _, IntoElement, MouseDownEvent, ParentElement as _, Pixels, Point,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, anchored, canvas, deferred,
    div, point, px,
};

use crate::button::Button;
use crate::collapsible::{OnOpenChange, Openness};
use crate::context::{current, provide};
use crate::moving::{Curve, Moving, takes};
use crate::part::Act;

/// Over the window's content and its dialogs, under menus: gpui-base's place for a dialog.
const PRIORITY: usize = 10;

/// Opens and closes a sheet, a drawer or a sidebar from anywhere, and says whether it is open.
///
/// Its owner keeps one and gives a clone to the component; a press on a trigger, Esc and the rest
/// go through the same handle.
#[derive(Clone, Default)]
pub struct LayerHandle(Rc<Kept>);

#[derive(Default)]
struct Kept {
    open: Cell<bool>,
    /// The owner keeps whether it is open, and is only asked.
    controlled: Cell<bool>,
    tell: RefCell<Option<OnOpenChange>>,
}

impl LayerHandle {
    /// A closed one.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether it is open.
    pub fn is_open(&self) -> bool {
        self.0.open.get()
    }

    /// Opens it.
    pub fn open(&self, window: &mut Window, cx: &mut App) {
        self.set(true, window, cx);
    }

    /// Closes it.
    pub fn close(&self, window: &mut Window, cx: &mut App) {
        self.set(false, window, cx);
    }

    pub(crate) fn set(&self, open: bool, window: &mut Window, cx: &mut App) {
        if self.is_open() == open {
            return;
        }
        if !self.0.controlled.get() {
            self.0.open.set(open);
        }
        let tell = self.0.tell.borrow().clone();
        if let Some(tell) = tell {
            tell(&open, window, cx);
        }
        window.refresh();
    }
}

/// How long a way takes, and along which curve.
pub(crate) type Way = (Curve, Duration);

/// A layer from its first opening on.
pub(crate) struct Layer {
    pub(crate) focus: FocusHandle,
    /// What had the keyboard before it opened.
    before: Option<FocusHandle>,
    handle: LayerHandle,
    /// It was drawn at least once.
    known: bool,
    pub(crate) open: bool,
    /// How much of it is in: 0 is beyond the edge.
    pub(crate) shown: Moving,
    /// How dark the window behind it is.
    pub(crate) veil: Moving,
}

/// The ways of a layer in and out.
#[derive(Clone, Copy)]
pub(crate) struct Ways {
    pub(crate) surface: Way,
    pub(crate) veil: Way,
    /// Where an open one rests, and how dark the window is then.
    pub(crate) rest: (f32, f32),
    /// While it is held by the pointer nothing goes anywhere by itself.
    pub(crate) held: bool,
}

/// A layer as it is drawn in this frame.
pub(crate) struct Standing {
    pub(crate) state: Entity<Layer>,
    pub(crate) handle: LayerHandle,
    pub(crate) open: bool,
    pub(crate) shown: f32,
    pub(crate) veil: f32,
    now: Instant,
}

/// The state of the layer `id`, which its component asks for before it says where it is to go.
pub(crate) fn state(id: &ElementId, window: &mut Window, cx: &mut App) -> Entity<Layer> {
    window.use_keyed_state((id.clone(), "layer"), cx, |_, cx| {
        let now = cx.background_executor().now();
        Layer {
            focus: cx.focus_handle(),
            before: None,
            handle: LayerHandle::new(),
            known: false,
            open: false,
            shown: Moving::at(0., now),
            veil: Moving::at(0., now),
        }
    })
}

/// Whether the layer is open now, by its owner's word, its handle or itself.
pub(crate) fn handle_of(
    state: &Entity<Layer>,
    handle: Option<LayerHandle>,
    opens: Openness,
    cx: &mut App,
) -> LayerHandle {
    let known = state.update(cx, |layer, _| std::mem::replace(&mut layer.known, true));
    let handle = handle.unwrap_or_else(|| state.read(cx).handle.clone());
    let kept = &handle.0;
    kept.controlled.set(opens.open.is_some());
    if let Some(open) = opens.open {
        kept.open.set(open);
    } else if !known && opens.default_open {
        kept.open.set(true);
    }
    kept.tell.replace(opens.on_change);
    handle
}

impl Standing {
    /// Sends the layer where it belongs, and gives the keyboard to it as it opens and back as it
    /// closes. Whoever draws it draws nothing once [`Self::is_gone`].
    pub(crate) fn new(
        state: Entity<Layer>,
        handle: LayerHandle,
        ways: Ways,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let open = handle.is_open();
        let now = cx.background_executor().now();
        let time = |(curve, time): Way, cx: &App| (curve, takes(time, cx));
        let (surface, veil) = (time(ways.surface, cx), time(ways.veil, cx));
        let (shown, dark, moving, focus, before) = state.update(cx, |layer, cx| {
            let mut focus = None;
            let mut before = None;
            if open != layer.open {
                layer.open = open;
                if open {
                    layer.before = window.focused(cx);
                    focus = Some(layer.focus.clone());
                } else if layer.focus.contains_focused(window, cx) {
                    before = Some(layer.before.take());
                }
            }
            if !(ways.held && open) {
                let (rest, dark) = if open { ways.rest } else { (0., 0.) };
                layer.shown.go_along(surface.0, rest, surface.1, now);
                layer.veil.go_along(veil.0, dark, veil.1, now);
            }
            let moving = layer.shown.is_moving(now) || layer.veil.is_moving(now);
            let at = (layer.shown.value(now), layer.veil.value(now));
            (at.0, at.1, moving, focus, before)
        });
        if let Some(focus) = focus {
            focus.focus(window, cx);
        }
        match before {
            Some(Some(before)) => before.focus(window, cx),
            Some(None) => window.blur(cx),
            None => {}
        }
        if moving {
            window.request_animation_frame();
        }
        Self {
            state,
            handle,
            open,
            shown,
            veil: dark,
            now,
        }
    }

    /// Whether it has left.
    pub(crate) fn is_gone(&self, cx: &App) -> bool {
        let layer = self.state.read(cx);
        !self.open && !layer.shown.is_moving(self.now) && !layer.veil.is_moving(self.now)
    }
}

/// What the parts inside a layer know of it.
pub(crate) struct Within {
    pub(crate) handle: LayerHandle,
    /// How much of the surface is in.
    pub(crate) shown: f32,
    /// How many layers there are around, with this one.
    depth: usize,
}

/// How a layer behaves toward the window.
pub(crate) struct Manner {
    /// It darkens the window, holds the keyboard in and takes every press beside it.
    pub(crate) modal: bool,
    pub(crate) label: Option<SharedString>,
    /// Where what opens it was pressed last. Without darkness that stays in reach, and closes the
    /// layer by itself.
    pub(crate) own_press: Rc<Cell<Option<Point<Pixels>>>>,
}

/// The layer over everything in the window: `overlay` behind `surface`. Esc and a press beside it
/// close it, and only it: a layer around it hears nothing of that.
pub(crate) fn over_the_window(
    id: &ElementId,
    standing: &Standing,
    manner: Manner,
    overlay: AnyElement,
    surface: AnyElement,
    window: &Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let depth = current::<Within>().map_or(0, |around| around.depth);
    let within = Within {
        handle: standing.handle.clone(),
        shown: standing.shown,
        depth: depth + 1,
    };
    let focus = standing.state.read(cx).focus.clone();
    let close = standing.handle.clone();
    let open = standing.open;
    let viewport = window.viewport_size();
    let modal = manner.modal;
    let label = manner.label;
    let layer = if modal {
        Host::new(cx)
            .focus_handle(focus)
            // One on its way out takes no press any more.
            .overlay_interactive(open)
            .request_close(move |window, cx| close.close(window, cx))
            .overlay(overlay)
            .surface(surface)
            .into_any_element()
    } else {
        // No host as large as the window: what is beside the surface stays in reach.
        let beside = standing.handle.clone();
        let own_press = manner.own_press;
        // As large as the window under the surface and what it opens, which cover it: a press that
        // reaches it is beside them all.
        let around = canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, hitbox, window, _| {
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    let own = own_press.get() == Some(event.position);
                    if open && phase.bubble() && !own && hitbox.is_hovered(window) {
                        beside.close(window, cx);
                    }
                });
            },
        )
        .absolute()
        .size_full();
        anchored()
            .position(point(px(0.), px(0.)))
            .child(
                // Without a size of its own, or it would take the keyboard at every press in the window.
                div()
                    .absolute()
                    .size_0()
                    .key_context("Sheet")
                    .track_focus(&focus)
                    .on_action(move |_: &Cancel, window, cx| close.close(window, cx))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .w(viewport.width)
                            .h(viewport.height)
                            .child(around)
                            .child(surface),
                    ),
            )
            .into_any_element()
    };
    deferred(
        div()
            .id((id.clone(), "over"))
            // Its place is the window's: it takes none where it is written.
            .absolute()
            .role(Role::Dialog)
            .when_some(label, |layer, label| layer.aria_label(label))
            // What is behind it is out of reach for assistive technology too.
            .when(modal && open, |layer| {
                layer.a11y_synthetic_children(|builder| builder.parent_node().set_modal())
            })
            .on_action(|_: &Cancel, _, _| {})
            .child(provide(Rc::new(within), layer)),
    )
    .with_priority(PRIORITY + depth)
}

/// What a press on a trigger or on what closes a layer does besides.
pub(crate) type Pressed = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// `button`, which does `act` after what its owner wants of it.
pub(crate) fn pressed(button: Button, own: Option<Pressed>, act: Act) -> Button {
    button.on_click(move |event, window, cx| {
        if let Some(own) = &own {
            own(event, window, cx);
        }
        act(window, cx);
    })
}

/// A trigger and what closes: `$name`, a button that does something of its own too.
macro_rules! presses {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(gpui_kit::IntoElement)]
        pub struct $name {
            button: $crate::button::Button,
            on_click: Option<$crate::layer::Pressed>,
        }

        impl $name {
            /// `button`, as it looks and with its words. What it does besides is said here, with
            /// [`Self::on_click`].
            pub fn new(button: $crate::button::Button) -> Self {
                Self {
                    button,
                    on_click: None,
                }
            }

            /// What a press does before that.
            pub fn on_click(
                mut self,
                act: impl Fn(&gpui_kit::ClickEvent, &mut gpui_kit::Window, &mut gpui_kit::App)
                + 'static,
            ) -> Self {
                self.on_click = Some(Box::new(act));
                self
            }
        }
    };
}
pub(crate) use presses;

/// What closes the layer around the element that is drawn now.
pub(crate) fn closes() -> Act {
    let handle = current::<Within>().map(|within| within.handle.clone());
    Rc::new(move |window, cx| {
        if let Some(handle) = &handle {
            handle.close(window, cx);
        }
    })
}

/// What opens the layer of `handle`, or closes it: its trigger.
pub(crate) fn toggles(handle: LayerHandle) -> Act {
    Rc::new(move |window, cx| handle.set(!handle.is_open(), window, cx))
}
