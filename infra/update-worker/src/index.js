// glint-updates: serves Glint's downloads at dl.tryglint.dev from the releases of
// a GitHub repository (see README.md beside this file).
//
//   GET /download               what the visitor's system installs from, by its User-Agent:
//                               the Windows installer, the Linux archive, else the macOS
//                               disk image (public: tryglint.dev links it)
//   GET /download/mac           the newest release's disk image
//   GET /download/windows       the newest release's installer
//   GET /download/linux         the newest release's Linux archive (what install.sh unpacks)
//   GET /release.json           per system, the file /download/<system> serves: its version,
//                               name, size and SHA-256 (public: tryglint.dev reads it)
//   GET /changelog.md           CHANGELOG.md at the newest published release's tag (public:
//                               tryglint.dev shows it as its release notes)
//   GET /robots.txt             nothing here is for search engines
//   GET /<secret>/latest.json   the newest published release's latest.json (the update feed)
//   GET /<secret>/<file>        a file of a published release (an archive, a dmg, an installer)
//
// Anything else is a 404 that says nothing, so the feed's address stays
// unlisted. The worker keeps only the SHA-256 of <secret> (PATH_SHA256), never
// the secret. It does not vouch for the files: Glint checks each update against
// the release key's signature.
//
// The newest release is looked up once in five minutes per location and kept
// for a day (served when GitHub fails): the token's 5,000 requests an hour are
// shared by every download and every installed copy's hourly look at the feed.
//
// It counts what it serves: a started download of /download and /download/<system> is a `download`
// event for tryglint.dev's website in Umami, and a running Glint's look at the feed and its fetch
// of an update are `update-check` and `update` for the `Glint app` website. The events go to
// tryglint.dev's collect proxy through ctx.waitUntil, so no answer waits on them or changes because
// of them.
//
// Environment: REPO ("owner/name"), PATH_SHA256 (hex), GITHUB_TOKEN (a secret:
// a fine-grained token that can read the repository's contents); STATS_SITE_ID and
// STATS_APP_ID (Umami's website ids, not secret) and STATS_KEY (a secret the collect
// proxy knows). Without STATS_KEY nothing is sent; without an id, nothing for it.

const API = "https://api.github.com";
const NAME = /^[A-Za-z0-9][A-Za-z0-9._-]*$/;
/**
 * What a person downloads the first time, per system: how a release names the
 * file (scripts/release-*.sh) and what kind of file it is.
 */
const DOWNLOADS = {
  mac: {
    file: /^Glint-\d+\.\d+\.\d+\.dmg$/,
    type: "application/x-apple-diskimage",
  },
  windows: {
    file: /^Glint-\d+\.\d+\.\d+-windows-x86_64-setup\.exe$/,
    type: "application/vnd.microsoft.portable-executable",
  },
  linux: {
    file: /^Glint-\d+\.\d+\.\d+-linux-x86_64\.tar\.gz$/,
    type: "application/gzip",
  },
};
/** How long a looked-up release is fresh, and how long it may stand in when GitHub fails. */
const FRESH_MS = 5 * 60 * 1000;
const STALE_MS = 24 * 60 * 60 * 1000;
/** Where the looked-up release is kept in the edge cache (never served to anyone). */
const CACHE_KEY = "https://dl.tryglint.dev/__cache/release-latest";
/** Where a tag's CHANGELOG.md is kept in the edge cache: a tag's file never changes. */
const NOTES_KEY = "https://dl.tryglint.dev/__cache/changelog/";
/** How tryglint.dev's server may keep /release.json and /changelog.md. */
const PUBLIC_CACHE = "public, max-age=300";
/** tryglint.dev's collect proxy, which passes keyed events on to Umami. */
const STATS_URL = "https://tryglint.dev/a/api/send";
/** How long an event may take before it is dropped; the proxy answers within 500 ms. */
const STATS_TIMEOUT_MS = 3000;
/**
 * The agent sent for a download by a script and for the app's traffic. Umami's bot check drops
 * agents such as curl, and neither has a page session to join, so a fixed browser-like agent stands
 * in. Umami's browser and OS columns mean nothing for these events.
 */
