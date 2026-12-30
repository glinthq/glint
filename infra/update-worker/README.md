# glint-updates

A Cloudflare Worker that serves Glint's update feed and archives at
`https://dl.tryglint.dev/<secret>/…` from the releases of the `glinthq/glint`
repository. It is how installed copies update. It was made while the repository was
private; now that it is public the worker works unchanged, and the `<secret>` part hides
nothing any more (`docs/RELEASING.md`, "Where
releases live").

| Request | Answer |
| --- | --- |
| `GET /download` | what the visitor's system installs from, by its `User-Agent`: the Windows installer, the Linux archive, otherwise the macOS disk image (public: the button on tryglint.dev). Until a release has a file for that system, the disk image. `HEAD` without the file, `Range` for a resumed download |
| `GET /download/mac`, `/download/windows`, `/download/linux` | that system's file from the newest published release that has one: `Glint-<version>.dmg`, `Glint-<version>-windows-x86_64-setup.exe`, `Glint-<version>-linux-x86_64.tar.gz` (the last is what `install.sh` fetches) |
| `GET /release.json` | for each of `mac`, `windows` and `linux`, the file `/download/<system>` serves right now: `{"version", "file", "bytes", "sha256"}`, or `null` when no published release has one. `sha256` is GitHub's digest of the uploaded file (`null` when GitHub has none). `Cache-Control: public, max-age=300`, no CORS: tryglint.dev's server reads it |
| `GET /changelog.md` | `CHANGELOG.md` at the newest published release's tag, as `text/markdown; charset=utf-8`, with the same caching. tryglint.dev shows it as its release notes |
| `GET /robots.txt` | `Disallow: /` |
| `GET /<secret>/latest.json` | `latest.json` of the newest published release (GitHub's *Latest*; never a draft or pre-release) |
| `GET /<secret>/<file>` | that file from the newest published release that has it (`Glint-0.2.0-macos-universal.tar.gz`, `Glint-0.2.0-linux-x86_64.tar.gz`, `Glint-0.2.0.dmg`) |
| anything else | `404 Not Found`, the same for a wrong secret as for a missing file |

The newest release is looked up at most once in five minutes per Cloudflare location
(`caches.default`), for downloads, the feed, `/release.json` and `/changelog.md` alike,
and for a day the last lookup stands in when GitHub fails. A tag's `CHANGELOG.md` is
kept as long, since it never changes. The token's 5,000 requests an hour are shared by every
download and every installed copy's hourly look at the feed, so a rush of downloads
never stops updates. Downloads stream through the worker; neither the files nor
their bandwidth count against the free plan, only requests (100,000 a day).

`<secret>` is the random part of the URL in `~/.config/glint-release/update-url`.
The worker keeps only its SHA-256 (`PATH_SHA256` in `wrangler.toml`). It does not
vouch for the files: Glint accepts an update only with the release key's signature.

The worker asks GitHub's API with `GITHUB_TOKEN`, a fine-grained token that can read
the repository's contents, and streams the file from GitHub's signed download
address (fetched without the token).

## What it counts

The worker sends three events to Umami at `stats.tryglint.dev`, through tryglint.dev's collect proxy
(`POST https://tryglint.dev/a/api/send`). Each is keyed with `STATS_KEY`, which the proxy checks;
without the key the proxy refuses these events.

| Event | Website | Sent when | Data |
| --- | --- | --- | --- |
| `download` | `tryglint.dev` (`STATS_SITE_ID`) | a `GET` of `/download` or `/download/<system>` answers 200, or 206 from byte 0. `HEAD`, a resumed part, a 404 and a 5xx are not downloads | `system` (`mac`, `windows`, `linux`: the file served), `version` (the file's), `from` (the link's `?from=` label, `direct` without one), `via` (`script` for curl, wget or `from=script`, else `browser`) |
| `update-check` | `Glint app` (`STATS_APP_ID`) | a running Glint (agent `Glint/<version>`) gets the feed, `GET /<secret>/latest.json` | `version` (the app's), `country` (Cloudflare's) |
| `update` | `Glint app` | a running Glint gets an archive or installer under `/<secret>/`, whole or from byte 0 | `from` (the app's version), `to` (the file's), `system` |

- A `download` carries the visitor's address and agent (`x-glint-visitor-ip`,
  `x-glint-visitor-agent`), so Umami puts it in the session of the visitor's page
  views. A script download has no page session, and Umami drops curl's agent as a
  bot's, so it gets a fixed browser-like agent: Umami's browser and OS columns mean
  nothing for `via: script`.
- The app's events carry neither its address nor its agent, nor the secret path (their `url` is
  `/latest.json` or the file's name). They go with a fixed placeholder address, `192.0.2.1` (a
  documentation address that is nobody's), and the fixed agent. The worker's request stays inside
  one Cloudflare zone, and there Cloudflare is said to hand tryglint.dev's server the install's own
  address as `cf-connecting-ip`, whatever the worker sends. The placeholder is what the proxy
  forwards to Umami in its place. The proxy's rule never to fall back to `cf-connecting-ip` belongs
  to the site. The `Glint app` website therefore has one visitor, which means nothing: read its
  events. A check is not a person.
- `?from=` changes nothing that is served or cached.
- Events go out through `ctx.waitUntil` after the answer has started, and are dropped
  after 3 seconds. A failing, slow or missing endpoint changes nothing about any
  answer. Without `STATS_KEY` nothing is sent; with an empty website id, nothing for
  that website.

## Set up (once)

1. Deploy, signed in to the Cloudflare account that holds `tryglint.dev`
   (`dl.tryglint.dev` is created as the worker's custom domain):

   ```bash
   npx --yes wrangler@4 login
   npx --yes wrangler@4 deploy
   ```

2. Create the token on GitHub as an owner of `glinthq`: Settings → Developer settings →
   Personal access tokens → Fine-grained tokens → Generate new token.
   - Resource owner: **glinthq**; Repository access: **Only select repositories** →
     `glinthq/glint`.
   - Permissions → Repository → **Contents: Read-only** (Metadata: Read-only comes with
     it). Nothing else.
   - Expiration: the longest GitHub allows. When it expires, updates stop until a new
     token is put in step 3.

3. Hand it to the worker (the command asks for it; it is stored encrypted in
   Cloudflare, nowhere else):

   ```bash
   npx --yes wrangler@4 secret put GITHUB_TOKEN
   ```

4. To count (once Umami runs at `stats.tryglint.dev`): put the ids of the websites `tryglint.dev`
   and `Glint app — counts, not people` into `STATS_SITE_ID` and `STATS_APP_ID` in `wrangler.toml`,
   hand the worker the same `STATS_KEY` as tryglint.dev's server has, and deploy:

   ```bash
   npx --yes wrangler@4 secret put STATS_KEY
   npx --yes wrangler@4 deploy
   ```

## Check

```bash
npm test                                   # the worker against a fake GitHub and a fake collect proxy
target/release/glint-release check --public-key <key> --feed "$(cat ~/.config/glint-release/update-url)"
```

The second, from the repository root, asks the live feed the way Glint does.
