//! `message-scroller`: a conversation that keeps to its end, and a button that leads back there.
//!
//! ```ignore
//! let scroller = cx.new(|cx| MessageScrollerState::new(messages.len(), cx));
//! MessageScroller::new("thread", scroller, |ix, window, cx| draw_message(ix, window, cx))
//! ```
//!
//! Ported from gpui-component 0.13.0 (`message_scroller.rs`), Apache-2.0, Copyright Longbridge: the
//! state over GPUI's list, which draws only the rows in sight, and what tells it which rows changed.
//! Changed for Glint: the look, the button and how it comes and goes are shadcn's, the rows go into the
//! ground at the end of the list as shadcn's do, and there is a button to the start too.

use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::base::motion::{Easing, Transition, transition};
use gpui_kit::base::{ScrollBounce, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Axis, Context, Div, ElementId, Entity, FollowMode, Hsla,
    InteractiveElement as _, IntoElement, ListAlignment, ListOffset, ListState, ParentElement as _,
    Pixels, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, StyleRefinement,
    Styled as _, WeakEntity, Window, div, list, px,
};

use crate::button::{Button, ButtonSize};
use crate::fade::fades;
use crate::part::{dressed, part};
use crate::scroll_area::bars;
use crate::tokens::{self, colors, rem};

/// How far out of sight rows are drawn, so that they are there when they come.
const LIST_OVERDRAW: Pixels = px(400.);
/// `duration-200 ease-[cubic-bezier(0.23,1,0.32,1)]`: how the button comes.
const COMES: (Duration, [f32; 4]) = (Duration::from_millis(200), [0.23, 1., 0.32, 1.]);
/// `duration-400 ease-[cubic-bezier(0.7,0,0.84,0)]`: how it goes.
const GOES: (Duration, [f32; 4]) = (Duration::from_millis(400), [0.7, 0., 0.84, 0.]);

/// The entity-owned scrolling state for a [`MessageScroller`].
///
/// shadcn: `MessageScrollerProvider`, which keeps it for a part of a page, and the hooks that read
/// it, `useMessageScroller`, `useMessageScrollerScrollable` and `useMessageScrollerVisibility`.
///
/// The state owns only GPUI's virtual-list bookkeeping. Message data remains
/// with the caller and is read by the row renderer passed to
/// [`MessageScroller::new`].
pub struct MessageScrollerState {
    list_state: ListState,
    /// The entity the list's scroll handler notifies, kept so that
    /// [`Self::with_alignment`] can hand it to the list it makes.
    entity: WeakEntity<Self>,
    uniform_item_height: Option<Pixels>,
    /// The hint still has to reach the list. GPUI's list drops every height
    /// hint on its first layout, so a hint is applied once it has laid out.
    uniform_item_height_pending: bool,
    /// Which rows are as high as they will stay ([`Self::with_ready_rows`]).
    ready_rows: Option<ReadyRows>,
}

/// Whether the row of an index is as high as it will stay.
type ReadyRows = Rc<dyn Fn(usize, &App) -> bool>;

impl MessageScrollerState {
    /// Create a state for `item_count` rows and enable tail following.
    ///
    /// The constructor receives the entity context so the list's scroll
    /// handler can safely defer its entity update until GPUI has released the
    /// list's internal borrow.
    pub fn new(item_count: usize, cx: &mut Context<Self>) -> Self {
        let entity = cx.weak_entity();
        Self {
            list_state: Self::list_state(item_count, ListAlignment::Top, &entity),
            entity,
            uniform_item_height: None,
            uniform_item_height_pending: false,
            ready_rows: None,
        }
    }

    fn list_state(
        item_count: usize,
        alignment: ListAlignment,
        entity: &WeakEntity<Self>,
    ) -> ListState {
        let list_state = ListState::new(item_count, alignment, LIST_OVERDRAW);
        list_state.set_follow_mode(FollowMode::Tail);

        let weak_state = entity.clone();
        list_state.set_scroll_handler(move |_, _, cx| {
            let weak_state = weak_state.clone();

            cx.defer(move |cx| {
                weak_state.update(cx, |_, cx| cx.notify()).ok();
            });
        });

        list_state
    }