const STATS_AGENT =
  "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36";
/**
 * The address sent for the app's traffic: a documentation address (RFC 5737) that is nobody's. The
 * worker's request to tryglint.dev stays inside one Cloudflare zone, so Cloudflare gives it the
 * app's own address as cf-connecting-ip. Every keyed event therefore names an address of its own,
 * and the proxy never falls back to that one.
 */
const STATS_ADDRESS = "192.0.2.1";
/** The longest `?from=` label kept; a longer one is cut. */
const LABEL_MAX = 32;
/** A running Glint's agent (`Glint/0.4.1`), and the version in it. */
const APP_AGENT = /^Glint\/(\d+\.\d+\.\d+[0-9A-Za-z.+-]{0,32})$/;

export default {
  async fetch(request, env, ctx) {
    return handle(request, env, fetch, {
      cache: caches.default,
      defer: (promise) => ctx.waitUntil(promise),
    });
  },
};

/**
 * The worker's logic, with `fetchImpl` for the network and `edge` for the
 * cache and `ctx.waitUntil` (`{ cache, defer, now }`; tests pass their own).
 */
export async function handle(request, env, fetchImpl, edge) {
  if (request.method !== "GET" && request.method !== "HEAD") {
    return notFound();
  }
  const parts = new URL(request.url).pathname.split("/").filter(Boolean);
  if (parts.length === 1 && parts[0] === "robots.txt") {
    return new Response("User-agent: *\nDisallow: /\n", {
      headers: { "Content-Type": "text/plain", "Cache-Control": "public, max-age=86400" },
    });
  }
  if (parts.length === 1 && parts[0] === "release.json") {
    return releaseJson(request, env, fetchImpl, edge);
  }
  if (parts.length === 1 && parts[0] === "changelog.md") {
    return changelog(request, env, fetchImpl, edge);
  }
  if (parts[0] === "download") {
    if (parts.length === 1) {
      // The visitor's own system; until a release has a file for it, the disk image.
      const system = systemOf(request.headers.get("User-Agent") || "");
      return download(request, env, fetchImpl, edge, [system, "mac"], true);
    }
    if (parts.length === 2 && Object.hasOwn(DOWNLOADS, parts[1])) {
      return download(request, env, fetchImpl, edge, [parts[1]], false);
    }
    return notFound();
  }
  if (parts.length !== 2) {
    return notFound();
  }
  const [secret, name] = parts;
  if (!NAME.test(name) || !(await matches(secret, env.PATH_SHA256))) {
    return notFound();
  }
  if (!env.GITHUB_TOKEN || !env.REPO) {
    return new Response("not configured", { status: 503 });
  }
  const github = client(env, fetchImpl);

  let asset;
  try {
    asset = await findAsset(github, name, edge);
  } catch (error) {
    return new Response(`upstream: ${error.message}`, { status: 502 });
  }
  if (!asset) {
    return notFound();
  }
  const body = await fetchAsset(github, fetchImpl, asset, request);
  if (!body.ok) {
    return new Response(`upstream: ${body.status}`, { status: 502 });
  }

  const feed = name === "latest.json";
  const headers = new Headers({
    "Content-Type": feed ? "application/json" : contentType(name),
    // A stale feed would hide a new version; an archive never changes.
    "Cache-Control": feed ? "no-cache" : "private, max-age=31536000, immutable",
    "X-Content-Type-Options": "nosniff",
  });
  const length = body.headers.get("Content-Length") || String(asset.size);
  headers.set("Content-Length", length);
  if (!feed) {
    headers.set("Content-Disposition", `attachment; filename="${name}"`);
  }
  const response = new Response(request.method === "HEAD" ? null : body.body, {
    status: 200,
    headers,
  });
  if (request.method === "GET" && started(body)) {
    countApp(request, env, fetchImpl, edge, name);
  }
  return response;
}

/** The system a browser says it runs on: "windows", "linux", else "mac". */
function systemOf(userAgent) {
  if (/Windows/i.test(userAgent)) {
    return "windows";
  }
  // Android and ChromeOS name Linux too, and neither runs the Linux build.
  if (/Linux|X11/i.test(userAgent) && !/Android|CrOS/i.test(userAgent)) {
    return "linux";
  }
  return "mac";
}

