//! `accordion`: parts under each other, of which one is open, or a few.
//!
//! ```ignore
//! Accordion::new("help")
//!     .default_value(["start"])
//!     .child(
//!         AccordionItem::new("start")
//!             .trigger(AccordionTrigger::new().child("How do I start?"))
//!             .content(AccordionContent::new().child(start)),
//!     )
//! ```
//!
//! ↵ and Space press a trigger, and Tab goes from one to the next, as Base UI has it.

use gpui_kit::assets::IconName;
use gpui_kit::base::{AccordionTrigger as BaseTrigger, LogicalStyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Div, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px,
};
use smallvec::SmallVec;

use crate::Icon;
use crate::chosen::{Chosen, chooses};
use crate::part::{dressed, folds, part};
use crate::tokens::{self, TEXT_SM, colors, focus_ring_of, rem};

/// Parts under each other, of which one is open. Its values are those of the open parts.
///
/// shadcn: `Accordion`.
#[derive(IntoElement)]
pub struct Accordion {
    base: Div,
    id: ElementId,
    chosen: Chosen,
    disabled: bool,
    items: Vec<AccordionItem>,
}
part!(Accordion, styled);
chooses!(Accordion);

impl Accordion {
    /// One without parts.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div(),
            id: id.into(),
            chosen: Chosen::default(),
            disabled: false,
            items: Vec::new(),
        }
    }

    /// One more part under the others.
    pub fn child(mut self, item: AccordionItem) -> Self {
        self.items.push(item);
        self
    }

    /// More parts under the others.
    pub fn children(mut self, items: impl IntoIterator<Item = AccordionItem>) -> Self {
        self.items.extend(items);
        self
    }

    /// None of its parts can be opened or closed now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for Accordion {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (chosen, choose) = self.chosen.resolve(&self.id, window, cx);
        let border = colors(cx).border;
        let last = self.items.len().saturating_sub(1);
        let mut items = Vec::with_capacity(self.items.len());
        for (ix, item) in self.items.into_iter().enumerate() {
            let value = item.value;
            let open = chosen.contains(&value);
            let id = ElementId::from((self.id.clone(), value.clone()));
            let trigger = item.trigger.map(|trigger| {
                let choose = choose.clone();
                trigger.draw(
                    BaseTrigger::new((id.clone(), "trigger"))
                        .open(open)
                        .disabled(self.disabled || item.disabled)
                        .on_change(move |_, _, window, cx| choose(&value, window, cx)),
                    self.disabled || item.disabled,
                    open,
                    cx,
                )
            });
            let content = item.content.map(IntoElement::into_any_element);
            let content = content.and_then(|content| folds(&id, open, content, window, cx));
            // `not-last:border-b`
            let item = dressed(item.base, |base| {
                base.flex()
                    .flex_none()
                    .flex_col()
                    .when(ix < last, |base| base.border_b_1().border_color(border))
            });
            // What a heading and what is under it are to assistive technology, as gpui-base's own
            // `AccordionHeader` and `AccordionPanel` say it. They do not open by their height.
            let heading = trigger.map(|trigger| {
                div()
                    .id((id.clone(), "heading"))
                    .role(Role::Heading)
                    .aria_level(3)
                    .child(trigger)
            });
            let panel = content.map(|content| {
                div()
                    .id((id.clone(), "panel"))
                    .role(Role::Region)
                    .child(content)
            });
            items.push(item.children(heading).children(panel));
        }
        // `flex w-full flex-col`
        dressed(self.base, |base| base.flex().flex_col().w_full()).children(items)
    }
}

/// A part of an accordion: what one presses, and what opens under it.
///
/// shadcn: `AccordionItem`.
pub struct AccordionItem {
    base: Div,
    value: SharedString,
    disabled: bool,
    trigger: Option<AccordionTrigger>,
    content: Option<AccordionContent>,
}
part!(AccordionItem, styled);

impl AccordionItem {
    /// A part with a value of its own, by which the accordion knows whether it is open.
    pub fn new(value: impl Into<SharedString>) -> Self {
        Self {
            base: div(),
            value: value.into(),
            disabled: false,
            trigger: None,
            content: None,
        }
    }

    /// It cannot be opened or closed now.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// What one presses.
    pub fn trigger(mut self, trigger: AccordionTrigger) -> Self {
        self.trigger = Some(trigger);
        self
    }

    /// What opens under it.
    pub fn content(mut self, content: AccordionContent) -> Self {
        self.content = Some(content);
        self
    }
}

/// What one presses to open a part, with an arrow at its end.
///
/// shadcn: `AccordionTrigger`.
pub struct AccordionTrigger {
    base: Div,
    children: SmallVec<[AnyElement; 1]>,
}
part!(AccordionTrigger, children);

impl AccordionTrigger {
    /// Without words.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            children: SmallVec::new(),
        }
    }

    fn draw(self, press: BaseTrigger, disabled: bool, open: bool, cx: &App) -> Div {
        let c = colors(cx);
        let corner = tokens::rounded_lg(cx);
        let (size, line) = TEXT_SM;
        let icon = if open {
            IconName::ChevronUp
        } else {
            IconName::ChevronDown
        };
        // `relative flex flex-1 items-start justify-between rounded-lg border border-transparent
        // py-2.5 text-left text-sm font-medium hover:underline`
        let trigger = dressed(press, |press| {
            press
                .relative()
                .flex()
                .flex_row_dir(cx)
                .w_full()
                .items_start()
                .justify_between()
                .rounded(corner)
                .border_1()
                .border_color(gpui_kit::transparent_black())
                .py(rem(0.625))
                .text_size(size)
                .line_height(line)
                .font_weight(FontWeight::MEDIUM)
                // `aria-disabled:pointer-events-none aria-disabled:opacity-50`
                .when(disabled, |press| press.opacity(0.5))
        })
        .on_any_mouse_down(|_, window, _| window.prevent_default())
        .when(!disabled, |press| {
            // ↵ and Space press what has the keyboard.
            press.tab_index(0).hover(|press| press.underline())
        })
        .child(div().min_w_0().children(self.children))
        // `ml-auto size-4 shrink-0 text-muted-foreground`
        .child(Icon::new(icon).color(c.muted_foreground));
        // `focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50`
        let ring = vec![(px(3.), c.ring.opacity(0.5))];
        let border = c.ring;
        let trigger = focus_ring_of(trigger, corner, ring, cx, |style| {
            style.border_color(border)
        });
        // What the caller styles and names is the line it is in: `AccordionPrimitive.Header`.
        dressed(self.base, |base| base.flex()).child(trigger)
    }
}

/// What opens.
///
/// shadcn: `AccordionContent`.
#[derive(IntoElement)]
pub struct AccordionContent {
    base: Div,
}
part!(AccordionContent);

impl AccordionContent {
    /// Nothing.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self { base: div() }
    }
}

impl RenderOnce for AccordionContent {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (size, line) = TEXT_SM;
        // `text-sm`, `pt-0 pb-2.5`
        dressed(self.base, |base| {
            base.w_full()
                .flex_none()
                .pb(rem(0.625))
                .text_size(size)
                .line_height(line)
        })
    }
}
