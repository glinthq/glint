//! `scroll-area`: a place for more than fits in it, with shadcn's bars.
//!
//! ```ignore
//! ScrollArea::new("files").h(px(200.)).child(files)
//! ScrollArea::new("log").size_full().bar(ScrollBar::horizontal()).child(log)
//! ```
//!
//! Every bar of the kit is drawn here: a menu's and a conversation's too.

use glint_theme::{Appearance, Platform, Theme, platform, theme};
use gpui_kit::base::{
    InteractiveElementExt as _, ScrollBounce, ScrollableMask, Scrollbar, ScrollbarHandle,
    ScrollbarMode, ScrollbarMotion, ScrollbarStyles, ScrollbarTheme,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AvailableSpace, Axis, Bounds, Div, ElementId, FocusHandle, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Point, RenderOnce,
    ScrollHandle, Size, StatefulInteractiveElement as _, Styled as _, Window, canvas, div, point,
    px, size, transparent_black,
};

use crate::part::{dressed, own_corner, part};
use crate::tokens::{self, colors, lines_while, rem};

/// `w-2.5`: how much of the edge a bar takes.
const BAR: Pixels = rem(0.625);
/// `p-px`: what is around its thumb.
const PAD: Pixels = px(1.);
/// A bar's `border-l` or `border-t`, which nobody sees: `transparent`.
const LINE: Pixels = px(1.);
/// How short a thumb gets, as Base UI has it: one can still take it.
const SHORTEST: Pixels = px(16.);
/// How far an arrow key goes, as in a browser.
const STEP: Pixels = px(40.);

/// A place for more than fits in it. It is as high as what is in it, until it is told a height.
///
/// shadcn: `ScrollArea`.
#[derive(IntoElement)]
pub struct ScrollArea {
    base: Div,
    id: ElementId,
    children: Vec<AnyElement>,
    down: bool,
    across: bool,
    focusable: bool,
}
part!(ScrollArea, children);

impl ScrollArea {
    /// An empty one that scrolls down.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div(),
            id: id.into(),
            children: Vec::new(),
            down: true,
            across: false,
            focusable: false,
        }
    }

    /// One more bar beside the one down, which is there already.
    pub fn bar(mut self, bar: ScrollBar) -> Self {
        match bar.orientation {
            Axis::Vertical => self.down = true,
            Axis::Horizontal => self.across = true,
        }
        self
    }

    /// Tab comes to it, and the arrows, Page Up, Page Down, Home and End scroll it: for words with
    /// nothing in them to come to.
    pub fn focusable(mut self, focusable: bool) -> Self {
        self.focusable = focusable;
        self
    }
}

impl RenderOnce for ScrollArea {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let state = window.use_keyed_state((id.clone(), "scroll"), cx, |_, cx| {
            (ScrollHandle::new(), cx.focus_handle())
        });
        let (scroll, focus) = state.read(cx).clone();
        let corner = own_corner(&mut self.base, px(0.), window);
        let (down, across) = (self.down, self.across);

        // What is in it is as big as it is, and not smaller than the place.
        let content = div()
            .flex_none()
            .when(!across, |content| content.w_full())
            .min_w_full()
            .min_h_full()
            .children(self.children);
        // `size-full`. It is in the flow: a dialog is as high as what is in it.
        let viewport = div()
            .id((id.clone(), "viewport"))
            .size_full()
            .flex()
            .track_scroll(&scroll)
            .map(|view| match (down, across) {
                (true, true) => view.items_start().overflow_scroll(),
                (false, _) => view.overflow_x_scroll(),
                _ => view.flex_col().overflow_y_scroll(),
            })
            // Fingers that go to the side do not scroll it down.
            .lock_scroll_axis()
            .child(content);

        // `relative`
        dressed(self.base, |base| {
            base.relative().flex().flex_col().min_w_0().min_h_0()
        })
        .id(id.clone())
        .child(ScrollBounce::new((id.clone(), "bounce"), &scroll, viewport))
        .child(bars((id, "bars"), &scroll, down, across))
        .when(self.focusable, |area| {
            takes_keys(area, corner, scroll, focus, cx)
        })
    }
}

