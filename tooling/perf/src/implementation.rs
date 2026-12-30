//! The implementation of this crate, kept in a module of its own as Zed does.
//!
//! Glint's changes to Zed's file: the identifiers say GLINT, not ZED; serde is behind the `cli`
//! feature, so the macro crate builds with no dependency; the standard `HashMap` replaces Zed's
//! `collections`; a run's timings are per iteration; and `compare_perf` reports each test as well
//! as each importance category, marking a change of 10% or more and listing a slowdown of 25% or
//! more first, in bold.

use std::collections::HashMap;
use std::{num::NonZero, time::Duration};

#[cfg(feature = "cli")]
use serde::{Deserialize, Serialize};

pub mod consts {
    //! Preset identifiers and constants, so that the runner and the attribute agree on how
    //! they talk to each other.

    /// The suffix on the test function itself, in a perf build.
    pub const SUF_NORMAL: &str = "__GLINT_PERF_FN";
    /// The suffix on an extra function which prints a test's metadata to stdout.
    pub const SUF_MDATA: &str = "__GLINT_PERF_MDATA";
    /// The environment variable through which the runner passes the iteration count.
    pub const ITER_ENV_VAR: &str = "GLINT_PERF_ITER";
    /// The prefix of every metadata line, to tell it from what the test harness prints.
    pub const MDATA_LINE_PREF: &str = "GLINT_MDATA_";
    /// The version of the metadata a test prints. Raise it on an incompatible change.
    pub const MDATA_VER: u32 = 0;
    /// The weight of a test that names none.
    pub const WEIGHT_DEFAULT: u8 = 50;
    /// How long one process of a test must run before its timing is taken as reliable.
    pub const NOISE_CUTOFF: std::time::Duration = std::time::Duration::from_millis(250);

    /// Name of the iteration count in a test's metadata.
    pub const ITER_COUNT_LINE_NAME: &str = "iter_count";
    /// Name of the weight in a test's metadata.
    pub const WEIGHT_LINE_NAME: &str = "weight";
    /// Name of the importance in a test's metadata.
    pub const IMPORTANCE_LINE_NAME: &str = "importance";
    /// Name of the metadata version.
    pub const VERSION_LINE_NAME: &str = "version";

    /// Where `--json=<name>` saves a run, under the repository's root.
    pub const RUNS_DIR: &str = ".perf-runs";

    /// A change of this much or more, either way, is marked in a comparison.
    pub const MARK_CHANGE: f64 = 0.10;
    /// A slowdown of this much or more is listed first, in bold, in a comparison.
    pub const FLAG_SLOWDOWN: f64 = 0.25;
}

/// How much a test's numbers matter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "cli", derive(Serialize, Deserialize))]
pub enum Importance {
    /// A regression is not accepted without good reason.
    Critical = 4,
    /// A regression gets extra attention.
    Important = 3,
    /// No extra attention, though a regression may still say something.
    #[default]
    Average = 2,
    /// It is unclear whether a regression means anything. The lowest level run by default.
    Iffy = 1,
    /// A regression is likely noise or touches nothing central. Not run by default.
    Fluff = 0,
}

impl std::fmt::Display for Importance {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Importance::Critical => f.write_str("critical"),
            Importance::Important => f.write_str("important"),
            Importance::Average => f.write_str("average"),
            Importance::Iffy => f.write_str("iffy"),
            Importance::Fluff => f.write_str("fluff"),
        }
    }
}

/// Why, or at which step, a test failed.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "cli", derive(Serialize, Deserialize))]
pub enum FailKind {
    /// It failed while the runner found its iteration count.
    Triage,
    /// It failed while it was profiled.
    Profile,
    /// It was built for a newer metadata version.
    VersionMismatch,
    /// Its metadata could not be read.
    BadMetadata,
    /// A filter of this run skipped it.
    Skipped,
}

impl std::fmt::Display for FailKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FailKind::Triage => f.write_str("errored in triage"),
            FailKind::Profile => f.write_str("errored while profiling"),
            FailKind::VersionMismatch => f.write_str("test version mismatch"),
            FailKind::BadMetadata => f.write_str("bad test metadata"),
            FailKind::Skipped => f.write_str("skipped"),
        }
    }
}