/**
 * `/download` and `/download/<system>`: the newest release's file for the
 * first of `systems` it has one for, named as it is (`Glint-0.1.1.dmg`).
 * `byAgent` says the system was read from the User-Agent. HEAD answers from the
 * release alone; a range request (a resumed download) gets its part.
 */
async function download(request, env, fetchImpl, edge, systems, byAgent) {
  const unavailable = () =>
    new Response(
      "The download is unavailable right now. Try again in a minute, or write to hello@tryglint.dev.\n",
      {
        status: 503,
        headers: {
          "Content-Type": "text/plain; charset=utf-8",
          "Retry-After": "60",
          "Cache-Control": "no-store",
        },
      },
    );
  if (!env.GITHUB_TOKEN || !env.REPO) {
    return unavailable();
  }
  const github = client(env, fetchImpl);
  let found;
  try {
    found = await findDownload(github, edge, systems);
  } catch {
    return unavailable();
  }
  if (!found) {
    return unavailable();
  }
  let { asset } = found;
  const headers = new Headers({
    "Content-Type": DOWNLOADS[found.system].type,
    "Content-Disposition": `attachment; filename="${asset.name}"`,
    ETag: `"asset-${asset.id}"`,
    "Accept-Ranges": "bytes",
    // The next release replaces it at the same address.
    "Cache-Control": "no-cache",
    "X-Content-Type-Options": "nosniff",
    "X-Robots-Tag": "noindex",
  });
  if (byAgent) {
    headers.set("Vary", "User-Agent");
  }
  if (request.method === "HEAD") {
    headers.set("Content-Length", String(asset.size));
    return new Response(null, { status: 200, headers });
  }
  let body = await fetchAsset(github, fetchImpl, asset, request);
  if (body.status === 404 && edge.cache) {
    // A release replaced since it was looked up: once more, from GitHub.
    found = await findDownload(github, { ...edge, cache: undefined }, systems).catch(() => null);
    if (!found) {
      return unavailable();
    }
    asset = found.asset;
    headers.set("Content-Type", DOWNLOADS[found.system].type);
    headers.set("Content-Disposition", `attachment; filename="${asset.name}"`);
    headers.set("ETag", `"asset-${asset.id}"`);
    body = await fetchAsset(github, fetchImpl, asset, request);
  }
  if (body.status !== 200 && body.status !== 206) {
    return unavailable();
  }
  headers.set("Content-Length", body.headers.get("Content-Length") || String(asset.size));
  const range = body.headers.get("Content-Range");
  if (body.status === 206 && range) {
    headers.set("Content-Range", range);
  }
  const response = new Response(body.body, { status: body.status, headers });
  if (started(body)) {
    countDownload(request, env, fetchImpl, edge, found.system, asset);
  }
  return response;
}

/**
 * Whether GitHub's answer starts a file: the whole of it, or a part from byte 0. A
 * resumed download asks for a later part, and is not a new download.
 */
function started(body) {
  return (
    body.status === 200 ||
    (body.status === 206 && /^bytes 0-/.test(body.headers.get("Content-Range") || ""))
  );
}

/**
 * The `download` event for tryglint.dev's website. It carries the visitor's address
 * and agent, so Umami puts it in the session their page views had. A script has no
 * page session, and Umami drops curl's agent as a bot's: it gets the fixed agent, as
 * does a request with no agent at all. `from` is the link's label (`direct` without
 * one), kept as the link says it.
 */
function countDownload(request, env, fetchImpl, edge, system, asset) {
  const url = new URL(request.url);
  const agent = request.headers.get("User-Agent") || "";
  const from = (url.searchParams.get("from") || "direct").slice(0, LABEL_MAX);
  const script = from === "script" || /curl|wget/i.test(agent);
  send(env, fetchImpl, edge, {
    website: env.STATS_SITE_ID,
    url,
    name: "download",
    data: { system, version: versionOf(asset.name), from, via: script ? "script" : "browser" },
    ip: request.headers.get("CF-Connecting-IP"),
    agent: script || !agent ? STATS_AGENT : agent,
  });
}

