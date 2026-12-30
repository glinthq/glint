//! A number on its way to another one: what moves by itself and may be sent elsewhere before it is
//! there.

use std::time::{Duration, Instant};

use gpui_kit::App;
use gpui_kit::base::animation::cubic_bezier;

/// A `cubic-bezier()` of CSS.
pub(crate) type Curve = [f32; 4];

/// `cubic-bezier(0.22,1,0.36,1)`: toasts, drawers and the menu of a site.
pub(crate) const OUT: Curve = [0.22, 1., 0.36, 1.];
/// `ease-in-out`: a sheet.
pub(crate) const IN_OUT: Curve = [0.4, 0., 0.2, 1.];
/// `linear`: a sidebar.
pub(crate) const LINEAR: Curve = [0., 0., 1., 1.];
/// CSS's own `ease`: the toasts of sonner.
pub(crate) const EASE: Curve = [0.25, 0.1, 0.25, 1.];

/// CSS's `ease-out`: a toast that was swiped away.
pub(crate) const EASE_OUT: Curve = [0., 0., 0.58, 1.];

/// A number that goes to where it is told to in its own time.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Moving {
    from: f32,
    to: f32,
    since: Instant,
    takes: Duration,
    curve: Curve,
}

impl Moving {
    /// One that stands at `value`.
    pub(crate) fn at(value: f32, now: Instant) -> Self {
        Self {
            from: value,
            to: value,
            since: now,
            takes: Duration::ZERO,
            curve: OUT,
        }
    }

    /// Where it is `now`.
    pub(crate) fn value(&self, now: Instant) -> f32 {
        let past = now.saturating_duration_since(self.since);
        if past >= self.takes {
            return self.to;
        }
        let [x1, y1, x2, y2] = self.curve;
        let eased = cubic_bezier(x1, y1, x2, y2)(past.div_duration_f32(self.takes));
        self.from + (self.to - self.from) * eased
    }

    /// Where it is going.
    pub(crate) fn goal(&self) -> f32 {
        self.to
    }

    /// Sends it to `to` from where it is, along [`OUT`]. One that is on its way there goes on.
    pub(crate) fn go(&mut self, to: f32, takes: Duration, now: Instant) {
        self.go_along(OUT, to, takes, now);
    }

    /// The same along another curve.
    pub(crate) fn go_along(&mut self, curve: Curve, to: f32, takes: Duration, now: Instant) {
        if self.to != to {
            *self = Self {
                from: self.value(now),
                to,
                since: now,
                takes,
                curve,
            };
        }
    }

    pub(crate) fn is_moving(&self, now: Instant) -> bool {
        self.from != self.to && now.saturating_duration_since(self.since) < self.takes
    }
}

/// `takes`, or no time at all where things stand still.
pub(crate) fn takes(takes: Duration, cx: &App) -> Duration {
    if crate::tokens::animates(cx) {
        takes
    } else {
        Duration::ZERO
    }
}
