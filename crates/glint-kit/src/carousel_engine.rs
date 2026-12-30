//! Where the slides of a carousel stand, and how they get there.
//!
//! Ported from Embla Carousel 8.6 (MIT, David Jerleke; `NOTICE`), which shadcn's stands on: what it
//! calls a snap, how it moves to one and what a hand that lets go does are its own.

use std::time::{Duration, Instant};

/// One step of the motion.
const STEP: Duration = Duration::from_micros(16_667);
/// How much of its speed the row keeps from one step to the next.
const FRICTION: f32 = 0.68;
/// Two sizes that are this near are one.
const TOLERANCE: f32 = 2.;
/// For how long a hand has to have moved before it lets go, to have thrown.
const THROWN: Duration = Duration::from_millis(170);
/// The slowest throw, in pixels to a millisecond.
const SLOWEST: f32 = 0.1;

/// Where a slide stands in the part that is seen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CarouselAlign {
    /// At its start.
    Start,
    /// In its middle.
    #[default]
    Center,
    /// At its end.
    End,
}

/// What becomes of the empty place before the first slide and after the last.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CarouselContain {
    /// There is none, and the slides that would stop at the same place stop there once.
    #[default]
    TrimSnaps,
    /// There is none, and every slide keeps its stop.
    KeepSnaps,
    /// It is seen.
    Off,
}

/// How many slides go at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CarouselStep {
    /// This many.
    Slides(usize),
    /// As many as are seen at once.
    Auto,
}

/// How a carousel moves.
///
/// shadcn: `opts`, Embla's options.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CarouselOptions {
    /// Where the slide it stops at stands.
    pub align: CarouselAlign,
    /// What becomes of the empty place at its ends.
    pub contain_scroll: CarouselContain,
    /// The first slide comes after the last.
    pub looped: bool,
    /// How many slides go at a time.
    pub slides_to_scroll: CarouselStep,
    /// It stops where a hand leaves it, and not at a slide.
    pub drag_free: bool,
    /// How far a press goes before it is no click any more.
    pub drag_threshold: f32,
    /// A strong throw goes over more than one slide.
    pub skip_snaps: bool,
    /// How long it is on its way, by Embla's own measure: 20 to 60.
    pub duration: f32,
    /// Which stop it is at when it comes.
    pub start_index: usize,
    /// Whether the pointer drags it.
    pub watch_drag: bool,
}

impl Default for CarouselOptions {
    fn default() -> Self {
        Self {
            align: CarouselAlign::Center,
            contain_scroll: CarouselContain::TrimSnaps,
            looped: false,
            slides_to_scroll: CarouselStep::Slides(1),
            drag_free: false,
            drag_threshold: 10.,
            skip_snaps: false,
            duration: 25.,
            start_index: 0,
            watch_drag: true,
        }
    }
}

/// A slide as it is laid out, from the start of the row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Slide {
    pub(crate) start: f32,
    pub(crate) size: f32,
}

/// The row and what is in it, along the way it scrolls.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Laid {
    pub(crate) view: f32,
    pub(crate) slides: Vec<Slide>,
}

impl Laid {
    /// Whether nothing of it has changed by half a pixel.
    fn is_near(&self, other: &Self) -> bool {
        let near = |a: f32, b: f32| (a - b).abs() < 0.5;
        near(self.view, other.view)
            && self.slides.len() == other.slides.len()
            && self
                .slides
                .iter()
                .zip(&other.slides)
                .all(|(a, b)| near(a.start, b.start) && near(a.size, b.size))
    }
}

/// A slide that stands at the other end while the row is on one side of `at`.
struct Turn {
    slide: usize,
    at: f32,
    /// How far it is moved while the row is short of that place, and past it.
    shifts: [f32; 2],
}

/// The pointer that drags.
struct Drag {
    from: (f32, Instant),
    last: (f32, Instant),
    /// Where it went down.
    down: f32,
}

/// What an [`Engine`] said has happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Happened {
    Nothing,
    /// It goes to another stop.
    Selected,
    /// It stands.
    Settled,
}

