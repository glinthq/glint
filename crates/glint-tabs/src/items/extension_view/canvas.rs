//! The editable view keeps its camera in drawing coordinates. Only a click on
//! Fit frames a changed drawing again. A layer that merely moves keeps both
//! its raster and its entry in the window's atlas.

mod camera;
mod field;
mod gestures;
mod layers;

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use glint_extension_host::{Answer, Cursor, Mark, Rect, TextField};
use glint_platform::num::saturate;
use glint_project_host::extension_host::NoPicture;
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, Context, DevicePixels, Edges, HitboxBehavior,
    InteractiveElement as _, IntoElement as _, ParentElement as _, PathBuilder, Pixels, Point,
    Size, Styled as _, Subscription, Task, Window, canvas, div, outline, point,
    prelude::FluentBuilder as _, px, quad, size,
};

use super::super::drawing;
use super::{COPY_SCALE, ExtensionView, Fonts, Shown, Zoom, viewer};
use camera::Camera;
use field::Field;
use gestures::Drag;
use layers::Layers;

// Positions, marks and text in a reply must become visible with the
// pixels they describe. Only the initial fit needs a layout first.
pub(super) struct Preview {
    pub(super) answer: Answer,
    scale: f32,
    pixels: Vec<(usize, Shown)>,
    fonts: Option<Arc<Fonts>>,
}

impl Preview {
    fn new(answer: Answer) -> Self {
        Self {
            answer,
            scale: 0.,
            pixels: Vec::new(),
            fonts: None,
        }
    }
}

#[derive(Default)]
pub(super) struct Canvas {
    camera: Camera,
    viewport: Rc<Cell<Bounds<Pixels>>>,
    bounds: Option<Rect>,
    layers: Layers,
    raster: Option<Task<()>>,
    scale: f32,
    marks: Vec<Mark>,
    cursor: Option<Cursor>,
    drag: Option<Drag>,
    space: bool,
    pub(super) style_open: bool,
    field: Option<TextField>,
    typing: Option<Field>,
    focus: Option<[Subscription; 2]>,
}

impl Canvas {
    pub(super) fn paste_position(&self) -> glint_extension_host::Point {
        let (x, y) = self.camera.center();
        glint_extension_host::Point { x, y }
    }

    fn size(&self) -> Option<(f32, f32)> {
        let bounds = self.bounds.as_ref()?;
        Some((screen(bounds.width), screen(bounds.height)))
    }

    /// The old pixels stay on screen until the replacement arrives.
    fn draw(
        &mut self,
        fonts: Option<&Arc<Fonts>>,
        files: &[std::path::PathBuf],
        cx: &mut Context<ExtensionView>,
    ) {
        if self.raster.is_some() || self.scale <= 0. {
            return;
        }
        let scale = self.scale;
        let jobs = self.layers.jobs(scale);
        if jobs.is_empty() && (fonts.is_some() || files.is_empty()) {
            return;
        }
        let (fonts, files, others) = (fonts.cloned(), files.to_vec(), self.layers.others(scale));
        let pixels = cx.background_spawn(async move {
            let fonts = fonts.unwrap_or_else(|| Arc::new(Fonts::load(&files)));
            let rasters = layers::rasters(jobs, others, &fonts, scale);
            (fonts, rasters)
        });
        self.raster = Some(cx.spawn(async move |this, cx| {
            let (fonts, result) = pixels.await;
            this.update(cx, |this, cx| {
                let Some(edit) = &mut this.editing else {
                    return;
                };
                this.fonts = Some(fonts);
                let canvas = &mut edit.canvas;
                canvas.raster = None;
                match result {
                    Ok(rasters) => {
                        for raster in rasters {
                            canvas.layers.install(raster, scale, cx);
                        }
                    }
                    Err(failure) if this.trouble.is_none() && canvas.layers.concerns(&failure) => {
                        this.trouble = Some(failure.reason)
                    }
                    Err(_) => {}
                }
                cx.notify();
            })
            .ok();
        }));
    }
}

