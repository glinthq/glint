//! The picture viewer that tabs share: an image file's ([`super::media`]) and a file an extension
//! draws ([`super::extension_view`]).
//!
//! [`Viewer`] is how a picture is looked at: its zoom, where it is scrolled to, the drag that moves
//! it. A tab holds one and says so with [`Views`]; [`picture`] draws the picture in it with the
//! clicks, the wheel, the pinch and the drag, and [`toolbar`] and [`zoom_buttons`] the bar above.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use glint_editor::Encoding;
use glint_kit::button::Button;
use glint_l10n::tr;
use glint_platform::num::saturate;
use glint_text::BufferSnapshot;
use glint_ui::Says as _;
use glint_ui::{FileIcon, IconButton, IconName};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, DispatchPhase, Div, EventEmitter,
    FontWeight, HitboxBehavior, ImageSource, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, ParentElement, PinchEvent, Pixels,
    Point, Render, RenderImage, ScrollDelta, ScrollEvent, ScrollHandle, StatefulInteractiveElement,
    Styled, StyledImage as _, Task, canvas, div, img, point, prelude::FluentBuilder as _, px,
};

use glint_base::item::ItemEvent;
use glint_base::notifications::Notification;

/// Zoom levels of − / + (VS Code's image preview steps).
const ZOOM_STEPS: &[f32] = &[
    0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0, 1.5, 2.0, 3.0, 5.0, 7.0, 10.0, 15.0, 20.0,
];
/// Room around an image in the view.
const PADDING: f32 = 24.;
/// The closest a pinch or the wheel zooms in (the last of [`ZOOM_STEPS`]).
const MAX_ZOOM: f32 = 20.;
/// The farthest they zoom out, unless fitting the view takes less.
const MIN_ZOOM: f32 = 0.1;
/// How much a wheel zooms per pixel scrolled (a notch of a mouse wheel is about
/// a tenth; a trackpad swipe is smooth).
const WHEEL_ZOOM: f32 = 0.005;
/// A press that moves farther than this is a drag, not a click.
const DRAG_SLOP: f32 = 4.;

/// Where an image `image` wide (or tall) starts in a view `view` wide: in the
/// middle while it fits, at the padding once it does not (so all of it can be
/// scrolled to).
fn image_start(view: f32, image: f32) -> f32 {
    ((view - image) / 2.).max(PADDING)
}

/// A drag that moves a zoomed image.
#[derive(Clone, Copy)]
struct Pan {
    /// Where the button went down.
    from: Point<Pixels>,
    /// The scroll offset then.
    offset: Point<Pixels>,
    /// It has moved far enough to be a drag.
    moved: bool,
}

/// How an image is sized.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zoom {
    /// Fitted to the view, never enlarged.
    Fit,
    /// This many view pixels per image pixel.
    Scale(f32),
}

/// How a picture is looked at.
pub(super) struct Viewer {
    zoom: Zoom,
    /// The view's size at the last frame (the scale "Fit" gives, for − / +).
    view: Rc<Cell<gpui_kit::Size<Pixels>>>,
    /// Where a zoomed picture is scrolled to.
    scroll: ScrollHandle,
    /// The size of the picture shown (its pixels, an SVG's units), for the keys.
    pub(super) picture: Option<(f32, f32)>,
    /// A drag moving the picture.
    pan: Option<Pan>,
}

/// A tab with a [`Viewer`].
pub(super) trait Views: Render + Sized {
    /// Its viewer.
    fn viewer(&mut self) -> &mut Viewer;
}

impl Viewer {
    /// A picture fitted to the view.
    pub(super) fn new() -> Self {
        Self {
            zoom: Zoom::Fit,
            view: Rc::new(Cell::new(gpui_kit::Size::default())),
            scroll: ScrollHandle::new(),
            picture: None,
            pan: None,
        }
    }

    /// The current zoom.
    pub(super) fn zoom(&self) -> Zoom {
        self.zoom
    }

    /// Sets the zoom.
    pub(super) fn set_zoom(&mut self, zoom: Zoom) {
        self.zoom = zoom;
    }