/// `focus-visible:ring-[3px] focus-visible:ring-ring/50`, and the keys a browser scrolls with.
fn takes_keys(
    area: gpui_kit::Stateful<Div>,
    corner: Pixels,
    scroll: ScrollHandle,
    focus: FocusHandle,
    cx: &App,
) -> gpui_kit::Stateful<Div> {
    let ring = vec![(px(3.), colors(cx).ring.opacity(0.5))];
    let outline = tokens::Outline::bare(corner);
    area.track_focus(&focus.clone().tab_stop(true).tab_index(0))
        .child(lines_while(outline, ring, None, {
            let focus = focus.clone();
            move |window| focus.is_focused(window) && window.last_input_was_keyboard()
        }))
        .on_key_down(move |event, window, cx| {
            // The keys of what is in it are its own.
            if !focus.is_focused(window) || event.keystroke.modifiers.modified() {
                return;
            }
            let page = scroll.bounds().size.height;
            let end = scroll.max_offset();
            let mut at = scroll.offset();
            match event.keystroke.key.as_str() {
                "up" => at.y += STEP,
                "down" => at.y -= STEP,
                "left" => at.x += STEP,
                "right" => at.x -= STEP,
                "pageup" => at.y += page,
                "pagedown" => at.y -= page,
                "home" => at.y = px(0.),
                "end" => at.y = -end.y,
                _ => return,
            }
            scroll.set_offset(point(
                at.x.clamp(-end.x, px(0.)),
                at.y.clamp(-end.y, px(0.)),
            ));
            window.refresh();
            cx.stop_propagation();
        })
}

/// A bar of a [`ScrollArea`].
///
/// shadcn: `ScrollBar`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrollBar {
    orientation: Axis,
}

impl ScrollBar {
    /// The one at the right, which every area has.
    pub fn vertical() -> Self {
        Self {
            orientation: Axis::Vertical,
        }
    }

    /// One at the bottom, for what is wider than the place.
    pub fn horizontal() -> Self {
        Self {
            orientation: Axis::Horizontal,
        }
    }
}

/// When the bars are seen. shadcn's always are; a system that hides its own hides these too: a Mac
/// until something scrolls, Windows until the pointer is over the place.
fn mode(hides: bool, platform: Platform) -> ScrollbarMode {
    match (hides, platform) {
        (false, _) => ScrollbarMode::Always,
        (true, Platform::Windows) => ScrollbarMode::Hover,
        (true, Platform::Mac | Platform::Linux) => ScrollbarMode::Scrolling,
    }
}

/// A thumb's color, and the one it has under the pointer.
fn thumb_colors(cx: &App) -> (Hsla, Hsla) {
    let theme = theme(cx);
    let of = |theme: &Theme| {
        (
            theme.editor.scrollbar_thumb,
            theme.editor.scrollbar_thumb_hover,
        )
    };
    let own = of(theme);
    let glints = of(&match theme.appearance {
        Appearance::Dark => Theme::dark(),
        Appearance::Light => Theme::light(),
    });
    if own == glints {
        // `bg-border rounded-full`, the same under the pointer
        (colors(cx).border, colors(cx).border)
    } else {
        // A color theme that says how its bars look (VS Code's `scrollbarSlider`) is followed.
        own
    }
}

/// How the kit's bars look, and when they are seen, for `gpui_kit::base`'s theme.
pub(crate) fn bar_theme(cx: &App) -> ScrollbarTheme {
    let (thumb, under_pointer) = thumb_colors(cx);
    let mode = mode(cx.should_auto_hide_scrollbars(), platform(cx));
    let motion = if tokens::animates(cx) {
        ScrollbarMotion::default()
            .with_enter(tokens::CHANGE)
            .with_exit(tokens::CHANGE)
    } else {
        ScrollbarMotion::default()
    };
    // `w-2.5 border-l border-l-transparent p-px`
    let styles = ScrollbarStyles::default()
        .track(|track| {
            track
                .width(BAR)
                .bg(transparent_black())
                .border_color(transparent_black())
        })
        .thumb(|it| {
            it.width(BAR - LINE - PAD * 2.)
                .inset(PAD)
                .radius(BAR)
                .min_length(SHORTEST + PAD * 2.)
                .bg(thumb)
        })
        .thumb_hover(|it| it.bg(under_pointer))
        .thumb_active(|it| it.bg(under_pointer));
    ScrollbarTheme::new()
        .with_mode(mode)
        .with_motion(motion)
        .with_styles(styles)
}

