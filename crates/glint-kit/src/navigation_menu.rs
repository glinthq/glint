//! `navigation-menu`: the places of a site in a row, some of them with a surface that shows what is
//! inside. One surface serves them all: it goes from name to name and takes the size of what it
//! shows.
//!
//! ```ignore
//! NavigationMenu::new("site").list(
//!     NavigationMenuList::new()
//!         .item(NavigationMenuItem::new("start")
//!             .trigger(NavigationMenuTrigger::new().child("Getting started"))
//!             .content(|_, _| NavigationMenuContent::new()
//!                 .child(NavigationMenuLink::new("intro").child("Introduction"))))
//!         .item(NavigationMenuItem::new("docs")
//!             .link(NavigationMenuLink::new("docs").child("Docs").on_click(open_docs))),
//! )
//! ```
//!
//! It opens under the pointer after a moment, and by a press, which keeps it open when the pointer
//! leaves. ← and → go along the row, ↓ opens; Tab goes on into the surface, Esc comes back.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::base::actions::{Cancel, SelectDown, SelectLeft, SelectRight};
use gpui_kit::base::{ElementExt as _, LayoutDirection, POPUP_PRIORITY};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Bounds, BoxShadow, Context, Div, Edges, ElementId, Entity, FocusHandle,
    FontWeight, InteractiveElement as _, IntoElement, KeyBinding, KeystrokeEvent,
    ParentElement as _, PathBuilder, Pixels, RenderOnce, Role, SharedString, Size, Stateful,
    StatefulInteractiveElement, Styled as _, Subscription, Task, Window, anchored, canvas,
    deferred, div, point, px,
};
use smallvec::SmallVec;

use crate::Icon;
use crate::context::{current, provide};
use crate::moving::{EASE, Moving, OUT, takes};
use crate::part::{dressed, part};
use crate::tokens::{self, TEXT_SM, colors, focus_lines, focus_mark, rem};

const KEY_CONTEXT: &str = "NavigationMenu";

/// `duration-[0.35s] ease-[cubic-bezier(0.22,1,0.36,1)]`.
const MOVES: Duration = Duration::from_millis(350);
/// `data-ending-style:duration-150`.
const LEAVES: Duration = Duration::from_millis(150);
/// Base UI's `delay` and `closeDelay`.
const DELAY: Duration = Duration::from_millis(50);
/// Base UI's `PATIENT_CLICK_THRESHOLD`: a press this soon after the pointer opened it keeps it open.
const PATIENT: Duration = Duration::from_millis(500);
/// `duration-300`: the chevron.
const TURNS: Duration = Duration::from_millis(300);
/// `sideOffset = 8`.
const SIDE_OFFSET: Pixels = px(8.);
/// What stays clear between the surface and the window's edges.
const WINDOW_MARGIN: Pixels = px(5.);
/// `translate-x-[50%]`: how far what it shows slides, of its own width.
const SLIDES: f32 = 0.5;

gpui_kit::actions!(
    navigation_menu,
    [
        /// Goes on into the open surface of a navigation menu, and out of its end.
        NavigationMenuNext,
        /// Goes back out of its beginning.
        NavigationMenuPrevious,
    ]
);

pub(crate) fn init(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("left", SelectLeft, context),
        KeyBinding::new("right", SelectRight, context),
        KeyBinding::new("down", SelectDown, context),
        KeyBinding::new("escape", Cancel, context),
        KeyBinding::new("tab", NavigationMenuNext, context),
        KeyBinding::new("shift-tab", NavigationMenuPrevious, context),
    ]);
}

/// Where the surface stands along the name it is of.
///
/// shadcn: `align`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NavigationMenuAlign {
    /// Their beginnings are one under the other.
    #[default]
    Start,
    /// Their middles.
    Center,
    /// Their ends.
    End,
}

type Fill = Rc<dyn Fn(&mut Window, &mut App) -> NavigationMenuContent>;
type OnValue = Rc<dyn Fn(&Option<SharedString>, &mut Window, &mut App)>;

/// The places of a site.
///
/// shadcn: `NavigationMenu`.
#[derive(IntoElement)]
pub struct NavigationMenu {
    base: Div,
    id: ElementId,
    list: NavigationMenuList,
    align: NavigationMenuAlign,
    default_value: Option<SharedString>,
    on_value_change: Option<OnValue>,
}
part!(NavigationMenu, styled);

