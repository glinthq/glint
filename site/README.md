# tryglint.dev

The website of Glint in ten languages: English at `/`, the others under their code, `/ru/`, `/zh/`,
`/hi/`, `/es/`, `/ar/`, `/fr/`, `/bn/`, `/pt/`, `/id/`. A Next.js 16 App Router app, rendered on the
server, in the look of the mockups (`docs/design/mockups/Landing*.dc.html`). It follows each release
by itself: the server reads the release and its notes from the update worker while it runs.

| Path | What |
| --- | --- |
| `app/` | the pages (`(en)/…`, `ru/…`, and `lang/[lang]/…` for the other eight, which `next.config.ts` rewrites `/zh/…` to), the plain files (`index.md`, `install.sh`, `robots.txt`, `sitemap.xml`, `llms.txt`, `favicon.ico`, the IndexNow key), the stats' tracker and collect proxy and what dresses the catalog's window (`a/`), the stylesheets, the fonts (WOFF2 subsets and their licenses), the link previews |
| `app/look.css` | generated from glint-theme (`palette.rs`, `style.rs`): "Make it yours" |
| `app/globals.css`, `app/parts.css`, `app/window.css` | what every page shares: the tokens with the menu and the footer, the parts ("The parts of a page" below), and Glint's window |
| `components/` | the page's parts, and in `routes/` each page with its head, once for every language: the files in `app/` only name the language; `copy-button.tsx`, `look-memory.tsx` and `fitting-room.tsx` are the only client code |
| `lib/` | the logic the tests read: the visitor's system, strings, the release, the notes, the look, the stats, the extension store's index and its pictures of packs, the security headers, the plain answers |
| `content/` | the languages (`langs.json`) and every string of each (same keys), the measured numbers, the features' state, the languages glint-syntax highlights; what the catalog adds to the store's index (`extensions.json`, `themes.json`, `catalog.*.json`, `permissions.json`, `logos/`) |
| `components/parts.tsx`, `components/ui/` | the shared parts as components |
| `components/window.tsx`, `components/demos.tsx` | HTML scenes for the hero, the product tour and the appearance picker |
| `brand/` | the logos, the agents' marks and the icons (copied by the assets step) |
| `proxy.ts` | per request: the nonce and the CSP, the language, `Vary`, the 404 and 503 marks |
| `app/install.sh/install.sh`, `app/mcp/client.json/client.json` | what `curl -fsSL https://tryglint.dev/install.sh \| sh` runs on Linux, and Glint's Client ID Metadata Document: each is served as it is, by the route beside it |
| `site.json` | the Cloudflare Web Analytics token (empty: no beacon); Umami's website ids, `stats_website` (empty: no tracker) and `stats_live_check`; the IndexNow key, which is public |
| `scripts/build_assets.py` | `assets`: fonts, `look.css`, the languages, the icons and previews; `themes`: the colors of the catalog's themes of Open VSX, and the samples of Glint's own icons. Each step is a module of `scripts/assets/` |
| `scripts/standalone.ts`, `scripts/server.js` | the last step of `npm run build`: the standalone server, and what it does around Next.js's own |
| `scripts/deploy.sh` | build, test and copy a release of the site to the server, then start and check it |
| `scripts/check_live.py` | checks the live site after a deploy; not the stats, which `infra/stats/check_stats.py` checks |
| `scripts/indexnow.py` | tells Bing, Yandex and the other engines of IndexNow which pages changed |
| `scripts/page.py` | a page as a visitor reads it, for the two above and the tests |
| `test/*.test.ts` | the unit tests (`node --test`) |
| `test/test_site.py` | the tests of the whole site, in four parts: what the server sends (`test_pages.py`), how Chrome draws it (`test_look.py`), its stats (`test_stats.py`) and the landing page's motion (`test_motion.py`). They share `harness.py`: the server they ask, its fake release, its fake store and its fake Umami |
| `test/chrome.py`, `test/shots.py` | headless Chrome for the style tests, and screenshots to judge the look by |
| `test/test_deploy.py` | the tests of `deploy.sh`, `indexnow.py` and `.github/workflows/site.yml`, against a fake server |

