// glint-updates: serves Glint's downloads at dl.tryglint.dev from the releases of
// a public GitHub repository (see README.md beside this file).
//
//   GET /download               what the visitor's system installs from, by its User-Agent:
//                               the Windows installer, the Linux archive, else the macOS
//                               disk image (public: tryglint.dev links it)
//   GET /download/mac           the newest release's disk image
//   GET /download/windows       the newest release's installer
//   GET /download/linux         the newest release's Linux archive (what install.sh unpacks)
//   GET /release.json           per system, the file /download/<system> serves: its version,
//                               name, size and SHA-256 (public: tryglint.dev reads it)
//   GET /changelog.md           the newest published release's CHANGELOG.md (public:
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
// It holds no token. Without one GitHub's API answers only 60 times an hour per address, and
// Cloudflare's workers share theirs, so the worker never asks it. It reads the files of a release
// where anyone can download them, and GitHub names no limit for that. Beside the archives it needs
// three that infra/ci/sign-release.sh makes: latest.json, which says the version, SHA256SUMS and
// CHANGELOG.md.
//
// The newest release's latest.json is read once in five minutes per location, and answers every
// installed copy's hourly look. For a day the last one stands in when GitHub fails.
//
// It counts what it serves: a started download of /download and /download/<system> is a `download`
// event for tryglint.dev's website in Umami, and a running Glint's look at the feed and its fetch
// of an update are `update-check` and `update` for the `Glint app` website. The events go to
// tryglint.dev's collect proxy through ctx.waitUntil, so no answer waits on them or changes because
// of them.
//
// Environment: REPO ("owner/name"), PATH_SHA256 (hex), and for the counting STATS_SITE_ID and
// STATS_APP_ID (Umami's website ids, not secret) and STATS_KEY (a secret the collect proxy
// knows). Without STATS_KEY nothing is sent; without an id, nothing for it.

/** A release's version, as infra/ci/sign-release.sh takes it; its tag is `v<version>`. */
const VERSION = /^\d+\.\d+\.\d+(-[0-9A-Za-z.]+)?$/;
/** What the secret path serves beside the feed, by its name; the first group is the version. */
const NAME =
  /^Glint-(\d+\.\d+\.\d+(?:-[0-9A-Za-z.]+?)?)(?:\.dmg|-(?:macos|windows|linux)-[0-9A-Za-z._-]+)$/;
/** What a person downloads the first time, per system, as scripts/release-*.sh name it. */
const DOWNLOADS = {
  mac: (version) => `Glint-${version}.dmg`,
  windows: (version) => `Glint-${version}-windows-x86_64-setup.exe`,
  linux: (version) => `Glint-${version}-linux-x86_64.tar.gz`,
};
/** How long what was read of a release is fresh, and how long it may stand in when GitHub fails. */
const FRESH_MS = 5 * 60 * 1000;
const STALE_MS = 24 * 60 * 60 * 1000;
/** Where the edge cache keeps what was read of a release. Nobody is served from these addresses. */
const KEPT = "https://dl.tryglint.dev/__cache/";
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
  const version = NAME.exec(name)?.[1];
  if ((name !== "latest.json" && !version) || !(await matches(secret, env.PATH_SHA256))) {
    return notFound();
  }
  const github = client(env, fetchImpl);
  let answer;
  try {
    answer = version
      ? await file(request, github, version, name, {
          // A published file never changes.
          "Cache-Control": "private, max-age=31536000, immutable",
        })
      : await feed(request, github, edge);
  } catch (error) {
    return new Response(`upstream: ${error.message}`, { status: 502 });
  }
  if (request.method === "GET" && started(answer)) {
    countApp(request, env, fetchImpl, edge, name);
  }
  return answer ?? notFound();
}