/// The bars of what `scroll` scrolls, over the element they are a child of. They come after what is
/// scrolled: they are as long as it says it is.
pub(crate) fn bars<H: ScrollbarHandle + Clone>(
    id: impl Into<ElementId>,
    scroll: &H,
    down: bool,
    across: bool,
) -> impl IntoElement {
    let id = id.into();
    thumbs(id.clone(), scroll, down, across).children((across && !down).then(|| {
        // A plain wheel only goes down: over what goes only to the side it goes there.
        ScrollableMask::vertical_wheel(scroll).id((id, "wheel"))
    }))
}

/// [`bars`] that leave a plain wheel to what is under them.
pub(crate) fn thumbs<H: ScrollbarHandle + Clone>(
    id: impl Into<ElementId>,
    scroll: &H,
    down: bool,
    across: bool,
) -> Div {
    let (id, handle) = (id.into(), scroll.clone());
    div().absolute().inset_0().child(
        canvas(
            move |place, window, cx| {
                let whole = handle.content_size();
                let down = down && whole.height > place.size.height;
                let across = across && whole.width > place.size.width;
                let mut drawn = Vec::new();
                for axis in [Axis::Horizontal, Axis::Vertical] {
                    if match axis {
                        Axis::Horizontal => across,
                        Axis::Vertical => down,
                    } {
                        let mut bar = bar(&id, &handle, axis, place, down && across);
                        let room = place.size.map(AvailableSpace::Definite);
                        bar.prepaint_as_root(place.origin, room, window, cx);
                        drawn.push(bar);
                    }
                }
                drawn
            },
            |_, drawn, window, cx| {
                for mut bar in drawn {
                    bar.paint(window, cx);
                }
            },
        )
        .size_full(),
    )
}

/// One bar over `place`, which has the other too if `both`.
fn bar<H: ScrollbarHandle + Clone>(
    id: &ElementId,
    scroll: &H,
    axis: Axis,
    place: Bounds<Pixels>,
    both: bool,
) -> AnyElement {
    let along = |size: Size<Pixels>| match axis {
        Axis::Horizontal => size.width,
        Axis::Vertical => size.height,
    };
    let (seen, whole) = (along(place.size), along(scroll.content_size()));
    // The corner is nobody's.
    let track = if both { seen - BAR } else { seen };
    let room = if both { track } else { track - PAD * 2. };
    let length = (room * (seen / whole)).max(SHORTEST).min(track - PAD * 2.);
    let name = match axis {
        Axis::Horizontal => "across",
        Axis::Vertical => "down",
    };
    let shorter = Shorter {
        scroll: scroll.clone(),
        by: along(scroll.viewport_bounds().size) - track,
    };
    div()
        .map(|bar| match axis {
            Axis::Horizontal => bar.w(track).h(place.size.height),
            Axis::Vertical => bar.w(place.size.width).h(track),
        })
        .child(
            Scrollbar::new(&shorter)
                .id((id.clone(), name))
                .axis(axis)
                .viewport_from_layout()
                .styles(|styles| styles.thumb(|thumb| thumb.min_length(length + PAD * 2.))),
        )
        .into_any_element()
}

/// What is scrolled, for a bar that is `by` shorter than the place it is seen in: one end of the
/// bar is still one end of it.
#[derive(Clone)]
struct Shorter<H> {
    scroll: H,
    by: Pixels,
}

impl<H: ScrollbarHandle> ScrollbarHandle for Shorter<H> {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.scroll.viewport_bounds()
    }

    fn offset(&self) -> Point<Pixels> {
        self.scroll.offset()
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        self.scroll.set_offset(offset);
    }

    fn content_size(&self) -> Size<Pixels> {
        let whole = self.scroll.content_size();
        size(whole.width - self.by, whole.height - self.by)
    }

    fn start_drag(&self) {
        self.scroll.start_drag();
    }

    fn end_drag(&self) {
        self.scroll.end_drag();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_hide_the_way_the_system_hides_its_own() {
        use ScrollbarMode as M;
        for (hides, platform, wanted) in [
            (true, Platform::Mac, M::Scrolling),
            (true, Platform::Linux, M::Scrolling),
            (true, Platform::Windows, M::Hover),
            (false, Platform::Mac, M::Always),
            (false, Platform::Linux, M::Always),
            (false, Platform::Windows, M::Always),
        ] {
            assert_eq!(
                mode(hides, platform),
                wanted,
                "{platform:?}, hides: {hides}"
            );
        }
    }
}