    /// Estimate every row not yet measured at `height`, so the scrollbar is
    /// sized for the whole transcript before its rows are rendered.
    ///
    /// Measured heights replace the estimate as rows render. [`Self::reset`]
    /// applies it to the new rows too, and so do [`Self::splice`],
    /// [`Self::append`] and [`Self::prepend`] when they add rows out of view,
    /// with an append to the followed tail that holds more rows than the view.
    /// Use it when rows are close to one height; `height` covers the row with
    /// its spacing.
    pub fn with_uniform_item_height(mut self, height: Pixels) -> Self {
        self.uniform_item_height = Some(height);
        self.uniform_item_height_pending = true;
        self
    }

    /// Tell which rows are as high as they will stay. The height of one that is not (a message whose
    /// text is still being read) is not kept: it is measured again each time the list is laid out,
    /// and the rows above it wait. Kept, it would be the height the list scrolls by, and reading up
    /// would jump over what the row got since.
    ///
    /// Whoever draws the rows notifies its view once such a row is ready.
    pub fn with_ready_rows(mut self, ready: impl Fn(usize, &App) -> bool + 'static) -> Self {
        self.ready_rows = Some(Rc::new(ready));
        self.hand_over_ready_rows();
        self
    }

    fn hand_over_ready_rows(&self) {
        if let Some(ready) = self.ready_rows.clone() {
            self.list_state
                .set_item_measurement_readiness(move |row, cx| ready(row, cx));
        }
    }

    /// Set where a transcript shorter than the viewport sits.
    ///
    /// [`ListAlignment::Top`], the default, starts it at the top of the
    /// viewport. [`ListAlignment::Bottom`] ends it at the bottom, next to the
    /// composer, as a messaging app does. A transcript taller than the
    /// viewport scrolls and follows its tail the same with either.
    ///
    /// A bottom-aligned list keeps no row at its top while it shows its end,
    /// so there [`Self::logical_scroll_top`] reports [`Self::item_count`], a
    /// position [`Self::scroll_to_offset`] refuses. Scrolled away from the
    /// end, it reports the row at the top again.
    pub fn with_alignment(mut self, alignment: ListAlignment) -> Self {
        let item_count = self.list_state.item_count();
        self.list_state = Self::list_state(item_count, alignment, &self.entity);
        self.hand_over_ready_rows();
        self
    }

    /// Return the current number of rows known by the virtual list.
    pub fn item_count(&self) -> usize {
        self.list_state.item_count()
    }

    /// Return whether the user has scrolled away from the latest content.
    pub fn is_scrolled_up(&self) -> bool {
        self.list_state.max_offset_for_scrollbar().y > px(0.)
            && !self.list_state.is_following_tail()
            && !self.list_state.is_scrolled_to_end().unwrap_or(false)
    }

    /// Return whether the list is actively following its tail.
    pub fn is_following_tail(&self) -> bool {
        self.list_state.is_following_tail()
    }

    /// Return the row at the top of the viewport and how far into it the list
    /// is scrolled.
    ///
    /// Wheel, trackpad, and scrollbar scrolls, [`Self::scroll_to_item`] and
    /// [`Self::scroll_to_offset`] update it at once. [`Self::scroll_to_end`]
    /// and tail following settle it when the list next lays out; right after
    /// `scroll_to_end`, `item_ix` is [`Self::item_count`] until then. A list
    /// set to [`ListAlignment::Bottom`] keeps that `item_ix` for as long as it
    /// shows its end ([`Self::with_alignment`]).
    pub fn logical_scroll_top(&self) -> ListOffset {
        self.list_state.logical_scroll_top()
    }

