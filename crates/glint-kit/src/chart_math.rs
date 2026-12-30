//! The numbers and the outlines of a chart: ticks that read well, scales, curves, bars and sectors.
//!
//! gpui-base has scales, curves and arcs of its own (`plot`). It has no ticks at round numbers, no
//! monotone curve and no step that turns in the middle, and its sectors have no round corners, so
//! what shadcn's charts are drawn with is written here, as Recharts 3.8 (MIT) and the parts of D3
//! under it (`d3-shape`, `d3-scale`, ISC) reckon it.

/// A place in a chart, from its top left corner.
pub(crate) type Spot = [f64; 2];

/// `n` things as a number. A chart has far fewer than a `u32` holds.
pub(crate) fn count(n: usize) -> f64 {
    f64::from(u32::try_from(n).unwrap_or(u32::MAX))
}

/// A length as GPUI has it.
pub(crate) fn short(length: f64) -> f32 {
    // A place in a window: far from where an `f32` ends, and a thousandth of a pixel is not seen.
    #[allow(clippy::cast_possible_truncation)]
    let length = length as f32;
    length
}

/// `mathSign`.
fn sign(n: f64) -> f64 {
    if n == 0. { 0. } else { n.signum() }
}

/// What is left of a sum of decimal fractions without the error of the binary ones: 12 digits.
fn tidy(n: f64) -> f64 {
    if n == 0. || !n.is_finite() {
        return n;
    }
    let digits = 11. - n.abs().log10().floor();
    if digits > 300. {
        return n;
    }
    if digits >= 0. {
        let by = 10f64.powf(digits);
        (n * by).round() / by
    } else {
        let by = 10f64.powf(-digits);
        (n / by).round() * by
    }
}

/// `Math.ceil` of a quotient that may be a hair over a whole number.
fn ceil(n: f64) -> f64 {
    (n - 1e-9).ceil()
}

/// `getAdaptiveStep`: the first step not under `rough` that reads well, or the one `more` after it.
fn step_over(rough: f64, decimals: bool, more: f64) -> f64 {
    if rough <= 0. {
        return 0.;
    }
    let digits = tidy(rough.log10()).floor() + 1.;
    let whole = 10f64.powf(digits);
    let part = if digits == 1. { 0.1 } else { 0.05 };
    let step = tidy((ceil(rough / whole / part) + more) * part * whole);
    if decimals { step } else { ceil(step) }
}

/// The numbers from `from` on, a `step` apart, before `to`.
fn stepped(from: f64, to: f64, step: f64) -> Vec<f64> {
    let mut found = Vec::new();
    // More than an axis has room for would only take time.
    while step > 0. && found.len() < 1000 {
        let next = tidy(from + step * count(found.len()));
        if next >= to {
            break;
        }
        found.push(next);
    }
    found
}

/// `getNiceTickValues`: `wanted` ticks at round numbers that have `least` and `most` between them.
/// Zero is one of them where it is inside.
pub(crate) fn nice_ticks(least: f64, most: f64, wanted: usize, decimals: bool) -> Vec<f64> {
    let wanted = wanted.max(2);
    if !least.is_finite() || !most.is_finite() {
        return Vec::new();
    }
    if least == most {
        return ticks_around(least, wanted, decimals);
    }
    let gaps = count(wanted - 1);
    let mut more = 0.;
    loop {
        let step = step_over((most - least) / gaps, decimals, more);
        let middle = if least <= 0. && most >= 0. {
            0.
        } else {
            let middle = f64::midpoint(least, most);
            tidy(middle - tidy(middle) % step)
        };
        let mut below = ceil((middle - least) / step);
        let mut above = ceil((most - middle) / step);
        let spare = gaps - below - above;
        // A step that is a hundred times as long as it could be: the numbers are not a chart's.
        if spare < 0. && more < 100. {
            more += 1.;
            continue;
        }
        if most > 0. {
            above += spare.max(0.);
        } else {
            below += spare.max(0.);
        }
        let first = tidy(middle - below * step);
        return stepped(first, middle + above * step + 0.1 * step, step);
    }
}