/// What a perf test says about itself.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "cli", derive(Serialize, Deserialize))]
pub struct TestMdata {
    /// The metadata version the test was built with. The runner reads every version up to
    /// `MDATA_VER`.
    pub version: u32,
    /// How many iterations one process runs: preset by the test, or found by the runner.
    pub iterations: Option<NonZero<usize>>,
    /// How much the test matters.
    pub importance: Importance,
    /// The test's weight within its importance, for the category summary of a comparison.
    pub weight: u8,
}

/// A test's timings, as hyperfine measured them, per iteration.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "cli", derive(Serialize, Deserialize))]
pub struct Timings {
    /// The mean time of one iteration.
    pub mean: Duration,
    /// The standard deviation of that time.
    pub stddev: Duration,
}

/// The tests of one importance category: name, timings and weight.
type CategoryInfo = HashMap<String, (Timings, u8)>;

/// What one run of the runner found.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "cli", derive(Serialize, Deserialize))]
pub struct Output {
    /// `(test name, metadata, timings)`. When the test succeeded, the metadata is there and
    /// its `iterations` is set.
    tests: Vec<(String, Option<TestMdata>, Result<Timings, FailKind>)>,
}

impl Output {
    /// An empty output, to merge others into.
    #[must_use]
    pub fn blank() -> Self {
        Output { tests: Vec::new() }
    }

    /// Records a test that was profiled.
    pub fn success(
        &mut self,
        name: impl AsRef<str>,
        mut mdata: TestMdata,
        iters: NonZero<usize>,
        timings: Timings,
    ) {
        mdata.iterations = Some(iters);
        self.tests
            .push((name.as_ref().to_string(), Some(mdata), Ok(timings)));
    }

    /// Records a test that failed, with the iteration count it was tried with, if any.
    pub fn failure(
        &mut self,
        name: impl AsRef<str>,
        mut mdata: Option<TestMdata>,
        attempted_iters: Option<NonZero<usize>>,
        kind: FailKind,
    ) {
        if let Some(ref mut mdata) = mdata {
            mdata.iterations = attempted_iters;
        }
        self.tests
            .push((name.as_ref().to_string(), mdata, Err(kind)));
    }