    /// Reset the list to `item_count` rows.
    pub fn reset(&mut self, item_count: usize, cx: &mut Context<Self>) {
        match self.uniform_item_height {
            Some(height) if !self.uniform_item_height_pending => {
                self.list_state
                    .reset_with_uniform_height(item_count, height);
            }
            _ => self.list_state.reset(item_count),
        }
        self.list_state.set_follow_mode(FollowMode::Tail);
        cx.notify();
    }

    /// Replace `old_range` with `count` new rows.
    ///
    /// Returns `false` when the range is outside the current list and leaves
    /// the state unchanged.
    pub fn splice(
        &mut self,
        old_range: Range<usize>,
        count: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.valid_range(&old_range) {
            return false;
        }

        let neighbor = old_range.start.checked_sub(1);
        let touches_start = old_range.start == 0;
        let hint = self.hint_for_rows_added_out_of_view(&old_range, count);
        self.list_state.splice(old_range, count);

        // GPUI puts the new rows in with no height hint, so rows added out of
        // view would count for nothing in the scrollbar until they are laid
        // out. Hand them the hint, as `reset` does.
        if let Some(height) = hint {
            drop(self.list_state.clone().with_uniform_item_height(height));
        }

        // The default row wrapper pads every row except the last, so a row
        // whose "last" status may have flipped carries a stale measured
        // height. Remeasure the new last row and the survivor next to the
        // splice.
        if let Some(last) = self.list_state.item_count().checked_sub(1) {
            self.list_state.remeasure_items(last..last + 1);
            if let Some(neighbor) = neighbor.filter(|neighbor| *neighbor != last) {
                self.list_state.remeasure_items(neighbor..neighbor + 1);
            }
        }

        // A surviving former first row may have lost its list inset, or a
        // surviving row may have become the first after a removal.
        if touches_start {
            for index in [0, count] {
                if index < self.list_state.item_count() {
                    self.list_state.remeasure_items(index..index + 1);
                }
            }
        }

        cx.notify();
        true
    }

    /// Append `count` rows to the end of the list.
    ///
    /// Append rows that come together in one call: with a uniform item height
    /// and the tail followed, an append whose rows fit in the view gets no
    /// height hint, so many `append(1)` in one frame leave the rows that end
    /// up above the view uncounted in the scrollbar until they are laid out.
    pub fn append(&mut self, count: usize, cx: &mut Context<Self>) -> bool {
        let item_count = self.list_state.item_count();
        self.splice(item_count..item_count, count, cx)
    }

    /// Prepend `count` rows while preserving the current scroll anchor.
    pub fn prepend(&mut self, count: usize, cx: &mut Context<Self>) -> bool {
        self.splice(0..0, count, cx)
    }

    /// Mark all rows for remeasurement while preserving a proportional anchor.
    pub fn remeasure(&mut self, cx: &mut Context<Self>) {
        self.list_state.remeasure();
        cx.notify();
    }