## The parts of a page

The landing page is the model: what it has, the other pages take from the same place. A page's own stylesheet says where a
part stands and how wide it is, never how it looks. `test_one_set_of_parts` compares the parts on a page of each kind, on a
large screen, on a phone and in another picked style. The landing page's stylesheets have a limit of 12,000 bytes, so the
parts it has no use for are outside `parts.css`: `.title` and `.facts` in `pages.css`, `.icon` in `items.css`.

| Part | Component | Class |
| --- | --- | --- |
| A page's title, the line under it, a logo beside it | `PageHead` | `.title`, `.lede` |
| A section's heading, and a smaller one; the second half is gray | `Lead`, `Sub` | `.lead`, `.sub` |
| "FIG. n" under a picture | `Fig` | `.figl` |
| Steps, a list, names with their values | `Steps`, `Dashes`, `Facts` | `.numbered`, `.dashed`, `.facts` |
| The name of a fact or of a choice; what is said aside | | `.label`, `.note` |
| A button: filled, with a line, as text; three sizes and one for a sign | `buttonVariants` | `.pill`, `.line`, `.ghost`, `.sm`, `.xs`, `.icon` |
| One of a few: radio buttons, links or buttons | `Switch` | `.seg` |
| A card, with room inside or without; the points under a section | `cardVariants`, `Cards` | `.box`, `.pad` |
| A chip, a chip to pick, a badge | `Badge` | `.chip`, `.chips`, `.badge` |
| A logo or a letter in its place | `Tile` | `.mk` |
| A command with its Copy button; a chord, each key in a cap of its own | `CommandLine`, `keycaps` | `.cmd`, `.keys`, `kbd` |
| Glint's window | `TitleBar` and the scenes | `.win` |

## Work on it

Node 22.23.5 (`.nvmrc`, exact: the container runs a release on the Node that built it):

```bash
cd site && npm ci
npm run dev                                  # http://localhost:3000, the release from dl.tryglint.dev
npm run lint && npm run typecheck && npm test
python3 test/test_site.py                    # builds, starts the server with a fake release, checks it all
python3 test/test_site.py look -k one_scale  # one part (pages, look, stats, motion), or only the tests of a name
python3 test/shots.py ~/glint-shots          # every page, 1440 and 390 px, dark and light
```

`GLINT_RELEASE_SOURCE` points the server somewhere other than `https://dl.tryglint.dev`.
`test_site.py` needs `fonttools` with `brotli` and Chrome; `npm run build` makes the
standalone server in `.next/standalone/` (`node server.js` starts it).

The deploy runs `test_site.py` on GitHub's runner, which has few fonts, none for Hindi, so a change
to a font or to a size can pass here and fail there. To test like the server on Linux, point
`FONTCONFIG_FILE` at a fontconfig file whose only `<dir>` holds DejaVu.

That server is slow too: the motion tests take six times longer there, and what plays once can
be over before a test looks. So a change to the motion or to its tests is also run with the pages
slowed down: `GLINT_SITE_SLOWER=12 python3 test/test_site.py motion`.

## How a page is made

- **The visitor's system** comes from `Sec-CH-UA-Platform`, else the `User-Agent`
  (`lib/os.ts`). It labels the download button, picks the keys (⌘ or Ctrl), the window's
  title bar, and rewrites the keys in the release notes.
- **The release** is `https://dl.tryglint.dev/release.json` and `/changelog.md`
  (`infra/update-worker`). A value is fresh for five minutes, is then used at once while a
  new one is fetched, and stands in for a day when the worker fails. Without one the pages
  leave out the version, file names, sizes and checksums, and `/changelog/` answers 503.