impl NavigationMenu {
    /// An empty one.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div(),
            id: id.into(),
            list: NavigationMenuList::new(),
            align: NavigationMenuAlign::Start,
            default_value: None,
            on_value_change: None,
        }
    }

    /// Its row.
    pub fn list(mut self, list: NavigationMenuList) -> Self {
        self.list = list;
        self
    }

    /// Where the surface stands along its name.
    pub fn align(mut self, align: NavigationMenuAlign) -> Self {
        self.align = align;
        self
    }

    /// The item that is open at first.
    pub fn default_value(mut self, value: impl Into<SharedString>) -> Self {
        self.default_value = Some(value.into());
        self
    }

    /// Told which item is open, or that none is any more.
    pub fn on_value_change(
        mut self,
        tell: impl Fn(&Option<SharedString>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_value_change = Some(Rc::new(tell));
        self
    }
}

/// The row of a navigation menu.
///
/// shadcn: `NavigationMenuList`.
pub struct NavigationMenuList {
    base: Div,
    items: Vec<NavigationMenuItem>,
}
part!(NavigationMenuList, styled);

impl NavigationMenuList {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            items: Vec::new(),
        }
    }

    /// Adds a place.
    pub fn item(mut self, item: NavigationMenuItem) -> Self {
        self.items.push(item);
        self
    }
}

/// A place in the row: a link, or a name with a surface.
///
/// shadcn: `NavigationMenuItem`.
pub struct NavigationMenuItem {
    base: Div,
    value: SharedString,
    trigger: Option<NavigationMenuTrigger>,
    content: Option<Fill>,
    link: Option<NavigationMenuLink>,
}
part!(NavigationMenuItem, styled);

impl NavigationMenuItem {
    fn takes_keyboard(&self) -> bool {
        self.link.is_some()
            || self
                .trigger
                .as_ref()
                .is_some_and(|trigger| !trigger.disabled)
    }

    /// The place that is known as `value`.
    pub fn new(value: impl Into<SharedString>) -> Self {
        Self {
            base: div(),
            value: value.into(),
            trigger: None,
            content: None,
            link: None,
        }
    }

    /// Its name, which opens the surface.
    pub fn trigger(mut self, trigger: NavigationMenuTrigger) -> Self {
        self.trigger = Some(trigger);
        self
    }

    /// What the surface shows, made while it is open.
    pub fn content(
        mut self,
        content: impl Fn(&mut Window, &mut App) -> NavigationMenuContent + 'static,
    ) -> Self {
        self.content = Some(Rc::new(content));
        self
    }

    /// Where it leads, for a place without a surface.
    pub fn link(mut self, link: NavigationMenuLink) -> Self {
        self.link = Some(link);
        self
    }
}

/// What it shows, and how it was asked for.
#[derive(Clone)]
struct Open {
    value: SharedString,
    /// A press or a key opened it: it stays when the pointer leaves.
    stays: bool,
    since: Instant,
}

/// What was shown before, on its way out.
struct Passed {
    value: SharedString,
    /// 1 when the new one comes from the right, −1 from the left.
    way: f32,
    turned: Moving,
}

/// What is known of the places once they were laid out.
#[derive(Default)]
struct Laid {
    /// The whole menu.
    root: Cell<Option<Bounds<Pixels>>>,
    names: RefCell<HashMap<SharedString, Bounds<Pixels>>>,
    /// How large what each shows is.
    sizes: RefCell<HashMap<SharedString, Size<Pixels>>>,
}

/// What of a navigation menu the pointer is on.
#[derive(Clone, PartialEq, Eq)]
enum Under {
    Name(SharedString),
    Surface,
}

/// A navigation menu from one frame to the next.
struct Nav {
    order: Vec<SharedString>,
    /// The names the keyboard comes to: those that are not off.
    stops: Vec<SharedString>,
    focus: HashMap<SharedString, FocusHandle>,
    /// The place Tab comes to.
    current: Option<SharedString>,
    inside: FocusHandle,
    open: Option<Open>,
    /// What is still seen while the surface closes.
    last: Option<SharedString>,
    passed: Option<Passed>,
    shown: Moving,
    left: Option<Moving>,
    width: Option<Moving>,
    height: Option<Moving>,
    laid: Rc<Laid>,
    /// What the pointer is on.
    under: Option<Under>,
    /// The pointer rests on a name, or has left: what happens in a moment.
    soon: Option<Task<()>>,
    tell: Option<OnValue>,
    _escapes: Subscription,
}

