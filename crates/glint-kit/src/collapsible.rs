//! `collapsible`: something that opens under what one presses. It has no look of its own.
//!
//! ```ignore
//! Collapsible::new("details")
//!     .trigger(CollapsibleTrigger::new().child("Details"))
//!     .content(CollapsibleContent::new().child(details))
//! ```

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Div, ElementId, IntoElement, ParentElement as _, RenderOnce,
    StatefulInteractiveElement as _, Styled as _, Window, div,
};

use crate::part::{Press, dressed, part};

/// What is told whether something is to open.
pub(crate) type OnOpenChange = Rc<dyn Fn(&bool, &mut Window, &mut App)>;

/// Whether something is open: its owner keeps it, or it does by itself.
#[derive(Default)]
pub(crate) struct Openness {
    /// The owner's word.
    pub(crate) open: Option<bool>,
    pub(crate) default_open: bool,
    pub(crate) on_change: Option<OnOpenChange>,
}

impl Openness {
    /// Whether it is open now, and what a press on its trigger does.
    pub(crate) fn resolve(
        self,
        id: &ElementId,
        window: &mut Window,
        cx: &mut App,
    ) -> (bool, impl Fn(&mut Window, &mut App) + 'static) {
        let first = self.default_open;
        let own = window.use_keyed_state((id.clone(), "open"), cx, move |_, _| first);
        let open = self.open.unwrap_or(*own.read(cx));
        let (kept, tell) = (self.open.is_some(), self.on_change);
        let toggle = move |window: &mut Window, cx: &mut App| {
            if !kept {
                own.update(cx, |own, cx| {
                    *own = !open;
                    cx.notify();
                });
            }
            if let Some(tell) = &tell {
                tell(&!open, window, cx);
            }
        };
        (open, toggle)
    }
}

/// `open`, `defaultOpen` and `onOpenChange` of what has an [`Openness`] by the name of `opens`.
macro_rules! opens {
    ($name:ty) => {
        impl $name {
            /// Whether it is open: its owner keeps that.
            pub fn open(mut self, open: bool) -> Self {
                self.opens.open = Some(open);
                self
            }

            /// It is open at first, and keeps by itself whether it is.
            pub fn default_open(mut self, open: bool) -> Self {
                self.opens.default_open = open;
                self
            }

            /// What is told whether it is to be open.
            pub fn on_open_change(
                mut self,
                tell: impl Fn(&bool, &mut gpui_kit::Window, &mut gpui_kit::App) + 'static,
            ) -> Self {
                self.opens.on_change = Some(std::rc::Rc::new(tell));
                self
            }
        }
    };
}
pub(crate) use opens;

/// Something that opens under what one presses.
///
/// shadcn: `Collapsible`.
#[derive(IntoElement)]
pub struct Collapsible {
    base: Div,
    id: ElementId,
    opens: Openness,
    trigger: Option<CollapsibleTrigger>,
    content: Option<CollapsibleContent>,
}
part!(Collapsible, styled);
opens!(Collapsible);

impl Collapsible {
    /// Nothing to press, and nothing to open.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div(),
            id: id.into(),
            opens: Openness::default(),
            trigger: None,
            content: None,
        }
    }

    /// What one presses.
    pub fn trigger(mut self, trigger: CollapsibleTrigger) -> Self {
        self.trigger = Some(trigger);
        self
    }

    /// What opens under it.
    pub fn content(mut self, content: CollapsibleContent) -> Self {
        self.content = Some(content);
        self
    }
}

impl RenderOnce for Collapsible {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (open, toggle) = self.opens.resolve(&self.id, window, cx);
        let trigger = self.trigger.map(|trigger| {
            let press = Press::new((self.id.clone(), "trigger"), move |_, window, cx| {
                toggle(window, cx);
            });
            // A `<button>` is as wide as what is in it.
            press
                .on(dressed(trigger.base, |base| base.self_start()))
                .aria_expanded(open)
        });
        dressed(self.base, |base| base.flex().flex_col())
            .children(trigger)
            .when(open, |base| base.children(self.content))
    }
}

/// What one presses to open the rest.
///
/// shadcn: `CollapsibleTrigger`.
pub struct CollapsibleTrigger {
    base: Div,
}
part!(CollapsibleTrigger);

impl CollapsibleTrigger {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

/// What opens.
///
/// shadcn: `CollapsibleContent`.
#[derive(IntoElement)]
pub struct CollapsibleContent {
    base: Div,
}
part!(CollapsibleContent);

impl CollapsibleContent {
    /// Nothing.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for CollapsibleContent {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.base
    }
}