- **Headers** are the app's alone: the CSP with a fresh nonce on every page, the security
  headers, the caching. Next.js gives a page no way to set its status or add to `Vary`, so
  the proxy marks the request and `server.js` (`scripts/server.js`, which `scripts/standalone.ts` puts
  around Next.js's own) sets them.
- **The guides** are in some languages only. `lib/guides.ts` lists them with their languages; the
  proxy, the sitemap, the head, the language menu and the footer read it. The words are in
  `content/guides/`, with the day they were checked: look at the other makers' pages again before
  moving that day. The pictures in `content/guides/shots/` are `glint-shot` scenes:
  `one-window-chats` (also `win-` and `linux-`), `review-comments-changes` (without its status bar)
  and `agent-menu-profiles`, 1440 px wide, as WebP.
- **The catalog of extensions** (English and Russian) reads the store's signed index,
  `https://extensions.tryglint.dev/index.json`, as the release is read (`lib/store.ts`), so an
  extension is there minutes after it is published. Without an index its pages answer 503. What the
  index does not have is in `content/extensions.json` by the extension's id: the Russian words, the
  file endings, the logo. One that is not there is shown in English with its first letter. What an
  extension may do is said in Glint's own words (`content/permissions.json`;
  `infra/ci/test_repository.py` compares them with Glint's). `GLINT_STORE_SOURCE` and
  `GLINT_STORE_KEY` point the server at another store.
- **Trying themes and icons on.** The colors and the drawings of the store's packs are in one file that the
  store makes when it publishes (`crates/glint-previews`): `previews.json` beside the index, read by
  `lib/previews.ts`; `GLINT_STORE_PREVIEWS` is another address for it. A pack that is not in it yet is
  shown with its first letter and cannot be tried on. `lib/wardrobe.ts` makes sheets of the file, and
  `/a/wear/` serves them and the pictures from this origin: a page links the sheets of its cards and
  of what its window wears, so it is dressed without a script. `lib/fitting-room.ts` is the script.
  What a visitor picked is in the cookie `glint-wear`.
- **What is picked by hand of the packs** is in `content/catalog.json`: the ready sets, which packs come
  first, and which icons go with which theme. A set is shown once the store has both of its parts.
- **The themes of Open VSX** are in `content/themes.json`. To add one, write its id, its version, its
  label in the extension and the word that finds it in Glint, run
  `python3 site/scripts/build_assets.py themes`, and look at it here and in Glint. One with `instead`
  gives its place to that pack of the store as soon as the pack can be tried on.
- **"Make it yours"** is radio inputs and CSS (`:has(:checked)`), with no script. The
  `LookMemory` island writes the pick to the cookie `glint-look`, and the server renders
  every page in it.

## Landing page motion

The landing page uses CSS and the browser's animation APIs. `LookMemory` starts
`lib/landing-motion.ts` on the landing page. There is no player. Scroll the window into view to see
the islands and the completion. Work, Chats and the review switch the same three tasks using radio
buttons. The examples cannot run commands. Compare them with the `work-board` and `one-window-chats`
scenes from `glint-shot`. Pick Light or Dark under "Make it yours" to see the transition on browsers
with View Transitions. The radio inputs and CSS still choose the appearance.

`shots.py` records the still layout. For motion, run
`python3 site/test/test_site.py motion` from the repository root.
Reduced motion and forced colors disable the effects.

## Stats

Visits, the page's actions and downloads go to our own Umami. Cloudflare Web Analytics stays beside
it.

- **On** when `site.json` has `stats_website` and the server's environment has
  `GLINT_STATS_URL` (Umami on the Docker network, `http://glint-stats:3000`). Without either,
  no page has the tracker and `/a/*` answers 404.
- **The tracker** is `<script defer src="/a/s.js" data-website-id="…" data-host-url="/a">`
  with the request's nonce, on every page. `/a/s.js` is Umami's `script.js`: the server fetches
  it and keeps it an hour, a browser a day. The CSP does not change.
- **The collect proxy**, `POST /a/api/send` (`lib/stats.ts`), passes an event of at most 4 KB
  to Umami with the visitor's agent and address (`cf-connecting-ip`, else the connection's) and
  no other header of theirs. It answers within 500 ms whatever Umami does: `200 {}` when Umami
  is slow or down. `download`, `update-check` and `update` come from the update worker only,
  with `STATS_KEY` (`/etc/glint-site/stats.env` on the server); for those it takes the visitor
  the worker names and never Cloudflare's address.