/**
 * The app's traffic for the `Glint app` website: `update-check` for the feed and
 * `update` for an archive or installer. Only a running Glint's agent counts, and
 * neither event carries its address, its agent or the feed's secret path: they go
 * with STATS_ADDRESS and STATS_AGENT, so the website has one visitor.
 */
function countApp(request, env, fetchImpl, edge, name) {
  const app = APP_AGENT.exec(request.headers.get("User-Agent") || "");
  if (!app) {
    return;
  }
  const url = new URL(request.url);
  url.pathname = `/${name}`;
  if (name === "latest.json") {
    const country = request.cf?.country;
    send(env, fetchImpl, edge, {
      website: env.STATS_APP_ID,
      url,
      name: "update-check",
      data: country ? { version: app[1], country } : { version: app[1] },
    });
    return;
  }
  const to = versionOf(name);
  const system = systemOfFile(name);
  if (to && system) {
    send(env, fetchImpl, edge, {
      website: env.STATS_APP_ID,
      url,
      name: "update",
      data: { from: app[1], to, system },
    });
  }
}

/**
 * Sends one event to the collect proxy as Umami's `{ type, payload }`, keyed with
 * STATS_KEY, through `edge.defer` (ctx.waitUntil). Nothing it does can fail the
 * answer: it never throws, its promise never rejects, and it gives up after
 * STATS_TIMEOUT_MS. Without the key or the website's id it sends nothing. An event
 * without a visitor's address or agent gets STATS_ADDRESS and STATS_AGENT.
 */
function send(env, fetchImpl, edge, { website, url, name, data, ip, agent }) {
  if (!env.STATS_KEY || !website) {
    return;
  }
  try {
    const headers = {
      "Content-Type": "application/json",
      "User-Agent": "glint-updates",
      "X-Glint-Stats-Key": env.STATS_KEY,
      "X-Glint-Visitor-IP": ip || STATS_ADDRESS,
      "X-Glint-Visitor-Agent": agent || STATS_AGENT,
    };
    const body = JSON.stringify({
      type: "event",
      payload: { website, hostname: url.hostname, url: url.pathname, name, data },
    });
    const sent = Promise.resolve(
      fetchImpl(STATS_URL, {
        method: "POST",
        headers,
        body,
        signal: AbortSignal.timeout(STATS_TIMEOUT_MS),
      }),
    )
      .then((answer) => answer.body?.cancel())
      .catch(() => {});
    edge.defer(sent);
  } catch {
    // A call that throws at once is dropped like one that fails later.
  }
}

/** The version in a file's name (`Glint-0.2.0-…` → `0.2.0`), or `null`. */
function versionOf(name) {
  return /^Glint-(\d+\.\d+\.\d+)/.exec(name)?.[1] ?? null;
}

/** The system a release file is for, by its name, or `null`. */
function systemOfFile(name) {
  if (/-macos-|\.dmg$/.test(name)) {
    return "mac";
  }
  if (/-windows-/.test(name)) {
    return "windows";
  }
  if (/-linux-/.test(name)) {
    return "linux";
  }
  return null;
}

/**
 * `/release.json`: for each system, the file `/download/<system>` serves right now, as
 * `{ version, file, bytes, sha256 }`, or `null` when no published release has one.
 * `sha256` is GitHub's digest of the uploaded file, or `null` when GitHub has none.
 * Only tryglint.dev's server reads it, so it allows no other origin.
 */
async function releaseJson(request, env, fetchImpl, edge) {
  if (!env.GITHUB_TOKEN || !env.REPO) {
    return unavailableText();
  }
  const github = client(env, fetchImpl);
  const answer = {};
  try {
    for (const system of Object.keys(DOWNLOADS)) {
      const found = await findDownload(github, edge, [system]);
      answer[system] = found ? describe(found.asset) : null;
    }
  } catch {
    return unavailableText();
  }
  return new Response(request.method === "HEAD" ? null : JSON.stringify(answer), {
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      "Cache-Control": PUBLIC_CACHE,
      "X-Content-Type-Options": "nosniff",
    },
  });
}

