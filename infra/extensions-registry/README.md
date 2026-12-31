# glinthq/extensions

Glint's extension store. Glint reads it at `https://extensions.tryglint.dev/index.json`
(Extensions window, Glint tab). This repository holds what the store publishes, and its CI
builds every archive from source and signs the index.

Its first contents came from `infra/extensions-registry/` in
[Glint's repository](https://github.com/glinthq/glint), which keeps a copy for its tests.

```text
glint/<id>/glint-extension.json   the team's own extensions, in full ("by Glint")
entries/<id>.json                 everyone else's: where the source is
api/                              the crate extensions with code are written with (glint-extension-api)
examples/<id>/                    two extensions with code to start from; checked, never published
withdrawn.json                    what Glint removes, and why
index-state.json                  the last published sequence (written by CI)
.github/workflows/check.yml       on a pull request: the checks and the bot's comment, with no secrets
.github/workflows/publish.yml     on a push to main and once a week: builds what the index lacks, uploads, signs
.github/scripts/components.sh     builds the code of extensions, for check.yml and publish.yml
```

How to write an extension is in Glint's
[docs/EXTENSIONS.md](https://github.com/glinthq/glint/blob/main/docs/EXTENSIONS.md). How to help is in
[CONTRIBUTING.md](CONTRIBUTING.md), and what to do about a dangerous extension in
[SECURITY.md](SECURITY.md).

## Publishing an extension

1. Put your extension in a public GitHub repository: a folder with a `glint-extension.json`
   and the files it names, and a licence file (`LICENSE`, `LICENCE` or `COPYING`).
2. Open a pull request here that adds `entries/<id>.json`, where `<id>` is your extension's
   id:

   ```json
   { "repository": "https://github.com/you/your-extension", "commit": "<the full 40-character SHA>", "path": "" }
   ```

   `path` is the extension's folder in your repository (empty for its top).
3. A new version is a pull request that changes `commit` (and the manifest's `version`).

You never upload an archive or a binary: CI builds the archive from your source at that
commit, every time. There are no accounts and no upload API.

### Who is the publisher

The GitHub owner of the entry's repository. Your manifest's `publisher` must be that name,
in lower case. The registry's own folder, `glint/`, is published by `glint`. Some ids are
reserved for the team: `typescript`, `prettier`, `biome`, `ruff`, `rust-analyzer`, `python`,
`gopls`, `eslint`, and names that pass for well-known extensions or for Glint itself.

### What a pull request is checked for

`check.yml` runs `glint-store check`, the same code Glint uses for manifests. It runs as
it is on main, never a pull request's copy of it (`pull_request_target`), and uses no secret:

- the source is fetched at the commit;
- the manifest passes Glint's checks (unknown fields, ids, versions, paths, checksums, language
  ids), and its id is the entry's file name;
- the id is free, or belongs to the same publisher;
- the version is newer than the published one;
- the `glint` range starts no lower than the first Glint that reads every field the manifest
  uses, so an older Glint refuses it by its range;
- the licence is OSI-approved (its SPDX id), and its file is there;
- every download exists for every system it names and matches the checksum the manifest pins;
- the code, if it has some, builds from its source (below);
- the archive builds: at most 20 MB and 2,000 files, with no links.

The bot then comments the permission sentences Glint will show and what changed since the
published version. Each sentence with a new identity (a new host, package, repository,
program or kind of contribution) is marked **needs review**.

### Extensions with code

An extension with code (a `code` field) is a crate beside its manifest, with its `Cargo.lock`. CI
builds the component with `cargo build --release --locked --target wasm32-wasip2` and the Rust
version pinned in `components.sh`, and puts it into the archive. A `.wasm` file in your repository
is never taken.

Building runs the author's build scripts and macros, so it is kept apart from everything worth
stealing. `check.yml` and `publish.yml` each have these two jobs:

- `code` builds, each extension as a user of its own. It has no secret, and its token can only read
  this public repository;
- the second job (`check`, or `publish` with the store key) takes the components as files. It builds
  no code and runs none: it always gives `glint-store` a `--component`, so an extension whose code
  did not build fails there and says so.

`publish.yml` has a third, `previews` (below), which builds no code either.

`bump.yml` can write to the repository, so it builds no code: an extension of the team's that has
some is bumped by hand.

### Review

The team reviews every pull request (`CODEOWNERS`):

- the first version of an extension: its source and its manifest are read;
- an update: the bot's comment;
- a pull request with a **needs review** mark is merged only with the label
  `permissions-reviewed`, which a maintainer adds after reading the new sentences. Until then
  `check.yml` fails.

## Publishing (CI)

On a push to main, `publish.yml`, with the secret `STORE_KEY` of the environment `store`, which
main alone may use:

- builds the archive of every extension version the published index lacks (deterministic:
  sorted, fixed times, no owners) and uploads it as the release `<id>-<version>`. A version
  is published once and never replaced. Because it builds what the index lacks rather than
  what one push changed, a run that was cancelled while it waited, failed half-way, or is
  run again by hand loses nothing and builds nothing twice. One extension that fails to
  build does not hold the others back; the run goes red at its end and names it;
- writes the index with the sequence in `index-state.json` plus one, and signs it;
- uploads it to the release `index`, and commits the new sequence to `index-state.json`;
- makes `previews.json` for [the website](https://tryglint.dev/extensions/) with `glint-previews`, from
  the archives of all theme and icon packs, and uploads it to the same release: the colors of every theme
  and samples of every pack's icons, as Glint itself draws them. Nothing installs from it, so it is not
  signed, and the job that makes it cannot see the store key. A pack that cannot be drawn makes the run
  red; it is published all the same, and the website shows it without a picture.

The index keeps each extension's five newest versions. `https://extensions.tryglint.dev`
serves the release `index` and the archives (`infra/extensions-worker` in the Glint
repository); it vouches for nothing. Glint takes an index only with the store key's
signature, a sequence no lower than the last one it took, and before its expiry; and an
archive only with the size and SHA-256 the index gives.

## Keeping the index fresh

An index is taken for 30 days after it is published, so a frozen one cannot be served
forever. `publish.yml` also runs every Monday: it builds whatever the index lacks (usually
nothing) and signs the index again with a new sequence and expiry, and commits the
sequence. That commit also keeps the repository active: GitHub turns off a public
repository's scheduled workflows after 60 days without activity.

Runs of `publish.yml` share one concurrency group: they never run at the same time, and each
starts from the sequence the last one committed (or the published index's, when that is
higher).

**If a run fails**, read its log, fix the cause, and run `publish.yml` by hand (Actions →
publish → Run workflow) before the index's 30 days are out: it builds every extension the
index lacks and signs a new index. Past them, every Glint keeps its
installed extensions working but cannot install or update, and says the store's list is out
of date.

A run that stops at "The index published now" because the release `index` has lost its
`index.json` needs the last one back first: a new one would lack every older version. An
upload that broke off can leave the release like that. Every Glint keeps the index that it took
last, on macOS here:

```bash
jq -r .file ~/Library/Application\ Support/Glint/extensions/store.json > index.json
gh release upload index index.json --repo glinthq/extensions
```

## Withdrawing a version

Withdrawal is only for versions that are malicious or dangerous: they steal, destroy, or break
Glint. Nothing else is withdrawn. A maintainer adds the versions, or `"*"` for every one, and
the reason to `withdrawn.json`:

```json
[
  { "id": "some-extension", "versions": ["1.2.0"], "reason": "It sent the person's tokens to a server.", "date": "2026-12-03" }
]
```

The next index carries it. Every Glint acts on it at its next daily check, even with
auto-update off: it moves to a newer version that asks for nothing new, or uninstalls the
extension, and says why in your words. Install never picks a withdrawn version.

## The first switch

Done once, by the owner, by hand:

1. Read and approve the workflows in `.github/workflows/`. They hold the store's signing
   secret and are the root of trust for every install. Then create this repository and push
   this folder to it. Protect it with the rulesets in `.github/rulesets/` (GitHub Free has them
   for a public repository only): Settings → Rules → Rulesets → New ruleset → Import a ruleset,
   one file at a time.
   - `main-history.json`: no one may force-push `main` or delete it. `publish.yml` writes
     `index-state.json` there, and a ruleset cannot except the workflows, so none closes `main`
     to whoever may write to this repository. Only the owner may, and everyone else sends a pull
     request. Nor does a rule ask for signed commits on `main`: GitHub would refuse to merge a
     pull request whose own commits have no signature, even as one commit.
   - `signed-branches.json`: every other branch takes signed commits alone. It keeps a
     checkout made before this repository opened from sending its history here by mistake.
     What a workflow commits goes through GitHub's API, which signs it: `bump.yml` on branches of
     its own, and `publish.yml` on `main`, since a branch that takes `main` in is checked for
     those commits too.

   `CODEOWNERS` names the owner until there is a team. Before anyone else gets write access,
   read "Who may release and merge" in the Glint repository's `docs/OPEN-SOURCE.md`: what is on
   `main` gets the store key.

   Then let `bump.yml` open pull requests: "Allow GitHub Actions to create and approve pull
   requests" (Settings → Actions → General), in the organization's settings first and then in the
   repository's.
2. The store key: `cargo run -p glint-extensions --bin glint-store -- keygen
   ~/.config/glint-release/store.key` in the Glint repository. Its public half goes into
   `glint_extensions::store::PUBLIC_KEY` in a commit; its secret half (the file's text) becomes
   the secret `STORE_KEY` of an environment `store` (Settings → Environments) that admits the
   branch `main` and nothing else. A secret of the whole repository would be there for a workflow
   on any branch.
3. The tools: run the workflow `Store tool` in Glint's repository, which builds `glint-store` and
   `glint-previews` on GitHub's runners and prints their SHA-256. Upload the programs to this
   repository's release `tools` as `glint-store-linux-x86_64` and `glint-previews-linux-x86_64`, and
   write the SHA-256 of the first into `GLINT_STORE_SHA256` in each workflow and that of the second into
   `GLINT_PREVIEWS_SHA256` in `publish.yml`. A newer one goes the same way. Extensions with code need the
   `glint-store` of Glint 0.10.0 or newer: renew it before these workflows first run, since an older one
   does not know `--component`.
4. The worker: deploy `infra/extensions-worker` (`npm run deploy` there) and point
   `extensions.tryglint.dev` at it. It reads a public repository's releases without a token.
