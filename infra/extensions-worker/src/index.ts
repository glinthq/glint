// glint-extensions: serves Glint's extension store at extensions.tryglint.dev from the releases of
// the repository glinthq/extensions (see README.md beside this file).
//
//   GET /index.json                  the release `index`'s index.json: the store's
//                                    index and its signature, in one file
//   GET /a/<id>-<version>.tar.gz     the release `<id>-<version>`'s archive, streamed
//                                    from GitHub, with Range for a resumed download
//
//   GET /mcp/v0.1/servers… the copy of the MCP Registry (src/mcp/),
//                                    synced every hour by the cron in wrangler.toml
//
//   GET /stats.json installs and ratings (src/reviews/) /session, /reviews/…, /reports/…, /admin/…
//   the reviews API (src/reviews/api.ts)
//
// Anything else is a 404. The worker vouches for nothing: Glint takes an index
// only with the store key's signature, and an archive only with the size and
// SHA-256 the signed index gives. It is a worker of its own, apart from
// dl.tryglint.dev, so the store never shares a path, a token or a cache with
// Glint's updates.
//
// Without GITHUB_TOKEN the repository must be public: a release's file comes from
// its public download address, and nothing secret is sent. For a private
// repository GITHUB_TOKEN is set, and the worker reads the release through
// GitHub's API with it: the API names the file's asset and redirects to a signed
// download address, which is fetched without the token. The token goes to
// api.github.com and nowhere else, never follows a redirect, and is in no answer
// and no log. Making the repository public needs no
// change here; the secret can then be deleted.
//
// Environment: REPO ("owner/name"); GITHUB_TOKEN (a secret, only for a
// private repository: a fine-grained token that can read its contents); and what
// ReviewsEnv in src/reviews/api.ts lists, for install counts and reviews.
//
// The file is TypeScript with types only (no enums, namespaces or parameter
// properties), so Node runs its tests as they are and Wrangler deploys it.

import type { D1Database } from "./mcp/db.ts";
import { mcpApi } from "./mcp/api.ts";
import { syncRun } from "./mcp/sync.ts";
import { type Published, type ReviewsEnv, reviewsApi, stats } from "./reviews/api.ts";
import { countInstall, forgetDays } from "./reviews/counts.ts";

/** What the worker reads from its environment. */
export interface Env extends ReviewsEnv {
  REPO?: string;
  /** A fine-grained token that can read the repository's contents; set only when it is private. */
  GITHUB_TOKEN?: string;
  /** The D1 database `mcp-registry`: the copy of the MCP Registry. */
  MCP_REGISTRY?: D1Database;
}

/** The `fetch` the worker calls (the platform's, or a test's). */
export type FetchLike = (input: string, init?: RequestInit & { cf?: unknown }) => Promise<Response>;

/**
 * Cloudflare's edge cache, and a way to finish work after the answer has gone
 * (`caches.default` and `ctx.waitUntil`; tests pass their own or nothing). Only
 * the token's path uses it: the public path's index is cached by Cloudflare itself.
 */
export interface Edge {
  cache?: {
    match(key: string): Promise<Response | undefined>;
    put(key: string, response: Response): Promise<void>;
  };
  defer?: (promise: Promise<unknown>) => void;
  /** The time now, when a test sets it. */
  now?: Date;
}

/** GitHub's API for one repository, with the token: `path` below `/repos/<owner>/<name>`. */
type GitHub = (path: string, accept?: string) => Promise<Response>;

/** What the token's path reads a private repository's releases with. */
interface Private {
  repo: string;
  github: GitHub;
  fetchImpl: FetchLike;
  edge: Edge;
}

/** An archive's name: the extension's id, then its version (semver). */
const ARCHIVE = /^([a-z0-9][a-z0-9-]{1,39}?)-(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?)\.tar\.gz$/;
/** How long the index may be kept: a new one goes out within five minutes. */
const INDEX_CACHE = "public, max-age=300";
/** An archive never changes: CI builds each version once, and never again. */
const ARCHIVE_CACHE = "public, max-age=31536000, immutable";
/** GitHub's API: the one address the token is sent to. */
const API = "https://api.github.com";
/** Where the token's path keeps what it fetched in the edge cache (never served to anyone). */
const KEPT = "https://extensions.tryglint.dev/__cache/";
/** How long the token's path keeps the index at the edge, as the public path's fetch does. */
const INDEX_KEPT_SECONDS = 300;
/**
 * How long the token's path keeps an archive's asset at the edge. CI publishes a
 * version once and never replaces its file, so the asset found stays right.
 */