/// `getTickOfSingleValue`: ticks around the only number there is.
fn ticks_around(value: f64, wanted: usize, decimals: bool) -> Vec<f64> {
    let (step, middle) = if value.fract() != 0. && decimals {
        if value.abs() < 1. {
            let step = 10f64.powf(value.abs().log10().floor());
            (step, tidy((value / step).floor() * step))
        } else {
            (1., value.floor())
        }
    } else if value == 0. {
        (1., count((wanted - 1) / 2))
    } else {
        (1., value.floor())
    };
    let before = count((wanted - 1) / 2);
    (0..wanted)
        .map(|ix| tidy(middle + (count(ix) - before) * step))
        .collect()
}

/// `getTickValuesFixedDomain`: ticks from `least` on, and one at `most`.
pub(crate) fn fixed_ticks(least: f64, most: f64, wanted: usize, decimals: bool) -> Vec<f64> {
    if least == most || !least.is_finite() || !most.is_finite() {
        return vec![least];
    }
    let step = step_over((most - least) / count(wanted.max(2) - 1), decimals, 0.);
    let mut found = stepped(least, most, step);
    found.push(most);
    if !decimals {
        found.iter_mut().for_each(|tick| *tick = tick.round());
    }
    found
}

/// `ticks` of `d3-array`: about `wanted` numbers inside, at 1, 2 or 5 of a power of ten.
pub(crate) fn plain_ticks(least: f64, most: f64, wanted: usize) -> Vec<f64> {
    if least == most {
        return vec![least];
    }
    let rough = (most - least) / count(wanted.max(1));
    if rough <= 0. || !rough.is_finite() {
        return Vec::new();
    }
    let power = 10f64.powf(rough.log10().floor());
    let over = rough / power;
    let times = if over >= 50f64.sqrt() {
        10.
    } else if over >= 10f64.sqrt() {
        5.
    } else if over >= 2f64.sqrt() {
        2.
    } else {
        1.
    };
    let step = tidy(power * times);
    let first = tidy(ceil(least / step) * step);
    stepped(first, most + step * 1e-6, step)
}

/// Where a number is on an axis: `scaleLinear`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Linear {
    pub(crate) domain: [f64; 2],
    pub(crate) range: [f64; 2],
}

impl Linear {
    pub(crate) fn at(&self, value: f64) -> f64 {
        let [least, most] = self.domain;
        let [from, to] = self.range;
        if least == most {
            return f64::midpoint(from, to);
        }
        from + (to - from) * (value - least) / (most - least)
    }

    /// `getBaseValueOfBar`: what a bar and an area stand on: zero, or what is nearest to it.
    pub(crate) fn base(&self) -> f64 {
        let [least, most] = self.domain;
        let (least, most) = (least.min(most), least.max(most));
        if least <= 0. && most >= 0. {
            0.
        } else if most < 0. {
            most
        } else {
            least
        }
    }

    /// `truncateByDomain`: a pair of numbers without what is past the ends of the axis.
    pub(crate) fn inside(&self, pair: [f64; 2]) -> [f64; 2] {
        let [least, most] = self.domain;
        pair.map(|n| n.clamp(least.min(most), least.max(most)))
    }
}

/// Where the rows of a chart are on an axis: `scaleBand` and `scalePoint`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Rows {
    n: usize,
    range: [f64; 2],
    /// Each has a band of its own, and is not a point.
    band: bool,
}

impl Rows {
    pub(crate) fn bands(n: usize, range: [f64; 2]) -> Self {
        Self {
            n,
            range,
            band: true,
        }
    }

    pub(crate) fn points(n: usize, range: [f64; 2]) -> Self {
        Self {
            n,
            range,
            band: false,
        }
    }

    /// From a row to the next, less than zero where the axis runs back.
    fn step(&self) -> f64 {
        let [from, to] = self.range;
        let gaps = if self.band { self.n } else { self.n.max(2) - 1 };
        (to - from) / count(gaps.max(1))
    }

    /// How wide a band is; a point has no width.
    pub(crate) fn width(&self) -> f64 {
        if self.band { self.step().abs() } else { 0. }
    }

    /// Where the row's band starts, or its point.
    pub(crate) fn start(&self, ix: usize) -> f64 {
        let [from, to] = self.range;
        if !self.band && self.n < 2 {
            return f64::midpoint(from, to);
        }
        let back = if self.band && to < from { 1 } else { 0 };
        from + self.step() * count(ix + back)
    }

    /// Where its tick is: in the middle of the band.
    pub(crate) fn middle(&self, ix: usize) -> f64 {
        self.start(ix) + self.width() / 2.
    }
}

