// The worker against a stand-in GitHub and tryglint.dev's collect proxy: npm test
import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";

import { handle } from "../src/index.js";

const SECRET = "0123456789abcdef0123";
const FEED = `/${SECRET}/latest.json`;
const API = "https://api.github.com/repos/glinthq/glint";
const ENV = {
  REPO: "glinthq/glint",
  PATH_SHA256: createHash("sha256").update(SECRET).digest("hex"),
  GITHUB_TOKEN: "test-token",
};
const STATS_ENV = { ...ENV, STATS_KEY: "stats-key", STATS_SITE_ID: "site-website-id", STATS_APP_ID: "app-website-id" };
const VISITOR_IP = "203.0.113.7";
const NOTES = "# Release notes\n\n## 0.2.0 — 2026-11-25\n\n- **Editor:** Faster.\n";

const WINDOWS =
  "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36";
const LINUX = "Mozilla/5.0 (X11; Linux x86_64; rv:132.0) Gecko/20100101 Firefox/132.0";
const MAC =
  "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Safari/605.1.15";
const ANDROID =
  "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Mobile Safari/537.36";
const CHROMEOS =
  "Mozilla/5.0 (X11; CrOS x86_64 14541.0.0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36";

/** What each file is, and its name in a release. */
const DMG = ["Glint-0.2.0.dmg", "application/x-apple-diskimage"];
const SETUP = ["Glint-0.2.0-windows-x86_64-setup.exe", "application/vnd.microsoft.portable-executable"];
const ARCHIVE = ["Glint-0.2.0-linux-x86_64.tar.gz", "application/gzip"];
const NEWEST = [
  "latest.json",
  "Glint-0.2.0-macos-universal.tar.gz",
  DMG[0],
  SETUP[0],
  ARCHIVE[0],
  "Glint-0.2.0-windows-x86_64.tar.gz",
];

/**
 * The worker with GitHub and the collect proxy around it. The newest release is 0.2.0, without the
 * files in `without`; before it come a draft and a pre-release, after it 0.1.0. A file's text is
 * "the bytes of <name>", and its digest two hex digits of its own over and over. `latest: false` is
 * a repository whose newest release GitHub does not know.
 */
function worker({ env = ENV, latest = true, without = [], stats = async () => Response.json({}) } = {}) {
  const asset = (name) => ({ name, id: name, size: `the bytes of ${name}`.length });
  const digests = { [DMG[0]]: "0a", [SETUP[0]]: "9b", [ARCHIVE[0]]: "1f" };
  const newest = {
    tag_name: "v0.2.0",
    assets: NEWEST.filter((name) => !without.includes(name))
      .map((name) => ({ ...asset(name), digest: name in digests ? `sha256:${digests[name].repeat(32)}` : null })),
  };
  const releases = [
    {
      tag_name: "v0.3.0",
      draft: true,
      assets: [asset("Glint-0.3.0-macos-universal.tar.gz"), asset("Glint-0.3.0.dmg")],
    },
    { tag_name: "v0.2.1", prerelease: true, assets: [asset("Glint-0.2.1.dmg")] },
    newest,
    { tag_name: "v0.1.0", assets: [asset("Glint-0.1.0.dmg")] },
  ];
  const github = { fails: 0 };
  const asked = [];
  const wrong = [];
  const events = [];

  function answer(url, init) {
    if (github.fails && url.startsWith(API)) {
      return new Response("failing", { status: github.fails });
    }
    if (url === `${API}/releases/latest`) {
      return latest ? Response.json(newest) : new Response("{}", { status: 404 });
    }
    if (url.startsWith(`${API}/releases?`)) {
      return Response.json(releases);
    }
    // The file itself, not what the API says about it.
    const raw = init.headers?.Accept === "application/vnd.github.raw+json";
    if (raw && url === `${API}/contents/CHANGELOG.md?ref=v0.2.0`) {
      return new Response(NOTES);
    }
    const file = /\/releases\/assets\/(.+)$/.exec(url);
    if (file && init.redirect === "manual") {
      return new Response(null, { status: 302, headers: { Location: `https://objects.example/${file[1]}?sig=1` } });
    }
    const signed = /^https:\/\/objects\.example\/(.+)\?sig=1$/.exec(url);
    if (!signed) {
      wrong.push(`asked for ${url}`);
      return new Response("unexpected", { status: 500 });
    }
    const text = `the bytes of ${signed[1]}`;
    const part = /^bytes=(\d+)-(\d+)$/.exec(init.headers?.Range ?? "");
    if (!part) {
      return new Response(text, { headers: { "Content-Length": String(text.length) } });
    }
    const [from, to] = [Number(part[1]), Number(part[2])];
    return new Response(text.slice(from, to + 1), {
      status: 206,
      headers: { "Content-Length": String(to + 1 - from), "Content-Range": `bytes ${from}-${to}/${text.length}` },
    });
  }

  // Not async: a `stats` that throws throws from the call itself.
  function fetchImpl(url, init = {}) {
    if (url === "https://tryglint.dev/a/api/send") {
      const { type, payload } = JSON.parse(init.body);
      events.push({ type, method: init.method, headers: new Headers(init.headers), signal: init.signal, payload });
      return stats(url, init);
    }
    asked.push(url);
    // GitHub's token goes to its API, and never to the signed address of a file.
    if ((init.headers?.Authorization === "Bearer test-token") !== url.startsWith(`${API}/`)) {
      wrong.push(`${url}: ${init.headers?.Authorization}`);
    }
    return Promise.resolve(answer(url, init));
  }

  const kept = new Map();
  const handed = [];
  const edge = {
    cache: {
      match: async (key) => (kept.has(key) ? new Response(kept.get(key)) : undefined),
      put: async (key, response) => void kept.set(key, await response.text()),
    },
    now: () => edge.time,
    time: 1_000_000,
    // `ctx.waitUntil`.
    defer: (promise) => handed.push(promise),
  };

  /** A request as Cloudflare hands it to the worker, and all that the answer says. */
  async function ask(path, { method = "GET", cf, cached = false, ...headers } = {}) {
    const request = new Request(`https://dl.tryglint.dev${path}`, {
      method,
      headers: { "CF-Connecting-IP": VISITOR_IP, ...headers },
    });
    Object.defineProperty(request, "cf", { value: cf });
    const response = await handle(request, env, fetchImpl, cached ? edge : { defer: edge.defer });
    const said = { status: response.status, headers: Object.fromEntries(response.headers) };
    said.body = await response.text();
    assert.deepEqual(wrong, []);
    return said;
  }

  return { ask, asked, github, edge, kept, handed, events };
}