const ARCHIVE_KEPT_SECONDS = 86400;
/** How long installs and ratings are kept, at the edge and by who asks. */
const STATS_KEPT_SECONDS = 3600;

export default {
  async fetch(request: Request, env: Env, ctx: { waitUntil(promise: Promise<unknown>): void }): Promise<Response> {
    // A wrapper, so that however the code calls it, the runtime's fetch is called
    // without a `this` of another object.
    const fetchImpl: FetchLike = (url, init) => fetch(url, init);
    return handle(request, env, fetchImpl, {
      cache: (caches as unknown as { default: NonNullable<Edge["cache"]> }).default,
      defer: (promise) => ctx.waitUntil(promise),
    });
  },

  /**
   * The cron (every 10 minutes): one bounded run of the MCP Registry's sync, and the end of the
   * install counts' days.
   */
  async scheduled(controller: { scheduledTime: number }, env: Env, ctx: { waitUntil(promise: Promise<unknown>): void }): Promise<void> {
    if (env.REVIEWS) {
      ctx.waitUntil(
        forgetDays(env.REVIEWS, new Date(controller.scheduledTime)).catch((error: unknown) =>
          console.log(`install counts: ${error instanceof Error ? error.message : String(error)}`),
        ),
      );
    }
    if (!env.MCP_REGISTRY) {
      return;
    }
    const fetchImpl: FetchLike = (url, init) => fetch(url, init);
    ctx.waitUntil(
      syncRun(env.MCP_REGISTRY, fetchImpl, new Date(controller.scheduledTime)).then(
        (result) => {
          if (result.error) {
            console.log(`mcp sync stopped after ${result.requests} requests: ${result.error}`);
          }
        },
        (error: unknown) => console.log(`mcp sync failed: ${error instanceof Error ? error.message : String(error)}`),
      ),
    );
  },
};

/**
 * The worker's logic, with `fetchImpl` for the network and `edge` for the edge
 * cache (tests pass their own or nothing).
 */
export async function handle(request: Request, env: Env, fetchImpl: FetchLike, edge: Edge = {}): Promise<Response> {
  const url = new URL(request.url);
  const path = url.pathname;
  const now = edge.now ?? new Date();
  const repo = env.REPO || "glinthq/extensions";
  // A private repository's releases are read through the API with the token; a
  // public one's from their public addresses, with nothing secret.
  const github = env.GITHUB_TOKEN ? client(repo, env.GITHUB_TOKEN, fetchImpl) : null;
  const published = () => publishedIn(repo, fetchImpl, github, edge);
  const review = await reviewsApi(request, path, url, { env, fetchImpl, now, published });
  if (review) {
    return request.method === "HEAD" ? new Response(null, { status: review.status, headers: review.headers }) : review;
  }
  if (request.method !== "GET" && request.method !== "HEAD") {
    return notFound();
  }
  if (path.startsWith("/mcp/")) {
    const answer = await mcpApi(path, url, env.MCP_REGISTRY);
    if (answer) {
      return request.method === "HEAD" ? new Response(null, { status: answer.status, headers: answer.headers }) : answer;
    }
    return notFound();
  }
  if (path === "/stats.json" && env.REVIEWS) {
    return statsFile(request, env.REVIEWS, edge);
  }
  if (path === "/index.json") {
    return index(request, repo, fetchImpl, github, edge);
  }
  const archive = /^\/a\/([^/]+)$/.exec(path);
  if (archive && ARCHIVE.test(archive[1])) {
    const answer = await archiveFile(request, repo, archive[1], fetchImpl, github, edge);
    const address = request.headers.get("CF-Connecting-IP");
    // Glint says why it downloads: only a new install that got its archive counts.
    if (request.method === "GET" && answer.ok && url.searchParams.get("reason") === "install" && env.REVIEWS && address) {
      const extension = ARCHIVE.exec(archive[1])?.[1] ?? "";
      const counted = countInstall(env.REVIEWS, extension, address, now).catch((error: unknown) =>
        // A count that fails costs nobody the archive.
        console.error("install counts:", error instanceof Error ? error.message : String(error)),
      );
      if (edge.defer) {
        edge.defer(counted);
      } else {
        await counted;
      }
    }
    return answer;
  }
  return notFound();
}