/// `polarToCartesian`: `angle` in degrees, from the right against the clock.
pub(crate) fn around([cx, cy]: Spot, radius: f64, angle: f64) -> Spot {
    let angle = (-angle).to_radians();
    [cx + angle.cos() * radius, cy + angle.sin() * radius]
}

/// A piece of an outline, from where the last one ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Piece {
    Move(Spot),
    Line(Spot),
    /// Two points that pull, and the end.
    Curve(Spot, Spot, Spot),
    Close,
}

/// An outline: SVG's `d`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Outline(pub(crate) Vec<Piece>);

impl Outline {
    pub(crate) fn line(from: Spot, to: Spot) -> Self {
        Self(vec![Piece::Move(from), Piece::Line(to)])
    }

    /// A polygon.
    pub(crate) fn closed(corners: &[Spot]) -> Self {
        let mut found = Self::default();
        for (ix, corner) in corners.iter().enumerate() {
            found.0.push(if ix == 0 {
                Piece::Move(*corner)
            } else {
                Piece::Line(*corner)
            });
        }
        found.0.push(Piece::Close);
        found
    }

    pub(crate) fn circle(center: Spot, radius: f64) -> Self {
        let mut found = Self(vec![Piece::Move(around(center, radius, 0.))]);
        found.arc(center, radius, 0., -360.);
        found.0.push(Piece::Close);
        found
    }

    fn line_to(&mut self, to: Spot) {
        self.0.push(Piece::Line(to));
    }

    /// Goes on along a circle, from the angle `from` to `to`.
    fn arc(&mut self, center: Spot, radius: f64, from: f64, to: f64) {
        let parts = ((to - from).abs() / 45.).ceil().max(1.);
        let by = (to - from) / parts;
        // How far the points that pull are along the tangents.
        let pull = 4. / 3. * (by.to_radians() / 4.).tan() * radius;
        let mut at = from;
        while (to - at).abs() > by.abs() / 2. {
            let next = at + by;
            let tangent = |angle: f64, by: f64| {
                let [x, y] = around(center, radius, angle);
                let angle = (-angle).to_radians();
                [x + angle.sin() * by, y - angle.cos() * by]
            };
            self.0.push(Piece::Curve(
                tangent(at, pull),
                tangent(next, -pull),
                around(center, radius, next),
            ));
            at = next;
        }
    }

    /// The other way along the same line. For one line that is not closed.
    fn back(&self) -> Self {
        let mut found = Vec::new();
        let mut before = Vec::new();
        for piece in &self.0 {
            match *piece {
                Piece::Move(at) | Piece::Line(at) => before.push((at, None)),
                Piece::Curve(a, b, at) => before.push((at, Some((a, b)))),
                Piece::Close => {}
            }
        }
        for pair in before.windows(2).rev() {
            let ([from, ..], (_, pull)) = ([pair[0].0], pair[1]);
            found.push(match pull {
                Some((a, b)) => Piece::Curve(b, a, from),
                None => Piece::Line(from),
            });
        }
        if let Some((last, _)) = before.last() {
            found.insert(0, Piece::Move(*last));
        }
        Self(found)
    }

    /// Between this line and `base` under it.
    fn down_to(mut self, base: &Self) -> Self {
        for piece in base.back().0 {
            self.0.push(match piece {
                Piece::Move(at) => Piece::Line(at),
                piece => piece,
            });
        }
        self.0.push(Piece::Close);
        self
    }

    /// As straight lines, a list for each part of it.
    pub(crate) fn flat(&self) -> Vec<Vec<Spot>> {
        const PARTS: u32 = 24;
        let mut lines: Vec<Vec<Spot>> = Vec::new();
        for piece in &self.0 {
            match (*piece, lines.last_mut()) {
                (Piece::Move(at), _) => lines.push(vec![at]),
                (Piece::Line(at), Some(line)) => line.push(at),
                (Piece::Curve(a, b, to), Some(line)) => {
                    let from = line.last().copied().unwrap_or(to);
                    line.extend((1..=PARTS).map(|n| {
                        let t = f64::from(n) / f64::from(PARTS);
                        let s = 1. - t;
                        [0, 1].map(|ix| {
                            s * s * s * from[ix]
                                + 3. * s * s * t * a[ix]
                                + 3. * s * t * t * b[ix]
                                + t * t * t * to[ix]
                        })
                    }));
                }
                (Piece::Close, Some(line)) => line.extend(line.first().copied()),
                (_, None) => {}
            }
        }
        lines
    }