    /// An editable canvas has no scroll limits, but shares the viewer's Fit and zoom controls.
    pub(super) fn measure(&self, size: gpui_kit::Size<Pixels>) {
        self.view.set(size);
    }

    /// The scale an image of `size` image pixels shows at under "Fit".
    pub(super) fn fit_scale(&self, size: (f32, f32)) -> f32 {
        self.fill_scale(size).min(1.)
    }

    /// The scale that fills the view with an image of `size` image pixels, however small it is.
    pub(super) fn fill_scale(&self, size: (f32, f32)) -> f32 {
        let view = self.view.get();
        let (w, h) = (
            (f32::from(view.width) - 2. * PADDING).max(1.),
            (f32::from(view.height) - 2. * PADDING).max(1.),
        );
        (w / size.0.max(1.)).min(h / size.1.max(1.)).min(MAX_ZOOM)
    }

    /// The scale the image shows at.
    fn scale(&self, size: Option<(f32, f32)>) -> f32 {
        match self.zoom {
            Zoom::Scale(scale) => scale,
            Zoom::Fit => size.map_or(1., |s| self.fit_scale(s)),
        }
    }

    /// Where the image is scrolled to (zero or negative, as a scroll offset is).
    pub(super) fn scroll_offset(&self) -> Point<Pixels> {
        self.scroll.offset()
    }

    /// Zooms to `scale`, keeping the image's point under `anchor` (a position
    /// in the window; the middle of the view without one) where it is.
    pub(super) fn zoom_at(
        &mut self,
        scale: f32,
        anchor: Option<Point<Pixels>>,
        size: Option<(f32, f32)>,
    ) {
        let old = self.scale(size);
        // Fitting a very large image may take less than the least step.
        let least = size.map_or(MIN_ZOOM, |s| self.fit_scale(s).min(MIN_ZOOM));
        let scale = scale.clamp(least, MAX_ZOOM);
        if let Some((w, h)) = size {
            let view = self.scroll.bounds();
            let anchor = anchor.map_or(
                (
                    f32::from(view.size.width) / 2.,
                    f32::from(view.size.height) / 2.,
                ),
                |at| {
                    (
                        f32::from(at.x - view.origin.x),
                        f32::from(at.y - view.origin.y),
                    )
                },
            );
            let offset = self.scroll.offset();
            let axis = |anchor: f32, view: f32, image: f32, offset: f32| {
                // The image's own point under the anchor, then where the
                // content has to be for it to be there at the new scale.
                let at = (anchor - offset - image_start(view, image * old)) / old.max(f32::EPSILON);
                let wanted = anchor - image_start(view, image * scale) - at * scale;
                let farthest = (image * scale + 2. * PADDING - view).max(0.);
                wanted.clamp(-farthest, 0.)
            };
            self.scroll.set_offset(point(
                px(axis(
                    anchor.0,
                    f32::from(view.size.width),
                    w,
                    f32::from(offset.x),
                )),
                px(axis(
                    anchor.1,
                    f32::from(view.size.height),
                    h,
                    f32::from(offset.y),
                )),
            ));
        }
        self.zoom = Zoom::Scale(scale);
    }

    /// Fits the image to the view again.
    pub(super) fn zoom_to_fit(&mut self) {
        self.scroll.set_offset(Point::default());
        self.zoom = Zoom::Fit;
    }

    /// A pinch on the trackpad: its delta is the share to grow or shrink by.
    pub(super) fn pinch(&mut self, event: &PinchEvent, size: Option<(f32, f32)>) {
        let scale = self.scale(size) * (1. + event.delta);
        self.zoom_at(scale, Some(event.position), size);
    }

    /// ⌘ or Ctrl with the wheel: up zooms in, down out.
    pub(super) fn wheel_zoom(&mut self, event: &ScrollEvent, size: Option<(f32, f32)>) {
        let scrolled = match event.delta {
            ScrollDelta::Pixels(delta) => f32::from(delta.y),
            ScrollDelta::Lines(delta) => delta.y * 20.,
        };
        if scrolled == 0. {
            return;
        }
        let scale = self.scale(size) * (scrolled * WHEEL_ZOOM).exp();
        self.zoom_at(scale, Some(event.position), size);
    }