impl Nav {
    fn new(open: Option<SharedString>, window: &Window, cx: &mut Context<Self>) -> Self {
        let now = cx.background_executor().now();
        let of = window.window_handle();
        let this = cx.weak_entity();
        // A press on a name leaves the keyboard where it was, and the pointer opens a surface
        // without any press: Esc closes it from there too.
        let escapes = cx.intercept_keystrokes(move |event: &KeystrokeEvent, window, cx| {
            let key = &event.keystroke;
            if window.window_handle() != of || key.key != "escape" || key.modifiers.modified() {
                return;
            }
            let closed = this.update(cx, |nav, cx| {
                // With the keyboard in the menu its own `Cancel` does it, after what is inside.
                let beside = nav.open.is_some() && !nav.has_keyboard(window, cx);
                if beside {
                    nav.show(None, false, window, cx);
                }
                beside
            });
            if closed.unwrap_or(false) {
                cx.stop_propagation();
            }
        });
        Self {
            order: Vec::new(),
            stops: Vec::new(),
            focus: HashMap::new(),
            current: None,
            inside: cx.focus_handle().tab_stop(false),
            last: open.clone(),
            open: open.map(|value| Open {
                value,
                stays: true,
                since: now,
            }),
            passed: None,
            shown: Moving::at(0., now),
            left: None,
            width: None,
            height: None,
            laid: Rc::default(),
            under: None,
            soon: None,
            tell: None,
            _escapes: escapes,
        }
    }

    fn has_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.inside.contains_focused(window, cx)
            || self
                .focus
                .values()
                .any(|name| name.contains_focused(window, cx))
    }

    fn is_open(&self, value: &SharedString) -> bool {
        self.open.as_ref().is_some_and(|open| open.value == *value)
    }

    fn show(
        &mut self,
        value: Option<SharedString>,
        stays: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.soon = None;
        let now = cx.background_executor().now();
        let was = self.open.as_ref().map(|open| open.value.clone());
        if was == value {
            if let Some(open) = &mut self.open {
                open.stays |= stays;
            }
            return;
        }
        if let (Some(was), Some(value)) = (&was, &value) {
            let at = |value: &SharedString| self.order.iter().position(|other| other == value);
            let mut turned = Moving::at(0., now);
            turned.go(1., takes(MOVES, cx), now);
            self.passed = Some(Passed {
                value: was.clone(),
                way: if at(value) > at(was) { 1. } else { -1. },
                turned,
            });
        }
        if value.is_none() && self.inside.contains_focused(window, cx) {
            self.focus_name(was.as_ref(), window, cx);
        }
        self.open = value.clone().map(|value| Open {
            value,
            stays,
            since: now,
        });
        if value.is_some() {
            self.last.clone_from(&value);
        }
        if let Some(tell) = self.tell.clone() {
            // The listener may ask for this menu again.
            window.defer(cx, move |window, cx| tell(&value, window, cx));
        }
        cx.notify();
    }

    fn focus_name(&self, value: Option<&SharedString>, window: &mut Window, cx: &mut App) {
        if let Some(name) = value.and_then(|value| self.focus.get(value)) {
            name.focus(window, cx);
        }
    }

    /// In a moment `then`, unless something else happens before.
    fn soon(
        &mut self,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.soon = Some(cx.spawn_in(window, async move |nav, cx| {
            cx.background_executor().timer(DELAY).await;
            // The window may have closed meanwhile.
            nav.update_in(cx, then).ok();
        }));
    }

    /// The pointer came to the name `value`, or left it.
    fn hovered(
        &mut self,
        value: &SharedString,
        over: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = Under::Name(value.clone());
        if !over {
            self.left(&name, window, cx);
            return;
        }
        self.under = Some(name);
        if self.is_open(value) {
            self.soon = None;
        } else if self.open.is_some() {
            self.show(Some(value.clone()), false, window, cx);
        } else {
            let value = value.clone();
            self.soon(
                move |nav, window, cx| nav.show(Some(value), false, window, cx),
                window,
                cx,
            );
        }
    }

    /// The pointer left a name or the surface: it closes unless it was asked to stay.
    fn left(&mut self, what: &Under, window: &mut Window, cx: &mut Context<Self>) {
        // What it went to may say so before what it left does.
        if self.under.as_ref() != Some(what) {
            return;
        }
        self.under = None;
        self.soon = None;
        if self.open.as_ref().is_some_and(|open| !open.stays) {
            self.soon(
                |nav, window, cx| nav.show(None, false, window, cx),
                window,
                cx,
            );
        }
    }

    /// A press on the name `value`.
    fn pressed(&mut self, value: &SharedString, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        match &mut self.open {
            Some(open) if open.value == *value => {
                if !open.stays && now.saturating_duration_since(open.since) < PATIENT {
                    // The pointer has just opened it: the press asks for the same.
                    open.stays = true;
                    self.soon = None;
                } else {
                    self.show(None, false, window, cx);
                }
            }
            _ => self.show(Some(value.clone()), true, window, cx),
        }
    }

    fn step(&mut self, to_the_right: bool, window: &mut Window, cx: &mut Context<Self>) {
        let forward = to_the_right != LayoutDirection::global(cx).is_rtl();
        let from = self
            .stops
            .iter()
            .position(|value| {
                self.focus
                    .get(value)
                    .is_some_and(|name| name.is_focused(window))
            })
            .unwrap_or(0);
        let to = if forward {
            from.saturating_add(1)
        } else {
            // The row has ends: the first stays where it is.
            from.saturating_sub(1)
        };
        if let Some(value) = self.stops.get(to).cloned() {
            self.focus_name(Some(&value), window, cx);
            self.current = Some(value);
            cx.notify();
        }
    }

    /// Tab: from a name into its surface, and out of the surface to what comes after the name.
    fn tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let step = if forward {
            Window::focus_next
        } else {
            Window::focus_prev
        };
        let open = self.open.as_ref().map(|open| open.value.clone());
        let Some(open) = open else {
            step(window, cx);
            return;
        };
        if self.inside.contains_focused(window, cx) {
            step(window, cx);
            if !self.inside.contains_focused(window, cx) || self.inside.is_focused(window) {
                self.focus_name(Some(&open), window, cx);
                if forward {
                    step(window, cx);
                }
                self.show(None, false, window, cx);
            }
        } else if forward {
            self.inside.focus(window, cx);
            step(window, cx);
            if !self.inside.contains_focused(window, cx) {
                // There is nothing inside to come to.
                self.focus_name(Some(&open), window, cx);
                step(window, cx);
                self.show(None, false, window, cx);
            }
        } else {
            step(window, cx);
            self.show(None, false, window, cx);
        }
    }

    /// Whether anything still moves, after everything was sent where it belongs.
    fn arrange(&mut self, align: NavigationMenuAlign, now: Instant, cx: &App) -> bool {
        let moves = takes(MOVES, cx);
        let appears = self.shown.value(now) <= 0.;
        if self.open.is_some() {
            self.shown.go_along(OUT, 1., moves, now);
        } else {
            self.shown.go_along(EASE, 0., takes(LEAVES, cx), now);
        }
        if let Some(open) = &self.open {
            let root = self.laid.root.get();
            let name = self.laid.names.borrow().get(&open.value).copied();
            let size = self.laid.sizes.borrow().get(&open.value).copied();
            if let (Some(root), Some(name), Some(size)) = (root, name, size) {
                let left = match align {
                    NavigationMenuAlign::Start => name.left(),
                    NavigationMenuAlign::Center => name.center().x - size.width / 2.,
                    NavigationMenuAlign::End => name.right() - size.width,
                } - root.left();
                // One that has just opened is there at once, as large as it is.
                let send = |part: &mut Option<Moving>, to: Pixels| {
                    let to = to.as_f32();
                    match part {
                        Some(part) if !appears => part.go(to, moves, now),
                        _ => *part = Some(Moving::at(to, now)),
                    }
                };
                send(&mut self.left, left);
                send(&mut self.width, size.width);
                send(&mut self.height, size.height);
            }
        }
        if self
            .passed
            .as_ref()
            .is_some_and(|passed| !passed.turned.is_moving(now))
        {
            self.passed = None;
        }
        self.passed.is_some()
            || self.shown.is_moving(now)
            || [self.left, self.width, self.height]
                .iter()
                .flatten()
                .any(|part| part.is_moving(now))
    }
}