    pub(crate) fn length(&self) -> f64 {
        self.flat()
            .iter()
            .flat_map(|line| line.windows(2))
            .map(|pair| distance(pair[0], pair[1]))
            .sum()
    }

    /// The first `part` of it: a line that is on its way (`stroke-dasharray`).
    pub(crate) fn first_part(&self, part: f64) -> Self {
        let mut left = self.length() * part;
        let mut found = Self::default();
        for line in self.flat() {
            for pair in line.windows(2) {
                if left <= 0. {
                    return found;
                }
                let long = distance(pair[0], pair[1]);
                if pair[0] == line[0] {
                    found.0.push(Piece::Move(pair[0]));
                }
                let to = if long > left {
                    between(pair[0], pair[1], left / long)
                } else {
                    pair[1]
                };
                found.line_to(to);
                left -= long;
            }
        }
        found
    }
}

pub(crate) fn distance(a: Spot, b: Spot) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// A part of the way from `a` to `b`.
pub(crate) fn between(a: Spot, b: Spot, part: f64) -> Spot {
    [0, 1].map(|ix| a[ix] + (b[ix] - a[ix]) * part)
}

/// How a line goes from one number to the next: Recharts' `type`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartCurve {
    /// Straight.
    #[default]
    Linear,
    /// Smooth, and through every number (`natural`).
    Natural,
    /// Smooth, and never past a number (`monotone`).
    Monotone,
    /// Smooth, and near the numbers (`basis`).
    Basis,
    /// Level at every number (`bump`).
    Bump,
    /// A stair that turns in the middle between two numbers (`step`).
    Step,
    /// A stair that turns at the next number (`stepAfter`).
    StepAfter,
    /// A stair that turns at the number before (`stepBefore`).
    StepBefore,
}

impl ChartCurve {
    /// The line through `spots`, which go along the axis: `down` where it runs from top to bottom.
    /// It is broken where there is none.
    pub(crate) fn through(self, spots: &[Option<Spot>], down: bool) -> Outline {
        let turned = |[x, y]: Spot| if down { [y, x] } else { [x, y] };
        let mut found = Outline::default();
        for run in spots.split(Option::is_none) {
            let run: Vec<_> = run.iter().flatten().copied().map(turned).collect();
            self.along(&run, &mut found);
        }
        if down {
            for piece in &mut found.0 {
                *piece = match *piece {
                    Piece::Move(at) => Piece::Move(turned(at)),
                    Piece::Line(at) => Piece::Line(turned(at)),
                    Piece::Curve(a, b, to) => Piece::Curve(turned(a), turned(b), turned(to)),
                    Piece::Close => Piece::Close,
                };
            }
        }
        found
    }

    /// The area between the line through the first of each pair and the one through the second.
    pub(crate) fn over(self, spots: &[Option<(Spot, Spot)>], down: bool) -> Outline {
        let mut found = Outline::default();
        for run in spots.split(Option::is_none) {
            if run.is_empty() {
                continue;
            }
            let side = |of: fn((Spot, Spot)) -> Spot| {
                let run: Vec<_> = run.iter().map(|pair| pair.map(of)).collect();
                self.through(&run, down)
            };
            let base = side(|(_, base)| base);
            found.0.extend(side(|(top, _)| top).down_to(&base).0);
        }
        found
    }

    fn along(self, run: &[Spot], found: &mut Outline) {
        let Some((first, rest)) = run.split_first() else {
            return;
        };
        found.0.push(Piece::Move(*first));
        if rest.is_empty() {
            return;
        }
        match self {
            Self::Linear => rest.iter().for_each(|at| found.line_to(*at)),
            Self::Step => {
                for pair in run.windows(2) {
                    let middle = f64::midpoint(pair[0][0], pair[1][0]);
                    found.line_to([middle, pair[0][1]]);
                    found.line_to([middle, pair[1][1]]);
                }
                found.line_to(rest[rest.len() - 1]);
            }
            Self::StepAfter => {
                for pair in run.windows(2) {
                    found.line_to([pair[1][0], pair[0][1]]);
                    found.line_to(pair[1]);
                }
            }
            Self::StepBefore => {
                for pair in run.windows(2) {
                    found.line_to([pair[0][0], pair[1][1]]);
                    found.line_to(pair[1]);
                }
            }
            Self::Bump => {
                for pair in run.windows(2) {
                    let middle = f64::midpoint(pair[0][0], pair[1][0]);
                    let pulls = ([middle, pair[0][1]], [middle, pair[1][1]]);
                    found.0.push(Piece::Curve(pulls.0, pulls.1, pair[1]));
                }
            }
            Self::Basis => basis(run, found),
            Self::Natural => natural(run, found),
            Self::Monotone => monotone(run, found),
        }
    }
}

