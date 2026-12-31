//! The most a chat takes of its panel (`glint.agent.maxWidth`), as in the Claude app: in a wider
//! one what is said and the message field stand in one column in the middle, so a line is no
//! longer than a page's.
//!
//! The width is that of what is said. The insets around it are a narrow panel's, so the field
//! stands a little further out at both sides at any width, and a panel with no room to spare looks
//! as it does with no limit. The scrollbar, the fade at the conversation's end, the place where
//! files are dropped and the ground the wheel scrolls over are the panel's, all of it.
//!
//! The app hands the setting over for every chat at once: one that is open measures its rows again.

use std::cell::Cell;
use std::rc::Rc;

use glint_kit::message_scroller::MessageScrollerState;
use gpui_kit::{
    App, Bounds, Context, Div, Entity, Global, Pixels, ScrollEvent, Styled as _, Subscription,
    Window, prelude::FluentBuilder as _, px,
};

use super::AgentView;
use super::message::ROW_INSET;

/// The narrowest column a setting can ask for: the row under the message field still fits it.
const NARROWEST: f32 = 320.;

/// From a side of the column to the message field and the cards over it.
pub(super) const FOOTER_INSET: f32 = 10.;

/// How wide what is said is at most; `None`: as wide as the panel lets it.
#[derive(Clone, Copy, PartialEq)]
struct MaxWidth(Option<Pixels>);

impl Global for MaxWidth {}

/// Sets how wide every chat is at most, in pixels (`glint.agent.maxWidth`): 0 is its whole panel.
pub fn set_max_width(width: f32, cx: &mut App) {
    let width = MaxWidth((width > 0.).then(|| px(width.max(NARROWEST))));
    if cx.try_global::<MaxWidth>() != Some(&width) {
        cx.set_global(width);
    }
}

/// How wide what is said is at most: as wide as the panel lets it, unless the app said.
fn most(cx: &App) -> Option<Pixels> {
    cx.try_global::<MaxWidth>()?.0
}

/// How wide a chat is in a panel `panel` wide, the insets of what is said included.
pub(super) fn within(panel: Pixels, cx: &App) -> Pixels {
    most(cx).map_or(panel, |most| panel.min(most + px(2. * ROW_INSET)))
}

/// `part` of a chat in the middle of what holds it, no wider than what is said may be, and
/// `insets` more when it has them at its sides itself, both together.
pub(super) fn in_column(part: Div, insets: Pixels, cx: &App) -> Div {
    part.w_full()
        .when_some(most(cx), |part, most| part.max_w(most + insets).mx_auto())
}

/// What the wheel does over a chat, whose conversation is drawn in `conversation`: over the empty
/// ground beside what stands under it, which looks a part of it, it scrolls the conversation. Over
/// the rest it does what it does there anyway.
pub(super) fn scroll_beside(
    conversation: Rc<Cell<Option<Bounds<Pixels>>>>,
    scroller: Entity<MessageScrollerState>,
) -> impl Fn(&ScrollEvent, &mut Window, &mut App) + 'static {
    move |event, _, cx| {
        let Some(conversation) = conversation.get() else {
            return;
        };
        let panel = conversation.size.width;
        let empty = (panel - within(panel, cx)) / 2.;
        if empty <= px(0.) || event.position.y < conversation.bottom() {
            return;
        }
        let from_side =
            (event.position.x - conversation.left()).min(conversation.right() - event.position.x);
        if from_side >= empty + px(FOOTER_INSET) {
            return;
        }
        // A line of a mouse's wheel is as long as over the conversation.
        let down = -event.delta.pixel_delta(px(20.)).y;
        scroller.update(cx, |scroller, cx| scroller.scroll_by(down, cx));
    }
}

/// Has a chat that is open take another width: its rows are as tall as their text wraps.
pub(super) fn register(cx: &mut Context<AgentView>) -> Subscription {
    cx.observe_global::<MaxWidth>(|chat, cx| chat.remeasure(cx))
}
