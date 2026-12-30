//! The info bar at the bottom of the window (`metrics.statusbar_height`,
//! 28px): breadcrumbs to the current symbol on the left, cursor position / encoding / language /
//! server status on the right.
//!
//! ```ignore
//! use glint_ui::{Breadcrumbs, InfoBar, InfoItem, Tone};
//! InfoBar::new()
//!     .left(Breadcrumbs::from_path("crates/glint-editor/src/element.rs")
//!         .symbols(["EditorElement", "paint_carets"]))
//!     .item(InfoItem::new("25:52"))
//!     .item(InfoItem::new("Rust").emphasized())
//!     .item(InfoItem::new("rust-analyzer").dot(Tone::Success))
//! ```

use std::rc::Rc;

use glint_kit::breadcrumb::{
    Breadcrumb, BreadcrumbItem, BreadcrumbList, BreadcrumbPage, BreadcrumbSeparator,
};
use glint_kit::tokens::{TEXT_XS, rem};
use gpui_kit::{
    AnyElement, App, ClickEvent, ElementId, InteractiveElement, IntoElement, MouseButton,
    ParentElement, RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder as _, px,
};
use smallvec::SmallVec;

use crate::style::{Tone, sizes};

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A breadcrumb trail: the path's segments, then the symbols; the last segment is
/// emphasized.
///
/// shadcn: `Breadcrumb` and its parts; this splits a path and appends the symbols.
#[derive(IntoElement, Clone, Debug, Default)]
pub struct Breadcrumbs {
    segments: SmallVec<[SharedString; 8]>,
    symbols: SmallVec<[SharedString; 4]>,
}

impl Breadcrumbs {
    /// Breadcrumbs from path segments.
    pub fn new<S: Into<SharedString>>(segments: impl IntoIterator<Item = S>) -> Self {
        Self {
            segments: segments.into_iter().map(Into::into).collect(),
            symbols: SmallVec::new(),
        }
    }

    /// Appends symbol segments (`impl Editor`, `paint_carets`), shown after the
    /// path.
    pub fn symbols<S: Into<SharedString>>(mut self, symbols: impl IntoIterator<Item = S>) -> Self {
        self.symbols.extend(symbols.into_iter().map(Into::into));
        self
    }

    /// Every segment in display order: the path, then the symbols. A
    /// chevron stands between any two.
    pub fn display_parts(&self) -> Vec<SharedString> {
        self.segments
            .iter()
            .chain(self.symbols.iter())
            .cloned()
            .collect()
    }

    /// Breadcrumbs from a `/`-separated path (empty segments are skipped).
    pub fn from_path(path: &str) -> Self {
        Self::new(
            path.split(['/', '\\'])
                .filter(|s| !s.is_empty())
                .map(|s| SharedString::from(s.to_string())),
        )
    }
}

impl RenderOnce for Breadcrumbs {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // Chevrons stand between the path and the symbols alike, and the last one is the page.
        // A long trail is cut at the bar's edge instead of going on in a second line.
        let mut list = BreadcrumbList::new().flex_nowrap().whitespace_nowrap();
        let parts = self.display_parts();
        let last = parts.len().saturating_sub(1);
        for (at, segment) in parts.into_iter().enumerate() {
            if at > 0 {
                list = list.child(BreadcrumbSeparator::new());
            }
            let item = BreadcrumbItem::new().flex_none();
            list = list.child(if at == last {
                item.child(BreadcrumbPage::new().child(segment))
            } else {
                item.child(segment)
            });
        }
        Breadcrumb::new().min_w_0().overflow_hidden().child(list)
    }
}

/// An item on the right side of the info bar.
///
/// shadcn: none (it has no status bar): a label with an optional status dot, clickable.
#[derive(IntoElement)]
pub struct InfoItem {
    id: Option<ElementId>,
    label: SharedString,
    emphasized: bool,
    dot: Option<Tone>,
    on_click: Option<ClickHandler>,
}