    /// A drag moves the picture with the pointer. Whether anything changed.
    pub(super) fn pan_move(&mut self, event: &MouseMoveEvent) -> bool {
        let Some(pan) = &mut self.pan else {
            return false;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.pan = None;
            return true;
        }
        let moved = event.position - pan.from;
        if !pan.moved && f32::from(moved.x).hypot(f32::from(moved.y)) <= DRAG_SLOP {
            return false;
        }
        pan.moved = true;
        let offset = pan.offset + moved;
        self.scroll
            .set_offset(point(offset.x.min(px(0.)), offset.y.min(px(0.))));
        true
    }

    /// The button went up. Whether a drag ended.
    pub(super) fn end_pan(&mut self) -> bool {
        self.pan.take().is_some()
    }

    /// One step in (`+1`) or out (`-1`) from the current scale, about `anchor`.
    pub(super) fn step_zoom_at(
        &mut self,
        direction: i32,
        size: Option<(f32, f32)>,
        anchor: Option<Point<Pixels>>,
    ) {
        let current = self.scale(size);
        let next = if direction > 0 {
            ZOOM_STEPS
                .iter()
                .copied()
                .find(|s| *s > current + 1e-3)
                .unwrap_or(current)
        } else {
            ZOOM_STEPS
                .iter()
                .rev()
                .copied()
                .find(|s| *s < current - 1e-3)
                .unwrap_or(current)
        };
        self.zoom_at(next, anchor, size);
    }

    /// The viewer's own keys: + and − step the zoom, 0 fits, 1 is 100%. (⌘+ and ⌘− zoom the whole
    /// window, as everywhere.) Whether it was one of them.
    pub(super) fn zoom_key(&mut self, event: &KeyDownEvent) -> bool {
        let keystroke = &event.keystroke;
        let m = &keystroke.modifiers;
        if m.platform || m.control || m.alt {
            return false;
        }
        let size = self.picture;
        match keystroke.key.as_str() {
            "=" | "+" => self.step_zoom_at(1, size, None),
            "-" => self.step_zoom_at(-1, size, None),
            "0" => self.zoom_to_fit(),
            "1" => self.zoom_at(1., None, size),
            _ => return false,
        }
        true
    }
}

