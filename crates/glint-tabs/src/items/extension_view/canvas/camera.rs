//! Maps a place in the drawing to a place in the view, and back.

/// The center, in drawing units, survives a zoom and a change in the size
/// of the tab or the drawing. Only Fit takes it from the drawing's bounds.
#[derive(Clone, Copy, Default)]
pub(super) struct Camera {
    center: (f64, f64),
    viewport: (f64, f64),
    pub(super) scale: f64,
}

impl Camera {
    // Reading the center also works before the first layout, when there
    // is no scale yet to turn a position in pixels into drawing units.
    pub(super) fn center(&self) -> (f64, f64) {
        self.center
    }

    pub(super) fn place(
        &mut self,
        viewport: (f64, f64),
        center: (f64, f64),
        scale: f64,
        fit: bool,
    ) {
        self.viewport = viewport;
        if fit || self.scale == 0. {
            self.center = center;
        }
        self.scale = scale;
    }

    pub(super) fn screen(&self, x: f64, y: f64) -> (f64, f64) {
        (
            (x - self.center.0) * self.scale + self.viewport.0 / 2.,
            (y - self.center.1) * self.scale + self.viewport.1 / 2.,
        )
    }

    pub(super) fn drawing(&self, x: f64, y: f64) -> (f64, f64) {
        (
            self.center.0 + (x - self.viewport.0 / 2.) / self.scale,
            self.center.1 + (y - self.viewport.1 / 2.) / self.scale,
        )
    }

    pub(super) fn pan(&mut self, dx: f64, dy: f64) {
        self.center.0 -= dx / self.scale;
        self.center.1 -= dy / self.scale;
    }

    /// Brings a place in the drawing to the middle of the view.
    pub(super) fn look_at(&mut self, x: f64, y: f64) {
        self.center = (x, y);
    }

    pub(super) fn zoom(&mut self, scale: f64, x: f64, y: f64) {
        let at = self.drawing(x, y);
        self.scale = scale;
        let now = self.screen(at.0, at.1);
        self.pan(x - now.0, y - now.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_fit_leaves_the_drawing_in_place_as_its_bounds_change() {
        let mut camera = Camera::default();
        camera.place((400., 300.), (-80., -15.), 0.5, true);
        assert_eq!(camera.screen(-80., -15.), (200., 150.));
        camera.place((400., 300.), (400., -200.), 0.5, false);
        assert_eq!(camera.screen(-80., -15.), (200., 150.));
        camera.pan(1200., -900.);
        assert_eq!(camera.screen(-80., -15.), (1400., -750.));
        assert_eq!(camera.drawing(1400., -750.), (-80., -15.));
        camera.place((400., 300.), (400., -200.), 0.25, true);
        assert_eq!(camera.screen(400., -200.), (200., 150.));
    }

    #[test]
    fn the_paste_target_stays_at_the_middle_of_the_view_after_pan_and_zoom() {
        let mut camera = Camera::default();
        assert_eq!(camera.center(), (0., 0.));
        camera.place((400., 300.), (-80., -15.), 0.5, true);
        camera.pan(20., -40.);
        camera.zoom(2., 90., 130.);
        assert_eq!(camera.center(), camera.drawing(200., 150.));
    }

    #[test]
    fn zoom_keeps_the_point_under_the_pointer() {
        let mut camera = Camera::default();
        camera.place((300., 500.), (-200., 400.), 1., true);
        let anchor = camera.drawing(25., 12.);
        camera.zoom(4., 25., 12.);
        assert_eq!(camera.drawing(25., 12.), anchor);
        camera.place((300., 500.), (0., 0.), 4., false);
        assert_eq!(camera.drawing(25., 12.), anchor);
    }
}