/// `curveBasis`.
fn basis(run: &[Spot], found: &mut Outline) {
    let last = run[run.len() - 1];
    if run.len() == 2 {
        found.line_to(last);
        return;
    }
    let mix = |a: Spot, b: Spot, part: f64| between(a, b, part / 3.);
    // The first and the last number count twice more, so the line starts and ends at them.
    let mut all = vec![run[0]];
    all.extend(run);
    all.extend([last]);
    let knot = |ix: usize| {
        let (a, b, c) = (all[ix - 1], all[ix], all[ix + 1]);
        [0, 1].map(|at| (a[at] + 4. * b[at] + c[at]) / 6.)
    };
    found.line_to(mix(run[0], run[1], 0.5));
    for ix in 2..all.len() - 1 {
        let (a, b) = (all[ix - 1], all[ix]);
        found
            .0
            .push(Piece::Curve(mix(a, b, 1.), mix(a, b, 2.), knot(ix)));
    }
    found.line_to(last);
}

/// `curveNatural`.
fn natural(run: &[Spot], found: &mut Outline) {
    if run.len() == 2 {
        found.line_to(run[1]);
        return;
    }
    let pulls = [0, 1].map(|axis| {
        let of: Vec<_> = run.iter().map(|at| at[axis]).collect();
        natural_pulls(&of)
    });
    for ix in 0..run.len() - 1 {
        found.0.push(Piece::Curve(
            [pulls[0].0[ix], pulls[1].0[ix]],
            [pulls[0].1[ix], pulls[1].1[ix]],
            run[ix + 1],
        ));
    }
}

/// `controlPoints` of `curveNatural`, along one axis. Three numbers at least.
fn natural_pulls(x: &[f64]) -> (Vec<f64>, Vec<f64>) {
    let n = x.len() - 1;
    let mut a = vec![1.; n];
    let mut b = vec![4.; n];
    let mut r: Vec<_> = (0..n).map(|ix| 4. * x[ix] + 2. * x[ix + 1]).collect();
    (a[0], b[0], r[0]) = (0., 2., x[0] + 2. * x[1]);
    (a[n - 1], b[n - 1], r[n - 1]) = (2., 7., 8. * x[n - 1] + x[n]);
    for ix in 1..n {
        let m = a[ix] / b[ix - 1];
        b[ix] -= m;
        r[ix] -= m * r[ix - 1];
    }
    a[n - 1] = r[n - 1] / b[n - 1];
    for ix in (0..n - 1).rev() {
        a[ix] = (r[ix] - a[ix + 1]) / b[ix];
    }
    b[n - 1] = f64::midpoint(x[n], a[n - 1]);
    for ix in 0..n - 1 {
        b[ix] = 2. * x[ix + 1] - a[ix + 1];
    }
    (a, b)
}

/// `curveMonotoneX`.
fn monotone(run: &[Spot], found: &mut Outline) {
    if run.len() == 2 {
        found.line_to(run[1]);
        return;
    }
    let long = |ix: usize| run[ix + 1][0] - run[ix][0];
    let slope = |ix: usize| {
        let by = long(ix);
        if by == 0. {
            0.
        } else {
            (run[ix + 1][1] - run[ix][1]) / by
        }
    };
    let last = run.len() - 1;
    let mut leans = vec![0.; run.len()];
    for (ix, found) in leans.iter_mut().enumerate().take(last).skip(1) {
        let (h0, h1) = (long(ix - 1), long(ix));
        let (s0, s1) = (slope(ix - 1), slope(ix));
        let p = (s0 * h1 + s1 * h0) / (h0 + h1);
        let lean = (sign(s0) + sign(s1)) * s0.abs().min(s1.abs()).min(0.5 * p.abs());
        *found = if lean.is_finite() { lean } else { 0. };
    }
    leans[0] = f64::midpoint(3. * slope(0), -leans[1]);
    leans[last] = f64::midpoint(3. * slope(last - 1), -leans[last - 1]);
    for ix in 0..last {
        let third = long(ix) / 3.;
        let (from, to) = (run[ix], run[ix + 1]);
        found.0.push(Piece::Curve(
            [from[0] + third, from[1] + third * leans[ix]],
            [to[0] - third, to[1] - third * leans[ix + 1]],
            to,
        ));
    }
}