/// Draws `source`, whose own size is `size` (an image's pixels, an SVG's units), in the viewer of
/// this tab. A `dimmed` one is a picture that is out of date.
pub(super) fn picture<T: Views>(
    viewer: &Viewer,
    source: ImageSource,
    size: Option<(f32, f32)>,
    dimmed: bool,
    cx: &mut Context<T>,
) -> AnyElement {
    let t = glint_theme::theme(cx);
    let view = viewer.view.clone();
    let entity = cx.entity_id();
    // The view's size, for the "Fit" scale: a change draws again with it.
    // Not with `window.refresh()`, which GPUI drops while it is drawing: the
    // view would stay empty until the next input. The view is redrawn once
    // this frame is done.
    let measure = canvas(
        move |bounds, _, cx| {
            if view.get() != bounds.size {
                view.set(bounds.size);
                cx.defer(move |cx| cx.notify(entity));
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full();
    // More of the image than the view holds: a drag moves it.
    let max = viewer.scroll.max_offset();
    let movable = max.x > px(0.) || max.y > px(0.);
    let root = div()
        .id("media-view")
        .debug_selector(|| "media-view".into())
        .relative()
        .size_full()
        .bg(t.surface.editor)
        .cursor(if viewer.pan.is_some_and(|pan| pan.moved) {
            gpui_kit::CursorStyle::ClosedHand
        } else if movable {
            gpui_kit::CursorStyle::OpenHand
        } else if viewer.zoom == Zoom::Fit {
            gpui_kit::CursorStyle::PointingHand
        } else {
            gpui_kit::CursorStyle::Arrow
        })
        // A click zooms in, ⌥-click out (VS Code's image preview), about
        // the point clicked. The end of a drag is not a click.
        .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
            if let ClickEvent::Mouse(mouse) = event {
                let moved = mouse.up.position - mouse.down.position;
                if f32::from(moved.x).hypot(f32::from(moved.y)) > DRAG_SLOP {
                    return;
                }
            }
            let out = event.modifiers().alt;
            let at = matches!(event, ClickEvent::Mouse(_)).then(|| event.position());
            this.viewer()
                .step_zoom_at(if out { -1 } else { 1 }, size, at);
            cx.notify();
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, event: &MouseDownEvent, _, _| {
                let viewer = this.viewer();
                viewer.pan = Some(Pan {
                    from: event.position,
                    offset: viewer.scroll.offset(),
                    moved: false,
                });
            }),
        )
        .child(measure);
    // A pinch on the trackpad, and ⌘ or Ctrl with the wheel, zoom about the
    // pointer. Both are taken here, over the view and before the scrolling
    // sees them, and by where the pointer is alone: after a key press an
    // element counts as hovered only once the pointer moves, and a pinch
    // does not move it.
    let gestures = canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        {
            let this = cx.entity().downgrade();
            move |_, hitbox: gpui_kit::Hitbox, window, _| {
                window.on_mouse_event({
                    let (this, hitbox) = (this.clone(), hitbox.clone());
                    move |event: &ScrollEvent, phase, window, cx| {
                        if phase == DispatchPhase::Capture
                            && (event.modifiers.platform || event.modifiers.control)
                            && hitbox.should_handle_scroll(window)
                        {
                            this.update(cx, |this, cx| {
                                this.viewer().wheel_zoom(event, size);
                                cx.notify();
                            })
                            .ok();
                            cx.stop_propagation();
                        }
                    }
                });
                window.on_mouse_event(move |event: &PinchEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && hitbox.should_handle_scroll(window) {
                        this.update(cx, |this, cx| {
                            this.viewer().pinch(event, size);
                            cx.notify();
                        })
                        .ok();
                        cx.stop_propagation();
                    }
                });
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    let framed = |root: gpui_kit::Stateful<gpui_kit::Div>| {
        div()
            .relative()
            .size_full()
            .child(root)
            .child(gestures)
            .into_any_element()
    };
    let Some((w, h)) = size else {
        return framed(root);
    };
    let scale = match viewer.zoom {
        Zoom::Scale(scale) => scale,
        // Before the view is measured nothing is drawn (one frame).
        Zoom::Fit if f32::from(viewer.view.get().width) <= 0. => return framed(root),
        Zoom::Fit => viewer.fit_scale((w, h)),
    };
    // The image is placed by hand, in content as large as the view or the image
    // with its padding: centered while it fits, from the padding once it does
    // not, so all of it can be scrolled to (auto margins center an overflowing
    // image across the row, out of reach). It gets its exact size: GPUI's own
    // fitting of a full-size image box is not reliable.
    let view = viewer.view.get();
    let (view_w, view_h) = (f32::from(view.width), f32::from(view.height));
    let (image_w, image_h) = (w * scale, h * scale);
    framed(
        root.overflow_scroll().track_scroll(&viewer.scroll).child(
            div()
                .relative()
                .flex_none()
                .w(px(view_w.max(image_w + 2. * PADDING)))
                .h(px(view_h.max(image_h + 2. * PADDING)))
                .child(
                    img(source)
                        .debug_selector(|| "media-image".into())
                        .absolute()
                        .left(px(image_start(view_w, image_w)))
                        .top(px(image_start(view_h, image_h)))
                        .w(px(image_w))
                        .h(px(image_h))
                        .object_fit(ObjectFit::Fill)
                        .when(dimmed, |image| image.opacity(0.4)),
                ),
        ),
    )
}

/// What a picture's bar says after the file's name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Info {
    /// Facts about the picture.
    Facts,
    /// Why it is out of date.
    Warning,
}

/// The bar above a picture: the file's name and `info` about it, which give way to the buttons
/// that follow: the facts first, then the name, each ending in "…".
pub(super) fn toolbar(name: String, info: String, tone: Info, cx: &App) -> Div {
    let t = glint_theme::theme(cx);
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .h(px(40.))
        .px(px(14.))
        .border_b_1()
        .border_color(t.border.divider)
        .child(FileIcon::for_path(&name))
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(px(8.))
                .overflow_hidden()
                .child(
                    div()
                        .debug_selector(|| "media-name".into())
                        .flex_none()
                        .max_w_full()
                        .truncate()
                        .text_color(t.text.primary)
                        .font_weight(FontWeight::MEDIUM)
                        .child(name),
                )
                .child(
                    div()
                        .id("media-info")
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(t.font.ui_size_sm)
                        .text_color(match tone {
                            Info::Facts => t.text.faint,
                            Info::Warning => t.status.warning,
                        })
                        .debug_selector(|| "media-info".into())
                        // A reason may be longer than a narrow island: its end says where.
                        .when(tone == Info::Warning, |line| {
                            let whole = info.clone();
                            line.tooltip(move |window, cx| {
                                glint_ui::tooltip(whole.clone()).build(window, cx)
                            })
                        })
                        .child(info),
                ),
        )
}

