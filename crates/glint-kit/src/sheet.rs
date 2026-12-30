//! `sheet`: a dialog that comes in from an edge of the window and stands along it.
//!
//! ```ignore
//! Sheet::new("profile")
//!     .trigger(SheetTrigger::new(Button::new("edit").outline().label("Edit profile")))
//!     .content(
//!         SheetContent::new()
//!             .child(
//!                 SheetHeader::new()
//!                     .child(SheetTitle::new().child("Edit profile"))
//!                     .child(SheetDescription::new().child("Others see it.")),
//!             )
//!             .child(form)
//!             .child(SheetFooter::new().child(SheetClose::new(Button::new("ok").label("Save")))),
//!     )
//! ```
//!
//! Esc, a press beside it, its × and a [`SheetClose`] close it. The keyboard stays in it while it
//! is open, and goes back to where it was.

use std::rc::Rc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Div, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div, relative,
};
use smallvec::SmallVec;

pub use crate::layer::LayerHandle as SheetHandle;

use crate::button::{Button, ButtonSize, ButtonVariant};
use crate::collapsible::{Openness, opens};
use crate::context::current;
use crate::layer::{self, Manner, Standing, Ways, Within, closes, pressed, presses, toggles};
use crate::moving::IN_OUT;
use crate::part::{dressed, part};
use crate::tokens::{self, TEXT_BASE, TEXT_SM, colors, rem};

/// `transition duration-200 ease-in-out`.
const COMES: Duration = Duration::from_millis(200);
/// `transition-opacity duration-150`: the window behind it.
const DARKENS: Duration = Duration::from_millis(150);
/// `translate-x-[2.5rem]`: how far from its place it starts.
const AWAY: f32 = 2.5;

/// The edge a sheet comes from.
///
/// shadcn: `side`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SheetSide {
    /// `top`: as wide as the window, as high as what is in it.
    Top,
    /// `right`: as high as the window.
    #[default]
    Right,
    /// `bottom`.
    Bottom,
    /// `left`.
    Left,
}

/// A sheet over the window while it is open, and what opens it.
///
/// shadcn: `Sheet`.
#[derive(IntoElement)]
pub struct Sheet {
    id: ElementId,
    opens: Openness,
    handle: Option<SheetHandle>,
    label: Option<SharedString>,
    trigger: Option<SheetTrigger>,
    content: Option<SheetContent>,
}
opens!(Sheet);

impl Sheet {
    /// A closed one, until its trigger, its handle or its owner says otherwise.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            opens: Openness::default(),
            handle: None,
            label: None,
            trigger: None,
            content: None,
        }
    }

    /// What opens and closes it from elsewhere.
    pub fn handle(mut self, handle: SheetHandle) -> Self {
        self.handle = Some(handle);
        self
    }

    /// The name assistive technology reads: its title.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// The button that opens it, drawn where the sheet is written.
    pub fn trigger(mut self, trigger: SheetTrigger) -> Self {
        self.trigger = Some(trigger);
        self
    }

    /// What it shows.
    pub fn content(mut self, content: SheetContent) -> Self {
        self.content = Some(content);
        self
    }
}

impl RenderOnce for Sheet {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = layer::state(&self.id, window, cx);
        let handle = layer::handle_of(&state, self.handle, self.opens, cx);
        let ways = Ways {
            surface: (IN_OUT, COMES),
            veil: (IN_OUT, DARKENS),
            rest: (1., 1.),
            held: false,
        };
        let standing = Standing::new(state, handle.clone(), ways, window, cx);
        let trigger = self.trigger.map(|trigger| {
            pressed(trigger.button, trigger.on_click, toggles(handle)).open(standing.open)
        });
        let sheet = self
            .content
            .filter(|_| !standing.is_gone(cx))
            .map(|content| {
                let overlay = SheetOverlay::new().opacity(standing.veil);
                let manner = Manner {
                    modal: true,
                    label: self.label,
                    own_press: Rc::default(),
                };
                layer::over_the_window(
                    &self.id,
                    &standing,
                    manner,
                    overlay.into_any_element(),
                    content.into_any_element(),
                    window,
                    cx,
                )
            });
        // By itself it takes no room.
        div()
            .when(trigger.is_none(), |div| div.absolute())
            .children(trigger)
            .children(sheet)
    }
}

presses! {
    /// The button that opens a sheet ([`Sheet::trigger`]).
    ///
    /// shadcn: `SheetTrigger`.
    SheetTrigger
}

presses! {
    /// A button that closes the sheet it is in.
    ///
    /// shadcn: `SheetClose`.
    SheetClose
}

impl RenderOnce for SheetTrigger {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // Outside of a sheet it has nothing to open.
        pressed(self.button, self.on_click, Rc::new(|_, _| {}))
    }
}

impl RenderOnce for SheetClose {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        pressed(self.button, self.on_click, closes())
    }
}

/// The darkened window behind a sheet.
///
/// shadcn: `SheetOverlay`, which its file keeps to itself.
#[derive(IntoElement)]
pub(crate) struct SheetOverlay {
    base: Div,
}
part!(SheetOverlay);

impl SheetOverlay {
    pub(crate) fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for SheetOverlay {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // `fixed inset-0 z-50 bg-black/10`
        dressed(self.base, |base| {
            base.absolute().inset_0().bg(tokens::scrim(cx)).occlude()
        })
    }
}

