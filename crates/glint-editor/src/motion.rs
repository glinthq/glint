//! Time-based visuals: caret blinking, caret glide and smooth scrolling.
//!
//! All functions are pure (time is passed in) so they are unit-tested without a window.
//! The element asks for animation frames only while something moves (caret glide,
//! smooth scroll). The caret blink never does: its fades step at [`FADE_STEP`] (30 Hz)
//! on a timer, and between fades a single timer waits, so an idle editor repaints
//! about 12 times per second with the default `smooth` blink (2–4 with `blink`),
//! whatever the display's refresh rate.

use std::time::{Duration, Instant};

use crate::options::CursorBlinking;

/// Ease-out cubic (`cubic-bezier(0.2, 0, 0, 1)`-like), `t` in `0..=1`.
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Ease-in-out (smoothstep), `t` in `0..=1`.
pub fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Interval between two opacity steps of a caret fade (30 Hz: smooth to the eye, a
/// quarter of the frames a 120 Hz display would ask for).
pub const FADE_STEP: Duration = Duration::from_millis(33);

/// When the caret needs the next repaint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wake {
    /// The caret is fading: repaint every frame.
    Frame,
    /// Nothing changes until this much time has passed.
    After(Duration),
    /// The caret is static.
    Never,
}

/// Caret appearance at one instant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlinkState {
    /// Opacity in `0..=1`.
    pub opacity: f32,
    /// Height factor in `0..=1` (only [`CursorBlinking::Expand`] changes it).
    pub scale: f32,
    /// Next repaint.
    pub wake: Wake,
}

impl BlinkState {
    const SOLID: Self = Self {
        opacity: 1.0,
        scale: 1.0,
        wake: Wake::Never,
    };
}

/// The caret's blink state `since_input` after the last keystroke or caret move: solid
/// for `delay`, then cycling with `period` (visible, fade out, hidden, fade in).
pub fn blink(
    style: CursorBlinking,
    since_input: Duration,
    period: Duration,
    delay: Duration,
) -> BlinkState {
    if style == CursorBlinking::Solid || period.is_zero() {
        return BlinkState::SOLID;
    }
    if since_input < delay {
        return BlinkState {
            wake: Wake::After(delay - since_input),
            ..BlinkState::SOLID
        };
    }
    let p = period.as_secs_f32();
    let fade = match style {
        CursorBlinking::Blink => 0.0,
        CursorBlinking::Phase => 0.25,
        _ => 0.15,
    };
    let on = 0.5 - fade;
    // The cycle starts with the fade-out so blinking begins right after the delay.
    let t = ((since_input - delay).as_secs_f32() / p + on).fract();
    // Fades are sampled at FADE_STEP boundaries (a timer per step, no frame loop).
    let step = FADE_STEP.as_secs_f32() / p;
    let quantize = |start: f32| start + ((t - start) / step).floor() * step;
    let (opacity, wake_at) = if t < on {
        (1.0, on)
    } else if t < on + fade {
        let at = quantize(on);
        (
            1.0 - ease_in_out((at - on) / fade),
            (at + step).min(on + fade),
        )
    } else if t < 1.0 - fade {
        (0.0, 1.0 - fade)
    } else {
        let at = quantize(1.0 - fade);
        (
            ease_in_out((at - (1.0 - fade)) / fade),
            (at + step).min(1.0),
        )
    };
    let remaining = ((wake_at - t) * p).max(0.001);
    let wake = Wake::After(Duration::from_secs_f32(remaining));
    match style {
        CursorBlinking::Expand => BlinkState {
            opacity: if opacity > 0.0 { 1.0 } else { 0.0 },
            scale: opacity,
            wake,
        },
        CursorBlinking::Phase => BlinkState {
            opacity: 0.25 + 0.75 * opacity,
            scale: 1.0,
            wake,
        },
        _ => BlinkState {
            opacity,
            scale: 1.0,
            wake,
        },
    }
}

/// A 2D position in content pixels (x from the text origin, y from the first row).
pub type Pos = (f32, f32);

/// The caret glide: carets slide from their previous positions to new ones.
#[derive(Clone, Debug, Default)]
pub struct Glide {
    targets: Vec<Pos>,
    from: Vec<Pos>,
    start: Option<Instant>,
}

impl Glide {
    /// Sets the targets for this frame. A change starts a glide from the currently shown
    /// positions when `animate` is true and the caret count is unchanged; otherwise the
    /// carets jump. Returns the positions to draw and whether the glide is still running.
    pub fn update(
        &mut self,
        targets: &[Pos],
        animate: bool,
        duration: Duration,
        max_distance: f32,
        now: Instant,
    ) -> (Vec<Pos>, bool) {
        if targets != self.targets.as_slice() {
            let can_glide = animate
                && !duration.is_zero()
                && self.targets.len() == targets.len()
                && self
                    .shown(duration, now)
                    .iter()
                    .zip(targets)
                    .all(|(a, b)| (a.1 - b.1).abs() <= max_distance);
            if can_glide {
                self.from = self.shown(duration, now);
                self.start = Some(now);
            } else {
                self.start = None;
            }
            self.targets = targets.to_vec();
        }
        let shown = self.shown(duration, now);
        let running = self
            .start
            .is_some_and(|s| now.saturating_duration_since(s) < duration);
        if !running {
            self.start = None;
        }
        (shown, running)
    }

    fn shown(&self, duration: Duration, now: Instant) -> Vec<Pos> {
        let Some(start) = self.start else {
            return self.targets.clone();
        };
        let t = now.saturating_duration_since(start).as_secs_f32() / duration.as_secs_f32();
        let k = ease_out(t);
        self.from
            .iter()
            .zip(&self.targets)
            .map(|(a, b)| (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k))
            .collect()
    }
}