test("the secret path serves the files of published releases alone", async () => {
  const { ask } = worker();
  for (const [file, type, caching] of [
    // A stale feed would hide a new version.
    ["latest.json", "application/json", "no-cache"],
    ["Glint-0.2.0-macos-universal.tar.gz", "application/gzip", "private, max-age=31536000, immutable"],
    [...SETUP, "private, max-age=31536000, immutable"],
    [...ARCHIVE, "private, max-age=31536000, immutable"],
    // Of an older release.
    ["Glint-0.1.0.dmg", "application/x-apple-diskimage", "private, max-age=31536000, immutable"],
  ]) {
    const { status, headers, body } = await ask(`/${SECRET}/${file}`);
    assert.deepEqual([status, body], [200, `the bytes of ${file}`]);
    assert.equal(headers["content-type"], type, file);
    assert.equal(headers["cache-control"], caching, file);
    assert.equal(headers["content-length"], String(body.length), file);
  }
  // A draft's, and a pre-release's.
  for (const file of ["Glint-0.3.0-macos-universal.tar.gz", "Glint-0.2.1.dmg"]) {
    assert.equal((await ask(`/${SECRET}/${file}`)).status, 404, file);
  }
  assert.equal((await worker({ latest: false }).ask(FEED)).status, 404);
});

test("HEAD and a part of a file", async () => {
  const { ask, asked } = worker();
  for (const path of [FEED, "/release.json", "/changelog.md", "/download"]) {
    asked.length = 0;
    const { status, body } = await ask(path, { method: "HEAD" });
    assert.deepEqual([status, body], [200, ""], path);
  }
  // Of the last one the file itself is not asked for.
  assert.deepEqual(asked, [`${API}/releases/latest`]);
  assert.equal((await ask("/download", { method: "HEAD" })).headers["content-length"], "28");
  // A download that goes on where it was cut off.
  const { status, headers, body } = await ask("/download", { Range: "bytes=4-8" });
  assert.deepEqual([status, body, headers["content-range"], headers["content-length"]],
    [206, "bytes", "bytes 4-8/28", "5"]);
});

