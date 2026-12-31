# Releasing Glint and updating it

Glint updates itself on macOS, Windows and Linux: a released copy looks for a newer
version, downloads it, checks that it is ours and takes its place. This is how a
release is made and what happens on the other side. Code: `crates/glint-update` (feed, download,
signature, install, publishing) and `crates/glint-base/src/updater.rs` (schedule
and UI).

## What a release is

Static files on any HTTPS host (GitHub Releases by default; object storage or a plain
web server work the same — nothing runs on the server):

| File | For |
|---|---|
| `latest.json` | the **feed**: the newest version and, per platform, its archive |
| `Glint-<version>-macos-universal.tar.gz` | what a running Glint downloads and installs on a Mac (`Glint.app`) |
| `Glint-<version>-linux-x86_64.tar.gz` | the same on Linux (the `glint.app` folder); also what `install.sh` unpacks the first time |
| `Glint-<version>-windows-x86_64.tar.gz` | the same on Windows (the `Glint` folder) |
| `Glint-<version>.dmg` | what a person downloads the first time on a Mac |
| `Glint-<version>-windows-x86_64-setup.exe` | what a person downloads the first time on Windows |
| `Glint-<version>-<system>-symbols.tar.gz` | what a crash report or a profile of that version is read with |
| `SHA256SUMS`, `CHANGELOG.md` | what the website says about the release: the files' checksums, and its release notes |

```json
{
  "version": "0.2.0",
  "notes_url": "https://example.com/glint/0.2.0",
  "platforms": {
    "macos-aarch64": {
      "url": "Glint-0.2.0-macos-aarch64.tar.gz",
      "size": 18734211,
      "sha256": "9f2c…",
      "signature": "base64…"
    }
  }
}
```

`url` is absolute or relative to the feed. Platforms are `<os>-<arch>` as Rust
names them (`macos-aarch64`, `macos-x86_64`, `linux-x86_64`, `windows-x86_64`). Each
system is built on a machine of its own. The workflow signs each archive on GitHub's runner
with `glint-release publish`, one platform at a time into one `latest.json`
(`infra/ci/sign-release.sh`). A release by hand signs on each machine instead, and
`glint-release merge` joins those machines' feeds, checking every signature on the way.

**Trust is in the release key, not in the host.** Every platform entry carries an
Ed25519 signature over the version, the platform, the archive's size and SHA-256,
and the notes link. The app has the public key compiled in and refuses a feed or
an archive the key did not sign: an old archive offered as a new version, another
platform's archive, different bytes, a changed notes link. The feed and the
archive come over https only (plain http is accepted from `127.0.0.1` alone, for
testing).

## Once: the release key

```bash
cargo run --release -p glint-update --bin glint-release -- keygen ~/.config/glint-release/release.key
```

It prints the public key. The file is the secret half: **back it up and keep it
private**. If it is lost, no installed Glint can ever accept an update again
(people would have to download a new build by hand); if it leaks, whoever has it
and your host can ship code to every user. The tool never overwrites a key.

### Changing the release key

When the key may have leaked (or to retire it), installed copies still trust only the old key, so the change
takes one bridge release:

1. Make the next key on a clean machine (`glint-release keygen <file>`), print its public half
   (`glint-release public-key <file>`), back the file up offline.
2. Set the repository variable `GLINT_NEXT_PUBLIC_KEY` to that public half and make a release as
   usual, all platforms from the workflow: its build jobs never hold a key. It is signed with the
   old key, which installed copies accept, and carries the next key: from this version on a copy
   trusts only the next key.
3. Publish it and let copies update; keep it the latest release for a while, because a copy that skips it
   cannot accept anything signed with the next key.
4. Put the next key into the `GLINT_RELEASE_KEY` secret, delete the `GLINT_NEXT_PUBLIC_KEY` variable, and
   destroy every copy of the old key. The release after the bridge is signed with the next key.

The build scripts check that the variable is a public key; a build that carried a broken key would never
update again.

## Where releases live

Anywhere that serves static files over https. Two setups are wired up:

- **On our own domain** (what Glint uses): the feed is
  `https://dl.tryglint.dev/<random>/latest.json` and the archive sits beside it. The
  random part of the path dates from when Glint was shared privately; it hides nothing now
  that the releases are public, and it stays because every installed copy has that URL
  compiled in. Only the release key's signature makes an update trustworthy. The URL is
  saved once in `~/.config/glint-release/update-url`, next to the release key, and every
  build reads it from there, because every build must carry the same feed URL. Behind
  `dl.tryglint.dev` is a Cloudflare Worker, [`infra/update-worker`](../infra/update-worker/README.md),
  that serves the files of `glinthq/glint`'s GitHub releases. The host behind
  `dl.tryglint.dev` can change at any time without breaking a build.
- **GitHub Releases** directly (below).

The worker needs no token: it reads a release's files at their public addresses, and never asks
GitHub's API, which answers only 60 times an hour per address without one. A move of the feed to
GitHub Releases is a separate decision: a build that reads the new URL has to be out, and
installed, before the old one may go.

The first download is on the website, tryglint.dev. Its server reads the release from the
same worker while it runs: `/release.json` names each system's file, its size and its
SHA-256 (from the release's `SHA256SUMS`), and `/changelog.md` is the release's
`CHANGELOG.md`, which the site shows as its release notes. The site's button labels itself
for the visitor's system and points at `https://dl.tryglint.dev/download/<system>`
(`mac`, `windows`), which the worker answers from the newest published release. Linux is
installed with `install.sh` from the site, which fetches `/download/linux`.

### GitHub Releases

Each version is a GitHub release `v<version>` of a **public** repository, with the
archive, the disk image and `latest.json` attached. The app reads the feed at

```
https://github.com/<owner>/<repo>/releases/latest/download/latest.json
```

which GitHub redirects to the newest release marked *Latest*, and each archive at
its own tagged address (`…/releases/download/v0.2.0/Glint-0.2.0-macos-aarch64.tar.gz`),
so a copy that read the feed just before the next release still finds its file.

- **Cost and limits.** Releases are free. Each file must be under 2 GiB and a release
  holds up to 1000 files; GitHub sets no limit on the total size of a release or on
  download bandwidth, and none on the number of releases. Its acceptable-use policy
  reserves throttling for bandwidth far beyond similar projects; an hourly fetch of a
  few hundred bytes per installed copy and one archive per version is ordinary.
- **The repository must be public.** Files of a private repository's releases are
  only served to people signed in with access to it, so installed copies could not
  fetch them. The source can stay private: publish from a separate public
  repository that only holds releases.
- The app downloads through these links, not the GitHub API, so the API's rate limit
  for anonymous requests (60 an hour per address) does not apply.
- The repository name is part of the feed URL compiled into every build: once a
  build is out, renaming or deleting the repository strands it. GitHub redirects a
  renamed repository's old URLs, but only until another repository takes the name.

## Each release

The short way is the workflow, `.github/workflows/release.yml`. Only the owner can push a release
tag (docs/OPEN-SOURCE.md, "Who may release and merge").

1. Set the version: `[workspace.package] version` in `Cargo.toml`, write its section in
   `CHANGELOG.md` (see [Release notes](#release-notes)), commit, and push. Read the landing page
   (`site/content/en.json`) against that section: a part of Glint that was renamed or removed is
   renamed or removed there too, in every language, and its old name goes into `RETIRED` in
   `site/test/test_pages.py`.
2. Tag that commit `v<version>` and push the tag:

   ```bash
   git tag v0.2.0 && git push origin v0.2.0
   ```

   The workflow builds each platform on a runner of GitHub's, with the feed's address and the public
   key compiled in and no release key:
   - Linux in an Ubuntu 22.04 container, and it checks that the binary needs no glibc newer than
     2.35;
   - Windows, with its installer;
   - macOS, universal and signed ad hoc, with its disk image.

   Then a short job builds `glint-release` from the tag, signs the archives with the release key,
   writes the feed, checks it against the files (`glint-release verify`), adds `SHA256SUMS` and
   `CHANGELOG.md`, and leaves everything in a **draft** release `v<version>`. A tag that is not the
   workspace's version stops it at once. A build that fails before the draft exists is fixed in a new
   commit, and the unpublished tag moves to it (`git tag -f -a v0.2.0 -m "Glint 0.2.0"`, then
   `git push --force origin refs/tags/v0.2.0`).
   The forced push starts the workflow as a push of a new tag does, so look first with
   `gh run list --repo glinthq/glint --workflow release.yml`, and start it with
   `gh workflow run release.yml --repo glinthq/glint --ref v0.2.0` only when no run began: a second
   run waits behind the first and builds everything again. Never move a tag whose release was
   published.
3. Look at the draft, try the files, then publish it. This is the moment installed
   copies start to update:

   ```bash
   gh release edit v0.2.0 --repo glinthq/glint --draft=false --latest
   ```

4. Ask the published feed what an installed copy will get (step 4 below), and point
   the website at the release (step 5 below).

The workflow needs a secret of the environment `release`, which only a tag `v*` may use, and a
variable of the repository (Settings → Environments, and Settings → Secrets and variables →
Actions), set once:

```bash
gh secret set GLINT_RELEASE_KEY --env release --repo glinthq/glint < ~/.config/glint-release/release.key
gh variable set GLINT_UPDATE_URL --repo glinthq/glint < ~/.config/glint-release/update-url
```

Run them as an account that administers the repository. `HTTP 404` means the account `gh` is using
cannot administer the repository, or that it has no environment `release` yet: `gh auth status`
shows which account is active, `gh auth switch --user <account>` changes it, and
`gh secret list --env release --repo glinthq/glint` and `gh variable list --repo glinthq/glint` show
the two names once they are set.

| Name | |
|---|---|
| `GLINT_RELEASE_KEY` | the secret: the contents of the release key file. Only `prepare` and `publish` get it, and whoever can push a tag `v*` can sign an update with it, so only the owner can |
| `GLINT_UPDATE_URL` | the variable: the address `latest.json` is served at. Every build carries it, so it is no secret |

The key signs what the build jobs built. A dependency that someone else took over could get its
build signed. The key itself is out of its reach, unless it is one of the packages (some 50) that
`glint-release` is built from: the two jobs that get the key build that program from the tag and
nothing else, and no job that builds Glint gets it.

A release by hand, without the workflow, is still the scripts with the key on each
machine: `scripts/release-macos.sh` on a Mac (where a Developer ID and notarization also
live), `scripts/release-linux.sh` on Ubuntu 22.04 and `scripts/release-windows.ps1` on
Windows, each writing its platforms into `dist/latest.json` and checking the archives
the feed names.

What it costs: nothing. GitHub's standard runners are free for a public repository.

### Nothing of the build machine in the app

A panic message names the source file it comes from, so a compiled dependency carries its full path:
the home folder of whoever built it (`/Users/<name>/.cargo/registry/…`) and the checkout. The
release scripts pass `--remap-path-prefix` for the cargo home, the rustup home and the checkout, so
those read `/cargo/…`, `/rustup/…` and `/glint/…`; the macOS and Linux scripts then stop if the
executable still names the home folder.

Commits are signed with the repository's own identity (`git config --local user.name`
and `user.email` in the main checkout), not the machine's global one.

### By hand

Each system has a script that does what its job in the workflow does, on a machine of
that system: `scripts/release-macos.sh`, `scripts/release-linux.sh`,
`scripts/release-windows.ps1`. All three read `GLINT_UPDATE_URL` (or the saved
`~/.config/glint-release/update-url`), `GLINT_RELEASE_KEY`, `GLINT_NOTES_URL` and
`GLINT_DIST`, and write their platforms into `dist/latest.json`, leaving the platforms
already there. Run on separate machines, they leave separate feeds: join them with
`glint-release merge --public-key <key> --out latest.json <feed>…`.

On a Mac:

1. Set the version: `[workspace.package] version` in `Cargo.toml`, write its section in
   `CHANGELOG.md`, and commit.
2. Build, pack, sign:

   ```bash
   scripts/release-macos.sh                                  # the saved feed URL on dl.tryglint.dev
   GLINT_GITHUB_REPO=glinthq/glint scripts/release-macos.sh  # or GitHub Releases
   ```

   | Variable | |
   |---|---|
   | `GLINT_GITHUB_REPO` | `owner/name` of the public repository the release goes to. Sets the feed URL above, the tagged archive URL and the notes link (the release's page) |
   | `GLINT_UPDATE_URL` | for another host: where `latest.json` will be served (required without `GLINT_GITHUB_REPO`). Compiled into the app, so it must stay valid for every build already out there |
   | `GLINT_UNIVERSAL` | `1` (default): one app for Apple Silicon and Intel (`lipo`), listed in the feed for both; `0`: this Mac's architecture only |
   | `GLINT_RELEASE_KEY` | the key file (default `~/.config/glint-release/release.key`) |
   | `GLINT_NOTES_URL` | an https page about this version; "Release Notes" opens it when the bundle carries no `CHANGELOG.md` (the app shows that file itself) |
   | `GLINT_CODESIGN_IDENTITY` | `Developer ID Application: …`; without it the app is signed ad hoc |
   | `GLINT_NOTARY_PROFILE` | a `xcrun notarytool store-credentials` profile; notarizes and staples the app and the disk image |
   | `GLINT_DIST` | output folder (default `dist/`) |

   The script builds `Glint` for both architectures with the feed URL and the public
   key compiled in, joins them with `lipo`, assembles `target/bundle/Glint.app`
   (`crates/glint-app/bundle/Info.plist`, the icon), signs it, packs
   `Glint-<version>-macos-universal.tar.gz` and `Glint-<version>.dmg`, writes both
   platforms into `dist/latest.json` and checks the result (`glint-release verify`).
3. Publish. On GitHub (`glinthq/glint`, behind `dl.tryglint.dev`), as a draft first, so the feed becomes *Latest* only with its files
   beside it (the script prints these commands with the names filled in; the tag's
   commit must be pushed). The website reads the checksums and the release notes from the release:

   ```bash
   (cd dist && shasum -a 256 Glint-0.2.0-macos-aarch64.tar.gz Glint-0.2.0-macos-aarch64.dmg) > dist/SHA256SUMS
   gh release create v0.2.0 --repo glinthq/glint --draft --title "Glint 0.2.0" --notes "" \
       dist/Glint-0.2.0-macos-aarch64.tar.gz dist/Glint-0.2.0-macos-aarch64.dmg dist/latest.json \
       dist/SHA256SUMS CHANGELOG.md
   gh release edit v0.2.0 --repo glinthq/glint --draft=false --latest
   ```

   Elsewhere: upload `dist/` to the folder of `GLINT_UPDATE_URL`, the archive and the
   disk image first, **`latest.json` last** (a feed must never name a file that is not
   there yet), and serve `latest.json` without long caching.
4. Ask the published feed what an installed copy will get, through the same request
   and checks the app makes:

   ```bash
   target/release/glint-release check --public-key <key> \
       --feed https://github.com/glinthq/glint/releases/latest/download/latest.json --current 0.1.0
   ```

Running copies pick the version up within the hour.

5. The website follows by itself: within ten minutes of publishing (five in the worker,
   five in the site) tryglint.dev names the new version, its files and checksums, and
   shows its release notes, with no deploy. Confirm it with
   `python3 site/scripts/check_live.py https://tryglint.dev`. That looks at the home page, and
   <https://tryglint.dev/changelog/> can follow some minutes later: once it shows the new notes,
   tell Bing and Yandex with `python3 site/scripts/indexnow.py https://tryglint.dev`. See
   [site/README.md](../site/README.md).

### Linux: the app folder and install.sh

`scripts/release-linux.sh` assembles `target/bundle/glint.app` and packs it as it is:

```
glint.app/
  bin/glint                                      the executable
  release.json                                   its version and platform
  CHANGELOG.md                                   the release notes (below)
  LICENSE, NOTICE, THIRD-PARTY-LICENSES.md       Glint's licence and the ones of what it includes
  share/applications/dev.glint.Glint.desktop     the launcher entry
  share/icons/hicolor/<n>x<n>/apps/dev.glint.Glint.png
```

There is no package and no root: `https://tryglint.dev/install.sh` (`site/app/install.sh/install.sh`)
downloads the archive from `https://dl.tryglint.dev/download/linux`, puts the folder at
`~/.local/glint.app`, links `~/.local/bin/glint` to its executable and writes the
launcher entry into `~/.local/share/applications` with full paths. Glint then updates
itself by swapping that folder, which is why it lives in the person's home. A copy in a
folder its user cannot write (unpacked under `/opt` by root, say) runs, and says that
it cannot update itself.

The executable needs a C library at least as new as the build machine's, and the
desktop's own libraries (X11 or Wayland, fontconfig, ALSA, a Vulkan driver). Building
on Ubuntu 22.04 sets the floor at glibc 2.35.

### Windows: the installer

`scripts/release-windows.ps1` assembles `target\bundle\Glint` (`Glint.exe`, `glint-task.exe`, `release.json`, the
release notes and the licences), packs it for updates and builds
`Glint-<version>-windows-x86_64-setup.exe` from `packaging/windows/glint.iss` with Inno
Setup 6. The installer is for the person who runs it, without administrator rights:
`%LOCALAPPDATA%\Programs\Glint`, a Start menu entry, an uninstaller in Settings → Apps.
There is no "for all users" choice and no choice of folder, because Glint updates
itself in that folder and must be able to write it.

`Glint.exe` carries its icon and version details (the app's build script, `rc.exe`),
links the C runtime statically (`.cargo/config.toml`), so it needs no Visual C++
redistributable, and is a windowed program in a release build (no console).

Neither the executable nor the installer is signed with a code-signing certificate, so
SmartScreen shows "Windows protected your PC" the first time: **More info**, then **Run
anyway**. Updates need no certificate: Glint downloads them itself and trusts the
release key. A certificate is a separate decision (a yearly cost, and reputation that
builds with downloads); with one, sign `Glint.exe` before `glint-release pack` and the
installer after Inno Setup.

### Opening it the first time on a Mac (without a Developer ID)

A disk image that came over the internet (a messenger, a browser) is quarantined, and
macOS refuses to open an app that is not notarized. Once per Mac:

1. Open the `.dmg` and drag Glint to Applications.
2. Open Glint. macOS says it cannot verify it: choose **Done**.
3. System Settings → Privacy & Security → at the bottom, "Glint was blocked" → **Open
   Anyway**, and confirm.

Or, in Terminal: `xattr -dr com.apple.quarantine /Applications/Glint.app`. Updates
after that need nothing: Glint downloads them itself, and its own downloads are not
quarantined.

### Apple signing

Updates do not need an Apple Developer account: the app downloads and installs
them itself, and the release key is what it trusts. The **first download** does:
macOS warns about (and on recent versions blocks) an app from the internet that is
not signed with a Developer ID and notarized. For anything beyond your own
machines, set `GLINT_CODESIGN_IDENTITY` and `GLINT_NOTARY_PROFILE`. The hardened
runtime that notarization requires gets the microphone entitlement dictation needs
(`crates/glint-app/bundle/Glint.entitlements`).

An ad hoc signature is also a new identity with every build, so macOS asks again
for the microphone after each update; a Developer ID keeps the permission.

The Developer ID and notarization branch of the script has not been run yet (it
needs the account); the ad hoc path is the tested one.

## Release notes

What changed in each version is written once, in `CHANGELOG.md` at the root of the
repository, and Glint shows it in its Release Notes tab. Each version is a section:

```markdown
## 0.3.0 — 2026-11-25
- **Language servers:** Problems, completion, hover and go to definition.
- **Snippets:** VS Code snippets with tabstops.
### Language servers
Free Markdown: what changed in more words, how to use it.
```

- The heading is `## <version> — <YYYY-MM-DD>` (an em dash), newest version first.
- The **summary** is the list right under the heading, one `- **Area:** text` per item.
  Items with the same area become one row of the card. Every version has a summary.
- The **detail**, everything after the summary, is optional Markdown (`###` headings,
  paragraphs, lists, inline code, `https://` links).
- A test (`crates/glint-update/tests/changelog.rs`) fails when the file does not parse or
  has no section for the workspace version, so the version bump and its notes go
  together. A section for a version not yet bumped to is fine.

Where Glint reads it:

- **The version that runs:** the file is compiled into the app.
- **An installed update before the restart:** the release scripts put the file in the
  bundle (`Glint.app/Contents/Resources/CHANGELOG.md`, `glint.app/CHANGELOG.md`,
  `Glint\CHANGELOG.md`), and the app reads it from the update it has just unpacked and
  checked. A release without it installs all the same; its toast's "Release Notes" then
  opens `GLINT_NOTES_URL` when the release has one.

## What the app does

`update.mode` (as in VS Code): `default` looks 30 seconds after start and then
hourly; `start` only after start; `manual` only on **Check for Updates…** (the Glint
menu on macOS, Help in the ☰ menu elsewhere, or the command); `none` never.

A copy updates itself when it was installed the way its system's release is: it runs
from `Glint.app`, from the `bin/` of a folder that holds `release.json` (Linux), or
beside a `release.json` (Windows). That copy is its `Installation`
(`glint_update::install`).

1. Fetches the feed; a version that is not newer than the one on disk ends here.
2. Downloads the archive into `updates` in the cache folder
   (`~/Library/Caches/Glint`, `~/.cache/glint`, `%LOCALAPPDATA%\Glint\Cache`; the
   title bar shows `Updating · 42%`), and keeps it only if its size and SHA-256 are
   the signed ones.
3. Unpacks it and checks it is the app at that version, for this platform, with the
   executable where the installed one is (`Info.plist` on macOS, `release.json`
   elsewhere). Then it takes the installed copy's place:
   - **macOS and Linux**: the bundle or the app folder is swapped whole, by two
     renames in the folder that holds it. The running process keeps its files.
   - **Windows**: a running executable cannot be replaced but can be renamed, so the
     folder's entries are swapped one by one. The old ones wait as `*.old-<pid>` and
     are removed at the next start; a failure half way puts everything back.

   Nothing needs a password, an administrator or a helper process.
4. Shows **Update** in the title bar and "Glint 0.2.0 is ready" with **Restart**.
   Restart closes the windows as quitting does (unsaved changes are asked about)
   and opens the same folders in the new version. Quitting and opening Glint later
   does the same without the button.
5. The new version opens its Release Notes tab once, on itself (`update.showReleaseNotes`).
   The notes are also one click away: "Release Notes" on the toast, the version at the
   right end of the status bar, and "Show Release Notes" in the Help menu.

A scheduled look that fails (offline, server down) says nothing and tries again
in an hour; **Check for Updates…** always answers. Where the app cannot replace
itself, it says that the new version exists and what to do: on macOS, run straight
from the disk image or from the Downloads folder (where macOS runs a read-only copy),
move Glint to Applications; on Linux, a copy in a folder its user cannot write updates
only when it lives in the home folder; on Windows, install again for the current user.

A build from source (`cargo run`) has no feed and never looks; asked, it says so.

## Trying it without a server

Everything above works against `http://127.0.0.1`:

```bash
target/release/glint-release keygen /tmp/glint-test/release.key
GLINT_UPDATE_URL=http://127.0.0.1:8765/latest.json GLINT_RELEASE_KEY=/tmp/glint-test/release.key \
    GLINT_DIST=/tmp/glint-test/site scripts/release-macos.sh
python3 -m http.server 8765 --bind 127.0.0.1 --directory /tmp/glint-test/site
```

Copy `target/bundle/Glint.app` somewhere, raise the version, run the script
again, and the copy updates itself. The tests do the same in-process:
`crates/glint-update/tests/update.rs` and `crates/glint-app/tests/updater.rs`.

The same on Linux and Windows, with that system's script and a key and a folder of its
own: unpack the first archive (`tar -xzf …/Glint-<version>-linux-x86_64.tar.gz -C
~/glint-test`, or run the installer), start that copy, raise the version, run the
script again, and choose **Check for Updates…**.

```bash
GLINT_UPDATE_URL=http://127.0.0.1:8765/latest.json GLINT_RELEASE_KEY=/tmp/glint-test/release.key \
    GLINT_DIST=/tmp/glint-test/site scripts/release-linux.sh
```

```powershell
$env:GLINT_UPDATE_URL = "http://127.0.0.1:8765/latest.json"
$env:GLINT_RELEASE_KEY = "$env:TEMP\glint-test\release.key"
$env:GLINT_DIST = "$env:TEMP\glint-test\site"
pwsh scripts\release-windows.ps1
python -m http.server 8765 --bind 127.0.0.1 --directory "$env:TEMP\glint-test\site"
```