/// The row of a carousel. Positions grow to the start: at its second slide it is at less than 0.
pub(crate) struct Engine {
    options: CarouselOptions,
    laid: Laid,
    /// Where the row stops.
    snaps: Vec<f32>,
    /// Which slides are at each stop.
    groups: Vec<Vec<usize>>,
    /// The least and the greatest position.
    limit: (f32, f32),
    content: f32,
    loops: bool,
    turns: Vec<Turn>,
    index: usize,
    previous_index: usize,
    location: f32,
    previous: f32,
    offset: f32,
    target: f32,
    velocity: f32,
    direction: f32,
    duration: f32,
    friction: f32,
    drag: Option<Drag>,
    /// The press that ends is no click.
    dragged: bool,
    /// The frame before this one, and the time that was too short for a step; none while it stands.
    runs: Option<(Option<Instant>, Duration)>,
}

fn slides(from: &[Slide], first: usize) -> impl Iterator<Item = (usize, &Slide)> {
    from.iter().enumerate().skip(first)
}

impl Engine {
    pub(crate) fn new(options: CarouselOptions) -> Self {
        Self {
            options,
            laid: Laid::default(),
            snaps: Vec::new(),
            groups: Vec::new(),
            limit: (0., 0.),
            content: 0.,
            loops: false,
            turns: Vec::new(),
            index: options.start_index,
            previous_index: options.start_index,
            location: 0.,
            previous: 0.,
            offset: 0.,
            target: 0.,
            velocity: 0.,
            direction: 0.,
            duration: options.duration,
            friction: FRICTION,
            drag: None,
            dragged: false,
            runs: None,
        }
    }

    /// Takes the row as it is laid out now, and whether anything is new in it: then it stands at the
    /// stop it was at.
    pub(crate) fn lay(&mut self, laid: Laid, options: CarouselOptions) -> bool {
        if self.options == options && self.laid.is_near(&laid) {
            return false;
        }
        // What it starts at is its owner's to say, and after that it stays where it is.
        if self.laid.slides.is_empty() {
            self.index = options.start_index;
        }
        (self.options, self.laid) = (options, laid);
        self.loops = options.looped;
        self.measure();
        if self.loops && !self.can_loop() {
            self.loops = false;
            self.measure();
        }
        self.index = self.index.min(self.snaps.len().saturating_sub(1));
        self.previous_index = self.index;
        let at = self.snaps.get(self.index).copied().unwrap_or(0.);
        (self.location, self.previous, self.offset, self.target) = (at, at, at, at);
        (self.velocity, self.direction) = (0., 0.);
        (self.duration, self.friction) = (options.duration, FRICTION);
        (self.drag, self.runs) = (None, None);
        true
    }

    /// How far each slide goes on to the next one.
    fn with_gaps(&self) -> Vec<f32> {
        let of = &self.laid.slides;
        let edge = self.loops || self.options.contain_scroll != CarouselContain::Off;
        let gap = of.first().filter(|_| edge).map_or(0., |first| first.start);
        of.iter()
            .enumerate()
            .map(|(ix, slide)| match of.get(ix + 1) {
                _ if ix == 0 => slide.size + gap.abs(),
                Some(next) => (next.start - slide.start).abs(),
                None => slide.size,
            })
            .collect()
    }

    /// The slides that go together.
    fn grouped(&self) -> Vec<Vec<usize>> {
        let of = &self.laid.slides;
        match self.options.slides_to_scroll {
            CarouselStep::Slides(count) => (0..of.len())
                .collect::<Vec<_>>()
                .chunks(count.max(1))
                .map(<[usize]>::to_vec)
                .collect(),
            CarouselStep::Auto => {
                let mut groups: Vec<Vec<usize>> = Vec::new();
                for (ix, slide) in slides(of, 0) {
                    let fits = groups
                        .last()
                        .and_then(|group| group.first())
                        .is_some_and(|first| {
                            let from = if *first == 0 && !self.loops {
                                0.
                            } else {
                                of[*first].start
                            };
                            slide.start + slide.size - from <= self.laid.view + TOLERANCE
                        });
                    match groups.last_mut() {
                        Some(group) if fits => group.push(ix),
                        _ => groups.push(vec![ix]),
                    }
                }
                groups
            }
        }
    }