test("anything else is a bare 404 and never reaches GitHub", async () => {
  const { ask, asked } = worker();
  for (const [path, method] of [
    ["/"],
    ["/latest.json"],
    ["/wrong-secret/latest.json"],
    [`/${SECRET}`],
    [`/${SECRET}/`],
    [`/${SECRET}/a/latest.json`],
    [`/${SECRET}/..%2Flatest.json`],
    [`/${SECRET.toUpperCase()}/latest.json`],
    [FEED, "POST"],
    ["/Download"],
    ["/downloads"],
    ["/download/x"],
    ["/download/Windows"],
    ["/download/constructor"],
    ["/download/mac/x"],
    ["/download", "POST"],
  ]) {
    const { status, body } = await ask(path, { method });
    assert.deepEqual([status, body], [404, "Not Found"], `${method} ${path}`);
  }
  assert.equal((await ask("/robots.txt")).body, "User-agent: *\nDisallow: /\n");
  assert.deepEqual(asked, []);
});

test("what is said when GitHub or the token fails", async () => {
  for (const [path, noToken, refused] of [
    // Not a 404, which would say that there is no update.
    [FEED, 503, 502],
    ["/download", 503, 503],
    ["/release.json", 503, 503],
    ["/changelog.md", 503, 503],
  ]) {
    const without = await worker({ env: { ...ENV, GITHUB_TOKEN: "" } }).ask(path);
    const failing = worker();
    failing.github.fails = 401;
    const said = await failing.ask(path);
    assert.deepEqual([without.status, said.status], [noToken, refused], path);
    if (path !== FEED) {
      for (const { headers } of [without, said]) {
        assert.deepEqual([headers["retry-after"], headers["cache-control"]], ["60", "no-store"], path);
      }
    }
    if (path === "/download") {
      assert.match(said.body, /unavailable right now.*hello@tryglint\.dev/, "a visitor reads it");
    }
  }
});

test("which file each download address serves", async () => {
  const older = ["Glint-0.1.0.dmg", DMG[1]];
  const others = { without: [SETUP[0], ARCHIVE[0]] };
  for (const [path, agent, [name, type], releases] of [
    ["/download/", "", DMG],
    ["/download", MAC, DMG],
    ["/download", WINDOWS, SETUP],
    ["/download", LINUX, ARCHIVE],
    // These say Linux too, and run none of the builds.
    ["/download", ANDROID, DMG],
    ["/download", CHROMEOS, DMG],
    ["/download", "curl/8.7.1", DMG],
    // Whatever the browser, when the address names the system.
    ["/download/mac", WINDOWS, DMG],
    ["/download/windows", MAC, SETUP],
    ["/download/linux", MAC, ARCHIVE],
    // The newest release that has one, never a draft or a pre-release.
    ["/download", MAC, older, { without: [DMG[0]] }],
    ["/download", MAC, DMG, { latest: false }],
    // No release has a file for the visitor's system.
    ["/download", WINDOWS, DMG, others],
    ["/download", LINUX, DMG, others],
  ]) {
    const { status, headers, body } = await worker(releases).ask(path, { "User-Agent": agent });
    assert.deepEqual([status, body], [200, `the bytes of ${name}`], `${path} ${agent}`);
    const { "x-content-type-options": _, ...said } = headers;
    assert.deepEqual(said, {
      "accept-ranges": "bytes",
      // The next release replaces it at the same address.
      "cache-control": "no-cache",
      "content-disposition": `attachment; filename="${name}"`,
      "content-length": String(body.length),
      "content-type": type,
      etag: `"asset-${name}"`,
      "x-robots-tag": "noindex",
      ...(path.length > "/download/".length ? {} : { vary: "User-Agent" }),
    }, `${path} ${agent}`);
  }
  for (const path of ["/download/windows", "/download/linux"]) {
    assert.equal((await worker(others).ask(path)).status, 503, path);
  }
});

test("the newest release is looked up once in five minutes and kept a day", async () => {
  const { ask, asked, github, edge, kept, handed } = worker();
  const paths = [FEED, "/download/mac?from=hero", "/download/mac?from=menu", "/release.json", "/changelog.md"];
  const all = async () => {
    const answers = [];
    for (const path of paths) {
      answers.push(await ask(path, { cached: true }));
    }
    return answers;
  };
  const times = (part) => asked.filter((url) => url.includes(part)).length;
  const first = await all();
  assert.deepEqual(first.map(({ status }) => status), [200, 200, 200, 200, 200]);
  assert.deepEqual(await all(), first);
  assert.deepEqual([times("/releases/latest"), times("/contents/")], [1, 1]);
  // One entry for the release, whatever a link's label is, and one for a tag's notes.
  assert.equal(kept.size, 2);
  assert.equal(handed.length, 2, "written after the answer, through ctx.waitUntil");
  assert.equal(times("from="), 0);
  edge.time += 6 * 60 * 1000;
  assert.deepEqual(await all(), first);
  assert.equal(times("/releases/latest"), 2);
  // While GitHub does not know its releases, the last answer stands in for a day.
  const lookups = /\/releases\/latest$|\/contents\//;
  github.fails = 500;
  edge.time += 23 * 60 * 60 * 1000;
  const later = await all();
  assert.deepEqual(later.slice(3), first.slice(3));
  assert.ok(asked.some((url) => lookups.test(url)));
  edge.time += 60 * 60 * 1000;
  assert.deepEqual((await all()).map(({ status }) => status), [502, 503, 503, 503, 503]);
});