/// `getRectanglePath`: a bar from `[x, y]`, `width` and `height` of which may be less than zero.
/// Its corners are from the first one on, by way of `x + width`.
pub(crate) fn bar([x, y, width, height]: [f64; 4], corners: [f64; 4]) -> Outline {
    let most = (width.abs() / 2.).min(height.abs() / 2.);
    let [a, b, c, d] = corners.map(|corner| corner.clamp(0., most.max(0.)));
    let (right, down) = (
        if width < 0. { -1. } else { 1. },
        if height < 0. { -1. } else { 1. },
    );
    /// How far from the corner, of the way to the side, the points that pull a quarter of a circle are.
    const PULL: f64 = 0.447_715;
    let (far, foot) = (x + width, y + height);
    let sides = [
        ([x, y + down * a], [x, y], [x + right * a, y]),
        ([far - right * b, y], [far, y], [far, y + down * b]),
        ([far, foot - down * c], [far, foot], [far - right * c, foot]),
        ([x + right * d, foot], [x, foot], [x, foot - down * d]),
    ];
    let mut found = Outline::default();
    for (to, corner, round) in sides {
        found.0.push(if found.0.is_empty() {
            Piece::Move(to)
        } else {
            Piece::Line(to)
        });
        if round != to {
            found.0.push(Piece::Curve(
                between(corner, to, PULL),
                between(corner, round, PULL),
                round,
            ));
        }
    }
    found.0.push(Piece::Close);
    found
}

/// A piece of a ring: Recharts' `Sector`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Sector {
    pub(crate) center: Spot,
    pub(crate) inner: f64,
    pub(crate) outer: f64,
    pub(crate) from: f64,
    pub(crate) to: f64,
    pub(crate) corner: f64,
}

/// `getTangentCircle`: where a round corner leaves the arc and where it meets the straight side,
/// the middle of the corner, and how much of the arc it takes.
struct Tangent {
    center: Spot,
    on_arc: Spot,
    on_side: Spot,
    theta: f64,
}

impl Sector {
    pub(crate) fn outline(&self) -> Option<Outline> {
        if self.outer < self.inner || self.from == self.to {
            return None;
        }
        let corner = self.corner.min((self.outer - self.inner) / 2.);
        let around = (self.from - self.to).abs();
        if corner > 0.
            && around < 360.
            && let Some(outline) = self.rounded(corner)
        {
            return Some(outline);
        }
        Some(self.plain())
    }

    fn plain(&self) -> Outline {
        let Self {
            center,
            inner,
            outer,
            from,
            ..
        } = *self;
        let by = (self.to - from).clamp(-359.999, 359.999);
        let to = from + by;
        let mut found = Outline(vec![Piece::Move(around(center, outer, from))]);
        found.arc(center, outer, from, to);
        if inner > 0. {
            found.line_to(around(center, inner, to));
            found.arc(center, inner, to, from);
        } else {
            found.line_to(center);
        }
        found.0.push(Piece::Close);
        found
    }

    fn tangent(&self, radius: f64, angle: f64, sign: f64, corner: f64, outside: bool) -> Tangent {
        let away = radius + if outside { corner } else { -corner };
        let theta = (corner / away).asin().to_degrees();
        let middle = angle + sign * theta;
        Tangent {
            center: around(self.center, away, middle),
            on_arc: around(self.center, radius, middle),
            on_side: around(self.center, away * theta.to_radians().cos(), angle),
            theta,
        }
    }

