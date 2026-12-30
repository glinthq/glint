<!-- The title becomes the subject of the commit on main: `feat(git): a file's history` (CONTRIBUTING.md). -->

## What changes

<!-- One or two sentences, from the user's side. -->

## Spec and criteria

<!-- The acceptance criteria this covers, each with its test, or the issue that has them. For a small change: why it needs none. -->

## How it was checked

- [ ] `scripts/check.sh` (or the crates touched: `cargo nextest run -p …`, `cargo clippy -p … -- -D warnings`, `cargo fmt --all`)
- [ ] New strings have their Russian (`crates/glint-l10n/src/ru/`)
- [ ] For UI: glint-shot scenes in dark and light (or "only Windows here, please render")