    fn measure(&mut self) {
        let of = &self.laid.slides;
        let view = self.laid.view;
        let groups = self.grouped();
        let aligned: Vec<f32> = groups
            .iter()
            .filter_map(|group| Some((of.get(*group.first()?)?, of.get(*group.last()?)?)))
            .map(|(first, last)| {
                let size = last.start + last.size - first.start;
                let room = match self.options.align {
                    CarouselAlign::Start => 0.,
                    CarouselAlign::Center => (view - size) / 2.,
                    CarouselAlign::End => view - size,
                };
                room - first.start.abs()
            })
            .collect();
        self.content = of.last().map_or(0., |last| last.start.abs())
            + self.with_gaps().last().copied().unwrap_or(0.);
        let contained = !self.loops && self.options.contain_scroll != CarouselContain::Off;
        (self.snaps, self.groups) = if contained {
            self.contained(&aligned, groups)
        } else {
            (aligned, groups)
        };
        let max = self.snaps.first().copied().unwrap_or(0.);
        let min = if self.loops {
            max - self.content
        } else {
            self.snaps.last().copied().unwrap_or(0.)
        };
        self.limit = (min.min(max), min.max(max));
        self.turns = if self.loops { self.turns() } else { Vec::new() };
    }

    /// The stops without an empty place at either end.
    fn contained(&self, aligned: &[f32], groups: Vec<Vec<usize>>) -> (Vec<f32>, Vec<Vec<usize>>) {
        let count = self.laid.slides.len();
        let all = || (0..count).collect::<Vec<_>>();
        let least = self.laid.view - self.content;
        if self.content <= self.laid.view + TOLERANCE {
            return (vec![0.], vec![all()]);
        }
        let end = aligned.len() - 1;
        let bounded: Vec<f32> = aligned
            .iter()
            .enumerate()
            .map(|(ix, snap)| match snap.clamp(least, 0.) {
                _ if ix == 0 => 0.,
                _ if ix == end => least,
                snap if (least - snap).abs() <= 1. => least,
                snap if snap.abs() <= 1. => 0.,
                snap => (snap * 1000.).round() / 1000.,
            })
            .collect();
        if self.options.contain_scroll == CarouselContain::KeepSnaps {
            return (bounded, groups);
        }
        // Of the stops at an end only the one next to the others stays.
        let last = bounded.last().copied().unwrap_or(0.);
        let first = bounded.iter().rposition(|snap| *snap == 0.).unwrap_or(0);
        let end = bounded.iter().position(|snap| *snap == last).unwrap_or(end);
        let snaps = bounded[first..=end].to_vec();
        let mut kept = groups[first..=end].to_vec();
        if snaps.len() == 1 {
            return (snaps, vec![all()]);
        }
        // The slides of the others are at it too.
        if let Some(group) = kept.first_mut()
            && let Some(last) = group.last().copied()
        {
            *group = (0..=last).collect();
        }
        if let Some(group) = kept.last_mut()
            && let Some(first) = group.first().copied()
        {
            *group = (first..count).collect();
        }
        (snaps, kept)
    }

    /// The slides that stand at the other end for a while.
    fn turns(&self) -> Vec<Turn> {
        let gaps = self.with_gaps();
        let first = self.snaps.first().copied().unwrap_or(0.);
        let within = |order: Vec<usize>, room: f32| {
            let mut left = room;
            let mut found = Vec::new();
            for ix in order {
                if left <= 0. {
                    break;
                }
                left -= gaps[ix];
                found.push(ix);
            }
            found
        };
        let count = self.laid.slides.len();
        let turn = |ix: usize, at_end: bool| {
            let slide = self.laid.slides[ix];
            let snap = -slide.start.abs();
            if at_end {
                Turn {
                    slide: ix,
                    at: snap + self.laid.view - 0.5 - self.content,
                    shifts: [self.content, 0.],
                }
            } else {
                Turn {
                    slide: ix,
                    at: snap - slide.size + 0.5 + self.content,
                    shifts: [0., -self.content],
                }
            }
        };
        let before = within((0..count).rev().collect(), first);
        let after = within((0..count).collect(), self.laid.view - first - 1.);
        before
            .into_iter()
            .map(|ix| turn(ix, false))
            .chain(after.into_iter().map(|ix| turn(ix, true)))
            .collect()
    }