/** What /release.json says of one file. */
function describe(asset) {
  const digest = /^sha256:([0-9a-f]{64})$/.exec(asset.digest || "");
  return {
    version: versionOf(asset.name),
    file: asset.name,
    bytes: asset.size,
    sha256: digest ? digest[1] : null,
  };
}

/**
 * `/changelog.md`: `CHANGELOG.md` at the newest published release's tag, read
 * through the contents API with the worker's token. A tag's file never changes, so it
 * is kept in the edge cache for as long as the release lookup may stand in.
 */
async function changelog(request, env, fetchImpl, edge) {
  if (!env.GITHUB_TOKEN || !env.REPO) {
    return unavailableText();
  }
  const github = client(env, fetchImpl);
  let text;
  try {
    const latest = await latestRelease(github, edge);
    if (!latest) {
      return notFound();
    }
    text = await notesAt(github, edge, latest.tag);
  } catch {
    return unavailableText();
  }
  if (text === null) {
    return notFound();
  }
  return new Response(request.method === "HEAD" ? null : text, {
    headers: {
      "Content-Type": "text/markdown; charset=utf-8",
      "Cache-Control": PUBLIC_CACHE,
      "X-Content-Type-Options": "nosniff",
    },
  });
}

/** `CHANGELOG.md` at `tag`, from the edge cache or GitHub; `null` when the tag has none. */
async function notesAt(github, edge, tag) {
  const key = NOTES_KEY + encodeURIComponent(tag);
  if (edge.cache) {
    const hit = await edge.cache.match(key);
    if (hit) {
      return hit.text();
    }
  }
  const response = await github(`/contents/CHANGELOG.md?ref=${encodeURIComponent(tag)}`, {
    headers: { Accept: "application/vnd.github.raw+json" },
  });
  if (response.status === 404) {
    return null;
  }
  if (!response.ok) {
    throw new Error(`contents ${response.status}`);
  }
  const text = await response.text();
  if (edge.cache) {
    const stored = edge.cache.put(
      key,
      new Response(text, {
        headers: {
          "Content-Type": "text/markdown; charset=utf-8",
          "Cache-Control": `max-age=${STALE_MS / 1000}`,
        },
      }),
    );
    edge.defer(stored);
  }
  return text;
}

/** A plain 503 for tryglint.dev's server, which then keeps its last good value. */
function unavailableText() {
  return new Response("unavailable right now\n", {
    status: 503,
    headers: {
      "Content-Type": "text/plain; charset=utf-8",
      "Retry-After": "60",
      "Cache-Control": "no-store",
    },
  });
}

/** GitHub's API for the repository, with the token. */
function client(env, fetchImpl) {
  return (path, init = {}) =>
    fetchImpl(`${API}/repos/${env.REPO}${path}`, {
      ...init,
      headers: {
        Accept: "application/vnd.github+json",
        Authorization: `Bearer ${env.GITHUB_TOKEN}`,
        "User-Agent": "glint-updates",
        "X-GitHub-Api-Version": "2022-11-28",
        ...(init.headers || {}),
      },
    });
}

/**
 * The file of `asset`. Its API address answers with a redirect to a signed
 * download address; that one is fetched without the token, with the request's
 * range if it has one.
 */
async function fetchAsset(github, fetchImpl, asset, request) {
  const redirect = await github(`/releases/assets/${asset.id}`, {
    headers: { Accept: "application/octet-stream" },
    redirect: "manual",
  });
  if (redirect.status < 300 || redirect.status >= 400) {
    return redirect;
  }
  const location = redirect.headers.get("Location");
  if (!location) {
    return new Response(null, { status: 502 });
  }
  const headers = {};
  for (const name of ["Range", "If-Range"]) {
    const value = request.headers.get(name);
    if (value) {
      headers[name] = value;
    }
  }
  return fetchImpl(location, { method: request.method, headers });
}