impl RenderOnce for NavigationMenu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let first = self.default_value;
        let nav = window.use_keyed_state((self.id.clone(), "nav"), cx, |window, cx| {
            Nav::new(first, window, cx)
        });
        let items = self.list.items;
        let now = cx.background_executor().now();
        let fills: HashMap<SharedString, Fill> = items
            .iter()
            .filter_map(|item| Some((item.value.clone(), item.content.clone()?)))
            .collect();
        let moving = nav.update(cx, |nav, cx| {
            nav.tell = self.on_value_change;
            nav.order = items.iter().map(|item| item.value.clone()).collect();
            nav.stops = items
                .iter()
                .filter(|item| item.takes_keyboard())
                .map(|item| item.value.clone())
                .collect();
            for value in &nav.order {
                nav.focus
                    .entry(value.clone())
                    .or_insert_with(|| cx.focus_handle());
            }
            if nav
                .current
                .as_ref()
                .is_none_or(|current| !nav.stops.contains(current))
            {
                nav.current = nav.stops.first().cloned();
            }
            if nav
                .open
                .as_ref()
                .is_some_and(|open| !fills.contains_key(&open.value))
            {
                nav.open = None;
            }
            nav.arrange(self.align, now, cx)
        });
        if moving {
            window.request_animation_frame();
        }
        let surface = surface(&nav, &fills, now, window, cx);
        let row = items
            .into_iter()
            .map(|item| place(&nav, item, cx))
            .collect::<Vec<_>>();
        let (laid, view) = (nav.read(cx).laid.clone(), nav.clone());
        let on = |step: fn(&mut Nav, &mut Window, &mut Context<Nav>)| {
            let nav = nav.clone();
            move |window: &mut Window, cx: &mut App| {
                nav.update(cx, |nav, cx| step(nav, window, cx));
            }
        };
        let left = on(|nav, window, cx| nav.step(false, window, cx));
        let right = on(|nav, window, cx| nav.step(true, window, cx));
        let next = on(|nav, window, cx| nav.tab(true, window, cx));
        let previous = on(|nav, window, cx| nav.tab(false, window, cx));
        let downs = nav.clone();
        let cancels = nav.clone();
        // `flex flex-1 list-none items-center justify-center gap-0`
        let list = dressed(self.list.base, |base| {
            base.flex().flex_1().items_center().justify_center()
        })
        .children(row);
        // `relative flex max-w-max flex-1 items-center justify-center`
        let menu = dressed(self.base, |base| {
            base.relative()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
        })
        .id(self.id)
        .role(Role::Navigation)
        .key_context(KEY_CONTEXT)
        .on_action(move |_: &SelectLeft, window, cx| left(window, cx))
        .on_action(move |_: &SelectRight, window, cx| right(window, cx))
        .on_action(move |_: &NavigationMenuNext, window, cx| next(window, cx))
        .on_action(move |_: &NavigationMenuPrevious, window, cx| previous(window, cx))
        .on_action(move |_: &SelectDown, window, cx| {
            downs.update(cx, |nav, cx| {
                let focused = nav.order.iter().find(|value| {
                    nav.focus
                        .get(*value)
                        .is_some_and(|name| name.is_focused(window))
                });
                match focused.cloned() {
                    Some(value) if fills.contains_key(&value) => {
                        nav.show(Some(value), true, window, cx);
                    }
                    _ => cx.propagate(),
                }
            });
        })
        .on_action(move |_: &Cancel, window, cx| {
            cancels.update(cx, |nav, cx| {
                if nav.open.is_some() {
                    nav.show(None, false, window, cx);
                } else {
                    // For what the menu is in.
                    cx.propagate();
                }
            });
        })
        .on_prepaint(move |bounds, window, _| {
            if laid.root.replace(Some(bounds)).is_none() {
                again(&view, window);
            }
        })
        .child(list)
        .children(surface);
        // `max-w-max`: it is as wide as its names, wherever it stands.
        div().flex().child(menu)
    }
}

