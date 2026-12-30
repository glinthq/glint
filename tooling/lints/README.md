# GPUI lints

A [dylint](https://github.com/trailofbits/dylint) library that catches GPUI mistakes in Glint. It is
Zed's `tooling/lints` (Apache-2.0, Copyright Zed Industries, Inc., see `LICENSE-APACHE`), taken at
zed-industries/zed `635c316` and trimmed to five lints.

## Lints

All five are `deny`: a finding fails `scripts/check.sh` and CI's Linux job.

- `notify_in_render`: `cx.notify()` inside `Render::render` or `RenderOnce::render`. Each render
  pass then schedules another one.
- `entity_update_in_render`: `Entity::update` or `WeakEntity::update` inside `render`: state
  changes during the pass that draws it.
- `blocking_io_on_foreground`: a blocking file, process or network call on the main thread (a
  function that takes GPUI's `App`, `Context` or `Window`), outside a closure.
- `owned_string_into_shared`: `"lit".to_string().into()` (or `String::from`, `to_owned`) into
  `SharedString`, `Arc<str>`, `Rc<str>` or `Cow<str>`: two allocations where one is enough.
- `async_block_without_await`: an `async` block that never awaits.

A line that is right as it is gets an allow with a comment that says why; the reviewer checks
those. rustc does not know these lints, so the allow goes through the cfg dylint sets:

```rust
// One stat of the file a restored tab shows, when a window opens.
#[cfg_attr(dylint_lib = "lints", allow(blocking_io_on_foreground))]
fn restore_pane(..) { .. }
```

## What Glint changed

- Zed's `map_lookup_then_insert` and `shared_string_from_str_literal` are left out: style, not
  bugs.
- The pinned nightly is `nightly-2026-11-26` with `clippy_utils` at rust-clippy `a528869`, and
  dylint 6.6.0. Zed's `nightly-2026-03-21` cannot build Glint's dependencies (wasmtime wants
  rustc 1.97) nor its code (it uses library features stabilized later). The newer rustc moved
  `declare_lint!` to `rustc_lint` and renamed `register_late_pass`.
- `async_block_without_await` does not fire on a block passed to GPUI's background executor
  (`cx.background_spawn(async move { .. })`, directly or as the value of a block that clones
  first, or `BackgroundExecutor::spawn`): it takes a future, and blocking work goes there. The
  foreground executor still counts: a future there runs on the main thread.
- `owned_string_into_shared` also knows GPUI's shared string under the crate name
  `gpui_pre_shared_string`, the snapshot Glint builds on.
- The default level is `deny` instead of `warn`.
- A UI test for `notify_in_render`, which Zed's library has none of; the UI test finds the
  fixture's output from Cargo's JSON messages, since newer Cargo no longer keeps it in
  `target/debug/deps`.

## Install

```
cargo install cargo-dylint dylint-link --version 6.6.0 --locked
cd tooling/lints && rustup toolchain install
```

The first run builds the library and checks the workspace a second time with the nightly (under
`target/dylint/`), so it is slow; later runs are cached.

## Run

- With the rest of the checks: `scripts/check.sh` (or `--changed` for the crates touched). Without
  cargo-dylint the step says "lints skipped: cargo-dylint is not installed, nothing was checked".
- By hand: `cargo dylint --all -- --workspace --all-targets` from the repository's root.
- One lint: `tooling/lints/single-lint blocking_io_on_foreground -p glint-app`.
- The lints' own tests: `cd tooling/lints && cargo test`. A changed `.stderr` is in `/tmp` after a
  failing run (`<test>.stage-id.stderr`); copy it over once its diagnostics are right.