    /// Whether there are slides enough to fill the place of one that is at the other end.
    fn can_loop(&self) -> bool {
        let gaps = self.with_gaps();
        let all: f32 = gaps.iter().sum();
        self.turns
            .iter()
            .all(|turn| self.laid.view - (all - gaps[turn.slide]) <= 0.1)
    }

    /// The stop `by` further, or this one where there is none.
    fn neighbor(&self, by: isize) -> usize {
        let count = self.snaps.len().max(1);
        match self.index.checked_add_signed(by) {
            Some(ix) if ix < count => ix,
            _ if !self.loops => self.index,
            Some(_) => 0,
            None => count - 1,
        }
    }

    pub(crate) fn can_scroll(&self, by: isize) -> bool {
        self.neighbor(by) != self.index
    }

    pub(crate) fn index(&self) -> usize {
        self.index
    }

    pub(crate) fn previous_index(&self) -> usize {
        self.previous_index
    }

    /// Where the stops are, from 0 to 1.
    pub(crate) fn snap_list(&self) -> Vec<f32> {
        self.snaps
            .iter()
            .map(|snap| self.progress_at(*snap))
            .collect()
    }

    /// How far it has come, from 0 to 1.
    pub(crate) fn progress(&self) -> f32 {
        self.progress_at(self.offset)
    }

    fn progress_at(&self, position: f32) -> f32 {
        let (min, max) = self.limit;
        if max > min {
            (max - position) / (max - min)
        } else {
            0.
        }
    }

    /// The slides something of which is seen.
    pub(crate) fn in_view(&self) -> Vec<usize> {
        slides(&self.laid.slides, 0)
            .filter(|(ix, slide)| {
                let start = slide.start + self.offset + self.shift(*ix);
                start < self.laid.view && start + slide.size > 0.
            })
            .map(|(ix, _)| ix)
            .collect()
    }

    /// The stop at which the slide `slide` is.
    pub(crate) fn stop_of(&self, slide: usize) -> Option<usize> {
        self.groups.iter().position(|group| group.contains(&slide))
    }

    /// Where the row is.
    pub(crate) fn offset(&self) -> f32 {
        self.offset
    }

    /// How far the slide `slide` stands from its place in the row.
    pub(crate) fn shift(&self, slide: usize) -> f32 {
        // One that turns at both ends is where the second says, unless that leaves it alone.
        let mut shift = 0.;
        for turn in self.turns.iter().filter(|turn| turn.slide == slide) {
            let [short, past] = turn.shifts;
            let now = if self.offset > turn.at { past } else { short };
            if now != 0. {
                shift = now;
            }
        }
        shift
    }

    /// The way to a place, of the ways round the shortest, or the shortest that goes `direction`.
    fn way(&self, distance: f32, direction: f32) -> f32 {
        if !self.loops {
            return distance;
        }
        let ways = [distance, distance + self.content, distance - self.content];
        let nearest = |of: &mut dyn Iterator<Item = f32>| {
            of.min_by(|a: &f32, b: &f32| a.abs().total_cmp(&b.abs()))
        };
        if direction == 0. {
            return nearest(&mut ways.into_iter()).unwrap_or(distance);
        }
        nearest(&mut ways.into_iter().filter(|way| sign(*way) == direction))
            .unwrap_or(distance - self.content * 2.)
    }

    /// The stop nearest to `target`, and `target` within the row.
    fn nearest(&self, target: f32) -> (usize, f32) {
        let (min, max) = self.limit;
        let target = if self.loops && self.content > 0. {
            target - self.content * ((target - max) / self.content).ceil()
        } else {
            target.clamp(min, max)
        };
        let far = |snap: f32| self.way(snap - target, 0.).abs();
        let nearest = (0..self.snaps.len())
            .min_by(|a, b| far(self.snaps[*a]).total_cmp(&far(self.snaps[*b])));
        (nearest.unwrap_or(0), target)
    }

