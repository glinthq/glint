//! Pixels belong to the SVG, independent of a layer's position and stacking order.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use glint_extension_host::Answer;
use glint_project_host::extension_host::NoPicture;
use gpui_kit::{App, RenderImage};

use super::super::{Drawing, Fonts, Shown};
use crate::items::drawing;

/// A series of small additions must stay within the budget of one picture.
const MAX_SVG_BYTES: usize = 32 * 1024 * 1024;
const MAX_LAYERS: usize = 32 * 1024;

/// A layer awaiting its first pixels or a better raster for a new SVG or zoom.
/// A replacement keeps its predecessor visible until its new pixels arrive.
pub(super) struct Tile {
    pub(super) x: f64,
    pub(super) y: f64,
    svg: Arc<String>,
    pub(super) shown: Option<Shown>,
    /// A raster records its source, so a later move can accept it even
    /// when it finishes after the layer has changed position.
    rendered: Option<Arc<String>>,
    requested: f32,
}

impl Tile {
    fn current(&self) -> bool {
        self.rendered
            .as_ref()
            .is_some_and(|svg| Arc::ptr_eq(svg, &self.svg))
    }

    fn show(&mut self, shown: Shown, requested: f32, cx: &mut App) {
        self.rendered = Some(self.svg.clone());
        self.requested = requested;
        if let Some(old) = self.shown.replace(shown) {
            cx.drop_image(old.image, None);
        }
    }

    fn wants(&self, scale: f32) -> bool {
        !self.current() || self.requested != scale
    }
}

#[derive(Default)]
pub(super) struct Layers {
    pub(super) by_id: HashMap<String, Tile>,
    order: Vec<String>,
    bytes: usize,
}

impl Layers {
    pub(super) fn ordered(&self) -> impl Iterator<Item = &Tile> {
        self.order.iter().filter_map(|id| self.by_id.get(id))
    }

    /// Check a delta before changing anything, including the document. Most
    /// moves have no order and need only look up the few ids they change.
    pub(super) fn validate(&self, reply: &Answer, reset: bool) -> Result<(), NoPicture> {
        let invalid =
            || NoPicture::Failed("The extension gave inconsistent drawing layers.".into());
        let mut removed = HashSet::new();
        let mut changed = HashSet::new();
        let mut bytes = if reset { 0 } else { self.bytes };
        let mut count = if reset { 0 } else { self.by_id.len() };
        for id in &reply.removed {
            if reset || !removed.insert(id) {
                return Err(invalid());
            }
            let tile = self.by_id.get(id).ok_or_else(invalid)?;
            count -= 1;
            bytes -= tile.svg.len();
        }
        for layer in &reply.changed {
            let id = &layer.id;
            if !changed.insert(id)
                || removed.contains(id)
                || !layer.x.is_finite()
                || !layer.y.is_finite()
            {
                return Err(invalid());
            }
            let old = self.by_id.get(id).filter(|_| !reset);
            if let Some(svg) = &layer.svg {
                bytes -= old.map_or(0, |tile| tile.svg.len());
                bytes = bytes.saturating_add(svg.len());
            } else if old.is_none() {
                return Err(invalid());
            }
            if old.is_none() {
                count += 1;
            }
        }
        if count > MAX_LAYERS || bytes > MAX_SVG_BYTES {
            return Err(NoPicture::Failed(
                "The extension gave too many or too large drawing layers.".into(),
            ));
        }
        if let Some(order) = &reply.order {
            let mut seen = HashSet::new();
            if order.len() != count
                || order.iter().any(|id| {
                    !seen.insert(id)
                        || removed.contains(id)
                        || (!changed.contains(id) && (reset || !self.by_id.contains_key(id)))
                })
            {
                return Err(invalid());
            }
        } else if count != (if reset { 0 } else { self.by_id.len() }) - removed.len() {
            return Err(invalid());
        }
        Ok(())
    }

