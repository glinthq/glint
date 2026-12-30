//! `carousel`: slides in a row, of which one sees one or a few.
//!
//! ```ignore
//! Carousel::new("pictures")
//!     .options(CarouselOptions { looped: true, ..CarouselOptions::default() })
//!     .child(CarouselContent::new().children(pictures.map(|it| CarouselItem::new().child(it))))
//!     .child(CarouselPrevious::new())
//!     .child(CarouselNext::new())
//! ```
//!
//! The buttons beside it, ← and →, and a drag go from one slide to the next. An application that
//! moves it by itself, or shows which slide it is at, holds a [`CarouselApi`].
//!
//! How it moves is Embla's, which shadcn's stands on (`carousel_engine.rs`), and not
//! gpui-component's carousel: that one stops at every slide, whether or not there is more to see,
//! goes round by leaping back, and moves by the wheel, which here scrolls what the carousel is in.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::base::{LayoutDirection, LogicalStyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, Context, DispatchPhase, Div, Element, ElementId,
    Entity, EventEmitter, FocusHandle, GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId,
    InteractiveElement as _, IntoElement, KeyDownEvent, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, RenderOnce, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, point,
    px, relative,
};

use crate::Icon;
use crate::button::{Button, ButtonSize, ButtonVariant};
pub use crate::carousel_engine::{CarouselAlign, CarouselContain, CarouselOptions, CarouselStep};
use crate::carousel_engine::{Engine, Happened, Laid, Slide};
use crate::context::{current, provide};
use crate::part::{dressed, part};
use crate::tokens::{self, rem};

/// Which way the slides go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CarouselOrientation {
    /// Side by side.
    #[default]
    Horizontal,
    /// One under another.
    Vertical,
}

/// What a carousel tells who holds its [`CarouselApi`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CarouselEvent {
    /// It goes to another stop.
    Select,
    /// It stands again.
    Settle,
    /// Its slides or its size are others: it was laid out anew.
    ReInit,
}

/// What a carousel is at, and how it is sent elsewhere.
///
/// shadcn: `CarouselApi`, by the name `setApi` gives it out.
#[derive(Clone)]
pub struct CarouselApi(Entity<Row>);

/// The row of a carousel and the keyboard in it.
struct Row {
    engine: Engine,
    /// Each slide's, to see the one the keyboard comes to.
    focus: Vec<(FocusHandle, Subscription)>,
}
impl EventEmitter<CarouselEvent> for Row {}

impl Row {
    fn tell(&mut self, happened: Happened, cx: &mut Context<Self>) {
        match happened {
            Happened::Nothing => {}
            Happened::Selected => cx.emit(CarouselEvent::Select),
            Happened::Settled => cx.emit(CarouselEvent::Settle),
        }
        cx.notify();
    }
}

impl CarouselApi {
    /// One for the carousel that is given it ([`Carousel::api`]).
    pub fn new(cx: &mut App) -> Self {
        Self(cx.new(|_| Row {
            engine: Engine::new(CarouselOptions::default()),
            focus: Vec::new(),
        }))
    }

    fn go(&self, cx: &mut App, go: impl FnOnce(&mut Engine, bool) -> Happened) {
        let jumps = !tokens::animates(cx);
        self.0.update(cx, |row, cx| {
            let happened = go(&mut row.engine, jumps);
            row.tell(happened, cx);
            if jumps && happened == Happened::Selected {
                row.tell(Happened::Settled, cx);
            }
        });
    }

    /// Goes to the next stop.
    pub fn scroll_next(&self, cx: &mut App) {
        self.go(cx, |engine, jumps| engine.scroll_by(1, jumps));
    }

    /// Goes to the one before.
    pub fn scroll_prev(&self, cx: &mut App) {
        self.go(cx, |engine, jumps| engine.scroll_by(-1, jumps));
    }

    /// Goes to the stop `index`, counted from 0.
    pub fn scroll_to(&self, index: usize, cx: &mut App) {
        self.go(cx, |engine, jumps| engine.scroll_to(index, jumps, 0.));
    }

    /// Whether there is a next stop.
    pub fn can_scroll_next(&self, cx: &App) -> bool {
        self.0.read(cx).engine.can_scroll(1)
    }

    /// Whether there is one before.
    pub fn can_scroll_prev(&self, cx: &App) -> bool {
        self.0.read(cx).engine.can_scroll(-1)
    }