impl InfoItem {
    /// A muted text item.
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            id: None,
            label: label.into(),
            emphasized: false,
            dot: None,
            on_click: None,
        }
    }

    /// Secondary (brighter) text, e.g. the language name.
    pub fn emphasized(mut self) -> Self {
        self.emphasized = true;
        self
    }

    /// A 6px status dot before the label (language-server state).
    pub fn dot(mut self, tone: Tone) -> Self {
        self.dot = Some(tone);
        self
    }

    /// Makes the item clickable.
    pub fn on_click(
        mut self,
        id: impl Into<ElementId>,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.id = Some(id.into());
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for InfoItem {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        let color = if self.emphasized {
            t.text.secondary
        } else {
            t.text.muted
        };
        let content = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .whitespace_nowrap()
            .text_color(color)
            .when_some(self.dot, |this, tone| {
                this.child(div().size(sizes::DOT).rounded_full().bg(tone.foreground(t)))
            })
            .child(self.label);
        match (self.id, self.on_click) {
            (Some(id), Some(handler)) => {
                let hover = t.text.primary;
                // A named item can be found (and clicked) by its name in tests.
                let name = match &id {
                    ElementId::Name(name) => Some(name.to_string()),
                    _ => None,
                };
                content
                    .id(id)
                    .when_some(name, |this, name| this.debug_selector(move || name))
                    .cursor_pointer()
                    .hover(move |s| s.text_color(hover))
                    // The keyboard stays where it is, so the menu that opens gives it back there.
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(move |event, window, cx| handler(event, window, cx))
                    .into_any_element()
            }
            _ => content.into_any_element(),
        }
    }
}

/// The bottom info bar.
///
/// shadcn: none: a window's status bar, as high as the theme says.
#[derive(IntoElement, Default)]
pub struct InfoBar {
    left: Option<AnyElement>,
    lead: SmallVec<[AnyElement; 2]>,
    items: SmallVec<[AnyElement; 6]>,
}

impl InfoBar {
    /// An empty info bar.
    pub fn new() -> Self {
        Self::default()
    }

    /// Breadcrumbs on the left.
    pub fn breadcrumbs<S: Into<SharedString>>(
        mut self,
        segments: impl IntoIterator<Item = S>,
    ) -> Self {
        self.left = Some(Breadcrumbs::new(segments).into_any_element());
        self
    }

    /// Any element on the left instead of breadcrumbs.
    pub fn left(mut self, element: impl IntoElement) -> Self {
        self.left = Some(element.into_any_element());
        self
    }

    /// Appends an item at the left end, before the breadcrumbs (the agents' usage). It keeps its
    /// width; the breadcrumbs beside it are cut first.
    pub fn lead(mut self, item: impl IntoElement) -> Self {
        self.lead.push(item.into_any_element());
        self
    }

    /// Appends an item on the right.
    pub fn item(mut self, item: impl IntoElement) -> Self {
        self.items.push(item.into_any_element());
        self
    }
}

impl RenderOnce for InfoBar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = glint_theme::theme(cx);
        let side = || div().flex().items_center().overflow_hidden();
        // It stands on the canvas like the title bar: no fill and no rule along its top, so the
        // islands' rounded corners and shadows above it show whole (the owner, 2026-12-18: the
        // bar's fill cut the shadows and its rule ran through the corners). Its height is the
        // theme's (`metrics.statusbar_height`, DESIGN.md "Window anatomy").
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(rem(0.5))
            .w_full()
            .h(t.metrics.statusbar_height)
            .px(rem(0.5))
            .text_size(TEXT_XS.0)
            .line_height(TEXT_XS.1)
            .text_color(t.text.muted)
            // The left side grows from nothing and cuts what does not fit, so a long trail never
            // pushes the items on the right out of the bar.
            .child(
                side()
                    .flex_1()
                    .min_w_0()
                    .gap(px(8.))
                    .children(
                        self.lead
                            .into_iter()
                            .map(|item| div().flex_none().child(item)),
                    )
                    .children(
                        self.left
                            .map(|left| div().flex_1().min_w_0().overflow_hidden().child(left)),
                    ),
            )
            .when(!self.items.is_empty(), |bar| {
                bar.child(
                    side().gap(rem(0.5)).children(
                        self.items
                            .into_iter()
                            .map(|item| div().flex_none().child(item)),
                    ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_becomes_breadcrumbs_with_its_symbols_after() {
        type Names<'a> = &'a [&'static str];
        let rows: [(&str, Names, Names); 6] = [
            (
                "/crates//glint-ui/src/lib.rs",
                &[],
                &["crates", "glint-ui", "src", "lib.rs"],
            ),
            (
                "C:\\проект\\src\\main.rs",
                &[],
                &["C:", "проект", "src", "main.rs"],
            ),
            (
                "src/element.rs",
                &["Element", "paint"],
                &["src", "element.rs", "Element", "paint"],
            ),
            ("", &["main"], &["main"]),
            ("", &[], &[]),
            ("/", &[], &[]),
        ];
        for (path, symbols, crumbs) in rows {
            let parts = Breadcrumbs::from_path(path)
                .symbols(symbols.iter().copied())
                .display_parts();
            assert_eq!(parts, crumbs, "{path:?}, {symbols:?}");
        }
    }
}