/// The surface of a sheet, along the edge it comes from. With nothing said about it, it has a ×.
///
/// shadcn: `SheetContent`.
#[derive(IntoElement)]
pub struct SheetContent {
    base: Div,
    children: SmallVec<[AnyElement; 3]>,
    side: SheetSide,
    cross: bool,
    cross_label: SharedString,
}
part!(SheetContent, children);

impl SheetContent {
    /// An empty one at the right.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            children: SmallVec::new(),
            side: SheetSide::Right,
            cross: true,
            cross_label: "Close".into(),
        }
    }

    /// The edge it comes from.
    pub fn side(mut self, side: SheetSide) -> Self {
        self.side = side;
        self
    }

    /// Whether it has a × (`showCloseButton`).
    pub fn show_close_button(mut self, show: bool) -> Self {
        self.cross = show;
        self
    }

    /// What assistive technology calls the ×: "Close", unless said in another language.
    pub fn close_label(mut self, label: impl Into<SharedString>) -> Self {
        self.cross_label = label.into();
        self
    }
}

impl RenderOnce for SheetContent {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let shown = current::<Within>().map_or(1., |within| within.shown);
        let away = rem(AWAY) * (shown - 1.);
        let border = colors(cx).border;
        let (size, line) = TEXT_SM;
        let side = self.side;
        // The fill does not hide the shadow under it until it is opaque.
        let mut shadow = tokens::shadow_lg();
        for layer in &mut shadow {
            layer.color = layer.color.opacity(shown.clamp(0., 1.).powi(3));
        }
        // `fixed z-50 flex flex-col gap-4 bg-popover bg-clip-padding text-sm
        // text-popover-foreground shadow-lg`, and by the side `inset-y-0 right-0 h-full w-3/4
        // border-l sm:max-w-sm` or `inset-x-0 bottom-0 h-auto border-t`
        dressed(self.base, |base| {
            base.absolute()
                .flex()
                .flex_col()
                .gap(rem(1.))
                .text_color(colors(cx).popover_foreground)
                .text_size(size)
                .line_height(line)
                .shadow(shadow)
                .border_color(border)
                .map(|base| match side {
                    SheetSide::Top => base.top(away).left_0().right_0().border_b_1(),
                    SheetSide::Bottom => base.bottom(away).left_0().right_0().border_t_1(),
                    SheetSide::Left => base.left(away).border_r_1(),
                    SheetSide::Right => base.right(away).border_l_1(),
                })
                .when(matches!(side, SheetSide::Left | SheetSide::Right), |base| {
                    base.top_0()
                        .h_full()
                        .w(relative(0.75))
                        .when(tokens::is_wide(window, 40.), |base| base.max_w(rem(24.)))
                })
        })
        .opacity(shown.clamp(0., 1.))
        .occlude()
        // `bg-clip-padding`: the fill ends where the border starts.
        .child(div().absolute().inset_0().bg(colors(cx).popover))
        .children(self.children)
        .when(self.cross, |sheet| {
            // `<Button variant="ghost" className="absolute top-3 right-3" size="icon-sm">`
            let cross = Button::new("sheet-close")
                .variant(ButtonVariant::Ghost)
                .size(ButtonSize::IconSm)
                .icon(IconName::X)
                .accessibility_label(self.cross_label)
                .debug_selector(|| "sheet-close".into());
            sheet.child(
                div()
                    .absolute()
                    .top(rem(0.75))
                    .right(rem(0.75))
                    .child(SheetClose::new(cross)),
            )
        })
    }
}

/// The title and the description of a sheet.
///
/// shadcn: `SheetHeader`.
#[derive(IntoElement)]
pub struct SheetHeader {
    base: Div,
}
part!(SheetHeader);

impl SheetHeader {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for SheetHeader {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `flex flex-col gap-0.5 p-4`
        dressed(self.base, |base| {
            base.flex().flex_col().gap(rem(0.125)).p(rem(1.))
        })
    }
}

/// The buttons of a sheet, at its end.
///
/// shadcn: `SheetFooter`.
#[derive(IntoElement)]
pub struct SheetFooter {
    base: Div,
}
part!(SheetFooter);

impl SheetFooter {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for SheetFooter {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // `mt-auto flex flex-col gap-2 p-4`
        dressed(self.base, |base| {
            base.mt_auto().flex().flex_col().gap(rem(0.5)).p(rem(1.))
        })
    }
}

/// What a sheet is.
///
/// shadcn: `SheetTitle`.
#[derive(IntoElement)]
pub struct SheetTitle {
    base: Div,
}
part!(SheetTitle);

impl SheetTitle {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

/// `text-base font-medium text-foreground`: the title of a sheet and of a drawer.
pub(crate) fn title(base: Div, cx: &App) -> Div {
    let (size, line) = TEXT_BASE;
    dressed(base, |base| {
        base.text_size(size)
            .line_height(line)
            .font_weight(FontWeight::MEDIUM)
            .text_color(colors(cx).foreground)
    })
}

/// `text-sm text-muted-foreground`: what is under it.
pub(crate) fn description(base: Div, cx: &App) -> Div {
    let (size, line) = TEXT_SM;
    dressed(base, |base| {
        base.text_size(size)
            .line_height(line)
            .text_color(colors(cx).muted_foreground)
    })
}

impl RenderOnce for SheetTitle {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        title(self.base, cx)
    }
}

/// A sentence or two under the title.
///
/// shadcn: `SheetDescription`.
#[derive(IntoElement)]
pub struct SheetDescription {
    base: Div,
}
part!(SheetDescription);

impl SheetDescription {
    /// An empty one.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for SheetDescription {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        description(self.base, cx)
    }
}