    /// The stop it is at, or goes to.
    pub fn selected_scroll_snap(&self, cx: &App) -> usize {
        self.0.read(cx).engine.index()
    }

    /// The stop it was at before.
    pub fn previous_scroll_snap(&self, cx: &App) -> usize {
        self.0.read(cx).engine.previous_index()
    }

    /// Its stops, each by how far along it is, from 0 to 1.
    pub fn scroll_snap_list(&self, cx: &App) -> Vec<f32> {
        self.0.read(cx).engine.snap_list()
    }

    /// How far along it is now, from 0 to 1.
    pub fn scroll_progress(&self, cx: &App) -> f32 {
        self.0.read(cx).engine.progress()
    }

    /// The slides of which something is seen.
    pub fn slides_in_view(&self, cx: &App) -> Vec<usize> {
        self.0.read(cx).engine.in_view()
    }

    /// Tells what happens to it, for as long as the subscription is kept.
    #[must_use = "it is told for as long as the subscription is kept"]
    pub fn on(
        &self,
        cx: &mut App,
        mut tell: impl FnMut(&Self, CarouselEvent, &mut App) + 'static,
    ) -> Subscription {
        cx.subscribe(&self.0, move |row, event, cx| tell(&Self(row), *event, cx))
    }
}

/// What the parts of a carousel know of it.
struct Within {
    api: CarouselApi,
    vertical: bool,
    options: CarouselOptions,
}

/// Slides in a row, and what goes from one to the next.
///
/// shadcn: `Carousel`.
#[derive(IntoElement)]
pub struct Carousel {
    base: Div,
    id: ElementId,
    label: Option<SharedString>,
    orientation: CarouselOrientation,
    options: CarouselOptions,
    api: Option<CarouselApi>,
    children: Vec<AnyElement>,
}
part!(Carousel, children);

impl Carousel {
    /// One without slides: it takes a [`CarouselContent`] and the two buttons.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div(),
            id: id.into(),
            label: None,
            orientation: CarouselOrientation::Horizontal,
            options: CarouselOptions::default(),
            api: None,
            children: Vec::new(),
        }
    }

    /// Which way its slides go. One that goes down has a [`CarouselContent`] with a height.
    pub fn orientation(mut self, orientation: CarouselOrientation) -> Self {
        self.orientation = orientation;
        self
    }

    /// How it moves (`opts`).
    pub fn options(mut self, options: CarouselOptions) -> Self {
        self.options = options;
        self
    }

    /// What its owner moves it by (`setApi`).
    pub fn api(mut self, api: &CarouselApi) -> Self {
        self.api = Some(api.clone());
        self
    }

    /// The name assistive technology reads.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }
}

/// The owner's [`CarouselApi`], or its own, and what draws the carousel again when it moves.
struct Kept {
    api: CarouselApi,
    _moves: Subscription,
}

impl RenderOnce for Carousel {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let name = self.api.as_ref().map_or_else(
            || SharedString::from("own"),
            |api| format!("api-{}", api.0.entity_id()).into(),
        );
        let given = self.api;
        let kept = window.use_keyed_state((self.id.clone(), name), cx, |_, cx| {
            let api = given.unwrap_or_else(|| CarouselApi::new(cx));
            let moves = cx.observe(&api.0, |_, _, cx| cx.notify());
            Kept { api, _moves: moves }
        });
        let api = kept.read(cx).api.clone();
        let vertical = self.orientation == CarouselOrientation::Vertical;
        let within = Rc::new(Within {
            api: api.clone(),
            vertical,
            options: self.options,
        });
        let children = self.children.into_iter();
        // `relative`
        dressed(self.base, |base| base.relative())
            .id(self.id)
            .role(Role::Region)
            .when_some(self.label, |base, label| base.aria_label(label))
            .on_key_down(move |event: &KeyDownEvent, _, cx| {
                if event.keystroke.modifiers.modified() {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "left" => api.scroll_prev(cx),
                    "right" => api.scroll_next(cx),
                    _ => return,
                }
                cx.stop_propagation();
            })
            .children(children.map(move |child| provide(within.clone(), child)))
    }
}

/// The part of a carousel in which its slides are seen. Styling it styles the row in it.
///
/// shadcn: `CarouselContent`.
#[derive(IntoElement)]
pub struct CarouselContent {
    base: Div,
    items: Vec<CarouselItem>,
}
part!(CarouselContent, styled);