/** The extensions the store's index lists; null when it cannot be read. */
async function publishedIn(
  repo: string,
  fetchImpl: FetchLike,
  github: GitHub | null,
  edge: Edge,
): Promise<Published[] | null> {
  const answer = await index(new Request("https://extensions.tryglint.dev/index.json"), repo, fetchImpl, github, edge);
  if (!answer.ok) {
    await answer.body?.cancel();
    return null;
  }
  try {
    const { extensions } = JSON.parse((await answer.json()).payload);
    return Array.isArray(extensions) ? extensions : null;
  } catch {
    return null;
  }
}

/** `/stats.json`: each extension's installs and rating, read from the database once an hour. */
async function statsFile(request: Request, db: D1Database, edge: Edge): Promise<Response> {
  const key = `${KEPT}stats.json`;
  let text = await (await recall(edge, key))?.text();
  if (text === undefined) {
    try {
      text = JSON.stringify({ extensions: await stats(db) });
    } catch (error) {
      console.error("stats:", error instanceof Error ? error.message : String(error));
      return unavailable();
    }
    await keep(edge, key, text, STATS_KEPT_SECONDS);
  }
  return new Response(request.method === "HEAD" ? null : text, {
    status: 200,
    headers: {
      "Content-Type": "application/json",
      "Cache-Control": `public, max-age=${STATS_KEPT_SECONDS}`,
      "X-Content-Type-Options": "nosniff",
    },
  });
}

/** A release's file on GitHub: its public download address. */
function releaseFile(repo: string, tag: string, file: string): string {
  return `https://github.com/${repo}/releases/download/${encodeURIComponent(tag)}/${encodeURIComponent(file)}`;
}

/** `/index.json`: the release `index`'s index.json. */
async function index(
  request: Request,
  repo: string,
  fetchImpl: FetchLike,
  github: GitHub | null,
  edge: Edge,
): Promise<Response> {
  let upstream: Response;
  try {
    upstream = github
      ? await privateIndex({ repo, github, fetchImpl, edge })
      : await fetchImpl(releaseFile(repo, "index", "index.json"), {
          method: "GET",
          redirect: "follow",
          cf: { cacheTtl: 300, cacheEverything: true },
        });
  } catch (error) {
    // What failed, for `wrangler tail`; it never holds the token, which only goes
    // into a request's headers.
    console.error("store worker:", error instanceof Error ? error.message : String(error));
    return unavailable();
  }
  if (upstream.status === 404) {
    await upstream.body?.cancel();
    return notFound();
  }
  if (!upstream.ok) {
    await upstream.body?.cancel();
    return unavailable();
  }
  const headers = new Headers({
    "Content-Type": "application/json",
    "Cache-Control": INDEX_CACHE,
    "X-Content-Type-Options": "nosniff",
  });
  const length = upstream.headers.get("Content-Length");
  if (length) {
    headers.set("Content-Length", length);
  }
  if (request.method === "HEAD") {
    await upstream.body?.cancel();
    return new Response(null, { status: 200, headers });
  }
  return new Response(upstream.body, { status: 200, headers });
}