    /// The rasterizer is allowed to finish while an extension moves a layer.
    /// Only replacing its SVG invalidates the work in flight.
    pub(super) fn apply(&mut self, reply: &Answer, reset: bool) -> Vec<Arc<RenderImage>> {
        let mut retired = Vec::new();
        if reset {
            self.bytes = 0;
            self.order.clear();
            let keep: HashSet<_> = reply.changed.iter().map(|layer| &layer.id).collect();
            self.by_id.retain(|id, tile| {
                if keep.contains(id) {
                    self.bytes += tile.svg.len();
                    true
                } else {
                    retired.extend(tile.shown.take().map(|shown| shown.image));
                    false
                }
            });
        }
        for id in &reply.removed {
            if let Some(tile) = self.by_id.remove(id) {
                self.bytes -= tile.svg.len();
                retired.extend(tile.shown.map(|shown| shown.image));
            }
        }
        for layer in &reply.changed {
            if let Some(tile) = self.by_id.get_mut(&layer.id) {
                (tile.x, tile.y) = (layer.x, layer.y);
                if let Some(svg) = &layer.svg
                    && *tile.svg != *svg
                {
                    self.bytes = self.bytes - tile.svg.len() + svg.len();
                    tile.svg = Arc::new(svg.clone());
                }
            } else if let Some(svg) = &layer.svg {
                self.bytes += svg.len();
                self.by_id.insert(
                    layer.id.clone(),
                    Tile {
                        x: layer.x,
                        y: layer.y,
                        svg: Arc::new(svg.clone()),
                        shown: None,
                        rendered: None,
                        requested: 0.,
                    },
                );
            }
        }
        if let Some(order) = &reply.order {
            self.order.clone_from(order);
        } else if !reply.removed.is_empty() {
            self.order.retain(|id| self.by_id.contains_key(id));
        }
        retired
    }

    /// The reply is validated before any pixels are allocated. A move
    /// without an SVG keeps the old image, even if a zoom is in flight.
    pub(super) fn changed_pixels(&self, reply: &Answer) -> Vec<usize> {
        reply
            .changed
            .iter()
            .enumerate()
            .filter_map(|(i, layer)| {
                let svg = layer.svg.as_ref()?;
                let cached = self
                    .by_id
                    .get(&layer.id)
                    .is_some_and(|t| t.current() && t.svg.as_str() == svg);
                (!cached).then_some(i)
            })
            .collect()
    }

    pub(super) fn show(&mut self, id: &str, shown: Shown, scale: f32, cx: &mut App) {
        if let Some(tile) = self.by_id.get_mut(id) {
            tile.show(shown, scale, cx);
        }
    }

    pub(super) fn settled(&self, scale: f32) -> bool {
        self.by_id.values().all(|tile| !tile.wants(scale))
    }

    pub(super) fn jobs(&self, scale: f32) -> Vec<Job> {
        self.by_id
            .iter()
            .filter(|(_, tile)| tile.wants(scale))
            .map(|(id, tile)| Job {
                id: id.clone(),
                svg: tile.svg.clone(),
                drawing: tile
                    .shown
                    .as_ref()
                    .filter(|_| tile.current())
                    .map(|shown| shown.drawing.clone()),
            })
            .collect()
    }

    /// The sizes of the layers that have pixels and that `keeps` names.
    fn sizes(&self, keeps: impl Fn(&str, &Tile) -> bool) -> Vec<(f32, f32)> {
        self.by_id
            .iter()
            .filter(|(id, tile)| keeps(id, tile))
            .filter_map(|(_, tile)| Some(tile.shown.as_ref()?.drawing.size()))
            .collect()
    }

    /// The sizes of the layers that [`Self::jobs`] leaves as they are.
    pub(super) fn others(&self, scale: f32) -> Vec<(f32, f32)> {
        self.sizes(|_, tile| !tile.wants(scale))
    }

    /// The sizes of the layers that stay as they are after `reply`, of whose layers `painted` get
    /// new pixels. A reply to a new text names every layer, and those it leaves out are gone.
    pub(super) fn kept(&self, reply: &Answer, reset: bool, painted: &[usize]) -> Vec<(f32, f32)> {
        let painted: HashSet<_> = painted.iter().map(|&i| &*reply.changed[i].id).collect();
        let named: HashSet<_> = reply.changed.iter().map(|layer| &*layer.id).collect();
        let removed: HashSet<_> = reply.removed.iter().map(|id| &**id).collect();
        self.sizes(|id, _| {
            !painted.contains(id) && !removed.contains(id) && (!reset || named.contains(id))
        })
    }

    /// A slow parser may reject the SVG of a layer that has already
    /// been replaced or removed. Such a failure has no place in the tab.
    pub(super) fn concerns(&self, failure: &Failure) -> bool {
        self.by_id
            .get(&failure.id)
            .is_some_and(|tile| Arc::ptr_eq(&failure.svg, &tile.svg))
    }

    pub(super) fn install(&mut self, result: Raster, requested: f32, cx: &mut App) {
        let Some(tile) = self.by_id.get_mut(&result.id) else {
            return;
        };
        if !Arc::ptr_eq(&result.svg, &tile.svg) {
            return;
        }
        tile.show(result.shown, requested, cx);
    }
}

pub(super) struct Job {
    id: String,
    svg: Arc<String>,
    drawing: Option<Arc<Drawing>>,
}

pub(super) struct Raster {
    id: String,
    svg: Arc<String>,
    shown: Shown,
}

#[derive(Debug)]
pub(super) struct Failure {
    id: String,
    svg: Arc<String>,
    pub(super) reason: NoPicture,
}