impl CarouselContent {
    /// One without slides.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            items: Vec::new(),
        }
    }

    /// One more slide.
    pub fn child(mut self, item: CarouselItem) -> Self {
        self.items.push(item);
        self
    }

    /// More slides.
    pub fn children(mut self, items: impl IntoIterator<Item = CarouselItem>) -> Self {
        self.items.extend(items);
        self
    }
}

impl RenderOnce for CarouselContent {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(within) = current::<Within>() else {
            // Without a carousel around it it is a row.
            return div()
                .overflow_hidden()
                .child(self.base.flex().children(self.items));
        };
        let vertical = within.vertical;
        let count = self.items.len();
        let focus = slide_focus(&within.api, count, window, cx);
        let ids = Rc::new(RefCell::new(Vec::with_capacity(count)));
        let items: Vec<_> = self
            .items
            .into_iter()
            .zip(focus)
            .enumerate()
            .map(|(ix, (mut item, focus))| {
                item.focus = Some(focus);
                Shifted {
                    ix,
                    api: within.api.clone(),
                    vertical,
                    ids: ids.clone(),
                    child: item.into_any_element(),
                }
            })
            .collect();
        // `flex -ml-4`, or `flex -mt-4 flex-col`
        let row = dressed(self.base, |row| {
            if vertical {
                row.flex().flex_col().mt(rem(-1.))
            } else {
                row.flex().flex_row_dir(cx).ms(rem(-1.), cx)
            }
        })
        .children(items);
        div().overflow_hidden().child(Track {
            within,
            ids,
            child: row.into_any_element(),
        })
    }
}

/// A handle for each slide. The one the keyboard comes to by Tab is brought into view.
fn slide_focus(
    api: &CarouselApi,
    count: usize,
    window: &mut Window,
    cx: &mut App,
) -> Vec<FocusHandle> {
    let had = api.0.read(cx).focus.len();
    for ix in had..count {
        let handle = cx.focus_handle();
        let row = api.0.downgrade();
        let comes = window.on_focus_in(&handle, cx, move |window, cx| {
            if !window.last_input_was_keyboard() {
                return;
            }
            let Some(row) = row.upgrade() else { return };
            row.update(cx, |row, cx| {
                if let Some(stop) = row.engine.stop_of(ix) {
                    let happened = row.engine.scroll_to(stop, true, 0.);
                    row.tell(happened, cx);
                }
            });
        });
        api.0.update(cx, |row, _| row.focus.push((handle, comes)));
    }
    api.0.update(cx, |row, _| {
        row.focus.truncate(count);
        row.focus.iter().map(|(handle, _)| handle.clone()).collect()
    })
}

/// One slide. It is as wide as the carousel, unless it is given a width (`basis-1/3`).
///
/// shadcn: `CarouselItem`.
#[derive(IntoElement)]
pub struct CarouselItem {
    base: Div,
    focus: Option<FocusHandle>,
}
part!(CarouselItem);

impl CarouselItem {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            focus: None,
        }
    }

    /// `basis-1/2`, `basis-1/3`: how much of the carousel it takes, of 1.
    pub fn basis(mut self, part: f32) -> Self {
        self.base = self.base.flex_basis(relative(part));
        self
    }
}

impl RenderOnce for CarouselItem {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let vertical = current::<Within>().is_some_and(|within| within.vertical);
        // `min-w-0 shrink-0 grow-0 basis-full`, and `pl-4` or `pt-4`
        dressed(self.base, |base| {
            let base = base.min_w_0().flex_none().flex_basis(relative(1.));
            if vertical {
                base.pt(rem(1.))
            } else {
                base.ps(rem(1.), cx)
            }
        })
        .id("slide")
        .role(Role::Group)
        .when_some(self.focus, |slide, focus| {
            slide
                // It only sees the keyboard come to what is in it, and takes it at no press.
                .track_focus(&focus.tab_stop(false))
                .on_any_mouse_down(|_, window, _| window.prevent_default())
        })
    }
}

/// How far along the way of the slides something is.
fn along(vertical: bool, length: Point<Pixels>) -> f32 {
    if vertical { length.y } else { length.x }.as_f32()
}

fn offset(vertical: bool, rtl: bool, by: f32) -> Point<Pixels> {
    if vertical {
        point(px(0.), px(by))
    } else {
        point(px(if rtl { -by } else { by }), px(0.))
    }
}

