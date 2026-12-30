# Perf runner

Glint's runner for `#[perf]` tests: `cargo perf-test` and `cargo perf-compare`
(`.cargo/config.toml`). It is Zed's `tooling/perf` (Apache-2.0, Copyright Zed Industries, Inc., see
`LICENSE-APACHE`), taken at zed-industries/zed `7adfdad`, with the `#[perf]` attribute from Zed's
`crates/util_macros` in `crates/glint-perf-macros`. How to use it: docs/ARCHITECTURE.md, "Measuring
speed".

It stays out of Glint's workspace, as `tooling/lints` does: the `cargo perf-test` runner builds
it on its own (`tooling/perf/target`, git-ignored), and no part of a release links it.
glint-perf-macros uses its library without the `cli` feature, which has no dependencies.

## What Glint changed

- The names Zed's runner and macro share say `GLINT_`, not `ZED_` (`GLINT_PERF_ITER`, the
  `__GLINT_PERF_FN` suffix).
- serde is behind the `cli` feature, and the standard `HashMap` replaces Zed's `collections`.
- A saved run is `.perf-runs/<name>.<package>--<test binary>.json`: two test binaries of one
  name in two crates (glint-editor's and glint-tools's `perf`) do not overwrite each other, and
  a comparison matches the whole name.
- hyperfine runs the test binary without a shell, and its timings come from its JSON export
  (hyperfine 1 and 2); the table shows the mean and ± of one iteration.
- `cargo perf-compare` prints each test both runs have, the worst slowdown first, marking a
  change of 10% or more (⚠) and putting a slowdown of 25% or more in bold, before Zed's summary
  per importance.
