//! One to five stars.
//!
//! ```ignore
//! Rating::new("review-stars", review.stars).size(px(12.))
//! Rating::new("my-stars", stars).on_click(cx.listener(|this, stars: &u8, _, cx| this.rate(*stars, cx)))
//! ```

use std::rc::Rc;

use gpui_kit::{
    App, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, RenderOnce,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};

use crate::assets::IconName;
use crate::icon::icon;

/// Around each star: they stand apart, and one that is clicked is as wide as there is room.
const PAD: Pixels = px(1.75);

type ClickHandler = Rc<dyn Fn(&u8, &mut Window, &mut App)>;

/// Five stars, the first of them filled. With [`Self::on_click`] they are there to choose: those up
/// to the pointer take the accent, and the one that is clicked is the rating.
///
/// shadcn: none.
#[derive(IntoElement)]
pub struct Rating {
    id: ElementId,
    stars: u8,
    size: Pixels,
    on_click: Option<ClickHandler>,
}

impl Rating {
    /// `stars` of five, to read.
    pub fn new(id: impl Into<ElementId>, stars: u8) -> Self {
        Self {
            id: id.into(),
            stars,
            size: px(14.),
            on_click: None,
        }
    }

    /// How big a star is: 14 px, unless it is told.
    pub fn size(mut self, size: Pixels) -> Self {
        self.size = size;
        self
    }

    /// Makes them there to choose. `handler` hears which star was clicked, the first being 1.
    pub fn on_click(mut self, handler: impl Fn(&u8, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Rating {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let under = window.use_keyed_state((self.id.clone(), "under"), cx, |_, _| 0u8);
        let pointed = *under.read(cx);
        let chosen = glint_theme::theme(cx).accent.primary;
        // The others are as the words beside them.
        let empty = window.text_style().color;
        let (size, chooses) = (self.size, self.on_click.is_some());
        div()
            .id(self.id)
            .flex()
            .items_center()
            .flex_none()
            .children((1..=5u8).map(|star| {
                let filled = star <= self.stars;
                let color = if filled || star <= pointed {
                    chosen
                } else {
                    empty
                };
                let name = if filled {
                    IconName::StarFill
                } else {
                    IconName::Star
                };
                let under = under.clone();
                div()
                    .id(usize::from(star))
                    .p(PAD)
                    .flex_none()
                    .child(icon(name, size, color))
                    .when_some(self.on_click.clone(), |it, handler| {
                        it.cursor_pointer()
                            .on_mouse_move(move |_, _, cx| {
                                under.update(cx, |under, cx| {
                                    if *under != star {
                                        *under = star;
                                        cx.notify();
                                    }
                                });
                            })
                            .on_click(move |_, window, cx| handler(&star, window, cx))
                    })
            }))
            .when(chooses, |row| {
                row.on_hover(move |inside, _, cx| {
                    if !inside {
                        under.update(cx, |under, cx| {
                            *under = 0;
                            cx.notify();
                        });
                    }
                })
            })
    }
}