/// A slide in the row: at the other end of it while a carousel goes round.
struct Shifted {
    ix: usize,
    api: CarouselApi,
    vertical: bool,
    ids: Rc<RefCell<Vec<LayoutId>>>,
    child: AnyElement,
}

impl Element for Shifted {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        // Each slide's own state, as the same content may be in all.
        Some(("slide", self.ix).into())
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
        let id = self.child.request_layout(window, cx);
        self.ids.borrow_mut().push(id);
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let rtl = LayoutDirection::global(cx).is_rtl();
        let shift = self.api.0.read(cx).engine.shift(self.ix);
        let shift = offset(self.vertical, rtl, shift);
        window.with_element_offset(shift, |window| self.child.prepaint(window, cx));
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
        self.child.paint(window, cx);
    }
}

/// The row of slides, moved to where its carousel is, and the pointer that drags it.
struct Track {
    within: Rc<Within>,
    ids: Rc<RefCell<Vec<LayoutId>>>,
    child: AnyElement,
}

impl Track {
    /// The row and its slides, as they are laid out in `row`.
    fn laid(&self, row: Bounds<Pixels>, rtl: bool, window: &mut Window) -> Laid {
        let vertical = self.within.vertical;
        let slides = self.ids.borrow();
        let slides = slides.iter().map(|id| {
            let slide = window.layout_bounds(*id);
            let start = if vertical {
                slide.top() - row.top()
            } else if rtl {
                row.right() - slide.right()
            } else {
                slide.left() - row.left()
            };
            let size = if vertical {
                slide.size.height
            } else {
                slide.size.width
            };
            Slide {
                start: start.as_f32(),
                size: size.as_f32(),
            }
        });
        let slides = slides.collect();
        let view = if vertical {
            row.size.height
        } else {
            row.size.width
        };
        Laid {
            view: view.as_f32(),
            slides,
        }
    }

    fn follow(&self, hitbox: &Hitbox, rtl: bool, window: &mut Window) {
        let vertical = self.within.vertical;
        // Along the way the slides go, from the start.
        let at = move |position: Point<Pixels>| {
            let at = along(vertical, position);
            if rtl && !vertical { -at } else { at }
        };
        let now = |cx: &App| -> Instant { cx.background_executor().now() };
        let row = self.within.api.0.clone();
        let over = hitbox.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble
                && event.button == MouseButton::Left
                && over.is_hovered(window)
            {
                let now = now(cx);
                row.update(cx, |row, _| row.engine.down(at(event.position), now));
            }
        });
        let row = self.within.api.0.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
            if phase != DispatchPhase::Capture || !row.read(cx).engine.is_held() {
                return;
            }
            let now = now(cx);
            row.update(cx, |row, cx| {
                if event.pressed_button == Some(MouseButton::Left) {
                    row.engine.drag(at(event.position), now);
                    cx.notify();
                } else {
                    // It went up outside of the window.
                    let (_, happened) = row.engine.up(now);
                    row.tell(happened, cx);
                }
            });
        });
        let row = self.within.api.0.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            if phase != DispatchPhase::Capture
                || event.button != MouseButton::Left
                || !row.read(cx).engine.is_held()
            {
                return;
            }
            let now = now(cx);
            let stands = !tokens::animates(cx);
            let dragged = row.update(cx, |row, cx| {
                let (dragged, happened) = row.engine.up(now);
                row.tell(happened, cx);
                if stands {
                    let happened = row.engine.arrive();
                    row.tell(happened, cx);
                }
                dragged
            });
            if dragged {
                // What was dragged is not pressed. The slides have heard it already, and wait for
                // the second phase to act.
                cx.stop_propagation();
            }
        });
    }
}