/**
 * The newest published release (GitHub's "latest": never a draft or a
 * pre-release) as `{ tag, assets: [{ id, name, size, digest }] }`, or `null` when there
 * is none. Kept in the edge cache: fresh for five minutes, and for a day it
 * stands in when GitHub fails.
 */
async function latestRelease(github, edge) {
  const now = edge.now ? edge.now() : Date.now();
  let cached = null;
  if (edge.cache) {
    const hit = await edge.cache.match(CACHE_KEY);
    if (hit) {
      cached = await hit.json();
      if (now - cached.at < FRESH_MS) {
        return cached.release;
      }
    }
  }
  let release;
  try {
    const response = await github("/releases/latest");
    if (response.status === 404) {
      release = null;
    } else if (!response.ok) {
      throw new Error(`releases/latest ${response.status}`);
    } else {
      const full = await response.json();
      release = {
        tag: full.tag_name,
        assets: (full.assets || []).map(({ id, name, size, digest }) => ({
          id,
          name,
          size,
          digest: digest || null,
        })),
      };
    }
  } catch (error) {
    if (cached && now - cached.at < STALE_MS) {
      return cached.release;
    }
    throw error;
  }
  if (edge.cache) {
    const stored = edge.cache.put(
      CACHE_KEY,
      new Response(JSON.stringify({ at: now, release }), {
        headers: {
          "Content-Type": "application/json",
          "Cache-Control": `max-age=${STALE_MS / 1000}`,
        },
      }),
    );
    edge.defer(stored);
  }
  return release;
}

/** Published releases, newest first (drafts and pre-releases left out). */
async function publishedReleases(github) {
  const list = await github("/releases?per_page=50");
  if (!list.ok) {
    throw new Error(`releases ${list.status}`);
  }
  return (await list.json()).filter((release) => !release.draft && !release.prerelease);
}

/**
 * The asset called `name`: the feed from the newest published release, any
 * other file from the newest published release that has it.
 */
async function findAsset(github, name, edge) {
  const latest = await latestRelease(github, edge);
  const found = latest?.assets.find((a) => a.name === name);
  if (found || name === "latest.json") {
    return found || null;
  }
  for (const release of await publishedReleases(github)) {
    const asset = (release.assets || []).find((a) => a.name === name);
    if (asset) {
      return asset;
    }
  }
  return null;
}

/**
 * The first-download file for the first of `systems` that has one, as
 * `{ asset, system }`: from the newest published release, else from the newest
 * older one that has it.
 */
async function findDownload(github, edge, systems) {
  const among = (assets, system) =>
    (assets || []).find((a) => DOWNLOADS[system].file.test(a.name));
  const latest = await latestRelease(github, edge);
  for (const system of systems) {
    const asset = among(latest?.assets, system);
    if (asset) {
      return { asset, system };
    }
  }
  const releases = await publishedReleases(github);
  for (const system of systems) {
    for (const release of releases) {
      const asset = among(release.assets, system);
      if (asset) {
        return { asset, system };
      }
    }
  }
  return null;
}

/** Whether `secret` hashes to `expected` (lowercase hex SHA-256). */
async function matches(secret, expected) {
  if (!expected || secret.length > 128) {
    return false;
  }
  const digest = await crypto.subtle.digest(
    "SHA-256",
    new TextEncoder().encode(secret),
  );
  const hex = [...new Uint8Array(digest)]
    .map((b) => b.toString(16).padStart(2, "0"))
    .join("");
  // Lengths are equal (64); compare every character regardless of a mismatch.
  let difference = hex.length ^ expected.length;
  for (let i = 0; i < hex.length; i++) {
    difference |= hex.charCodeAt(i) ^ expected.charCodeAt(i);
  }
  return difference === 0;
}

function contentType(name) {
  if (name.endsWith(".tar.gz")) return "application/gzip";
  if (name.endsWith(".dmg")) return "application/x-apple-diskimage";
  if (name.endsWith(".exe")) return "application/vnd.microsoft.portable-executable";
  return "application/octet-stream";
}

function notFound() {
  return new Response("Not Found", {
    status: 404,
    headers: { "Content-Type": "text/plain", "Cache-Control": "no-store" },
  });
}
