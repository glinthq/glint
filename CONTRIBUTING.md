# Contributing to Glint

Thank you for looking. Glint is early and moves fast, so a short conversation first saves
work: open an issue (or comment on one) before a large change, and say what you plan.

## Building

Glint builds with the Rust version pinned in `rust-toolchain.toml`; `rustup` installs it on
the first build. What each system needs besides Rust is in the README, "Install".

```bash
cargo run -p glint-app -- /path/to/project
```

## Checking a change

`scripts/check.sh` is what CI runs: rustfmt, Clippy with `-D warnings`, every crate's tests,
the site's and the workers' tests. Besides Rust it needs Node (the version in `site/.nvmrc`),
Python 3 with `fonttools` and `brotli` for the site's tests (`site/README.md`), and Chrome.
Run it as your own user, not as root: a few tests check what happens when a file cannot be
removed, and root can remove anything. While you work, check one crate:

```bash
cargo install cargo-nextest --version 0.9.154 --locked   # once
cargo nextest run -p <crate>
cargo clippy -p <crate> --all-targets -- -D warnings
cargo fmt --all
```

The tests need [cargo-nextest](https://nexte.st), which gives each of them a process of its own;
under plain `cargo test` some fail. A few that fail now and then for a reason not found yet are left
out of every run, and `.config/nextest.toml` says which and why.

A pull request that changes what a crate reads runs `.github/workflows/ci.yml` on GitHub's runners:
format, Clippy and the tests on Linux, the tests on Windows and macOS. A change to the site,
`infra/` or `scripts/` runs `.github/workflows/tools.yml`, and a change to documents alone runs
neither. The title is checked every time. When you are not a maintainer, the runs wait until one
approves them.

UI is checked with screenshots rendered headlessly on macOS or Linux
(`cargo run -p glint-shot -- <dir> [scene-prefix]`). On Linux with no graphics
card, install Mesa's software Vulkan driver first (`mesa-vulkan-drivers` on Debian and Ubuntu). If you have only
Windows, say so in the pull request and a maintainer renders them.

## How work is done here

The working agreement is in [AGENTS.md](AGENTS.md) and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md);
it applies to people and coding agents alike. In short:

- **Acceptance criteria first for anything non-trivial**, each with the test that checks it, in the
  issue or the pull request. `.claude/skills/spec/TEMPLATE.md` is a form for them.
- **A test first,** then the code.
- **The rules that review checks**, among them: crates without a UI never depend on GPUI;
  everything a user can do is a command with a stable id, and every behavior a settings key;
  what differs between systems is a value (`glint_platform::Platform`), not `cfg`; programs
  start through `glint_platform::process::Spawn`; no `unwrap()` or panic on a path a user can
  reach; no tokio.
- **New user-facing strings** (palette commands, menu items, `tr!`) come with their Russian
  in the same change; the failing test names the table in `crates/glint-l10n/src/ru/`.
- **Look and behavior** follow [docs/DESIGN.md](docs/DESIGN.md). When in doubt, do what
  VS Code does.
- Zed's editor crates are GPL: read them for ideas, never copy them.

## Commits and pull requests

- Commit messages follow [Conventional Commits](https://www.conventionalcommits.org): a type, the part
  of Glint in brackets when one word names it, and what changed, in plain words. For example
  `feat(git): a file's history`, `fix(chat): a draft outlives a restart`, `docs: how to build on Linux`.
  The types are `feat`, `fix`, `docs`, `refactor`, `perf`, `test`, `style`, `build`, `ci`, `chore` and
  `revert`, and a `!` before the colon says that something people use stops working as it did. What
  changed begins with a small letter, a name too (`fix(windows): paths`), and ends without a full stop.
- A pull request lands as one commit with its title as the subject, so its title reads the same way, in 92
  characters at most. A check on GitHub says when it does not.
- A commit has one author: no `Co-Authored-By`, no line that credits a tool and no link to a chat with one.
- `scripts/commitlint.sh --install`, once in a clone, has every message checked before its commit is made.
  Without an argument the script checks the commits that a branch already has.
- Commits, comments and documents are in English. Comments say why, in full sentences. Docs are
  plain English.
- Test data, scenes and screenshots hold made-up names: no real person, account, home folder or
  other project of yours. Anyone can read what you push, and it stays readable. A check looks for
  addresses at mail services, home folders and files that hold accounts, in the pull request's text too.
- Keep a pull request to one change. Say which criteria it covers, and how you checked it.
- Do not run a blanket `cargo update`: dependency versions are pinned on purpose. `vendor/`
  holds patched GPUI (see `vendor/README.md`).

## Licence

Glint is licensed under the [Apache License 2.0](LICENSE). By sending a contribution you agree
that it is licensed under the same terms (section 5 of the licence), with no further terms.

## Security

Please do not report a vulnerability in an issue. See [SECURITY.md](SECURITY.md).

## Conduct

Everyone here follows the [Code of Conduct](CODE_OF_CONDUCT.md).