impl Element for Track {
    type RequestLayoutState = LayoutId;
    type PrepaintState = Option<Hitbox>;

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
    ) -> (LayoutId, LayoutId) {
        let id = self.child.request_layout(window, cx);
        (id, id)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut LayoutId,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Hitbox> {
        let rtl = LayoutDirection::global(cx).is_rtl();
        let laid = self.laid(bounds, rtl, window);
        let options = self.within.options;
        let now = cx.background_executor().now();
        let row = self.within.api.0.clone();
        let (anew, happened, moves, by) = row.update(cx, |row, _| {
            let engine = &mut row.engine;
            let anew = engine.lay(laid, options);
            let happened = engine.frame(now);
            (anew, happened, engine.is_moving(), engine.offset())
        });
        if anew || happened == Happened::Settled {
            // Its buttons, and who else asks where it is, were drawn before this.
            cx.defer(move |cx| {
                row.update(cx, |row, cx| {
                    if anew {
                        cx.emit(CarouselEvent::ReInit);
                    }
                    row.tell(happened, cx);
                });
            });
        }
        if moves {
            window.request_animation_frame();
        }
        let hitbox = options
            .watch_drag
            .then(|| window.insert_hitbox(bounds, HitboxBehavior::Normal));
        let by = offset(self.within.vertical, rtl, by);
        window.with_element_offset(by, |window| self.child.prepaint(window, cx));
        hitbox
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut LayoutId,
        hitbox: &mut Option<Hitbox>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        if let Some(hitbox) = hitbox {
            let rtl = LayoutDirection::global(cx).is_rtl();
            self.follow(hitbox, rtl, window);
        }
    }
}

/// The two buttons, which differ in where they stand and where they lead.
macro_rules! button {
    ($(#[$doc:meta])* $name:ident, $words:literal, $icon:ident, $by:literal) => {
        $(#[$doc])*
        #[derive(IntoElement)]
        pub struct $name {
            base: Button,
        }
        part!($name, styled);

        impl $name {
            /// A round button with an arrow.
            #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
            pub fn new() -> Self {
                Self {
                    base: Button::new($words)
                        .variant(ButtonVariant::Outline)
                        .size(ButtonSize::IconSm)
                        .accessibility_label($words),
                }
            }

            /// What it looks like.
            pub fn variant(mut self, variant: ButtonVariant) -> Self {
                self.base = self.base.variant(variant);
                self
            }

            /// How big it is.
            pub fn size(mut self, size: ButtonSize) -> Self {
                self.base = self.base.size(size);
                self
            }

            /// The name assistive technology reads.
            pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
                self.base = self.base.accessibility_label(label);
                self
            }
        }

        impl RenderOnce for $name {
            fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
                let within = current::<Within>();
                let can = within
                    .as_ref()
                    .is_some_and(|within| within.api.0.read(cx).engine.can_scroll($by));
                stands(self.base, IconName::$icon, $by < 0, within.as_deref(), cx)
                    .disabled(!can)
                    .on_click(move |_, _, cx| {
                        if let Some(within) = &within {
                            within.api.go(cx, |engine, jumps| engine.scroll_by($by, jumps));
                        }
                    })
            }
        }
    };
}

button! {
    /// Goes to the slide before. It is off at the first.
    ///
    /// shadcn: `CarouselPrevious`.
    CarouselPrevious, "Previous slide", ChevronLeft, -1
}
button! {
    /// Goes to the next slide. It is off at the last.
    ///
    /// shadcn: `CarouselNext`.
    CarouselNext, "Next slide", ChevronRight, 1
}

/// The button before the slides or the one after them, in its place.
fn stands(
    button: Button,
    icon: IconName,
    before: bool,
    within: Option<&Within>,
    cx: &App,
) -> Button {
    let vertical = within.is_some_and(|within| within.vertical);
    let rtl = LayoutDirection::global(cx).is_rtl();
    // `rotate-90`, and `cn-rtl-flip`
    let turn = match (vertical, rtl) {
        (true, _) => 0.25,
        (false, true) => 0.5,
        (false, false) => 0.,
    };
    let button = button.icon(Icon::new(icon).turned(turn));
    // `absolute rounded-full`
    dressed(button, |button| {
        let button = button.absolute().rounded_full();
        match (vertical, before) {
            // `inset-y-0 -left-12 my-auto`
            (false, true) => button.top_0().bottom_0().my_auto().inset_s(rem(-3.), cx),
            // `inset-y-0 -right-12 my-auto`
            (false, false) => button.top_0().bottom_0().my_auto().inset_e(rem(-3.), cx),
            // `-top-12 left-1/2 -translate-x-1/2`
            (true, true) => button.left_0().right_0().mx_auto().top(rem(-3.)),
            // `-bottom-12 left-1/2 -translate-x-1/2`
            (true, false) => button.left_0().right_0().mx_auto().bottom(rem(-3.)),
        }
    })
}