    /// The stop that a way of `distance` leads to, and the way: to that stop if it `snaps`.
    fn by_distance(&self, distance: f32, snaps: bool) -> (usize, f32) {
        let target = self.target + distance;
        let (index, within) = self.nearest(target);
        let (min, max) = self.limit;
        let beyond = !self.loops && !(min..=max).contains(&target);
        if !snaps || beyond {
            return (index, distance);
        }
        let Some(snap) = self.snaps.get(index) else {
            return (index, distance);
        };
        (index, distance + self.way(snap - within, 0.))
    }

    fn go(&mut self, (index, distance): (usize, f32)) -> Happened {
        self.target += distance;
        if distance != 0. {
            if self.duration == 0. {
                self.step();
                self.render(1.);
                self.runs = None;
            } else {
                self.start();
            }
        }
        if index == self.index {
            return Happened::Nothing;
        }
        self.previous_index = self.index;
        self.index = index;
        Happened::Selected
    }

    fn start(&mut self) {
        self.runs.get_or_insert((None, Duration::ZERO));
    }

    /// Goes to the stop `index`, at once if it `jumps`.
    pub(crate) fn scroll_to(&mut self, index: usize, jumps: bool, direction: f32) -> Happened {
        let index = index.min(self.snaps.len().saturating_sub(1));
        let Some(snap) = self.snaps.get(index) else {
            return Happened::Nothing;
        };
        self.friction = FRICTION;
        self.duration = if jumps { 0. } else { self.options.duration };
        self.go((index, self.way(snap - self.target, direction)))
    }

    /// Goes `by` one stop, on or back.
    pub(crate) fn scroll_by(&mut self, by: isize, jumps: bool) -> Happened {
        let direction = if by > 0 { -1. } else { 1. };
        self.scroll_to(self.neighbor(by), jumps, direction)
    }

    /// The pointer goes down at `at`.
    pub(crate) fn down(&mut self, at: f32, now: Instant) {
        (self.friction, self.duration) = (0., 0.);
        self.target = self.location;
        self.dragged = false;
        self.drag = Some(Drag {
            from: (at, now),
            last: (at, now),
            down: at,
        });
    }

    pub(crate) fn is_held(&self) -> bool {
        self.drag.is_some()
    }

    /// The pointer that is down moves to `at`.
    pub(crate) fn drag(&mut self, at: f32, now: Instant) {
        let Some(drag) = &mut self.drag else { return };
        let by = at - drag.last.0;
        let long_ago = now.saturating_duration_since(drag.from.1) > THROWN;
        drag.last = (at, now);
        if long_ago {
            drag.from = drag.last;
        }
        self.dragged |= (at - drag.down).abs() > self.options.drag_threshold;
        (self.friction, self.duration) = (0.3, 0.75);
        self.target += by;
        self.start();
    }

    /// The pointer goes up, and whether it was a drag and no click.
    pub(crate) fn up(&mut self, now: Instant) -> (bool, Happened) {
        let Some(drag) = self.drag.take() else {
            return (false, Happened::Nothing);
        };
        let options = self.options;
        let snaps = !options.drag_free;
        let since = |then: Instant| now.saturating_duration_since(then);
        let taken = since(drag.from.1).as_secs_f32() * 1000.;
        let speed = (drag.last.0 - drag.from.0) / taken;
        let thrown = taken > 0. && since(drag.last.1) <= THROWN && speed.abs() > SLOWEST;
        let raw = if thrown {
            speed * if snaps { 300. } else { 500. }
        } else {
            0.
        };
        let elsewhere = self.by_distance(0., false).0 != self.index;
        let far_enough = (self.laid.view * 0.2).clamp(50., 225.);
        let force = if options.drag_free || raw.abs() < far_enough {
            self.by_distance(raw, snaps).1
        } else if options.skip_snaps && elsewhere {
            self.by_distance(raw, snaps).1 * 0.5
        } else {
            let next = self.neighbor(if raw > 0. { -1 } else { 1 });
            let snap = self.snaps.get(next).copied().unwrap_or(self.target);
            self.way(snap - self.target, 0.)
        };
        let factor = if raw == 0. || force == 0. || raw.abs() <= force.abs() {
            0.
        } else {
            ((raw.abs() - force.abs()) / raw).abs()
        };
        self.duration = if snaps { 25. } else { 43. } - 10. * factor;
        self.friction = FRICTION + factor / 50.;
        let to = self.by_distance(force, snaps);
        let happened = self.go(to);
        // It may stand past its end.
        self.start();
        (std::mem::take(&mut self.dragged), happened)
    }