/// Draws the menu once more: it is known now where things are.
fn again(nav: &Entity<Nav>, window: &mut Window) {
    let nav = nav.clone();
    window.on_next_frame(move |_, cx| nav.update(cx, |_, cx| cx.notify()));
    window.request_animation_frame();
}

/// A place of the row, as it is now.
fn place(nav: &Entity<Nav>, item: NavigationMenuItem, cx: &App) -> impl IntoElement + use<> {
    let state = nav.read(cx);
    let value = item.value;
    let focus = state.focus.get(&value).map(|focus| {
        focus
            .clone()
            .tab_index(0)
            .tab_stop(state.current.as_ref() == Some(&value))
    });
    let open = state.is_open(&value);
    let laid = state.laid.clone();
    // `relative`
    let place = dressed(item.base, |base| base.relative().flex_none());
    if let Some(link) = item.link {
        return place.child(link.when_some(focus, |link, focus| link.track_focus(&focus)));
    }
    let Some(trigger) = item.trigger else {
        return place;
    };
    let (hovers, presses, view) = (nav.clone(), nav.clone(), nav.clone());
    let (hovered, pressed) = (value.clone(), value.clone());
    let disabled = trigger.disabled;
    place
        .child(
            trigger
                .open(open)
                .named(value.clone())
                .when_some(focus.filter(|_| !disabled), |trigger, focus| {
                    trigger.track_focus(&focus)
                })
                .when(!disabled, |trigger| {
                    trigger
                        .on_hover(move |over, window, cx| {
                            hovers.update(cx, |nav, cx| nav.hovered(&hovered, *over, window, cx));
                        })
                        .on_click(move |_, window, cx| {
                            presses.update(cx, |nav, cx| nav.pressed(&pressed, window, cx));
                        })
                }),
        )
        .on_prepaint(move |bounds, window, _| {
            if laid.names.borrow_mut().insert(value, bounds) != Some(bounds) {
                again(&view, window);
            }
        })
}