/// An animated scroll from one offset to another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollAnimation {
    /// Start offset.
    pub from: Pos,
    /// Target offset.
    pub to: Pos,
    /// Start time.
    pub start: Instant,
    /// Duration.
    pub duration: Duration,
}

impl ScrollAnimation {
    /// The offset at `now` and whether the animation is still running.
    pub fn sample(&self, now: Instant) -> (Pos, bool) {
        if self.duration.is_zero() {
            return (self.to, false);
        }
        let t =
            now.saturating_duration_since(self.start).as_secs_f32() / self.duration.as_secs_f32();
        if t >= 1.0 {
            return (self.to, false);
        }
        let k = ease_out(t);
        (
            (
                self.from.0 + (self.to.0 - self.from.0) * k,
                self.from.1 + (self.to.1 - self.from.1) * k,
            ),
            true,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: Duration = Duration::from_millis(1100);
    const D: Duration = Duration::from_millis(550);

    #[test]
    fn solid_while_typing_then_fades() {
        let s = blink(CursorBlinking::Smooth, Duration::from_millis(100), P, D);
        assert_eq!(s.opacity, 1.0);
        assert_eq!(s.wake, Wake::After(Duration::from_millis(450)));
        // Right after the delay the fade-out starts.
        let s = blink(CursorBlinking::Smooth, D + Duration::from_millis(40), P, D);
        assert!(s.opacity < 1.0 && s.opacity > 0.0);
        assert!(matches!(s.wake, Wake::After(d) if d <= FADE_STEP));
        // Hidden in the middle of the cycle, with a timer to the fade-in.
        let s = blink(CursorBlinking::Smooth, D + Duration::from_millis(300), P, D);
        assert_eq!(s.opacity, 0.0);
        assert!(matches!(s.wake, Wake::After(_)));
        assert_eq!(
            blink(CursorBlinking::Solid, Duration::from_secs(9), P, D),
            BlinkState::SOLID
        );
    }

    #[test]
    fn smooth_blink_repaints_at_most_at_the_fade_step() {
        // Simulate the element: repaint at every wake, count repaints per cycle.
        let mut t = D;
        let mut repaints = 0;
        let mut last = None;
        while t < D + P * 4 {
            let s = blink(CursorBlinking::Smooth, t, P, D);
            let Wake::After(next) = s.wake else {
                panic!("the blink never asks for animation frames");
            };
            if last != Some(s.opacity) {
                repaints += 1;
                last = Some(s.opacity);
            }
            t += next;
        }
        // 4 cycles: two fades of ~165 ms at 30 Hz plus the on/off edges.
        assert!(repaints <= 4 * 14, "{repaints} repaints");
        assert!(repaints >= 4 * 4, "{repaints} repaints");
    }

    /// A hard blink is on or off and asks for no frames, a phase never goes out, and an expanding
    /// caret is never taller than its line.
    #[test]
    fn every_blink_style_stays_in_its_range() {
        for ms in (0..3000).step_by(13) {
            let at = |style| blink(style, Duration::from_millis(ms), P, D);
            let hard = at(CursorBlinking::Blink);
            assert!(hard.opacity == 0.0 || hard.opacity == 1.0);
            assert_ne!(hard.wake, Wake::Frame);
            assert!((0.25..=1.0).contains(&at(CursorBlinking::Phase).opacity));
            assert!((0.0..=1.0).contains(&at(CursorBlinking::Expand).scale));
        }
    }

    #[test]
    fn glide_interpolates_and_jumps() {
        let mut g = Glide::default();
        let t0 = Instant::now();
        let dur = Duration::from_millis(60);
        let (shown, running) = g.update(&[(0.0, 0.0)], true, dur, 1000.0, t0);
        assert_eq!(shown, vec![(0.0, 0.0)]);
        assert!(!running);
        let (shown, running) = g.update(&[(100.0, 0.0)], true, dur, 1000.0, t0);
        assert_eq!(shown, vec![(0.0, 0.0)]);
        assert!(running);
        let (shown, _) = g.update(&[(100.0, 0.0)], true, dur, 1000.0, t0 + dur / 2);
        assert!(shown[0].0 > 50.0 && shown[0].0 < 100.0, "ease-out is ahead");
        let (shown, running) = g.update(&[(100.0, 0.0)], true, dur, 1000.0, t0 + dur);
        assert_eq!(shown, vec![(100.0, 0.0)]);
        assert!(!running);
        // A far jump or a new caret count does not glide.
        let (shown, running) = g.update(&[(0.0, 5000.0)], true, dur, 1000.0, t0 + dur);
        assert_eq!(shown, vec![(0.0, 5000.0)]);
        assert!(!running);
        let (_, running) = g.update(&[(1.0, 1.0), (2.0, 2.0)], true, dur, 1000.0, t0);
        assert!(!running);
    }

    #[test]
    fn scroll_animation_ends_on_target() {
        let t0 = Instant::now();
        let a = ScrollAnimation {
            from: (0.0, 0.0),
            to: (0.0, 300.0),
            start: t0,
            duration: Duration::from_millis(130),
        };
        let (mid, running) = a.sample(t0 + Duration::from_millis(65));
        assert!(running && mid.1 > 150.0 && mid.1 < 300.0);
        assert_eq!(
            a.sample(t0 + Duration::from_millis(200)),
            ((0.0, 300.0), false)
        );
    }
}