impl Job {
    fn failed(&self, reason: NoPicture) -> Failure {
        Failure {
            id: self.id.clone(),
            svg: self.svg.clone(),
            reason,
        }
    }

    fn raster(self, drawing: Arc<Drawing>, wanted: f32, most: f32) -> Result<Raster, Failure> {
        let shown = paint(drawing, wanted, most).map_err(|reason| self.failed(reason))?;
        Ok(Raster {
            id: self.id,
            svg: self.svg,
            shown,
        })
    }
}

/// Paints every job. `others` are the sizes of the layers that keep their pixels.
pub(super) fn rasters(
    jobs: Vec<Job>,
    others: Vec<(f32, f32)>,
    fonts: &Fonts,
    wanted: f32,
) -> Result<Vec<Raster>, Failure> {
    let drawings = jobs
        .iter()
        .map(|job| match &job.drawing {
            Some(drawing) => Ok(drawing.clone()),
            None => read(&job.svg, fonts).map_err(|reason| job.failed(reason)),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let most = budget(&drawings, others, wanted);
    jobs.into_iter()
        .zip(drawings)
        .map(|(job, drawing)| job.raster(drawing, wanted, most))
        .collect()
}

pub(super) fn budget(drawings: &[Arc<Drawing>], others: Vec<(f32, f32)>, wanted: f32) -> f32 {
    let sizes = drawings.iter().map(|drawing| drawing.size()).chain(others);
    drawing::layer_budget(sizes, wanted)
}

pub(super) fn read(svg: &str, fonts: &Fonts) -> Result<Arc<Drawing>, NoPicture> {
    Drawing::read(svg, fonts).map(Arc::new).map_err(|error| {
        NoPicture::Failed(format!(
            "The extension gave a layer Glint cannot read: {error}."
        ))
    })
}

pub(super) fn paint(drawing: Arc<Drawing>, wanted: f32, most: f32) -> Result<Shown, NoPicture> {
    let scale = drawing.layer_scale(wanted, most);
    let image = drawing
        .layer(scale)
        .ok_or_else(|| NoPicture::Failed("The extension gave a layer with no pixels.".into()))?;
    Ok(Shown {
        drawing,
        image,
        scale,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_extension_host::{Layer, Rect};

    fn answer() -> Answer {
        Answer {
            changed: vec![Layer {
                id: "title".into(),
                x: -5.,
                y: 8.,
                svg: Some("<svg/>".into()),
            }],
            removed: vec![],
            order: Some(vec!["title".into()]),
            bounds: Rect {
                x: -5.,
                y: 8.,
                width: 20.,
                height: 24.,
            },
            marks: vec![],
            cursor: glint_extension_host::Cursor::Default,
            field: None,
            clipboard: None,
            edits: vec![],
            actions: vec![],
        }
    }

    #[test]
    fn a_layer_with_no_svg_must_already_exist_and_an_order_names_each_layer_once() {
        let mut layers = Layers::default();
        let mut reply = answer();
        layers.validate(&reply, true).expect("a new layer");
        reply.order = Some(vec!["title".into(), "title".into()]);
        assert!(layers.validate(&reply, true).is_err());
        reply.order = Some(vec![]);
        assert!(layers.validate(&reply, true).is_err());
        reply.order = answer().order;
        reply.changed[0].svg = None;
        assert!(layers.validate(&reply, true).is_err());
        layers.apply(&answer(), true);
        reply.order = None;
        layers.validate(&reply, false).expect("a move");
        assert!(layers.validate(&reply, true).is_err());
        reply.changed[0].x = f64::INFINITY;
        assert!(layers.validate(&reply, false).is_err());
    }

    #[test]
    fn random_layer_moves_keep_their_pixels() {
        glint_platform::seeds::run(
            "glint-tabs",
            "random_layer_moves_keep_their_pixels",
            20,
            |rng| {
                let mut layers = Layers::default();
                let mut reply = answer();
                layers.apply(&reply, true);
                let mut original = layers.by_id["title"].svg.clone();
                let mut edits = 0;
                for step in 0..100 {
                    let moved = rng.chance(70);
                    if !moved {
                        edits += 1;
                    }
                    reply.order = None;
                    let change = &mut reply.changed[0];
                    change.x = f64::from(step);
                    let svg = format!("<svg width='{edits}'/>");
                    change.svg = (!moved).then_some(svg.clone());
                    layers.validate(&reply, false).unwrap();
                    layers.apply(&reply, false);
                    let layer = &layers.by_id["title"];
                    assert_eq!(layer.x, f64::from(step));
                    assert_eq!(Arc::ptr_eq(&original, &layer.svg), moved, "step {step}");
                    if !moved {
                        assert_eq!(layer.svg.as_str(), svg);
                        original = layer.svg.clone();
                    }
                }
            },
        );
    }

    /// Undo brings every layer again. Those that look as before still need their pixels, and those
    /// that are gone do not.
    #[gpui_kit::test]
    fn layers_that_stay_count_in_the_budget_of_new_pixels(cx: &mut gpui_kit::TestAppContext) {
        let fonts = Fonts::load(&[]);
        let layer = |id: &str, width: u32| Layer {
            id: id.into(),
            x: 0.,
            y: 0.,
            svg: Some(format!(
                r#"<svg width="{width}" height="2" xmlns="http://www.w3.org/2000/svg"><rect width="{width}" height="2"/></svg>"#
            )),
        };
        let all = |sizes: &[(&str, u32)]| Answer {
            changed: sizes.iter().map(|(id, width)| layer(id, *width)).collect(),
            order: Some(sizes.iter().map(|(id, _)| (*id).into()).collect()),
            ..answer()
        };
        let mut layers = Layers::default();
        layers.apply(&all(&[("a", 10), ("b", 20), ("c", 30)]), true);
        let painted = rasters(layers.jobs(1.), vec![], &fonts, 1.).unwrap();
        cx.update(|cx| {
            for raster in painted {
                layers.install(raster, 1., cx);
            }
        });
        let kept = |reply: &Answer, reset| {
            let mut sizes = layers.kept(reply, reset, &layers.changed_pixels(reply));
            sizes.sort_by(|a, b| a.0.total_cmp(&b.0));
            sizes
        };
        let undone = all(&[("a", 10), ("b", 25)]);
        assert_eq!(kept(&undone, true), [(10., 2.)]);
        let mut edited = all(&[("b", 25)]);
        assert_eq!(kept(&edited, false), [(10., 2.), (30., 2.)]);
        edited.removed = vec!["c".into()];
        assert_eq!(kept(&edited, false), [(10., 2.)]);
    }

    #[gpui_kit::test]
    fn a_raster_follows_its_layer_across_moves_but_not_another_svg(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        let mut layers = Layers::default();
        let mut reply = answer();
        let fonts = Fonts::load(&[]);
        let svg = r#"<svg width="4" height="3" xmlns="http://www.w3.org/2000/svg"><rect width="4" height="3" fill="red"/></svg>"#;
        reply.changed[0].svg = Some(svg.into());
        layers.apply(&reply, true);
        let job = layers.jobs(2.).pop().expect("new layer");
        reply.changed[0].svg = None;
        reply.changed[0].x = 3.;
        reply.order = None;
        layers.apply(&reply, false);
        let painted = |job, scale| {
            rasters(vec![job], vec![], &fonts, scale).map(|mut all| all.pop().unwrap())
        };
        let raster = painted(job, 2.).expect("a red rectangle");
        let id = raster.shown.image.id;
        cx.update(|cx| layers.install(raster, 2., cx));
        assert!(layers.jobs(2.).is_empty());
        let previous = || layers.by_id["title"].shown.as_ref().unwrap().image.id;
        assert_eq!(previous(), id);
        let zoom = layers.jobs(3.).pop().expect("zoom changed");
        assert!(zoom.drawing.is_some(), "zoom reuses the parsed tree");
        let replacement = painted(zoom, 3.).expect("a larger rectangle");
        assert_ne!(replacement.shown.image.id, id);
        assert_eq!(previous(), id);
        reply.changed[0].svg = Some("bad".into());
        layers.apply(&reply, false);
        cx.update(|cx| layers.install(replacement, 3., cx));
        let failure = painted(layers.jobs(3.).pop().unwrap(), 3.).err().unwrap();
        assert!(layers.concerns(&failure));
        reply.changed[0].svg = Some(svg.replace("red", "blue"));
        layers.apply(&reply, false);
        assert!(
            !layers.concerns(&failure),
            "a stale error must not hide the new picture"
        );
        assert_eq!(layers.by_id["title"].shown.as_ref().unwrap().image.id, id);
        let new = painted(layers.jobs(3.).pop().unwrap(), 3.).unwrap();
        let copy = crate::items::drawing::composite(
            (12., 10.),
            2.,
            vec![(2., 1., new.shown.drawing.clone())],
            gpui_kit::white(),
        )
        .expect("clipboard picture");
        let pixels = copy.as_bytes(0).unwrap();
        assert_eq!(&pixels[..4], &[255, 255, 255, 255]);
        let index = (2 * 24 + 4) * 4;
        assert_eq!(&pixels[index..index + 4], &[255, 0, 0, 255], "BGRA blue");
        cx.update(|cx| layers.install(new, 3., cx));
        assert_ne!(layers.by_id["title"].shown.as_ref().unwrap().image.id, id);
    }
}
