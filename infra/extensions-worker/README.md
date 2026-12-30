# glint-extensions

A Cloudflare Worker that serves Glint's extension store at `https://extensions.tryglint.dev` from
the releases of the repository `glinthq/extensions`. It is a worker of its own, apart from
`dl.tryglint.dev` (`infra/update-worker`), so the store never shares a path, a token or a cache with
Glint's updates.

| Request | Answer |
| --- | --- |
| `GET /index.json` | `index.json` of the release `index`: the store's index and its signature in one file. `Cache-Control: public, max-age=300` |
| `GET /a/<id>-<version>.tar.gz` | that release's archive, streamed from GitHub's download address. `Range` for a resumed download; `Cache-Control: public, max-age=31536000, immutable` (a version is published once) |
| `GET /mcp/v0.1/servers?search=&cursor=&limit=` | the copy of the MCP Registry, in the registry's own list shape. `Cache-Control: public, max-age=300` |
| `GET /mcp/v0.1/servers/<name>/versions/latest` | one server of the copy, `<name>` URL-encoded |
| `GET /stats.json` | each extension's installs and rating. `Cache-Control: public, max-age=3600` |
| `/session`, `/reviews/<extension>`, `/reports/<review>`, `/admin/…` | the reviews ("Install counts, ratings and reviews" below) |
| anything else | `404 Not Found`, and GitHub is not asked |

`HEAD` answers as `GET` without the body. A release or file that is not there is `404`. When
GitHub fails, the answer is `503` with `Retry-After: 60`, and Glint keeps the index it has.

It vouches for nothing: Glint takes an index only with the store key's signature, a sequence
no lower than the last one it took, and before its expiry, and an archive only with the size
and SHA-256 the index gives. Its settings are `REPO` in `wrangler.toml` and, for a private
repository, the secret `GITHUB_TOKEN`.

## A public repository: no token

Without `GITHUB_TOKEN`, the worker fetches a release's file from its public address,
`https://github.com/<REPO>/releases/download/<tag>/<file>`, and sends nothing secret.
Cloudflare keeps the index for five minutes, and nothing of an archive: GitHub redirects to an
address that is good for about an hour, and a kept redirect could outlive it.

## A private repository: `GITHUB_TOKEN`

GitHub answers `404` at a private repository's public addresses. For one, the worker holds
`GITHUB_TOKEN` and reads the releases through GitHub's API:

1. `GET api.github.com/repos/<REPO>/releases/tags/<tag>` names the file's asset;
2. `GET api.github.com/repos/<REPO>/releases/assets/<id>` redirects to a signed download
   address, valid for a few minutes;
3. the worker streams the file from that address **without** the token, with the request's
   `Range`.

The token goes to `api.github.com` and nowhere else, never follows a redirect, and is in no
answer and no log. The answers are the same as without it: the same headers, the same `404`
for a release or file that is not there, the same `503` when GitHub fails, an expired or
revoked token included. A token that cannot see the repository gets GitHub's `404`, so then
the index is a `404` too: check the token's repository.

Cloudflare cannot keep these answers by their addresses (the API's need the token, and the
signed address changes with every request), so the worker keeps what it found in the edge
cache (`caches.default`): the index for five minutes, so the API is asked at most once in
five minutes per Cloudflare location, and an archive's asset id for a day, since CI never
replaces a version's file. An archive's bytes stream from a fresh signed address each time.
The token's 5,000 API requests an hour belong to the store alone.

### Set up the token

1. Create it on GitHub as an owner of `glinthq`: Settings → Developer settings → Personal
   access tokens → Fine-grained tokens → Generate new token.
   - Resource owner: **glinthq**; Repository access: **Only select repositories** →
     `glinthq/extensions`.
   - Permissions → Repository permissions → **Contents: Read-only** (Metadata: Read-only
     comes with it). Nothing else. Contents covers releases and their files.
   - Expiration: the longest GitHub allows. When it expires, the store answers `503` until
     a new token is put in step 2.
   - A token of its own, which nothing else uses.
   - If `glinthq` requires approval of fine-grained tokens, approve it under the
     organization's Settings → Personal access tokens → Pending requests.

2. Hand it to the worker, signed in to the Cloudflare account that holds `tryglint.dev`
   (the command asks for the token; it is stored encrypted in Cloudflare, nowhere else),
   from this folder:

   ```bash
   npx --yes wrangler@4 secret put GITHUB_TOKEN
   ```

   A secret takes effect at once; it needs no deploy.

### When the repository becomes public

Nothing in the code changes. Make the repository public; the token keeps working. To stop
holding it, delete the secret, and the worker goes back to the public addresses:

```bash
npx --yes wrangler@4 secret delete GITHUB_TOKEN
```

Then revoke the token on GitHub.

## The MCP Registry's copy

The registry at `registry.modelcontextprotocol.io` asks host apps not to read it directly but
through a copy synced about hourly. The worker keeps that copy in a D1 database of its own,
`mcp-registry` (binding `MCP_REGISTRY`), and serves it under `/mcp/` with the registry's list
API. The registry's data is CC0. The copy vouches for nothing: Glint checks every entry and
shows the person what would run before anything is installed.

- **The sync** (`src/mcp/sync.ts`) runs from the cron every 10 minutes. A run that finds the
  last pass finished less than an hour ago does nothing. A pass asks for what changed since
  the last finished pass (`updated_since`, the same on every page); the first pass copies
  every server's latest version. A run makes at most 40 requests (the free plan allows 50
  subrequests) and keeps its cursor in the database, so a pass that is behind goes on 10
  minutes later. The latest active version of each server is kept; a record that arrives
  `deprecated` or `deleted` removes the server; an older version never replaces a newer one.
  Only servers Glint can run, or whose package it names as one it cannot run yet, are kept.