impl ExtensionView {
    /// Prepare exactly the changed SVGs while the preceding complete
    /// picture stays visible. A later input cannot invalidate a half-painted
    /// frame. It will be coalesced by the normal input queue instead.
    pub(super) fn preview(
        &self,
        answer: Answer,
        reset: bool,
        version: u64,
        cx: &mut Context<Self>,
    ) -> Task<Result<Preview, NoPicture>> {
        let mut preview = Preview::new(answer);
        let Some(edit) = &self.editing else {
            return Task::ready(Ok(preview));
        };
        if self.document.read(cx).version() != version {
            return Task::ready(Ok(preview));
        }
        let canvas = &edit.canvas;
        let answer = &preview.answer;
        if let Err(error) = canvas.layers.validate(answer, reset) {
            return Task::ready(Err(error));
        }
        if canvas.scale <= 0. && answer.edits.is_empty() {
            return Task::ready(Ok(preview));
        }
        let changes = canvas.layers.changed_pixels(answer);
        if changes.is_empty() {
            return Task::ready(Ok(preview));
        }
        preview.scale = canvas.scale;
        let fonts = self.fonts.clone();
        let files = if fonts.is_none() {
            self.view.fonts.clone()
        } else {
            Vec::new()
        };
        let gone: HashSet<_> = answer
            .changed
            .iter()
            .filter(|layer| layer.svg.is_some())
            .map(|layer| layer.id.as_str())
            .chain(answer.removed.iter().map(String::as_str))
            .collect();
        let others = canvas.layers.sizes(|id, _| gone.contains(id));
        cx.background_spawn(async move {
            let fonts = fonts.unwrap_or_else(|| Arc::new(Fonts::load(&files)));
            let svgs = changes.iter().filter_map(|&i| {
                let svg = preview.answer.changed[i].svg.as_deref()?;
                Some((i, svg))
            });
            let (places, drawings): (Vec<_>, Vec<_>) = svgs
                .map(|(i, svg)| Ok((i, layers::read(svg, &fonts)?)))
                .collect::<Result<Vec<_>, NoPicture>>()?
                .into_iter()
                .unzip();
            let most = layers::budget(&drawings, others, preview.scale);
            for (i, drawing) in places.into_iter().zip(drawings) {
                let shown = layers::paint(drawing, preview.scale, most)?;
                preview.pixels.push((i, shown));
            }
            preview.fonts = Some(fonts);
            Ok(preview)
        })
    }

    pub(super) fn update_canvas(&mut self, preview: Preview, reset: bool, cx: &mut Context<Self>) {
        if self.fonts.is_none() {
            self.fonts = preview.fonts;
        }
        let reply = &preview.answer;
        if reset || reply.field.is_none() {
            self.dismiss_field(cx);
        }
        let Some(edit) = &mut self.editing else {
            return;
        };
        let canvas = &mut edit.canvas;
        if reset {
            canvas.drag = None;
            canvas.space = false;
        }
        for old in canvas.layers.apply(reply, reset) {
            cx.drop_image(old, None);
        }
        for (index, shown) in preview.pixels {
            canvas
                .layers
                .show(&reply.changed[index].id, shown, preview.scale, cx);
        }
        canvas.bounds = Some(reply.bounds);
        canvas.cursor = Some(reply.cursor);
        canvas.marks.clone_from(&reply.marks);
        canvas.field.clone_from(&reply.field);
        cx.notify();
    }

    pub(super) fn release_canvas(&mut self, cx: &mut App) {
        if let Some(edit) = &mut self.editing {
            for (_, tile) in std::mem::take(&mut edit.canvas).layers.by_id {
                if let Some(shown) = tile.shown {
                    cx.drop_image(shown.image, None);
                }
            }
        }
    }

    pub(super) fn canvas_settled(&self) -> bool {
        self.editing.as_ref().is_none_or(|edit| {
            let canvas = &edit.canvas;
            canvas.raster.is_none()
                && (self.trouble.is_some()
                    || (canvas.scale > 0.
                        && canvas.layers.settled(canvas.scale)
                        && (canvas.field.is_none() || canvas.typing.is_some())))
        })
    }

    pub(super) fn canvas_size(&self) -> Option<(f32, f32)> {
        self.editing.as_ref()?.canvas.size()
    }