/// − , the zoom's level (Fit or 100%) and +, for a picture of `size`.
pub(super) fn zoom_buttons<T: Views>(
    viewer: &Viewer,
    size: Option<(f32, f32)>,
    cx: &mut Context<T>,
) -> [AnyElement; 3] {
    let locale = glint_ui::locale(cx);
    let level = match viewer.zoom {
        Zoom::Fit => tr!(locale, "Fit").to_string(),
        Zoom::Scale(scale) => format!("{}%", saturate::<i32>((scale * 100.).round())),
    };
    let step = move |direction: i32| {
        move |this: &mut T, _: &ClickEvent, _: &mut gpui_kit::Window, cx: &mut Context<T>| {
            this.viewer().step_zoom_at(direction, size, None);
            cx.notify();
        }
    };
    [
        IconButton::new("media-zoom-out", IconName::ZoomOut)
            .tooltip(tr!(locale, "Zoom Out"))
            .on_click(cx.listener(step(-1)))
            .into_any_element(),
        Button::new("media-zoom-level")
            .ghost()
            .xsmall()
            .min_w(px(44.))
            .says(tr!(locale, "Fit / 100%"))
            .on_click(cx.listener(move |this: &mut T, _, _, cx| {
                let viewer = this.viewer();
                if viewer.zoom == Zoom::Fit {
                    viewer.zoom_at(1., None, size);
                } else {
                    viewer.zoom_to_fit();
                }
                cx.notify();
            }))
            .label(level)
            .into_any_element(),
        IconButton::new("media-zoom-in", IconName::ZoomIn)
            .tooltip(tr!(locale, "Zoom In"))
            .on_click(cx.listener(step(1)))
            .into_any_element(),
    ]
}

/// A PNG of BGRA pixels (the layout of GPUI's rasters).
pub(super) fn png_from_bgra(bgra: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let mut rgba = bgra.to_vec();
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let image = ::image::RgbaImage::from_raw(width, height, rgba)?;
    let mut png = Vec::new();
    image
        .write_to(
            &mut std::io::Cursor::new(&mut png),
            ::image::ImageFormat::Png,
        )
        .ok()?;
    Some(png)
}

/// Why a picture was not copied.
#[derive(Debug, thiserror::Error)]
pub(super) enum CopyError {
    #[error(transparent)]
    Unreadable(#[from] std::io::Error),
    #[error("the image is not loaded yet")]
    NotLoaded,
    #[error("the image has no pixels")]
    NoPixels,
    #[error("the image could not be encoded")]
    NotEncoded,
}

/// `raster` as a PNG for the clipboard.
pub(super) fn clipboard_png(raster: &RenderImage) -> Result<gpui_kit::Image, CopyError> {
    let size = raster.size(0);
    let bgra = raster.as_bytes(0).ok_or(CopyError::NoPixels)?;
    let png = png_from_bgra(bgra, saturate(size.width.0), saturate(size.height.0))
        .ok_or(CopyError::NotEncoded)?;
    Ok(gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Png, png))
}