/// The open surface, under the name it is of.
fn surface(
    nav: &Entity<Nav>,
    fills: &HashMap<SharedString, Fill>,
    now: Instant,
    window: &mut Window,
    cx: &mut App,
) -> Option<impl IntoElement + use<>> {
    let state = nav.read(cx);
    let shown = state.shown.value(now);
    let open = state.open.is_some();
    if !open && shown <= 0. {
        return None;
    }
    let value = state.last.clone()?;
    let fill = fills.get(&value)?.clone();
    let at = |part: Option<Moving>| part.map(|part| px(part.value(now)));
    let (left, width, height) = (at(state.left), at(state.width), at(state.height));
    let known = state.laid.sizes.borrow().contains_key(&value) && left.is_some();
    let turned = state
        .passed
        .as_ref()
        .map(|passed| (passed.value.clone(), passed.way, passed.turned.value(now)));
    let (laid, inside) = (state.laid.clone(), state.inside.clone());
    let sizes = laid.sizes.borrow().clone();
    let top = laid.root.get().map_or(px(0.), |root| root.size.height);

    let one = |value: &SharedString,
               fill: &Fill,
               slides: f32,
               opacity: f32,
               window: &mut Window,
               cx: &mut App| {
        let width = sizes.get(value).map_or(px(0.), |size| size.width);
        let (laid, view, value) = (laid.clone(), nav.clone(), value.clone());
        // As wide as it is by itself, however wide the surface is now.
        div()
            .absolute()
            .top_0()
            .left(width * slides)
            .w(px(0.))
            .flex()
            .items_start()
            .opacity(opacity)
            .child(div().flex_none().child(fill(window, cx)).on_prepaint(
                move |bounds, window, _| {
                    let size = bounds.size;
                    if laid.sizes.borrow_mut().insert(value, size) != Some(size) {
                        again(&view, window);
                    }
                },
            ))
    };
    let mut views: SmallVec<[Div; 2]> = SmallVec::new();
    let (way, turn) = turned
        .as_ref()
        .map_or((0., 1.), |(_, way, turn)| (*way, *turn));
    if let Some((passed, ..)) = &turned
        && let Some(fill) = fills.get(passed)
    {
        views.push(one(
            passed,
            fill,
            -way * SLIDES * turn,
            1. - turn,
            window,
            cx,
        ));
    }
    views.push(one(
        &value,
        &fill,
        way * SLIDES * (1. - turn),
        turn,
        window,
        cx,
    ));

    let (hovers, leaves, closes) = (nav.clone(), nav.clone(), nav.clone());
    let popup = NavigationMenuPositioner::new()
        .debug_selector(|| "navigation-menu-surface".into())
        .relative()
        .overflow_hidden()
        .when_some(width, |popup, width| popup.w(width))
        .when_some(height, |popup, height| popup.h(height))
        .faded(if known { shown } else { 0. })
        .children(views);
    Some(
        div()
            .absolute()
            .top(top)
            .left(left.unwrap_or(px(0.)))
            .size_0()
            .child(
                deferred(
                    anchored()
                        .snap_to_window_with_margin(Edges::all(WINDOW_MARGIN))
                        .child(
                            // The gap is the surface's own, so the pointer crosses it without leaving.
                            div()
                                .id("navigation-menu-surface")
                                .pt(SIDE_OFFSET)
                                .occlude()
                                .track_focus(&inside)
                                .on_hover(move |over, window, cx| {
                                    let nav = if *over { &hovers } else { &leaves };
                                    nav.update(cx, |nav, cx| {
                                        if *over {
                                            nav.under = Some(Under::Surface);
                                            nav.soon = None;
                                        } else {
                                            nav.left(&Under::Surface, window, cx);
                                        }
                                    });
                                })
                                .when(open, |around| {
                                    around.on_mouse_down_out(move |event, window, cx| {
                                        closes.update(cx, |nav, cx| {
                                            // A press on a name is the name's.
                                            let on_a_name = nav.laid.names.borrow().iter().any(
                                                |(value, name)| {
                                                    name.contains(&event.position)
                                                        && nav.order.contains(value)
                                                },
                                            );
                                            if !on_a_name {
                                                nav.show(None, false, window, cx);
                                            }
                                        });
                                    })
                                })
                                .child(popup),
                        ),
                )
                .with_priority(POPUP_PRIORITY),
            ),
    )
}

