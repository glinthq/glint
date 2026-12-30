//! `resizable`: panels beside each other, with a line between two that one drags.
//!
//! ```ignore
//! ResizablePanelGroup::new("split")
//!     .panel(ResizablePanel::new().default_size(relative(0.25)).min_size(rem(10.)).child(list))
//!     .handle(ResizableHandle::new().with_handle(true))
//!     .panel(ResizablePanel::new().child(text))
//!     .on_resize(cx.listener(|this, sizes: &Vec<f32>, _, cx| this.keep(sizes, cx)))
//! ```
//!
//! Tab comes to a line too: the arrow keys move it by 5 % of the group, Home and End as far as it
//! goes. The panels stand from left to right wherever the interface reads from: which of them is a
//! list and which is a text is for their owner to say.

use std::rc::Rc;

use gpui_kit::base::{ResizablePanelGroup as BasePanelGroup, ResizableState, resizable_panel};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Axis, DefiniteLength, Div, ElementId, Empty, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Pixels, RenderOnce, Role, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use crate::part::{dressed, part};
use crate::tokens::{Outline, colors, lines_while, rem};

/// Which way the panels of a group go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ResizableOrientation {
    /// Side by side.
    #[default]
    Horizontal,
    /// One under another.
    Vertical,
}

/// `w-px`: the line between two panels.
const LINE: Pixels = px(1.);
/// How much of a group an arrow key moves a line by.
const KEY_STEP: f32 = 0.05;

type Tell = Rc<dyn Fn(&Vec<f32>, &mut Window, &mut App)>;

/// What a group keeps from one frame to the next.
struct Kept {
    state: Entity<ResizableState>,
    /// The keyboard's places: one at each line.
    focus: Vec<FocusHandle>,
}

/// Panels beside each other, or one under another. It fills the place it is in.
///
/// shadcn: `ResizablePanelGroup`.
#[derive(IntoElement)]
pub struct ResizablePanelGroup {
    base: Div,
    id: ElementId,
    orientation: ResizableOrientation,
    panels: Vec<(ResizableHandle, ResizablePanel)>,
    next: Option<ResizableHandle>,
    on_resize: Option<Tell>,
}
part!(ResizablePanelGroup, styled);

impl ResizablePanelGroup {
    /// Without panels.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div(),
            id: id.into(),
            orientation: ResizableOrientation::Horizontal,
            panels: Vec::new(),
            next: None,
            on_resize: None,
        }
    }

    /// Which way its panels go.
    pub fn orientation(mut self, orientation: ResizableOrientation) -> Self {
        self.orientation = orientation;
        self
    }

    /// One more panel after the others. Between two there is always a line.
    pub fn panel(mut self, panel: ResizablePanel) -> Self {
        let handle = self.next.take().unwrap_or_else(ResizableHandle::new);
        self.panels.push((handle, panel));
        self
    }

    /// The line before the next panel, where it is not a plain one.
    pub fn handle(mut self, handle: ResizableHandle) -> Self {
        self.next = Some(handle);
        self
    }

    /// Told what part of the group each panel takes, 0 to 1, once a line has been moved.
    pub fn on_resize(mut self, tell: impl Fn(&Vec<f32>, &mut Window, &mut App) + 'static) -> Self {
        self.on_resize = Some(Rc::new(tell));
        self
    }
}

/// `length` of a group whose panels have `whole` between them.
fn of(length: DefiniteLength, whole: Pixels, window: &Window) -> Pixels {
    length.to_pixels(whole.into(), window.rem_size())
}

/// What part of a group each panel takes, by what they and the lines before them take together.
fn parts(sizes: &[Pixels]) -> Vec<f32> {
    let own: Vec<f32> = sizes
        .iter()
        .enumerate()
        .map(|(ix, size)| (*size - lead(ix)).max(px(0.)).as_f32())
        .collect();
    let whole: f32 = own.iter().sum();
    own.iter().map(|size| size / whole.max(1.)).collect()
}

/// How much of the panel number `ix` is the line before it: gpui-base has the lines over the
/// panels, and in the original they stand between them.
fn lead(ix: usize) -> Pixels {
    if ix == 0 { px(0.) } else { LINE }
}