// The clipboard is shared across windows. A slow PNG must never
// overwrite a newer selection, even in a different tab.
#[derive(Default)]
struct PictureCopy(Option<Task<()>>);

impl gpui_kit::Global for PictureCopy {}

/// Places the accepted Copy or Cut result on the clipboard.
pub(super) fn copy_selection(text: String, cx: &mut App) {
    cx.default_global::<PictureCopy>().0 = None;
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
}

/// Puts the picture that `encoded` becomes on the clipboard, and says so.
pub(super) fn copy<T: EventEmitter<ItemEvent>>(
    encoded: Task<Result<gpui_kit::Image, CopyError>>,
    cx: &mut Context<T>,
) {
    let pending = cx.spawn(async move |this, cx| {
        let result = encoded.await;
        this.update(cx, |_, cx| match result {
            Ok(image) => {
                cx.write_to_clipboard(gpui_kit::ClipboardItem::new_image(&image));
                cx.emit(ItemEvent::Notify(Notification::success("Image copied")));
            }
            Err(error) => cx.emit(ItemEvent::Notify(
                Notification::error("Could not copy the image").message(error.to_string()),
            )),
        })
        .ok();
    });
    cx.default_global::<PictureCopy>().0 = Some(pending);
}

/// Asks where, then saves a copy of the file at `source` there: `unsaved`, its text, when that is
/// not on disk yet.
pub(super) fn save_as<T: EventEmitter<ItemEvent>>(
    source: PathBuf,
    unsaved: Option<(BufferSnapshot, Encoding)>,
    cx: &mut Context<T>,
) {
    let directory = source.parent().map(Path::to_path_buf).unwrap_or_default();
    let name = source
        .file_name()
        .map(|name| name.to_string_lossy().into_owned());
    let chosen = cx.prompt_for_new_path(&directory, name.as_deref());
    cx.spawn(async move |this, cx| {
        let Ok(Ok(Some(target))) = chosen.await else {
            return;
        };
        if target == source {
            return;
        }
        let copy = cx
            .background_spawn(async move {
                match unsaved {
                    // As the text editor writes it: with the file's line ends and encoding.
                    Some((text, encoding)) => {
                        glint_editor::io::save_as(&target, &text, encoding).map(|_| ())
                    }
                    None => std::fs::copy(&source, &target).map(|_| ()),
                }
                .map(|()| target)
            })
            .await;
        this.update(cx, |_, cx| {
            cx.emit(ItemEvent::Notify(match copy {
                Ok(target) => Notification::success(format!(
                    "Saved {}",
                    target
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default()
                )),
                Err(error) => {
                    Notification::error("Could not save the file").message(error.to_string())
                }
            }));
        })
        .ok();
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui_kit::test]
    fn a_slow_picture_copy_cannot_overwrite_a_new_cut(cx: &mut gpui_kit::TestAppContext) {
        struct View;
        impl EventEmitter<ItemEvent> for View {}
        let view = cx.new(|_| View);
        let (finish, wait) = futures_channel::oneshot::channel();
        view.update(cx, |_, cx| {
            let encoded = cx.background_spawn(async move {
                wait.await.map_err(|_| CopyError::NotEncoded)?;
                Ok(gpui_kit::Image::from_bytes(
                    gpui_kit::ImageFormat::Png,
                    png_from_bgra(&[0, 0, 0, 255], 1, 1).unwrap(),
                ))
            });
            copy(encoded, cx);
        });
        cx.run_until_parked();
        cx.update(|cx| copy_selection("selection".into(), cx));
        finish.send(()).ok();
        cx.run_until_parked();
        assert_eq!(
            cx.read_from_clipboard().and_then(|i| i.text()).as_deref(),
            Some("selection")
        );
    }
}