test("/release.json names what /download/<system> serves", async () => {
  const { status, headers, body } = await worker().ask("/release.json");
  assert.equal(status, 200);
  assert.equal(headers["content-type"], "application/json; charset=utf-8");
  assert.equal(headers["cache-control"], "public, max-age=300");
  // tryglint.dev's server reads it, and no other site's page.
  assert.equal(headers["access-control-allow-origin"], undefined);
  assert.deepEqual(JSON.parse(body), {
    mac: { version: "0.2.0", file: DMG[0], bytes: 28, sha256: "0a".repeat(32) },
    windows: { version: "0.2.0", file: SETUP[0], bytes: 49, sha256: "9b".repeat(32) },
    linux: { version: "0.2.0", file: ARCHIVE[0], bytes: 44, sha256: "1f".repeat(32) },
  });
  // From an older release, whose file has no digest; and none for a system without a file.
  const few = await worker({ without: [DMG[0], SETUP[0], ARCHIVE[0]] }).ask("/release.json");
  assert.deepEqual(JSON.parse(few.body), {
    mac: { version: "0.1.0", file: "Glint-0.1.0.dmg", bytes: 28, sha256: null },
    windows: null,
    linux: null,
  });
});

test("/changelog.md is CHANGELOG.md at the newest release's tag", async () => {
  const { status, headers, body } = await worker().ask("/changelog.md");
  assert.deepEqual([status, body], [200, NOTES]);
  assert.equal(headers["content-type"], "text/markdown; charset=utf-8");
  assert.equal(headers["cache-control"], "public, max-age=300");
  assert.equal(headers["access-control-allow-origin"], undefined);
  assert.equal((await worker({ latest: false }).ask("/changelog.md")).status, 404);
});

// What the worker counts.

/** The agent that stands in for a script and for Glint: nothing that Umami's bot check drops. */
const FIXED_AGENT =
  "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36";

/** An event as the collect proxy gets it: who it is about, and what it says. */
const sent = ({ type, method, headers, payload }) => {
  assert.deepEqual([type, method, headers.get("Content-Type"), headers.get("X-Glint-Stats-Key")],
    ["event", "POST", "application/json", "stats-key"]);
  return [headers.get("X-Glint-Visitor-IP"), headers.get("X-Glint-Visitor-Agent"), payload];
};

test("which request sends which download event", async () => {
  const none = undefined;
  for (const [path, { agent = MAC, fails = 0, releases = {}, ...request }, data] of [
    ["/download/mac?from=hero", {}, ["mac", "0.2.0", "hero", "browser"]],
    ["/download/windows?from=install", {}, ["windows", "0.2.0", "install", "browser"]],
    ["/download/linux?from=others", {}, ["linux", "0.2.0", "others", "browser"]],
    ["/download/mac", {}, ["mac", "0.2.0", "direct", "browser"]],
    [`/download/mac?from=${"x".repeat(40)}`, {}, ["mac", "0.2.0", "x".repeat(32), "browser"]],
    // The system that was served, read from the agent, and the version of the file.
    ["/download", { agent: WINDOWS }, ["windows", "0.2.0", "direct", "browser"]],
    ["/download/mac", { releases: { without: [DMG[0]] } }, ["mac", "0.1.0", "direct", "browser"]],
    // A part from the first byte starts a download, and a later one goes on with it.
    ["/download/mac?from=menu", { Range: "bytes=0-3" }, ["mac", "0.2.0", "menu", "browser"]],
    ["/download/mac", { Range: "bytes=4-7" }, none],
    ["/download/mac", { method: "HEAD" }, none],
    ["/download/x", {}, none],
    ["/download/windows", { releases: { without: [SETUP[0]] } }, none],
    ["/download/mac", { fails: 500 }, none],
    // Umami would drop curl's own agent as a bot's.
    ["/download/linux", { agent: "curl/8.7.1" }, ["linux", "0.2.0", "direct", "script"]],
    ["/download/linux", { agent: "Wget/1.21.4" }, ["linux", "0.2.0", "direct", "script"]],
    ["/download/linux?from=script", { agent: LINUX }, ["linux", "0.2.0", "script", "script"]],
  ]) {
    const { ask, github, handed, events } = worker({ ...releases, env: STATS_ENV });
    github.fails = fails;
    await ask(path, { "User-Agent": agent, ...request });
    const [system, version, from, via] = data ?? [];
    assert.deepEqual(events.map(sent), data ? [[VISITOR_IP, via === "script" ? FIXED_AGENT : agent, {
      website: "site-website-id",
      hostname: "dl.tryglint.dev",
      url: path.split("?")[0],
      name: "download",
      data: { system, version, from, via },
    }]] : [], `${path} ${JSON.stringify(request)}`);
    assert.equal(handed.length, events.length, "sent through ctx.waitUntil");
  }
});