impl RenderOnce for ResizablePanelGroup {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let count = self.panels.len();
        let kept = window.use_keyed_state((self.id.clone(), "panels"), cx, |_, cx| Kept {
            state: gpui_kit::AppContext::new(cx, |_| ResizableState::default()),
            focus: Vec::new(),
        });
        let (state, focus) = kept.update(cx, |kept, cx| {
            while kept.focus.len() < count {
                kept.focus.push(cx.focus_handle().tab_stop(true));
            }
            kept.focus.truncate(count);
            (kept.state.clone(), kept.focus.clone())
        });
        let axis = match self.orientation {
            ResizableOrientation::Horizontal => Axis::Horizontal,
            ResizableOrientation::Vertical => Axis::Vertical,
        };
        // What the panels have between them. Nothing before the first frame, which only then
        // knows how big the group is.
        let lines: Pixels = (0..count).map(lead).fold(px(0.), |sum, line| sum + line);
        let whole = (state.read(cx).container_size() - lines).max(px(0.));
        // Those that name no size share what the others leave.
        let named: Vec<Option<f32>> = self
            .panels
            .iter()
            .map(|(_, panel)| match panel.default_size {
                Some(DefiniteLength::Fraction(part)) => Some(part),
                Some(DefiniteLength::Absolute(_)) => Some(0.),
                None => None,
            })
            .collect();
        let free = named.iter().filter(|part| part.is_none()).count();
        let left = (1. - named.iter().flatten().sum::<f32>()).max(0.);
        let share = left / f32::from(u16::try_from(free.max(1)).unwrap_or(u16::MAX));

        let tell = self.on_resize;
        let group = self
            .panels
            .into_iter()
            .zip(named)
            .enumerate()
            .map(|(ix, ((handle, panel), part))| {
                let lead = lead(ix);
                let least = panel.min_size.map_or(px(0.), |min| of(min, whole, window));
                let most = match panel.max_size {
                    Some(max) if whole > px(0.) => of(max, whole, window).max(least) + lead,
                    _ => Pixels::MAX,
                };
                let base = resizable_panel().size_range(least + lead..most);
                let base = match panel.default_size {
                    Some(size @ DefiniteLength::Absolute(_)) => {
                        base.size(of(size, whole, window) + lead).flex_none()
                    }
                    _ => base.flex_basis(lead).flex_grow(part.unwrap_or(share)),
                };
                let content = dressed(panel.base, |content| {
                    content.flex_1().min_w_0().h_full().overflow_hidden()
                });
                let base = match axis {
                    Axis::Horizontal => base.pl(lead),
                    Axis::Vertical => base.pt(lead),
                };
                base.child(content).when(ix > 0, |base| {
                    let moved = Moved {
                        state: state.clone(),
                        before: ix - 1,
                        axis,
                        tell: tell.clone(),
                    };
                    base.child(handle.draw(ix, moved, &focus[ix], cx))
                })
            })
            .fold(
                BasePanelGroup::new(self.id)
                    .axis(axis)
                    .with_state(&state)
                    // The line is ours: gpui-base's takes a color of its own under the pointer.
                    .with_handle_appearance(Rc::new(|_, _, _| Some(Empty.into_any_element()))),
                BasePanelGroup::child,
            )
            .when_some(tell, |group, tell| {
                group.on_resize(move |state, window, cx| {
                    let parts = parts(state.read(cx).sizes());
                    tell(&parts, window, cx);
                })
            });
        // `flex h-full w-full aria-[orientation=vertical]:flex-col`
        // What stands out of it is cut, so that the ring of a line ends at its edges.
        dressed(self.base, |base| base.size_full().overflow_hidden()).child(group)
    }
}

/// A panel of a group. What it is styled with is for its content, which is cut at its edges.
///
/// shadcn: `ResizablePanel`.
pub struct ResizablePanel {
    base: Div,
    default_size: Option<DefiniteLength>,
    min_size: Option<DefiniteLength>,
    max_size: Option<DefiniteLength>,
}
part!(ResizablePanel);