/** `/a/<id>-<version>.tar.gz`: that release's archive, a range of it when asked. */
async function archiveFile(
  request: Request,
  repo: string,
  file: string,
  fetchImpl: FetchLike,
  github: GitHub | null,
  edge: Edge,
): Promise<Response> {
  const tag = file.slice(0, -".tar.gz".length);
  const forwarded: Record<string, string> = {};
  for (const name of ["Range", "If-Range"]) {
    const value = request.headers.get(name);
    if (value) {
      forwarded[name] = value;
    }
  }
  let upstream: Response;
  try {
    upstream = github
      ? await privateFile(
          { repo, github, fetchImpl, edge },
          tag,
          file,
          { method: request.method, headers: forwarded },
          ARCHIVE_KEPT_SECONDS,
        )
      : await fetchImpl(releaseFile(repo, tag, file), {
          method: request.method,
          headers: forwarded,
          redirect: "follow",
          // GitHub redirects to an address that is good for about an hour. Kept by Cloudflare,
          // the redirect could outlive that address, and once the archive itself was dropped
          // from the cache, nobody there could install it until the redirect went too.
          cache: "no-store",
        });
  } catch (error) {
    // What failed, for `wrangler tail`; it never holds the token, which only goes
    // into a request's headers.
    console.error("store worker:", error instanceof Error ? error.message : String(error));
    return unavailable();
  }
  if (upstream.status === 404) {
    await upstream.body?.cancel();
    return notFound();
  }
  if (upstream.status === 416) {
    await upstream.body?.cancel();
    return new Response(null, {
      status: 416,
      headers: { "Content-Range": upstream.headers.get("Content-Range") || "bytes */0" },
    });
  }
  if (upstream.status !== 200 && upstream.status !== 206) {
    await upstream.body?.cancel();
    return unavailable();
  }
  const headers = new Headers({
    "Content-Type": "application/gzip",
    "Content-Disposition": `attachment; filename="${file}"`,
    "Cache-Control": ARCHIVE_CACHE,
    "Accept-Ranges": "bytes",
    "X-Content-Type-Options": "nosniff",
  });
  for (const name of ["Content-Length", "Content-Range", "ETag", "Last-Modified"]) {
    const value = upstream.headers.get(name);
    if (value) {
      headers.set(name, value);
    }
  }
  if (request.method === "HEAD") {
    await upstream.body?.cancel();
    return new Response(null, { status: upstream.status, headers });
  }
  return new Response(upstream.body, { status: upstream.status, headers });
}

/**
 * GitHub's API for `repo`, with the token. The token goes to api.github.com and
 * nowhere else: a redirect comes back as it is (`redirect: "manual"`) and is
 * never followed with the token.
 */
function client(repo: string, token: string, fetchImpl: FetchLike): GitHub {
  return (path, accept = "application/vnd.github+json") =>
    fetchImpl(`${API}/repos/${repo}${path}`, {
      method: "GET",
      redirect: "manual",
      headers: {
        Accept: accept,
        Authorization: `Bearer ${token}`,
        "User-Agent": "glint-extensions",
        "X-GitHub-Api-Version": "2022-11-28",
      },
    });
}

/**
 * The private repository's index.json, as its public address would answer: 200
 * with the file, a 404, or GitHub's failure. It is kept at the edge for five
 * minutes, as the public path's fetch is, so the API is asked at most once in five
 * minutes per Cloudflare location. Its asset is looked up every time, since CI
 * replaces the file (and so its asset) with each new index.
 */
async function privateIndex(from: Private): Promise<Response> {
  const key = `${KEPT}${from.repo}/index.json`;
  const kept = await recall(from.edge, key);
  if (kept) {
    return whole(await kept.arrayBuffer());
  }
  const upstream = await privateFile(from, "index", "index.json", { method: "GET", headers: {} }, 0);
  if (upstream.status !== 200) {
    return upstream;
  }
  const bytes = await upstream.arrayBuffer();
  await keep(from.edge, key, bytes, INDEX_KEPT_SECONDS);
  return whole(bytes);
}

/**
 * `file` of the private release `tag`, as its public address would answer. The
 * release names the file's asset; the asset's API address redirects to a signed
 * download address, fetched without the token with `request`'s method and headers
 * (a range). A release or file that is not there is a 404; GitHub failing comes
 * back as its failure. With `keepSeconds`, the asset found is kept at the edge
 * that long.
 */