    /// The layer's position in drawing units, even before it has pixels.
    #[cfg(any(test, feature = "test-support"))]
    pub fn layer_position(&self, id: &str) -> Option<(f64, f64)> {
        let layer = self.editing.as_ref()?.canvas.layers.by_id.get(id)?;
        Some((layer.x, layer.y))
    }

    /// Where the drawing's zero is in the canvas, and the scale.
    #[cfg(any(test, feature = "test-support"))]
    pub fn camera(&self) -> Option<(f64, f64, f64)> {
        let camera = self.editing.as_ref()?.canvas.camera;
        let (x, y) = camera.screen(0., 0.);
        Some((x, y, camera.scale))
    }

    /// Where the canvas is in the window.
    #[cfg(any(test, feature = "test-support"))]
    pub fn canvas_place(&self) -> Bounds<Pixels> {
        let edit = self.editing.as_ref();
        edit.map_or_else(Bounds::default, |edit| edit.canvas.viewport.get())
    }

    /// The raster a move must keep and a change of the SVG or zoom replaces.
    #[cfg(any(test, feature = "test-support"))]
    pub fn layer_image(&self, id: &str) -> Option<&Arc<gpui_kit::RenderImage>> {
        let layer = self.editing.as_ref()?.canvas.layers.by_id.get(id)?;
        Some(&layer.shown.as_ref()?.image)
    }

    pub(super) fn copy_canvas(&self, cx: &mut Context<Self>) {
        let Some(edit) = &self.editing else { return };
        let canvas = &edit.canvas;
        let (Some(bounds), Some(size)) = (canvas.bounds.as_ref(), canvas.size()) else {
            return;
        };
        let layers = canvas
            .layers
            .ordered()
            .filter_map(|tile| {
                Some((
                    screen(tile.x - bounds.x),
                    screen(tile.y - bounds.y),
                    tile.shown.as_ref()?.drawing.clone(),
                ))
            })
            .collect();
        let scale = canvas.scale.max(COPY_SCALE);
        let surface = &glint_theme::theme(cx).surface;
        let under = surface.panel.blend(surface.editor);
        let encoded = cx.background_spawn(async move {
            let picture = drawing::composite(size, scale, layers, under)
                .ok_or(viewer::CopyError::NoPixels)?;
            viewer::clipboard_png(&picture)
        });
        viewer::copy(encoded, cx);
    }

    pub(super) fn render_canvas(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(edit) = &mut self.editing else {
            return div().into_any_element();
        };
        let state = &mut edit.canvas;
        if state.focus.is_none() {
            state.focus = Some([
                cx.on_focus_out(&self.focus_handle, window, |this, _, _, cx| {
                    this.lost_focus(cx)
                }),
                cx.observe_window_activation(window, |this, window, cx| {
                    if !window.is_window_active() {
                        this.lost_focus(cx);
                    }
                }),
            ]);
        }
        let viewport = state.viewport.clone();
        let view = viewport.get().size;
        let dim = self.trouble.is_some();
        if view.width > px(0.)
            && view.height > px(0.)
            && let Some(bounds) = state.bounds.as_ref()
        {
            self.viewer.measure(view);
            let fit = self.viewer.zoom() == Zoom::Fit;
            let scale = match self.viewer.zoom() {
                Zoom::Fit => self
                    .viewer
                    .fit_scale((screen(bounds.width), screen(bounds.height))),
                Zoom::Scale(scale) => scale,
            };
            // Fit is an instruction, not an ongoing constraint. A resize
            // gesture may change the drawing's bounds at every step.
            self.viewer.set_zoom(Zoom::Scale(scale));
            state.camera.place(
                (view.width.into(), view.height.into()),
                (bounds.x + bounds.width / 2., bounds.y + bounds.height / 2.),
                f64::from(scale),
                fit,
            );
            state.scale = window.scale_factor() * scale;
            if !dim {
                state.draw(self.fonts.as_ref(), &self.view.fonts, cx);
            }
        }

        let camera = state.camera;
        let pixels: Vec<_> = state
            .layers
            .ordered()
            .filter_map(|tile| {
                let shown = tile.shown.as_ref()?;
                let (width, height) = shown.drawing.size();
                let place = rect(camera, tile.x, tile.y, f64::from(width), f64::from(height));
                Some((place, shown.image.clone()))
            })
            .collect();
        let marks = state.marks.clone();
        let entity = cx.entity_id();
        let weak = cx.weak_entity();
        let painting = canvas(
            move |bounds, window, cx| {
                if viewport.replace(bounds) != bounds {
                    cx.defer(move |cx| cx.notify(entity));
                }
                window.insert_hitbox(bounds, HitboxBehavior::Normal)
            },
            move |bounds, hitbox, window, cx| {
                for (mut place, image) in pixels {
                    place.origin += bounds.origin;
                    // The clear pixels around the raster lie outside its
                    // place, where only the edge of a stretched one reads them.
                    let edge = edge(place.size, image.size(0));
                    if let Err(error) = window.paint_image(
                        bounds.intersect(&place),
                        place.extend(edge),
                        Default::default(),
                        image,
                        0,
                        false,
                    ) {
                        log::warn!("drawing layer: {error}");
                    }
                }
                if !dim {
                    paint_marks(camera, bounds.origin, &marks, window, cx);
                    gestures::listen(weak, hitbox, window);
                }
            },
        )
        .absolute()
        .size_full()
        .when(dim, |paint| paint.opacity(0.4));
        let cursor = state.pointer();
        let label = if dim || state.scale <= 0. {
            None
        } else {
            state.render_field(self.fonts.as_ref(), &self.view.fonts, window, cx)
        };
        div()
            .id("editable-view")
            .debug_selector(|| "editable-view".into())
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(glint_theme::theme(cx).surface.editor)
            .cursor(cursor)
            .child(painting)
            .children(label)
            .when(!dim, |host| host.children(self.action_bar(cx)))
            .into_any_element()
    }
}