/** `/<secret>/latest.json`: the newest release's feed, or `null` when there is none. */
async function feed(request, github, edge) {
  let release;
  try {
    release = await newestRelease(github, edge);
  } catch (error) {
    if (error instanceof Refused) {
      return elsewhere(error.address);
    }
    throw error;
  }
  return (
    release &&
    text(request, release.feed, {
      "Content-Type": "application/json",
      // A stale feed would hide a new version.
      "Cache-Control": "no-cache",
    })
  );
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
 * `byAgent` says the system was read from the User-Agent.
 */
async function download(request, env, fetchImpl, edge, systems, byAgent) {
  const github = client(env, fetchImpl);
  try {
    // A release withdrawn since it was looked up has no files left: then once more, from GitHub.
    for (const looked of [edge, { ...edge, cache: undefined }]) {
      const release = await newestRelease(github, looked);
      for (const system of release ? systems : []) {
        const name = DOWNLOADS[system](release.version);
        const answer = await file(request, github, release.version, name, {
          "Accept-Ranges": "bytes",
          // The next release replaces it at the same address.
          "Cache-Control": "no-cache",
          "X-Robots-Tag": "noindex",
          ...(byAgent && { Vary: "User-Agent" }),
        });
        if (!answer) {
          continue;
        }
        if (request.method === "GET" && started(answer)) {
          countDownload(request, env, fetchImpl, edge, system, release.version);
        }
        return answer;
      }
    }
  } catch {
    // The same words as for a release without the file.
  }
  return unavailable(
    "The download is unavailable right now. Try again in a minute, or write to hello@tryglint.dev.\n",
  );
}

/**
 * The answer with `name` of the release `version`, `headers` among its own: the file, the part that
 * the request's `Range` asks for, or for HEAD its size alone. `null` when the release has no such
 * file. When GitHub refuses the worker, it sends to where GitHub serves the file to anyone.
 */
async function file(request, github, version, name, headers) {
  const etag = `"${name}"`;
  const sizeOnly = request.method === "HEAD";
  // Whether the request goes on with another file, as it can at /download after a release. A part
  // of this one would not fit what is there, so it gets the whole.
  const another = ![null, etag].includes(request.headers.get("If-Range"));
  // The answer with a part names the size of the whole.
  const range = sizeOnly ? "bytes=0-0" : !another && request.headers.get("Range");
  let upstream;
  try {
    upstream = await github(`/download/v${version}/${name}`, range);
  } catch (error) {
    // GitHub's file host takes no notice of `If-Range`.
    if (error instanceof Refused && !another) {
      return elsewhere(error.address);
    }
    throw error;
  }
  if (!upstream) {
    return null;
  }
  const answer = new Headers({
    "Content-Type": contentType(name),
    "Content-Disposition": `attachment; filename="${name}"`,
    ETag: etag,
    "X-Content-Type-Options": "nosniff",
    ...headers,
  });
  if (sizeOnly) {
    await upstream.body?.cancel();
    answer.set("Content-Length", sizeIn(upstream));
    return new Response(null, { headers: answer });
  }
  for (const header of ["Content-Length", "Content-Range"]) {
    const value = upstream.headers.get(header);
    if (value) {
      answer.set(header, value);
    }
  }
  return new Response(upstream.body, { status: upstream.status, headers: answer });
}

/**
 * Whether an answer starts a file: the whole of it, or a part from byte 0. A
 * resumed download asks for a later part, and is not a new download.
 */
function started(answer) {
  return (
    answer?.status === 200 ||
    (answer?.status === 206 && /^bytes 0-/.test(answer.headers.get("Content-Range") || ""))
  );
}

/**
 * The `download` event for tryglint.dev's website. It carries the visitor's address
 * and agent, so Umami puts it in the session their page views had. A script has no
 * page session, and Umami drops curl's agent as a bot's: it gets the fixed agent, as
 * does a request with no agent at all. `from` is the link's label (`direct` without
 * one), kept as the link says it.
 */
function countDownload(request, env, fetchImpl, edge, system, version) {
  const url = new URL(request.url);
  const agent = request.headers.get("User-Agent") || "";
  const from = (url.searchParams.get("from") || "direct").slice(0, LABEL_MAX);
  const script = from === "script" || /curl|wget/i.test(agent);
  send(env, fetchImpl, edge, {
    website: env.STATS_SITE_ID,
    url,
    name: "download",
    data: { system, version, from, via: script ? "script" : "browser" },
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
  const to = NAME.exec(name)?.[1];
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
 * `{ version, file, bytes, sha256 }`, or `null` when the newest release has none.
 * Only tryglint.dev's server reads it, so it allows no other origin.
 */
function releaseJson(request, env, fetchImpl, edge) {
  const type = "application/json; charset=utf-8";
  return aboutRelease(request, env, fetchImpl, edge, type, async (github, release) => {
    if (!release) {
      return JSON.stringify({ mac: null, windows: null, linux: null });
    }
    const { version } = release;
    return remembered(edge, `release/${version}`, async () => {
      const sums = await digests(github, version);
      const files = await Promise.all(
        Object.entries(DOWNLOADS).map(async ([system, named]) => {
          const name = named(version);
          const bytes = await sizeOf(github, version, name);
          return [system, bytes && { version, file: name, bytes, sha256: sums.get(name) ?? null }];
        }),
      );
      if (!files.some(([, found]) => found)) {
        throw new Error(`${version} was withdrawn`);
      }
      return JSON.stringify(Object.fromEntries(files));
    });
  });
}

/** `/changelog.md`: the newest published release's `CHANGELOG.md`. */
function changelog(request, env, fetchImpl, edge) {
  const type = "text/markdown; charset=utf-8";
  return aboutRelease(request, env, fetchImpl, edge, type, async (github, release) => {
    if (!release) {
      return null;
    }
    return remembered(edge, `changelog/${release.version}`, async () => {
      const answer = await github(`/download/v${release.version}/CHANGELOG.md`);
      return answer && answer.text();
    });
  });
}

/**
 * What tryglint.dev's server reads of the newest release: the text that `say` makes of it, a 404
 * for `null`, and a 503 when GitHub fails, with which that server keeps its last good value.
 */
async function aboutRelease(request, env, fetchImpl, edge, type, say) {
  const github = client(env, fetchImpl);
  let said;
  try {
    said = await say(github, await newestRelease(github, edge));
  } catch {
    return unavailable("unavailable right now\n");
  }
  return said === null
    ? notFound()
    : text(request, said, { "Content-Type": type, "Cache-Control": PUBLIC_CACHE });
}

/** A plain 503 that asks to come back in a minute. */
function unavailable(words) {
  return new Response(words, {
    status: 503,
    headers: {
      "Content-Type": "text/plain; charset=utf-8",
      "Retry-After": "60",
      "Cache-Control": "no-store",
    },
  });
}

/** An answer with `words`, or for HEAD with what it would say about them. */
function text(request, words, headers) {
  const bytes = new TextEncoder().encode(words);
  return new Response(request.method === "HEAD" ? null : bytes, {
    headers: {
      "Content-Length": String(bytes.length),
      "X-Content-Type-Options": "nosniff",
      ...headers,
    },
  });
}

/** Sends to `address`, where GitHub serves the file to anyone. */
function elsewhere(address) {
  return new Response(null, {
    status: 302,
    headers: { Location: address, "Cache-Control": "no-store" },
  });
}

/**
 * GitHub's answer that this address may not ask now. Cloudflare's workers share their addresses, so
 * what others did can bring it on, and who asked the worker may still get the file at `address`.
 */
class Refused extends Error {
  constructor(address, status) {
    super(`GitHub refused: ${status}`);
    this.address = address;
  }
}

/**
 * Fetches a file of the repository's releases (`path` is below `/releases`), or the part of it that
 * `range` names, as anyone can. `null` when there is no such file; every other failure is an error.
 *
 * GitHub answers with a redirect to an address that is good for some minutes. So nothing of it is
 * left to Cloudflare's cache, where the redirect could outlive the address it names.
 */
function client(env, fetchImpl) {
  return async (path, range) => {
    const address = `https://github.com/${env.REPO}/releases${path}`;
    const answer = await fetchImpl(address, {
      headers: { "User-Agent": "glint-updates", ...(range && { Range: range }) },
      redirect: "follow",
      cache: "no-store",
    });
    if (answer.ok) {
      return answer;
    }
    await answer.body?.cancel();
    if (answer.status === 404) {
      return null;
    }
    if (answer.status === 403 || answer.status === 429) {
      throw new Refused(address, answer.status);
    }
    throw new Error(`GitHub ${answer.status}`);
  };
}

/** The size of the whole file, from the answer with a part of it (`bytes 0-0/1234` → `1234`). */
function sizeIn(part) {
  return /\/(\d+)$/.exec(part.headers.get("Content-Range"))[1];
}

/** How many bytes `name` of the release `version` has, or `null` when there is no such file. */
async function sizeOf(github, version, name) {
  const first = await github(`/download/v${version}/${name}`, "bytes=0-0");
  await first?.body?.cancel();
  return first && Number(sizeIn(first));
}

/** The SHA-256 of each file by its name, from the release's `SHA256SUMS`; none without it. */
async function digests(github, version) {
  const answer = await github(`/download/v${version}/SHA256SUMS`);
  const lines = answer ? (await answer.text()).matchAll(/^([0-9a-f]{64}) [ *](\S+)$/gm) : [];
  return new Map([...lines].map(([, sha256, name]) => [name, sha256]));
}

/**
 * The newest published release (GitHub's "latest": never a draft or a
 * pre-release) as `{ version, feed }`, where `feed` is the text of its latest.json, or `null`
 * when there is none.
 */
function newestRelease(github, edge) {
  return remembered(edge, "newest", async () => {
    const answer = await github("/latest/download/latest.json");
    if (!answer) {
      return null;
    }
    const feed = await answer.text();
    const { version } = JSON.parse(feed);
    if (!VERSION.test(version)) {
      throw new Error("latest.json names no version");
    }
    return { version, feed };
  });
}

/**
 * What `read` says of a release, kept in the edge cache under `key`: fresh for five minutes, and
 * for a day it stands in when GitHub fails.
 */
async function remembered(edge, key, read) {
  const now = edge.now ? edge.now() : Date.now();
  const hit = await edge.cache?.match(KEPT + key);
  const kept = hit && (await hit.json());
  if (kept && now - kept.at < FRESH_MS) {
    return kept.said;
  }
  let said;
  try {
    said = await read();
  } catch (error) {
    if (kept && now - kept.at < STALE_MS) {
      return kept.said;
    }
    throw error;
  }
  if (edge.cache) {
    const headers = { "Cache-Control": `max-age=${STALE_MS / 1000}` };
    const stored = new Response(JSON.stringify({ at: now, said }), { headers });
    edge.defer(edge.cache.put(KEPT + key, stored));
  }
  return said;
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
