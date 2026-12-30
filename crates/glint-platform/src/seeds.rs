//! Seeds for random tests that do not run on GPUI's scheduler.
//!
//! A random test plays a random sequence of steps against the code and against a plain
//! model of the same behavior, and compares them after every step. [`run`] plays it once
//! per seed and, when one fails, prints the seed and the command that replays it. It
//! reads the same variables as `#[gpui::test(iterations = N)]`, so one rule holds for
//! every random test in Glint:
//!
//! - `SEED=n` runs seeds `n .. n + iterations` (the first is the one that failed);
//! - `ITERATIONS=k` runs `k` seeds instead of the test's own count (the full
//!   `scripts/check.sh` sets 100).
//!
//! [`Rng`] is a small generator with the same sequence on every system, so a seed found
//! on CI replays on a Mac.
//!
//! This file uses the standard library only, so the tests of a crate that does not
//! depend on glint-platform can include it by its path
//! (`#[path = "../../glint-platform/src/seeds.rs"] mod seeds;`). Its own tests are in
//! `crates/glint-platform/tests/seeds.rs`, so a file that includes it does not run them
//! again.

use std::panic::{self, AssertUnwindSafe};

/// How many seeds a random test runs unless `ITERATIONS` says otherwise: enough to be
/// worth running on every change, few enough for the end-of-turn check to stay quick.
pub const DEFAULT_ITERATIONS: u64 = 20;

/// The seeds to run: `SEED .. SEED + n` with `SEED` set, else `0 .. n`, where `n` is
/// `ITERATIONS` when set, else `iterations`. As `gpui::seeds::calculate_seeds`, so
/// both kinds of random test read the variables the same way.
pub fn seeds(iterations: u64) -> std::ops::Range<u64> {
    let iterations = env_number("ITERATIONS").unwrap_or(iterations);
    let start = env_number("SEED").unwrap_or(0);
    start..start.saturating_add(iterations)
}

/// A variable's value as a number; a value that is not one stops the test with a
/// message rather than run seeds the person did not ask for.
fn env_number(name: &str) -> Option<u64> {
    let value = std::env::var(name).ok()?;
    match value.trim().parse() {
        Ok(number) => Some(number),
        Err(_) => panic!("{name}={value} is not a whole number"),
    }
}

/// Runs `test` once for each of [`seeds`]`(iterations)`, with an [`Rng`] made from the
/// seed. When a run panics, prints the seed and how to replay it
/// (`SEED=<seed> cargo test -p <package> <test>`), then goes on panicking.
pub fn run(package: &str, test: &str, iterations: u64, mut body: impl FnMut(&mut Rng)) {
    for seed in seeds(iterations) {
        let mut rng = Rng::new(seed);
        if let Err(error) = panic::catch_unwind(AssertUnwindSafe(|| body(&mut rng))) {
            eprintln!("failing seed: {seed}");
            eprintln!("replay it with: SEED={seed} cargo test -p {package} {test}");
            panic::resume_unwind(error);
        }
    }
}

/// A seeded pseudo-random generator (SplitMix64): the same numbers for the same seed on
/// every system and every build.
#[derive(Clone, Debug)]
pub struct Rng {
    state: u64,
}

impl Rng {
    /// A generator for `seed`.
    pub fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    /// The next 64 random bits.
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number in `0..bound` (0 when `bound` is 0).
    pub fn below(&mut self, bound: usize) -> usize {
        if bound == 0 {
            return 0;
        }
        // The remainder is below `bound`, which is a `usize`.
        #[allow(clippy::cast_possible_truncation)]
        let below = (self.next_u64() % bound as u64) as usize;
        below
    }

    /// A number in `range` (its start when it is empty).
    pub fn in_range(&mut self, range: std::ops::Range<usize>) -> usize {
        range.start + self.below(range.end.saturating_sub(range.start))
    }

    /// True `percent` times in a hundred.
    pub fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    /// One of `items` (`None` when there are none).
    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> Option<&'a T> {
        items.get(self.below(items.len()))
    }

    /// An index into `weights`, each chosen in proportion to its weight.
    pub fn weighted(&mut self, weights: &[usize]) -> usize {
        let total: usize = weights.iter().sum();
        let mut at = self.below(total);
        for (index, &weight) in weights.iter().enumerate() {
            if at < weight {
                return index;
            }
            at -= weight;
        }
        weights.len().saturating_sub(1)
    }
}