/// The host bounds positions to a billion drawing units. Pixels have
/// enough range for that at every zoom, but less precision than the drawing.
fn screen(value: f64) -> f32 {
    f32::from(Pixels::from(value))
}

fn at(camera: Camera, x: f64, y: f64) -> Point<Pixels> {
    let (x, y) = camera.screen(x, y);
    point(x.into(), y.into())
}

fn rect(camera: Camera, x: f64, y: f64, w: f64, h: f64) -> Bounds<Pixels> {
    Bounds::new(
        at(camera, x, y),
        size((w * camera.scale).into(), (h * camera.scale).into()),
    )
}

/// How far the clear pixels of a layer's raster reach beyond its place.
fn edge(place: Size<Pixels>, raster: Size<DevicePixels>) -> Edges<Pixels> {
    let clear = f32::from(drawing::EDGE);
    let reach = |side: Pixels, pixels: DevicePixels| {
        side * (clear / (f32::from(saturate::<u16>(i32::from(pixels))) - 2. * clear).max(1.))
    };
    let (x, y) = (
        reach(place.width, raster.width),
        reach(place.height, raster.height),
    );
    Edges {
        top: y,
        right: x,
        bottom: y,
        left: x,
    }
}

fn paint_marks(
    camera: Camera,
    origin: Point<Pixels>,
    marks: &[Mark],
    window: &mut Window,
    cx: &App,
) {
    let t = glint_theme::theme(cx);
    let color = t.accent.primary;
    let place = |r: &Rect| {
        let mut place = rect(camera, r.x, r.y, r.width, r.height);
        place.origin += origin;
        place
    };
    for mark in marks {
        match mark {
            Mark::Frame(r) => window.paint_quad(outline(place(r), color, Default::default())),
            Mark::Handle(p) => {
                // The handle is the same target at every zoom.
                let bounds =
                    Bounds::centered_at(origin + at(camera, p.x, p.y), size(px(8.), px(8.)));
                window.paint_quad(quad(
                    bounds,
                    px(2.),
                    t.surface.panel,
                    px(1.),
                    color,
                    Default::default(),
                ));
            }
            Mark::Area(r) => window.paint_quad(quad(
                place(r),
                px(0.),
                t.accent.soft,
                px(1.),
                color,
                Default::default(),
            )),
            Mark::Line(line) => {
                let mut path = PathBuilder::stroke(px(1.));
                path.move_to(origin + at(camera, line.from.x, line.from.y));
                path.line_to(origin + at(camera, line.to.x, line.to.y));
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            }
        }
    }
}