    /// Whether no test ran.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tests.is_empty()
    }

    /// Sorts the tests in the order they are printed: by importance, then weight, the most
    /// important first; tests without metadata last; then by name.
    pub fn sort(&mut self) {
        self.tests.sort_by(|a, b| match (&a.1, &b.1) {
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (Some(a_mdata), Some(b_mdata)) => b_mdata
                .importance
                .cmp(&a_mdata.importance)
                .then(b_mdata.weight.cmp(&a_mdata.weight))
                .then(a.0.cmp(&b.0)),
            (None, None) => a.0.cmp(&b.0),
        });
    }

    /// Appends the tests of `other`, their names prefixed with `pref_other::`.
    pub fn merge<'a>(&mut self, other: Self, pref_other: impl Into<Option<&'a str>>) {
        let pref = pref_other
            .into()
            .map(|pref| format!("{pref}::"))
            .unwrap_or_default();
        self.tests.extend(
            other
                .tests
                .into_iter()
                .map(|(name, md, tm)| (pref.clone() + &name, md, tm)),
        );
    }

    /// The tests that succeeded, by name: their importance, weight and timings.
    fn succeeded(&self) -> impl Iterator<Item = (&str, &TestMdata, Timings)> {
        self.tests.iter().filter_map(|(name, mdata, timings)| {
            Some((name.as_str(), mdata.as_ref()?, *timings.as_ref().ok()?))
        })
    }

    /// Compares `self`, the new run, with `baseline`: each test that both ran, and each
    /// importance category.
    #[must_use]
    pub fn compare_perf(self, baseline: Self) -> PerfReport {
        let old: HashMap<&str, Timings> = baseline
            .succeeded()
            .map(|(name, _, timings)| (name, timings))
            .collect();
        let mut tests: Vec<TestDelta> = self
            .succeeded()
            .filter_map(|(name, _, new)| {
                let old = *old.get(name)?;
                Some(TestDelta {
                    name: name.to_owned(),
                    old: old.mean,
                    new: new.mean,
                    change: change(old.mean, new.mean),
                })
            })
            .collect();
        // The worst slowdown first, so a flagged one leads the table.
        tests.sort_by(|a, b| b.change.total_cmp(&a.change).then(a.name.cmp(&b.name)));
        let only_new = self
            .succeeded()
            .filter(|(name, ..)| !old.contains_key(name))
            .map(|(name, ..)| name.to_owned())
            .collect();
        // A test the old run timed and this one did not: it failed, or it is gone.
        let new_names: HashMap<&str, &Result<Timings, FailKind>> = self
            .tests
            .iter()
            .map(|(name, _, timings)| (name.as_str(), timings))
            .collect();
        let mut lost: Vec<(String, Duration, String)> = baseline
            .succeeded()
            .filter_map(|(name, _, timings)| {
                let why = match new_names.get(name) {
                    Some(Ok(_)) => return None,
                    Some(Err(kind)) => format!("failed: {kind}"),
                    None => "not in this run".to_owned(),
                };
                Some((name.to_owned(), timings.mean, why))
            })
            .collect();
        lost.sort();

        let self_categories = self.collapse();
        let mut other_categories = baseline.collapse();
        let deltas = self_categories
            .into_iter()
            .filter_map(|(cat, self_data)| {
                // Only categories where both runs have data.
                let mut other_data = other_categories.remove(&cat)?;
                let mut max = f64::MIN;
                let mut min = f64::MAX;
                let mut numerator = 0.;
                let mut denominator = 0;
                for (name, (s_timings, weight)) in self_data {
                    let Some((o_timings, _)) = other_data.remove(&name) else {
                        continue;
                    };
                    let shift = change(o_timings.mean, s_timings.mean);
                    max = max.max(shift);
                    min = min.min(shift);
                    numerator += shift * f64::from(weight);
                    denominator += u32::from(weight);
                }
                (denominator > 0).then(|| {
                    let mean = numerator / f64::from(denominator);
                    (cat, PerfDelta { max, mean, min })
                })
            })
            .collect();

        PerfReport {
            tests,
            only_new,
            lost,
            deltas,
        }
    }

    /// The succeeded tests by importance category.
    fn collapse(&self) -> HashMap<Importance, CategoryInfo> {
        let mut categories = HashMap::<Importance, CategoryInfo>::default();
        for (name, mdata, timings) in self.succeeded() {
            categories
                .entry(mdata.importance)
                .or_default()
                .insert(name.to_owned(), (timings, mdata.weight));
        }
        categories
    }
}

/// How much slower `new` is than `old`, as a fraction: 0.25 is 25% slower, -0.2 is 20% faster.
fn change(old: Duration, new: Duration) -> f64 {
    let old = old.as_secs_f64();
    if old == 0. {
        return 0.;
    }
    new.as_secs_f64() / old - 1.
}

/// Milliseconds, for the tables.
fn ms(time: Duration) -> f64 {
    time.as_secs_f64() * 1000.
}

impl std::fmt::Display for Output {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.tests.is_empty() {
            return Ok(());
        }
        let mut sorted = self.clone();
        sorted.sort();
        writeln!(
            f,
            "| Test | Mean [ms] | ± [ms] | Runs | Importance (weight) |"
        )?;
        writeln!(f, "|:---|---:|---:|---:|---:|")?;
        for (name, metadata, timings) in &sorted.tests {
            match (metadata, timings) {
                (Some(metadata), Ok(timings)) => writeln!(
                    f,
                    "| {} | {:.3} | {:.3} | {} | {} ({}) |",
                    name,
                    ms(timings.mean),
                    ms(timings.stddev),
                    metadata
                        .iterations
                        .map_or_else(|| "N/A".to_owned(), |i| i.to_string()),
                    metadata.importance,
                    metadata.weight,
                )?,
                (Some(metadata), Err(err)) => writeln!(
                    f,
                    "| ({}) {} | N/A | N/A | {} | {} ({}) |",
                    err,
                    name,
                    metadata
                        .iterations
                        .map_or_else(|| "N/A".to_owned(), |i| i.to_string()),
                    metadata.importance,
                    metadata.weight
                )?,
                (None, Err(err)) => writeln!(f, "| ({err}) {name} | N/A | N/A | N/A | N/A |")?,
                (None, Ok(_)) => writeln!(f, "| {name} | N/A | N/A | N/A | N/A |")?,
            }
        }
        Ok(())
    }
}