- **The page's events**, through the tracker and the two islands, never holding a click:
  `look` (`LookMemory`), `copy` (`CopyButton`, by the command's key) and `language` (a click on
  a language in the menu's list, `LookMemory`, which is on every page for the menu). A link to a file says where it
  is with `?from=` (`hero`, `menu`, `others`, `install`; `install.sh` says `script`), and the
  worker counts the download with it, so that works with JavaScript off.
- **Nothing is stored** in the browser but `glint-look` and, once something was tried on in the
  catalog, `glint-wear`: the tracker sets no cookie and writes nothing.
- **The words of the catalog's search** reach no statistic. They are in the address when a visitor
  takes them along to another kind, so on the catalog's pages the tracker's tag has
  `data-exclude-search="true"`, and the next page is not told the address (`<meta name="referrer">`).
  Cloudflare [logs no query strings](https://developers.cloudflare.com/web-analytics/faq/).
- `test_site.py` runs every page with the stats on, against a fake Umami whose tracker does what
  Umami's does for the site. `GLINT_STATS_WEBSITE` in the server's environment stands in for
  `site.json`'s id there, empty for off; the server never sets it.

## When the app, glint-theme or glint-syntax changes

```bash
uv run --no-project --with pillow==12.3.0 --with fonttools==4.65.0 --with brotli==1.2.0 \
    python3 site/scripts/build_assets.py assets
```

renders `one-window-chats` with `glint-shot` for the social link previews (cached in `.cache/`),
cuts the fonts down to the characters the copy uses, and rewrites
`app/look.css` and `content/languages.json`. Commit what it writes.

## A release

Nothing to do: within ten minutes of publishing, the site names the new release and shows its
notes. `python3 site/scripts/check_live.py https://tryglint.dev` confirms it. Bing and Yandex hear of the
notes with the next deploy, or at once from `python3 site/scripts/indexnow.py https://tryglint.dev`, run when
`/changelog/` shows them: that page can follow the others some minutes later.

## Where it runs

A Node process (`node server.js` of the standalone build) in the `glint-site` container on the
server. The container is Glint's: `infra/site-server/compose.yml`, on the Node that `site/.nvmrc`
names. It sits behind the server's front door, the one Caddy for every site on the server (set up
outside this repository), on the network `tryglint`. It passes the site's requests to the container
and sets no header of its own. Cloudflare proxies it.

## Deploying

A push to main that changes the site, or a file its build reads, deploys it
(`.github/workflows/site.yml`). The job runs on GitHub's runner, and it runs `deploy.sh`, which does
this:

1. checks that `node --version` is `site/.nvmrc`'s;
2. builds the committed tree outside the repository;
3. runs lint, types, the unit tests and `test_site.py` without the motion, where a skipped test fails the run;
4. refuses a build that names something personal;
5. copies it to `/opt/glint-site-app/releases/<build id>/` and points `current` at it;
6. makes the container anew on that release's Node;
7. runs `check_live.py`. When the check fails, it goes back to the previous release;
8. runs `indexnow.py`: Bing and Yandex hear which pages say something new. A failure here is a line
   in the log, and the next deploy tells them;
9. runs `test_site.py motion` last, with the site live: a failure makes the run red, and the site stays.

A build that is already live is not copied again. A commit older than the live one is refused.
One deploy runs at a time: the server holds a lock, and GitHub keeps one waiting run.

Every call on the server goes through its wrapper, `glint-site-deploy`. The runner's key may run
nothing else (`infra/site-server/README.md`).

By hand, from a checkout of main:

```bash
site/scripts/deploy.sh --dry-run     # build and test only
site/scripts/deploy.sh               # the destination: ~/.config/glint-release/site-dest, else GLINT_SITE_DEST
site/scripts/deploy.sh --rollback    # back to the release before the live one
```

A deploy from the Mac needs GNU rsync 3 first on PATH (`brew install rsync`). macOS's own
`/usr/bin/rsync` is openrsync, which the server's rrsync refuses, and `deploy.sh` says so before
it builds.

A wrong site is undone by `git revert` and a push, or by `--rollback`.

To move to a newer Node, change `site/.nvmrc` to its exact version and push. The runner builds
with it, and the container runs the release on it.
