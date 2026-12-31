//! Segmented control: a row of mutually exclusive options, the kit's
//! `TabsList` (shadcn Tabs).
//!
//! ```ignore
//! use glint_ui::SegmentedControl;
//! SegmentedControl::new("cursor-style", ["line", "block", "underline"])
//!     .selected(0)
//!     .on_select(|ix, window, cx| { /* write editor.cursorStyle */ })
//! ```

use std::rc::Rc;

use glint_kit::tabs::{TabsList, TabsTrigger};
use gpui_kit::{
    App, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    SharedString, Window, prelude::FluentBuilder as _,
};
use smallvec::SmallVec;

type SelectHandler = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// A row of mutually exclusive options.
///
/// shadcn: the kit's `TabsList`; this keeps the label list and index callback the settings page builds from a schema.
#[derive(IntoElement)]
pub struct SegmentedControl {
    id: ElementId,
    items: SmallVec<[SharedString; 4]>,
    selected: usize,
    on_select: Option<SelectHandler>,
}

impl SegmentedControl {
    /// A control with labels; the first is selected.
    pub fn new<S: Into<SharedString>>(
        id: impl Into<ElementId>,
        items: impl IntoIterator<Item = S>,
    ) -> Self {
        Self {
            id: id.into(),
            items: items.into_iter().map(Into::into).collect(),
            selected: 0,
            on_select: None,
        }
    }

    /// Index of the active segment (clamped when rendering).
    pub fn selected(mut self, ix: usize) -> Self {
        self.selected = ix;
        self
    }

    /// Called with the index of a clicked segment.
    pub fn on_select(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for SegmentedControl {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let selected = self.selected.min(self.items.len().saturating_sub(1));
        let handler = self.on_select;
        let items = self.items.into_iter().enumerate();
        TabsList::new(self.id).children(items.map(|(ix, label)| {
            TabsTrigger::new(("segment", ix))
                .debug_selector(move || format!("segment-{ix}"))
                .active(ix == selected)
                .child(label)
                .when_some(handler.clone(), |tab, handler| {
                    tab.on_click(move |_, window, cx| handler(ix, window, cx))
                })
        }))
    }
}