/// The surface that shows what is inside a place. [`NavigationMenu`] draws its own with it, and
/// puts it where it belongs.
///
/// shadcn: `NavigationMenuPositioner`, with the popup and the viewport in it.
#[derive(IntoElement)]
pub struct NavigationMenuPositioner {
    base: Div,
    shown: f32,
}
part!(NavigationMenuPositioner);

impl NavigationMenuPositioner {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            shown: 1.,
        }
    }

    /// How much of it is there.
    fn faded(mut self, shown: f32) -> Self {
        self.shown = shown;
        self
    }
}

/// `shadow ring-1 ring-foreground/10`.
fn floats(shown: f32, cx: &App) -> Vec<BoxShadow> {
    let mut shadow = tokens::elevation(tokens::Elevation::Ring, cx);
    shadow.extend(tokens::shadow_sm());
    // The fill does not hide the shadow under it until it is opaque.
    for layer in &mut shadow {
        layer.color = layer.color.opacity(shown.powi(3));
    }
    shadow
}

impl RenderOnce for NavigationMenuPositioner {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let shown = self.shown.clamp(0., 1.);
        // `rounded-lg bg-popover text-popover-foreground shadow ring-1 ring-foreground/10`
        dressed(self.base, |base| {
            base.rounded(tokens::rounded_lg(cx))
                .bg(colors(cx).popover)
                .text_color(colors(cx).popover_foreground)
                .shadow(floats(shown, cx))
        })
        .opacity(shown)
    }
}

/// `inline-flex h-9 w-max items-center justify-center rounded-lg px-2.5 py-1.5 text-sm
/// font-medium`: the look of a name, for a link that stands in the row beside the names too.
///
/// shadcn: `navigationMenuTriggerStyle`.
pub fn navigation_menu_trigger_style<E: gpui_kit::Styled>(base: E, cx: &App) -> E {
    let (size, line) = TEXT_SM;
    dressed(base, |base| {
        base.relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(rem(2.25))
            .rounded(tokens::rounded_lg(cx))
            .px(rem(0.625))
            .py(rem(0.375))
            .text_size(size)
            .line_height(line)
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
    })
}

/// The name of a place with a surface, and a chevron that turns as it opens.
///
/// shadcn: `NavigationMenuTrigger`.
#[derive(IntoElement)]
pub struct NavigationMenuTrigger {
    base: Stateful<Div>,
    children: SmallVec<[AnyElement; 1]>,
    open: bool,
    disabled: bool,
}
part!(NavigationMenuTrigger, children);
impl StatefulInteractiveElement for NavigationMenuTrigger {}

impl NavigationMenuTrigger {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div().id("navigation-menu-trigger"),
            children: SmallVec::new(),
            open: false,
            disabled: false,
        }
    }

    /// Its surface is open (`data-popup-open`).
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// Its surface cannot be opened now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Known by the value of its place.
    fn named(mut self, value: SharedString) -> Self {
        self.base.interactivity().element_id = Some(value.into());
        self
    }
}

impl RenderOnce for NavigationMenuTrigger {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted = colors(cx).muted;
        let ring = colors(cx).ring;
        let rest = if self.open {
            // `data-popup-open:bg-muted/50`
            muted.opacity(0.5)
        } else {
            muted.opacity(0.)
        };
        // `transition duration-300 group-data-popup-open:rotate-180`
        let id = self.base.interactivity().element_id.clone();
        let half = if self.open { 0.5 } else { 0. };
        let turned = match id {
            Some(id) if tokens::animates(cx) => gpui_kit::base::motion::transition(
                (id, "chevron"),
                half,
                gpui_kit::base::motion::Transition::new(TURNS),
                window,
                cx,
            ),
            _ => half,
        };
        let corner = tokens::rounded_lg(cx);
        let trigger = navigation_menu_trigger_style(self.base, cx)
            .role(Role::Button)
            .aria_expanded(self.open)
            .cursor_pointer()
            .bg(rest)
            .when(self.disabled, |trigger| trigger.opacity(0.5))
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .when(!self.disabled, |trigger| {
                trigger.hover(|trigger| trigger.bg(muted))
            })
            .children(self.children)
            .child(
                // `relative top-px ml-1 size-3`, after a space between the words and it
                div()
                    .debug_selector(|| "navigation-menu-chevron".into())
                    .relative()
                    .top(px(1.))
                    .ml(rem(0.25))
                    .child(
                        Icon::new(IconName::ChevronDown)
                            .size(rem(0.75))
                            .turned(turned),
                    ),
            );
        // `focus:bg-muted focus-visible:ring-3 focus-visible:ring-ring/50`
        focus_mark(trigger, cx, |style| style.bg(muted)).child(focus_lines(
            tokens::Outline::bare(corner),
            vec![(px(3.), ring.opacity(0.5))],
            None,
            cx,
        ))
    }
}