/// One test's change between two runs.
struct TestDelta {
    /// The test's name, prefixed with its test binary.
    name: String,
    /// Its mean time per iteration in the old run.
    old: Duration,
    /// Its mean time per iteration in the new run.
    new: Duration,
    /// How much slower it got, as a fraction (see [`change`]).
    change: f64,
}

/// The change in one importance category between two runs.
struct PerfDelta {
    /// The largest slowdown (or smallest speedup).
    max: f64,
    /// The weighted mean change.
    mean: f64,
    /// The largest speedup (or smallest slowdown).
    min: f64,
}

/// A comparison of two runs: each test, then each importance category.
pub struct PerfReport {
    /// The tests both runs have, the worst slowdown first.
    tests: Vec<TestDelta>,
    /// Tests only the new run has.
    only_new: Vec<String>,
    /// Tests the old run timed and the new one did not: name, old time, why.
    lost: Vec<(String, Duration, String)>,
    /// The change per importance category.
    deltas: HashMap<Importance, PerfDelta>,
}

/// A change as text: "+12.3% slower" or "−4.0% faster", with ⚠ when it is
/// `consts::MARK_CHANGE` or more either way.
fn describe(change: f64) -> String {
    if change.abs() < 0.0005 {
        return "±0.0%".to_owned();
    }
    let word = if change > 0. { "slower" } else { "faster" };
    let sign = if change > 0. { "+" } else { "−" };
    let mark = if change.abs() >= consts::MARK_CHANGE {
        " ⚠"
    } else {
        ""
    };
    format!("{sign}{:.1}% {word}{mark}", change.abs() * 100.)
}

impl std::fmt::Display for PerfReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.tests.is_empty() && self.lost.is_empty() {
            return write!(f, "(no matching tests)");
        }
        writeln!(f, "| Test | Before [ms] | After [ms] | Change |")?;
        writeln!(f, "|:---|---:|---:|---:|")?;
        // First what could not be timed this time: a number that is missing is news too.
        for (name, old, why) in &self.lost {
            writeln!(
                f,
                "| **{name}** | **{:.3}** | **—** | **{why}** |",
                ms(*old)
            )?;
        }
        for test in &self.tests {
            let row = format!(
                "{} | {:.3} | {:.3} | {}",
                test.name,
                ms(test.old),
                ms(test.new),
                describe(test.change)
            );
            if test.change >= consts::FLAG_SLOWDOWN {
                // Bold each cell: Markdown does not bold a whole row.
                let bold: Vec<String> =
                    row.split(" | ").map(|cell| format!("**{cell}**")).collect();
                writeln!(f, "| {} |", bold.join(" | "))?;
            } else {
                writeln!(f, "| {row} |")?;
            }
        }
        for name in &self.only_new {
            writeln!(f, "| {name} | — | — | new |")?;
        }

        let mut sorted = self.deltas.iter().collect::<Vec<_>>();
        sorted.sort_by(|a, b| b.0.cmp(a.0));
        writeln!(f)?;
        writeln!(f, "| Category | Worst | Mean | Best |")?;
        write!(f, "|:---|---:|---:|---:|")?;
        for (cat, delta) in sorted {
            write!(
                f,
                "\n| {cat} | {} | {} | {} |",
                describe(delta.max),
                describe(delta.mean),
                describe(delta.min)
            )?;
        }
        Ok(())
    }
}