    /// Mark rows in `range` for remeasurement while preserving an item anchor.
    ///
    /// Returns `false` when the range is outside the current list.
    pub fn remeasure_items(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> bool {
        if !self.valid_range(&range) {
            return false;
        }

        self.list_state.remeasure_items(range);
        cx.notify();
        true
    }

    /// Scroll to the row at `index`, if it exists.
    pub fn scroll_to_item(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        self.scroll_to_offset(
            ListOffset {
                item_ix: index,
                offset_in_item: px(0.),
            },
            cx,
        )
    }

    /// Scroll to a position [`Self::logical_scroll_top`] returned, if its row exists:
    /// the row at the top of the viewport and how far into it the list is scrolled.
    ///
    /// Restores a saved reading position to the pixel, where [`Self::scroll_to_item`]
    /// puts the top of the row at the top of the viewport.
    pub fn scroll_to_offset(&mut self, offset: ListOffset, cx: &mut Context<Self>) -> bool {
        if offset.item_ix >= self.list_state.item_count() {
            return false;
        }

        self.list_state.scroll_to(offset);
        cx.notify();
        true
    }

    /// Scroll by `distance`, down when it is positive, as a wheel over the list does: no further
    /// than its ends, and up lets go of the tail.
    ///
    /// For a wheel over what lies beside the list and looks a part of it.
    pub fn scroll_by(&mut self, distance: Pixels, cx: &mut Context<Self>) {
        let at = -self.list_state.scroll_px_offset_for_scrollbar().y;
        let left = (self.list_state.max_offset_for_scrollbar().y - at).max(px(0.));
        self.list_state.scroll_by(distance.min(left));
        cx.notify();
    }

    /// Resume tail following and scroll to the latest row.
    pub fn scroll_to_end(&mut self, cx: &mut Context<Self>) {
        self.list_state.set_follow_mode(FollowMode::Tail);
        self.list_state.scroll_to_end();
        cx.notify();
    }

    /// The hint to hand over after a splice of `old_range` by `count` rows:
    /// only when the state's hint has reached the list, the splice adds rows,
    /// and they land out of view. GPUI can only hint every row that has none,
    /// which also marks each measured row to be measured again, so a splice
    /// that replaces rows in place (a streaming message) hands over nothing,
    /// and so does a splice into a list that shows its end, as an append to
    /// the followed tail, when its rows and the rows after them fit in the
    /// view: they come into view, and are measured as they are laid out.
    fn hint_for_rows_added_out_of_view(
        &self,
        old_range: &Range<usize>,
        count: usize,
    ) -> Option<Pixels> {
        let height = self
            .uniform_item_height
            .filter(|_| !self.uniform_item_height_pending)?;
        if count <= old_range.len() {
            return None;
        }
        let item_count = self.list_state.item_count();
        // The list shows its end after the splice when it follows its tail and
        // the rows go in at the end, or when it keeps no row at its top: a
        // bottom-aligned list at its end, or any list right after
        // `scroll_to_end`. There the rows after the splice stay at the bottom
        // of the view, so the rows added end up above it only when they and
        // the rows after them do not fit in it. Each row counts at the hint,
        // not at its measured height: rows that a misestimate leaves just
        // above the view are still measured in the list's overdraw.
        let shows_end = self.list_state.is_following_tail() && old_range.start == item_count;
        if shows_end || self.list_state.logical_scroll_top().item_ix >= item_count {
            let rows = count + (item_count - old_range.end);
            let fits = height * rows <= self.list_state.viewport_bounds().size.height;
            return (!fits).then_some(height);
        }
        // Rows put in before the row at the view's top stay above the view, as
        // the list keeps that row in place.
        let above = old_range.end <= self.list_state.logical_scroll_top().item_ix;
        // Rows put in after a row below the view, or after a row not measured,
        // are taken as below the view: a row not measured was never laid out,
        // or a splice in this frame marked it.
        let below = old_range
            .start
            .checked_sub(1)
            .is_some_and(|before| self.list_state.item_is_below_viewport(before) != Some(false));
        (above || below).then_some(height)
    }

    /// Hand the uniform height hint to the list once it has laid out.
    ///
    /// GPUI's list clears every hint whenever its width changes, and its first
    /// layout counts as one, so a hint given earlier would be lost.
    fn apply_pending_uniform_item_height(&mut self, cx: &mut Context<Self>) {
        if !self.uniform_item_height_pending {
            return;
        }
        let Some(height) = self.uniform_item_height else {
            return;
        };
        if self.list_state.viewport_bounds().size.width <= px(0.) {
            return;
        }

        self.uniform_item_height_pending = false;
        drop(self.list_state.clone().with_uniform_item_height(height));
        cx.notify();
    }

    fn valid_range(&self, range: &Range<usize>) -> bool {
        range.start <= range.end && range.end <= self.list_state.item_count()
    }
}

/// Draws the row of an index.
type Row = Box<dyn FnMut(usize, &mut Window, &mut App) -> AnyElement>;

/// A conversation that keeps to its end while one is there, and draws only the messages in sight.
///
/// shadcn: `MessageScroller`, with its `MessageScrollerViewport`, `MessageScrollerContent` and
/// `MessageScrollerItem` in it: GPUI's list is all three.
#[derive(IntoElement)]
pub struct MessageScroller {
    base: Div,
    id: ElementId,
    state: Entity<MessageScrollerState>,
    row: Row,
    row_style: StyleRefinement,
    ground: Option<Hsla>,
    end: Option<MessageScrollerButton>,
    start: Option<MessageScrollerButton>,
}
part!(MessageScroller, styled);

impl MessageScroller {
    /// The rows of `state`, each drawn by `row`.
    pub fn new<E: IntoElement>(
        id: impl Into<ElementId>,
        state: Entity<MessageScrollerState>,
        mut row: impl FnMut(usize, &mut Window, &mut App) -> E + 'static,
    ) -> Self {
        Self {
            base: div(),
            id: id.into(),
            state,
            row: Box::new(move |ix, window, cx| row(ix, window, cx).into_any_element()),
            row_style: StyleRefinement::default(),
            ground: None,
            end: Some(MessageScrollerButton::new()),
            start: None,
        }
    }