async function privateFile(
  from: Private,
  tag: string,
  file: string,
  request: { method: string; headers: Record<string, string> },
  keepSeconds: number,
): Promise<Response> {
  const asset = await findAsset(from, tag, file, keepSeconds);
  if (asset instanceof Response) {
    return asset;
  }
  const answer = await from.github(`/releases/assets/${asset}`, "application/octet-stream");
  if (answer.status < 300 || answer.status >= 400) {
    // The file itself (GitHub may stream it), a 404, or a failure.
    if (answer.status >= 400 && answer.status !== 404) {
      console.error(`store worker: GitHub answered ${answer.status} for the asset ${asset}`);
    }
    return answer;
  }
  await answer.body?.cancel();
  const location = answer.headers.get("Location");
  if (!location) {
    return new Response(null, { status: 502 });
  }
  // The signed address carries its own permission, for a few minutes: no token.
  // Called on its own, never as `from.fetchImpl(…)`: the runtime's fetch throws
  // "Illegal invocation" when it gets another object as `this`.
  const fetchImpl = from.fetchImpl;
  return fetchImpl(new URL(location, API).href, {
    method: request.method,
    headers: request.headers,
    redirect: "follow",
  });
}

/**
 * The id of `file`'s asset in the release `tag`, or the answer to give instead: a
 * 404 when the release or the file is not there, a 502 when GitHub fails. What is
 * not there is never kept: it may be published a minute later.
 */
async function findAsset(from: Private, tag: string, file: string, keepSeconds: number): Promise<number | Response> {
  const key = `${KEPT}${from.repo}/asset/${encodeURIComponent(file)}`;
  if (keepSeconds) {
    const kept = await recall(from.edge, key);
    // An entry that does not read as one is a miss.
    const id = await kept?.json().then(
      (entry) => entry?.id,
      () => undefined,
    );
    if (Number.isSafeInteger(id)) {
      return id;
    }
  }
  const release = await from.github(`/releases/tags/${encodeURIComponent(tag)}`);
  if (!release.ok) {
    await release.body?.cancel();
    if (release.status !== 404) {
      // GitHub's own answer, for `wrangler tail` (no token in it).
      console.error(`store worker: GitHub answered ${release.status} for the release ${tag}`);
    }
    return new Response(null, { status: release.status === 404 ? 404 : 502 });
  }
  const { assets } = await release.json();
  const asset = Array.isArray(assets) ? assets.find((a) => a?.name === file) : undefined;
  if (!asset || !Number.isSafeInteger(asset.id)) {
    return new Response(null, { status: 404 });
  }
  if (keepSeconds) {
    await keep(from.edge, key, JSON.stringify({ id: asset.id }), keepSeconds);
  }
  return asset.id;
}

/** A whole file, as GitHub would answer with it. */
function whole(bytes: ArrayBuffer): Response {
  return new Response(bytes, { status: 200, headers: { "Content-Length": String(bytes.byteLength) } });
}

/** What the edge cache keeps under `key`; a cache that fails is a miss. */
async function recall(edge: Edge, key: string): Promise<Response | undefined> {
  if (!edge.cache) {
    return undefined;
  }
  try {
    return await edge.cache.match(key);
  } catch {
    return undefined;
  }
}

/**
 * Keeps `body` at the edge under `key` for `seconds`, after the answer when the
 * platform allows it. A cache that fails loses only the shortcut.
 */
async function keep(edge: Edge, key: string, body: ArrayBuffer | string, seconds: number): Promise<void> {
  const cache = edge.cache;
  if (!cache) {
    return;
  }
  const stored = (async () => {
    try {
      await cache.put(key, new Response(body, { headers: { "Cache-Control": `max-age=${seconds}` } }));
    } catch {
      // The next request asks GitHub again.
    }
  })();
  if (edge.defer) {
    edge.defer(stored);
  } else {
    await stored;
  }
}

function notFound(): Response {
  return new Response("Not Found\n", {
    status: 404,
    headers: { "Content-Type": "text/plain", "Cache-Control": "no-store" },
  });
}

function unavailable(): Response {
  return new Response("The extension store is unavailable right now. Glint tries again by itself.\n", {
    status: 503,
    headers: {
      "Content-Type": "text/plain; charset=utf-8",
      "Retry-After": "60",
      "Cache-Control": "no-store",
    },
  });
}