test("the app's traffic is counted without its address", async () => {
  const app = { "User-Agent": "Glint/0.1.0", cf: { country: "DE" } };
  for (const [file, request, name, data] of [
    ["latest.json", app, "update-check", { version: "0.1.0", country: "DE" }],
    ["Glint-0.2.0-macos-universal.tar.gz", app, "update", { from: "0.1.0", to: "0.2.0", system: "mac" }],
    ["Glint-0.2.0-linux-x86_64.tar.gz", app, "update", { from: "0.1.0", to: "0.2.0", system: "linux" }],
    ["Glint-0.2.0-windows-x86_64.tar.gz", app, "update", { from: "0.1.0", to: "0.2.0", system: "windows" }],
    ["Glint-0.2.0-windows-x86_64-setup.exe", app, "update", { from: "0.1.0", to: "0.2.0", system: "windows" }],
    ["latest.json", { ...app, method: "HEAD" }],
    // The owner's `glint-release check`.
    ["latest.json", { "User-Agent": "glint-release/0.4.1" }],
  ]) {
    const { ask, events } = worker({ env: STATS_ENV });
    assert.equal((await ask(`/${SECRET}/${file}`, request)).status, 200);
    // A documentation address. Without one the proxy would take the app's own, which Cloudflare
    // gives to the worker's request too. Nor does the secret path go anywhere.
    assert.deepEqual(events.map(sent), name ? [["192.0.2.1", FIXED_AGENT, {
      website: "app-website-id",
      hostname: "dl.tryglint.dev",
      url: `/${file}`,
      name,
      data,
    }]] : [], file);
    const all = JSON.stringify(events.map(({ headers, payload }) => [...headers, payload]));
    assert.doesNotMatch(all, new RegExp(`${VISITOR_IP}|Glint/0\\.1\\.0|${SECRET}`), file);
  }
});

test("stats never get in the way", async () => {
  const requests = [
    ["/download/mac?from=hero", { "User-Agent": MAC }],
    ["/download/linux", { "User-Agent": "curl/8.7.1" }],
    ["/download/mac", { method: "HEAD" }],
    [FEED, { "User-Agent": "Glint/0.1.0" }],
    [`/${SECRET}/Glint-0.2.0-macos-universal.tar.gz`, { "User-Agent": "Glint/0.1.0" }],
  ];
  const all = ["download", "download", "update-check", "update"];
  const fail = () => {
    throw new TypeError("no network");
  };
  // Waits until the worker gives up on it.
  const hang = (_, { signal }) =>
    new Promise((_, reject) => signal.addEventListener("abort", () => reject(signal.reason)));
  let without;
  for (const [what, stats, env, names] of [
    ["no stats at all", fail, ENV, []],
    ["the proxy answers", undefined, STATS_ENV, all],
    ["the proxy fails", async () => new Response("bad gateway", { status: 502 }), STATS_ENV, all],
    ["the proxy is unreachable", async () => fail(), STATS_ENV, all],
    ["the call throws at once", fail, STATS_ENV, all],
    ["the proxy hangs", hang, STATS_ENV, all],
    ["an empty key", undefined, { ...STATS_ENV, STATS_KEY: "" }, []],
    ["only the site's website", undefined, { ...STATS_ENV, STATS_APP_ID: "" }, all.slice(0, 2)],
    ["only the app's website", undefined, { ...STATS_ENV, STATS_SITE_ID: "" }, all.slice(2)],
  ]) {
    const { ask, events, handed } = worker({ env, stats });
    const answers = [];
    for (const [path, request] of requests) {
      answers.push(await ask(path, request));
    }
    without ??= answers;
    assert.deepEqual(answers, without, what);
    assert.deepEqual(events.map(({ payload }) => payload.name), names, what);
    assert.ok(events.every(({ signal }) => signal instanceof AbortSignal), "it gives up some time");
    // Nothing that the worker hands to ctx.waitUntil fails. A hanging one ends after three seconds.
    if (stats !== hang) {
      await Promise.all(handed);
    }
  }
});