/// Said to the links inside a surface.
struct InSurface;

/// What a surface shows.
///
/// shadcn: `NavigationMenuContent`.
#[derive(IntoElement)]
pub struct NavigationMenuContent {
    base: Div,
}
part!(NavigationMenuContent);

impl NavigationMenuContent {
    /// Nothing.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for NavigationMenuContent {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `h-full w-auto p-1`
        let content = dressed(self.base, |base| base.p(rem(0.25)));
        provide(Rc::new(InSurface), content)
    }
}

/// A link to a place.
///
/// shadcn: `NavigationMenuLink`.
#[derive(IntoElement)]
pub struct NavigationMenuLink {
    base: Stateful<Div>,
    active: bool,
    as_trigger: bool,
}
part!(NavigationMenuLink);
impl StatefulInteractiveElement for NavigationMenuLink {}

impl NavigationMenuLink {
    /// Without words.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div().id(id),
            active: false,
            as_trigger: false,
        }
    }

    /// It leads to where one is (`data-active`).
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// It looks as the names beside it in the row do: `className={navigationMenuTriggerStyle()}`.
    pub fn trigger_style(mut self) -> Self {
        self.as_trigger = true;
        self
    }
}

impl RenderOnce for NavigationMenuLink {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let inside = current::<InSurface>().is_some();
        let (muted, ring) = (colors(cx).muted, colors(cx).ring);
        let (size, line) = TEXT_SM;
        // `rounded-lg in-data-[slot=navigation-menu-content]:rounded-md`
        let corner = if inside {
            tokens::rounded_md(cx)
        } else {
            tokens::rounded_lg(cx)
        };
        let base = if self.as_trigger {
            navigation_menu_trigger_style(self.base, cx)
        } else {
            self.base
        };
        // `flex items-center gap-2 rounded-lg p-2 text-sm data-active:bg-muted/50`
        let link = dressed(base, |base| {
            base.relative()
                .flex()
                .items_center()
                .gap(rem(0.5))
                .rounded(corner)
                .p(rem(0.5))
                .text_size(size)
                .line_height(line)
                .cursor_pointer()
                .when(self.active, |base| base.bg(muted.opacity(0.5)))
        })
        .role(Role::Link)
        .tab_index(0)
        .on_any_mouse_down(|_, window, _| window.prevent_default())
        .hover(|link| link.bg(muted));
        let link = focus_mark(link, cx, |style| style.bg(muted));
        // `**:data-[slot=navigation-menu-link]:focus:ring-0`: in a surface the fill alone shows it.
        link.when(!inside, |link| {
            link.child(focus_lines(
                tokens::Outline::bare(corner),
                vec![(px(3.), ring.opacity(0.5))],
                None,
                cx,
            ))
        })
    }
}

/// A small corner over the edge of a surface, that points at its name.
///
/// shadcn: `NavigationMenuIndicator`.
#[derive(IntoElement)]
pub struct NavigationMenuIndicator {
    base: Div,
}
part!(NavigationMenuIndicator, styled);

impl NavigationMenuIndicator {
    /// The corner. It stands under what it is a child of.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for NavigationMenuIndicator {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = colors(cx).border;
        let round = tokens::rounded_sm(cx);
        // `flex h-1.5 items-end justify-center overflow-hidden`, and in it `relative top-[60%] h-2
        // w-2 rotate-45 rounded-tl-sm bg-border`: a square on its corner, seen by its upper half.
        // Its shadow falls where the row cuts it off.
        dressed(self.base, |base| {
            base.relative().h(rem(0.375)).overflow_hidden()
        })
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    let side = rem(0.5);
                    let half = side * std::f32::consts::FRAC_1_SQRT_2;
                    let middle = point(bounds.center().x, bounds.top() + rem(0.35));
                    let tip = middle - point(px(0.), half);
                    // Along a side, as far as the corner is round.
                    let along = round.min(side) * std::f32::consts::FRAC_1_SQRT_2;
                    let mut path = PathBuilder::fill();
                    path.move_to(tip + point(-along, along));
                    path.curve_to(tip + point(along, along), tip);
                    path.line_to(middle + point(half, px(0.)));
                    path.line_to(middle + point(px(0.), half));
                    path.line_to(middle - point(half, px(0.)));
                    path.close();
                    // A path of finite points is always built.
                    if let Ok(path) = path.build() {
                        window.paint_path(path, color);
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
    }
}