    /// How the element around every row is styled, over the gap it has under it.
    pub fn with_row_style(mut self, style: StyleRefinement) -> Self {
        self.row_style = style;
        self
    }

    /// The color it lies on, which the last row in sight goes into; the page's, unless it is said.
    pub fn ground(mut self, ground: Hsla) -> Self {
        self.ground = Some(ground);
        self
    }

    /// The button that leads to the end, or none.
    pub fn button(mut self, button: impl Into<Option<MessageScrollerButton>>) -> Self {
        self.end = button.into();
        self
    }

    /// `direction="start"`: a button that leads to the start.
    pub fn start_button(mut self, button: impl Into<Option<MessageScrollerButton>>) -> Self {
        self.start = button.into();
        self
    }
}

impl RenderOnce for MessageScroller {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let ground = self.ground.unwrap_or(colors(cx).background);
        let (list_state, scrolled_up, hint_pending) = {
            let state = self.state.read(cx);
            (
                state.list_state.clone(),
                state.is_scrolled_up(),
                state.uniform_item_height_pending,
            )
        };
        if hint_pending {
            // Runs after this frame's layout, which is the list's first one.
            let state = self.state.clone();
            window.defer(cx, move |_, cx| {
                state.update(cx, |state, cx| state.apply_pending_uniform_item_height(cx));
            });
        }
        let down = list_state.scroll_px_offset_for_scrollbar().y < px(0.);

        let row_style = self.row_style;
        let mut row = self.row;
        // Read outside of the row's closure: the list holds its state while it draws rows.
        let count = list_state.item_count();
        let rows = list(list_state.clone(), move |ix, window, cx| {
            // `min-w-0 shrink-0`, in a column of `gap-6`
            div()
                .w_full()
                .min_w_0()
                .when(ix + 1 < count, |it| it.pb(rem(1.5)))
                .refine_style(&row_style)
                .child(row(ix, window, cx))
                .into_any_element()
        })
        .size_full()
        .min_h_0();

        // `size-full min-h-0 min-w-0 scrollbar-thin overflow-y-auto`; the fade is `fades`
        let scrolled = list_state.clone();
        let viewport = div()
            .id((id.clone(), "viewport"))
            // Rows that come are said, as `role="log"` does.
            .role(Role::Log)
            .relative()
            .size_full()
            .min_h_0()
            .min_w_0()
            .child(
                // The bounce scrolls the list itself, past the list's own scroll handler: the state
                // is told, as that handler would.
                ScrollBounce::new((id.clone(), "bounce"), &list_state, rows).on_scroll({
                    let state = self.state.downgrade();
                    move |_, cx| {
                        state.update(cx, |_, cx| cx.notify()).ok();
                    }
                }),
            )
            // Under the scrollbar and the button, which it would wash out.
            .child(fades(Axis::Vertical, ground, move || {
                let at = -scrolled.scroll_px_offset_for_scrollbar().y;
                (px(0.), scrolled.max_offset_for_scrollbar().y - at)
            }))
            .child(bars("scrollbar", &list_state, true, false));