impl ResizablePanel {
    /// One that shares what the others leave.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div(),
            default_size: None,
            min_size: None,
            max_size: None,
        }
    }

    /// How big it is at first: a part of the group (`relative(0.25)`), or a length.
    pub fn default_size(mut self, size: impl Into<DefiniteLength>) -> Self {
        self.default_size = Some(size.into());
        self
    }

    /// It is dragged no smaller than this.
    pub fn min_size(mut self, size: impl Into<DefiniteLength>) -> Self {
        self.min_size = Some(size.into());
        self
    }

    /// It is dragged no bigger than this.
    pub fn max_size(mut self, size: impl Into<DefiniteLength>) -> Self {
        self.max_size = Some(size.into());
        self
    }
}

/// What moving a line by the keyboard needs.
struct Moved {
    state: Entity<ResizableState>,
    /// The panel before the line.
    before: usize,
    axis: Axis,
    tell: Option<Tell>,
}

impl Moved {
    /// Moves the line by a key, if it is one that does.
    fn by(&self, event: &KeyDownEvent, window: &mut Window, cx: &mut App) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let state = self.state.read(cx);
        let Some(now) = state.sizes().get(self.before).copied() else {
            return;
        };
        let whole = state.container_size();
        let to = match (self.axis, event.keystroke.key.as_str()) {
            (Axis::Horizontal, "left") | (Axis::Vertical, "up") => now - whole * KEY_STEP,
            (Axis::Horizontal, "right") | (Axis::Vertical, "down") => now + whole * KEY_STEP,
            (_, "home") => px(0.),
            (_, "end") => whole,
            _ => return,
        };
        let before = state.sizes().clone();
        cx.stop_propagation();
        self.state.update(cx, |state, cx| {
            state.resize_panel(self.before, to, window, cx);
        });
        let after = self.state.read(cx).sizes();
        if let Some(tell) = &self.tell
            && *after != before
        {
            let parts = parts(after);
            tell(&parts, window, cx);
        }
    }
}

/// The line between two panels. One takes hold of it a little beside it too.
///
/// shadcn: `ResizableHandle`.
pub struct ResizableHandle {
    base: Stateful<Div>,
    grip: bool,
}
part!(ResizableHandle, styled);

impl ResizableHandle {
    /// A plain line.
    #[expect(clippy::new_without_default, reason = "a part is nothing by itself")]
    pub fn new() -> Self {
        Self {
            base: div().id("line"),
            grip: false,
        }
    }

    /// With a small bar at its middle that says it can be dragged.
    pub fn with_handle(mut self, grip: bool) -> Self {
        self.grip = grip;
        self
    }

    fn draw(self, ix: usize, moved: Moved, focus: &FocusHandle, cx: &App) -> impl IntoElement {
        let c = colors(cx);
        let axis = moved.axis;
        // `z-10 flex h-6 w-1 shrink-0 rounded-lg bg-border`, and `rotate-90` in a vertical group
        let (long, thick) = (rem(1.5), rem(0.25));
        let grip = div()
            .flex_none()
            .rounded_full()
            .bg(c.border)
            .debug_selector(move || format!("resizable-grip-{ix}"))
            .map(|grip| match axis {
                Axis::Horizontal => grip.w(thick).h(long),
                Axis::Vertical => grip.w(long).h(thick),
            });
        let focused = focus.clone();
        // `relative flex w-px items-center justify-center bg-border`,
        // `aria-[orientation=horizontal]:h-px aria-[orientation=horizontal]:w-full`
        dressed(self.base, |base| {
            base.absolute()
                .top_0()
                .left_0()
                .map(|base| match axis {
                    Axis::Horizontal => base.h_full().w(LINE),
                    Axis::Vertical => base.w_full().h(LINE),
                })
                .flex()
                .items_center()
                .justify_center()
                .bg(c.border)
        })
        .role(Role::Splitter)
        .track_focus(focus)
        // A drag leaves the keyboard where it is.
        .capture_any_mouse_down(|_, window, _| window.prevent_default())
        .on_key_down(move |event, window, cx| moved.by(event, window, cx))
        // `focus-visible:ring-1 focus-visible:ring-ring`
        .child(lines_while(
            Outline::bare(px(0.)),
            vec![(px(1.), c.ring)],
            None,
            move |window| focused.is_focused(window) && window.last_input_was_keyboard(),
        ))
        .when(self.grip, |base| base.child(grip))
    }
}