- **A failed run** keeps the copy as it was and the next run tries again from where it stopped.
- **Each answer's `_meta`** has `dev.tryglint/mcp-copy`: `syncedAt` (when the last finished pass
  began) and `complete` (false until the first whole copy is done).
- **Search** is over the name, title and description; name and title matches come first, then
  servers with a remote, then by title. With nothing typed: remotes first, then by title.

The tables are created by the worker itself when they are missing.

### The first switch (once, by the owner)

From this folder, signed in to the Cloudflare account that holds `tryglint.dev`:

```bash
npx --yes wrangler@4 d1 create mcp-registry
```

Put the `database_id` it prints into `wrangler.toml` (the `[[d1_databases]]` block), then
deploy, which also starts the cron:

```bash
npm run deploy
```

No secret is needed: the registry takes no token. The first whole copy takes a few hours of
10-minute runs; until then `@registry` in Glint says the copy is still being built.

## Install counts, ratings and reviews

Everything here needs the D1 database `extension-reviews` (binding `REVIEWS`). Without it the worker
answers `404` to these requests, and Glint shows no counts and no reviews. The worker creates the
tables itself.

- **Installs** (`src/reviews/counts.ts`). Glint downloads an archive with `?reason=install` for a
  new install and `?reason=update` for an update; only the first counts, once per address (an
  IPv6 address by its /64), extension and day. The address is not stored. A hash of it with the
  extension and a random salt of the day tells a second install apart; the cron deletes the salt
  and the hashes when the day is over, and only the day's count stays. Many machines can still
  inflate a count: it is a hint.
- **Sign-in** (`src/reviews/session.ts`). `POST /session` takes a GitHub token, asks GitHub's
  `/user` whose it is, and answers with a session signed with `SESSION_KEY`, valid for 90 days.
  The token is stored nowhere. It must be one of the store's own OAuth app: GitHub names the app
  in the answer's `X-OAuth-Client-Id`, and a token of any other app is refused. The session is
  not stored either, so a person who writes nothing leaves nothing here. A new `SESSION_KEY`
  signs everyone out.
- **Reviews** (`src/reviews/api.ts`, which lists the requests). One per GitHub account and
  extension. Refused: the extension's publisher, an account younger than 30 days, a text over
  1,000 characters. An organization that publishes an extension is known by its own login only:
  GitHub does not tell a sign-in without scopes who its members are. For Glint's own extensions
  `TEAM_IDS` names them.

### Moderation, by hand

Look at the reports once a week, and after each new extension's first days:

```bash
curl -H "Authorization: Bearer $ADMIN_TOKEN" https://extensions.tryglint.dev/admin/reports
curl -X POST -H "Authorization: Bearer $ADMIN_TOKEN" https://extensions.tryglint.dev/admin/reviews/<id>/hide
```

A hidden review is not shown and not counted, stays hidden when its author edits it, and its
author cannot post another for that extension. They see that it was hidden. One hidden by mistake
comes back with:

```bash
npx --yes wrangler@4 d1 execute extension-reviews --remote --command "UPDATE reviews SET hidden = 0 WHERE id = <id> AND deleted = 0"
```

### The first switch (once, by the owner)

1. On GitHub, as an owner of `glinthq`: Settings → Developer settings → OAuth apps → New OAuth
   app. Name **Glint Extension Store**, homepage `https://tryglint.dev`, callback URL
   `https://tryglint.dev` (the device flow uses none), **Enable Device Flow** on. No client secret
   is needed. Put its client id into `GITHUB_CLIENT_ID` in `wrangler.toml` and into
   `SIGN_IN_CLIENT_ID` in `crates/glint-extensions/src/store.rs`; it is not a secret.
2. From this folder, signed in to the Cloudflare account that holds `tryglint.dev`:

   ```bash
   npx --yes wrangler@4 d1 create extension-reviews
   ```

   Uncomment the `REVIEWS` block in `wrangler.toml` and put the `database_id` it prints there.
3. The secrets. `openssl rand -base64 32` makes a value for the first two; keep `ADMIN_TOKEN`,
   the reports are read with it. `TEAM_IDS` is the GitHub account numbers of who publishes
   Glint's own extensions, comma-separated (`https://api.github.com/users/<login>` gives `id`):

   ```bash
   npx --yes wrangler@4 secret put SESSION_KEY
   npx --yes wrangler@4 secret put ADMIN_TOKEN
   npx --yes wrangler@4 secret put TEAM_IDS
   ```
4. `npm run deploy`, then check that `https://extensions.tryglint.dev/stats.json` answers
   `{"extensions":{}}`. Sign in from a Glint built with the client id, and write and delete a
   review.

## Code and tests

The code is TypeScript with types only (no enums, namespaces or parameter properties): Node
runs its tests as they are, and Wrangler deploys it. The tests need Node 22.18 or newer, the
first that runs `.ts` files without a flag.

```bash
npm test          # node --test, against a fake GitHub and a stand-in MCP Registry over node:sqlite; scripts/check.sh runs it
npm run deploy    # npx wrangler@4 deploy: the owner, at the first switch
```

Deploying is the owner's step 4 of "The first switch" (and `infra/extensions-registry/README.md`):
deploy it, then point `extensions.tryglint.dev` at it (`custom_domain = true` in `wrangler.toml`
does it on the first deploy). For a private repository, put the token right after the first deploy;
until then the store answers `404`.