    fn step(&mut self) {
        if !self.loops {
            self.pull_back();
        }
        let way = self.target - self.location;
        self.previous = self.location;
        if self.duration == 0. {
            self.velocity = 0.;
            self.previous = self.target;
            self.location = self.target;
            self.direction = sign(way);
        } else {
            self.velocity = (self.velocity + way / self.duration) * self.friction;
            self.location += self.velocity;
            self.direction = sign(self.velocity);
        }
    }

    /// Past its ends the row gives way less and less.
    fn pull_back(&mut self) {
        if !self.is_beyond() {
            return;
        }
        let (min, max) = self.limit;
        let edge = if self.offset < min { min } else { max };
        let left = self.target - self.offset;
        let far = (edge - self.offset).abs() / (self.laid.view / 2.);
        self.target -= left * far.clamp(0.1, 0.99);
        if self.drag.is_none() && left.abs() < self.laid.view * 0.1 {
            self.target = self.target.clamp(min, max);
            (self.duration, self.friction) = (25., FRICTION);
        }
    }

    fn is_beyond(&self) -> bool {
        let (min, max) = self.limit;
        let beyond = |position: f32| position < min || position > max;
        beyond(self.target) && beyond(self.offset)
    }

    /// `part` of the way from the step before to the last one, and whether it stands there.
    fn render(&mut self, part: f32) -> bool {
        let stands = (self.target - self.offset).abs() < 0.001 && (self.loops || !self.is_beyond());
        self.offset = self.location * part + self.previous * (1. - part);
        if self.loops {
            let (min, max) = self.limit;
            let round = if self.direction > 0. && self.offset > max + 0.1 {
                -self.content
            } else if self.direction < 0. && self.offset < min + 0.1 {
                self.content
            } else {
                0.
            };
            self.location += round;
            self.previous += round;
            self.offset += round;
            self.target += round;
        }
        stands
    }

    /// Goes on to where it is `now`.
    pub(crate) fn frame(&mut self, now: Instant) -> Happened {
        let Some((last, mut left)) = self.runs else {
            return Happened::Nothing;
        };
        if last.is_none() {
            self.step();
            self.step();
        }
        left += last.map_or(Duration::ZERO, |last| now.saturating_duration_since(last));
        // After a long sleep it is there, and not on its way for as long.
        left = left.min(STEP * 240);
        while left >= STEP {
            self.step();
            left -= STEP;
        }
        let stands = self.render(left.div_duration_f32(STEP));
        if stands && self.drag.is_none() {
            self.runs = None;
            self.offset = self.target;
            self.location = self.target;
            self.previous = self.target;
            return Happened::Settled;
        }
        self.runs = Some((Some(now), left));
        Happened::Nothing
    }

    /// It is where it goes at once.
    pub(crate) fn arrive(&mut self) -> Happened {
        if self.runs.take().is_none() {
            return Happened::Nothing;
        }
        if !self.loops {
            let (min, max) = self.limit;
            self.target = self.target.clamp(min, max);
        }
        (self.previous, self.location) = (self.target, self.target);
        self.velocity = 0.;
        self.render(1.);
        Happened::Settled
    }

    pub(crate) fn is_moving(&self) -> bool {
        self.runs.is_some()
    }
}

fn sign(n: f32) -> f32 {
    if n == 0. { 0. } else { n.signum() }
}