        let to_end = self.end.and_then(|button| {
            let state = self.state.clone();
            button.draw(&id, Towards::End, scrolled_up, window, cx, move |cx| {
                state.update(cx, |state, cx| state.scroll_to_end(cx));
            })
        });
        let to_start = self.start.and_then(|button| {
            let state = self.state.clone();
            button.draw(&id, Towards::Start, down, window, cx, move |cx| {
                state.update(cx, |state, cx| {
                    state.scroll_to_item(0, cx);
                });
            })
        });
        // `relative flex size-full min-h-0 flex-col overflow-hidden`
        dressed(self.base, |base| {
            base.relative()
                .flex()
                .flex_col()
                .size_full()
                .min_h_0()
                .overflow_hidden()
        })
        .id(id)
        .child(viewport)
        .children(to_end)
        .children(to_start)
    }
}

/// Where a [`MessageScrollerButton`] leads.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Towards {
    End,
    Start,
}

/// The button that leads to an end of the conversation. It is there while that end is out of sight.
///
/// shadcn: `MessageScrollerButton`.
pub struct MessageScrollerButton {
    base: Div,
    label: Option<SharedString>,
    dress: Option<Box<dyn FnOnce(Button) -> Button>>,
}
part!(MessageScrollerButton, styled);

impl MessageScrollerButton {
    /// An arrow.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            label: None,
            dress: None,
        }
    }

    /// The name assistive technology reads, in place of shadcn's "Scroll to end".
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Changes the button itself: another size, a tooltip.
    pub fn with(mut self, dress: impl FnOnce(Button) -> Button + 'static) -> Self {
        self.dress = Some(Box::new(dress));
        self
    }

    fn draw(
        self,
        id: &ElementId,
        towards: Towards,
        active: bool,
        window: &mut Window,
        cx: &mut App,
        go: impl Fn(&mut App) + 'static,
    ) -> Option<AnyElement> {
        let (name, icon, label) = match towards {
            Towards::End => ("to-end", IconName::ArrowDown, "Scroll to end"),
            // `data-[direction=start]:[&_svg]:rotate-180`
            Towards::Start => ("to-start", IconName::ArrowUp, "Scroll to start"),
        };
        let shown = if active { 1. } else { 0. };
        let shown = if tokens::animates(cx) {
            let (takes, [x1, y1, x2, y2]) = if active { COMES } else { GOES };
            let mut moves = Transition::new(takes);
            if let Ok(easing) = Easing::cubic_bezier(x1, y1, x2, y2) {
                moves = moves.easing(easing);
            }
            transition((id.clone(), name), shown, moves, window, cx)
        } else {
            shown
        };
        if shown <= 0. && !active {
            return None;
        }
        let c = colors(cx);
        let (ground, muted, text, border) = (c.background, c.muted, c.foreground, c.border);
        // `border-border bg-background text-foreground hover:bg-muted hover:text-foreground`
        let button = Button::new((id.clone(), name))
            .secondary()
            .size(ButtonSize::IconSm)
            .icon(icon)
            .accessibility_label(self.label.unwrap_or_else(|| label.into()))
            .colors(ground, muted, text)
            .border_color(border)
            .disabled(!active)
            .on_click(move |_, _, cx| go(cx));
        let button = match self.dress {
            Some(dress) => dress(button),
            None => button,
        };
        // `data-[active=false]:translate-y-full`, of its own height.
        let away = ButtonSize::IconSm.height() * (1. - shown);
        // `absolute inset-s-1/2 -translate-x-1/2 data-[direction=end]:bottom-4
        // data-[direction=start]:top-4`
        let place = dressed(self.base, |base| {
            let base = base.absolute().left_0().right_0().flex().justify_center();
            match towards {
                Towards::End => base.bottom(rem(1.) - away),
                Towards::Start => base.top(rem(1.) - away),
            }
        });
        Some(place.opacity(shown).child(button).into_any_element())
    }
}