    /// `getSectorWithCorner`. None where there is no room for the corners.
    fn rounded(&self, corner: f64) -> Option<Outline> {
        let sign = sign(self.to - self.from);
        let whole = (self.from - self.to).abs();
        let start = self.tangent(self.outer, self.from, sign, corner, false);
        let end = self.tangent(self.outer, self.to, -sign, corner, false);
        if whole - start.theta - end.theta < 0. {
            return None;
        }
        let mut found = Outline(vec![Piece::Move(start.on_side)]);
        found.turn(&start, start.on_side, start.on_arc, corner);
        found.arc(
            self.center,
            self.outer,
            self.from + sign * start.theta,
            self.to - sign * end.theta,
        );
        found.turn(&end, end.on_arc, end.on_side, corner);
        if self.inner > 0. {
            let start = self.tangent(self.inner, self.from, sign, corner, true);
            let end = self.tangent(self.inner, self.to, -sign, corner, true);
            found.line_to(end.on_side);
            found.turn(&end, end.on_side, end.on_arc, corner);
            found.arc(
                self.center,
                self.inner,
                self.to - sign * end.theta,
                self.from + sign * start.theta,
            );
            found.turn(&start, start.on_arc, start.on_side, corner);
        } else {
            found.line_to(self.center);
        }
        found.0.push(Piece::Close);
        Some(found)
    }

    /// `inRangeOfSector`: how far from the center `at` is and at which angle, between the angles of
    /// the sector. None outside of it.
    pub(crate) fn holds(&self, at: Spot) -> Option<(f64, f64)> {
        let radius = distance(at, self.center);
        if radius < self.inner || radius > self.outer || radius == 0. {
            return None;
        }
        let (least, most) = (self.from.min(self.to), self.from.max(self.to));
        let angle = -(at[1] - self.center[1])
            .atan2(at[0] - self.center[0])
            .to_degrees();
        let angle = least + (angle - least).rem_euclid(360.);
        (angle <= most).then_some((radius, angle))
    }
}

impl Outline {
    /// A round corner: the short way around the middle of `tangent`.
    fn turn(&mut self, tangent: &Tangent, from: Spot, to: Spot, radius: f64) {
        let angle = |at: Spot| {
            -(at[1] - tangent.center[1])
                .atan2(at[0] - tangent.center[0])
                .to_degrees()
        };
        let from = angle(from);
        let by = (angle(to) - from + 180.).rem_euclid(360.) - 180.;
        self.arc(tangent.center, radius, from, from + by);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_are_at_round_numbers() {
        assert_eq!(nice_ticks(0., 305., 5, true), [0., 80., 160., 240., 320.]);
        assert_eq!(nice_ticks(0., 1., 5, true), [0., 0.25, 0.5, 0.75, 1.]);
        assert_eq!(nice_ticks(0., 0., 5, true), [0., 1., 2., 3., 4.]);
        assert_eq!(nice_ticks(-207., 214., 5, true).len(), 5);
        assert!(nice_ticks(-207., 214., 5, true).contains(&0.));
        assert_eq!(fixed_ticks(0., 100., 3, true), [0., 50., 100.]);
        assert_eq!(plain_ticks(0., 275., 6), [0., 50., 100., 150., 200., 250.]);
    }

    #[test]
    fn numbers_that_are_no_chart_end() {
        assert!(nice_ticks(0., f64::INFINITY, 5, true).is_empty());
        assert!(nice_ticks(f64::NAN, 1., 5, true).is_empty());
        assert!(!nice_ticks(-1e300, 1e300, 5, true).is_empty());
        assert!(!nice_ticks(1e-300, 2e-300, 5, true).is_empty());
        assert!(plain_ticks(1., f64::INFINITY, 10).is_empty());
    }

    #[test]
    fn a_line_goes_back_the_way_it_came() {
        let spots = [[0., 0.], [10., 5.], [20., -3.], [30., 8.]].map(Some);
        for curve in [
            ChartCurve::Natural,
            ChartCurve::StepAfter,
            ChartCurve::Basis,
        ] {
            let line = curve.through(&spots, false);
            let back = line.back();
            assert!((line.length() - back.length()).abs() < 1e-6);
            assert_eq!(back.back(), line);
            assert!((line.first_part(0.5).length() - line.length() / 2.).abs() < 1e-6);
        }
    }

    #[test]
    fn a_sector_knows_what_is_in_it() {
        let sector = Sector {
            center: [100., 100.],
            inner: 10.,
            outer: 50.,
            from: 90.,
            to: -270.,
            corner: 0.,
        };
        assert!(sector.holds([100., 100.]).is_none());
        assert!(sector.holds([100., 151.]).is_none());
        assert_eq!(sector.holds([130., 100.]), Some((30., 0.)));
        let half = Sector { to: 0., ..sector };
        assert!(half.holds([70., 100.]).is_none());
        assert!(half.holds([120., 80.]).is_some());
    }
}
