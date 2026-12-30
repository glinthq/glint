// The worker against a stand-in GitHub and tryglint.dev's collect proxy: npm test
import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";

import { handle } from "../src/index.js";

const sha256 = (text) => createHash("sha256").update(text).digest("hex");

const SECRET = "0123456789abcdef0123";
const FEED = `/${SECRET}/latest.json`;
const RELEASES = "https://github.com/glinthq/glint/releases";
const ENV = { REPO: "glinthq/glint", PATH_SHA256: sha256(SECRET) };
const STATS_ENV = { ...ENV, STATS_KEY: "stats-key", STATS_SITE_ID: "site-website-id", STATS_APP_ID: "app-website-id" };
const VISITOR_IP = "203.0.113.7";
const NOTES = "# Release notes\n\n## 0.2.0 — 2026-11-25\n\n- **Editor:** Faster.\n";
const LATEST = '{\n  "version": "0.2.0",\n  "platforms": {}\n}\n';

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
  "CHANGELOG.md",
  "SHA256SUMS",
  "Glint-0.2.0-macos-universal.tar.gz",
  DMG[0],
  SETUP[0],
  ARCHIVE[0],
  "Glint-0.2.0-windows-x86_64.tar.gz",
];

/** What a file says that people or Glint download. */
const bytesOf = (name) => `the bytes of ${name}`;

/** Where GitHub serves a file of the newest release to anyone. */
const publicly = (name) => `${RELEASES}/download/v0.2.0/${name}`;

/**
 * The worker with GitHub and the collect proxy around it. The newest release is 0.2.0, without the
 * files in `without`, and 0.1.0 is an older one. `latest: null` is a repository that has published
 * nothing, or a draft alone, which GitHub shows to nobody.
 */
function worker({ env = ENV, latest = "v0.2.0", without = [], stats = async () => Response.json({}) } = {}) {
  const archives = NEWEST.filter((name) => name.startsWith("Glint-"));
  const texts = {
    "v0.2.0/latest.json": LATEST,
    "v0.1.0/latest.json": LATEST.replace("0.2.0", "0.1.0"),
    "v0.2.0/CHANGELOG.md": NOTES,
    "v0.2.0/SHA256SUMS": archives.map((name) => `${sha256(bytesOf(name))}  ${name}\n`).join(""),
  };
  const releases = {
    "v0.2.0": NEWEST.filter((name) => !without.includes(name)),
    "v0.1.0": ["latest.json", "Glint-0.1.0.dmg"],
    "v0.1.0-rc.1": ["Glint-0.1.0-rc.1.dmg", "Glint-0.1.0-rc.1-linux-x86_64.tar.gz"],
  };
  // `fails` is the status of every answer, and `says` its text.
  const github = { latest, releases, fails: 0, says: undefined };
  const asked = [];
  const wrong = [];
  const events = [];

  function answer(url, range) {
    if (github.fails) {
      return new Response("failing", { status: github.fails });
    }
    if (github.says !== undefined) {
      return new Response(github.says);
    }
    const [, tag = github.latest, name] =
      /^\/(?:latest\/download|download\/([^/]+))\/([^/]+)$/.exec(url.replace(RELEASES, "")) ?? [];
    if (!name) {
      wrong.push(`asked for ${url}`);
    }
    if (!releases[tag]?.includes(name)) {
      return new Response("Not Found", { status: 404 });
    }
    const text = texts[`${tag}/${name}`] ?? bytesOf(name);
    const part = /^bytes=(\d+)-(\d+)$/.exec(range ?? "");
    if (!part) {
      return new Response(text, { headers: { "Content-Length": String(Buffer.byteLength(text)) } });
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
    const { Range: range, ...headers } = init.headers;
    asked.push(range ? `${url} ${range}` : url);
    // GitHub redirects to an address that is good for minutes, so the redirect is followed and
    // Cloudflare keeps neither of the two. Nothing secret goes along, and nothing of the visitor's.
    if (init.redirect !== "follow" || init.cache !== "no-store" || JSON.stringify(headers) !== '{"User-Agent":"glint-updates"}') {
      wrong.push(`${url}: ${JSON.stringify(init)}`);
    }
    return Promise.resolve(answer(url, range));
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

test("the secret path serves the feed and the files of published releases alone", async () => {
  const { ask } = worker();
  const forever = "private, max-age=31536000, immutable";
  for (const [file, text, type, caching] of [
    // A stale feed would hide a new version.
    ["latest.json", LATEST, "application/json", "no-cache"],
    ["Glint-0.2.0-macos-universal.tar.gz", undefined, "application/gzip", forever],
    [SETUP[0], undefined, SETUP[1], forever],
    [ARCHIVE[0], undefined, ARCHIVE[1], forever],
    // Of older releases. A version may have a suffix, as sign-release.sh takes it.
    ["Glint-0.1.0.dmg", undefined, "application/x-apple-diskimage", forever],
    ["Glint-0.1.0-rc.1.dmg", undefined, "application/x-apple-diskimage", forever],
    ["Glint-0.1.0-rc.1-linux-x86_64.tar.gz", undefined, "application/gzip", forever],
  ]) {
    const { status, headers, body } = await ask(`/${SECRET}/${file}`);
    assert.deepEqual([status, body], [200, text ?? bytesOf(file)]);
    assert.equal(headers["content-type"], type, file);
    assert.equal(headers["cache-control"], caching, file);
    assert.equal(headers["content-length"], String(body.length), file);
  }
  // A draft's, and one that its release does not have.
  for (const file of ["Glint-0.3.0-macos-universal.tar.gz", "Glint-0.1.0-linux-x86_64.tar.gz"]) {
    assert.equal((await ask(`/${SECRET}/${file}`)).status, 404, file);
  }
  assert.equal((await worker({ latest: null }).ask(FEED)).status, 404);
  const { ask: soon, github } = worker();
  github.says = '{"version": "0.3.0-rc.1"}';
  assert.equal((await soon(FEED)).body, github.says);
});

test("HEAD and a part of a file", async () => {
  const { ask, asked } = worker();
  const archive = `/${SECRET}/${ARCHIVE[0]}`;
  for (const path of [FEED, "/release.json", "/changelog.md", archive, "/download"]) {
    asked.length = 0;
    const { status, body } = await ask(path, { method: "HEAD" });
    assert.deepEqual([status, body], [200, ""], path);
  }
  // Of the last one the file itself is not asked for, only how long it is.
  assert.deepEqual(asked, [`${RELEASES}/latest/download/latest.json`, `${publicly(DMG[0])} bytes=0-0`]);
  assert.equal((await ask("/download", { method: "HEAD" })).headers["content-length"], "28");
  assert.equal((await ask(archive, { method: "HEAD" })).headers["content-length"], "44");
  // A download that goes on where it was cut off.
  const { etag } = (await ask("/download")).headers;
  for (const [path, range, text, part] of [
    ["/download", { Range: "bytes=4-8" }, "bytes", "bytes 4-8/28"],
    ["/download", { Range: "bytes=4-8", "If-Range": etag }, "bytes", "bytes 4-8/28"],
    [archive, { Range: "bytes=4-8" }, "bytes", "bytes 4-8/44"],
    // It began with another version's file: a part of this one would not fit what is there.
    ["/download", { Range: "bytes=4-8", "If-Range": etag.replace("0.2.0", "0.1.0") }, bytesOf(DMG[0])],
  ]) {
    const { status, headers, body } = await ask(path, range);
    assert.deepEqual([status, body, headers["content-range"], headers["content-length"]],
      [part ? 206 : 200, text, part, String(text.length)], `${path} ${JSON.stringify(range)}`);
  }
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
    [`/${SECRET}/SHA256SUMS`],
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

test("what is said when GitHub fails", async () => {
  for (const [path, says] of [
    // Not a 404, which would say that there is no update.
    [FEED, 502],
    ["/download", 503],
    ["/release.json", 503],
    ["/changelog.md", 503],
  ]) {
    // The last two are not a feed: a page of GitHub's own, and a feed without a version.
    for (const state of [{ fails: 500 }, { says: "<html>Whoa there!</html>" }, { says: "{}" }]) {
      const { ask, github } = worker();
      Object.assign(github, state);
      const { status, headers, body } = await ask(path);
      assert.equal(status, says, `${path} ${JSON.stringify(state)}`);
      if (path !== FEED) {
        assert.deepEqual([headers["retry-after"], headers["cache-control"]], ["60", "no-store"], path);
      }
      if (path === "/download") {
        assert.match(body, /unavailable right now.*hello@tryglint\.dev/, "a visitor reads it");
      }
    }
  }
});

test("when GitHub refuses the worker, whoever asked is sent to GitHub", async () => {
  // Workers share their addresses, and GitHub may refuse one for what somebody else's did.
  for (const refusal of [403, 429]) {
    const { ask, github, events } = worker({ env: STATS_ENV });
    // Nothing is known here yet: the feed is GitHub's, and without a version no file has a name.
    github.fails = refusal;
    const app = { "User-Agent": "Glint/0.1.0", cached: true };
    const feed = await ask(FEED, app);
    assert.deepEqual([feed.status, feed.headers.location], [302, `${RELEASES}/latest/download/latest.json`]);
    for (const path of ["/download/mac", "/release.json", "/changelog.md"]) {
      assert.equal((await ask(path, app)).status, 503, path);
    }
    github.fails = 0;
    await ask(FEED, { cached: true });
    github.fails = refusal;
    for (const [path, file] of [["/download/mac", DMG[0]], [`/${SECRET}/${ARCHIVE[0]}`, ARCHIVE[0]]]) {
      for (const method of ["GET", "HEAD"]) {
        const { status, headers, body } = await ask(path, { ...app, method });
        assert.deepEqual([status, headers.location, headers["cache-control"], body],
          [302, publicly(file), "no-store", ""], `${method} ${path}`);
      }
    }
    // The rest of another version's file: GitHub takes no notice of If-Range, and would send a part of this one.
    for (const [begun, status] of [[DMG[0], 302], ["Glint-0.1.0.dmg", 503]]) {
      const rest = { Range: "bytes=4-", "If-Range": `"${begun}"` };
      assert.equal((await ask("/download/mac", { ...app, ...rest })).status, status, begun);
    }
    assert.deepEqual(events, [], "what the worker did not serve it does not count");
  }
});

test("which file each download address serves", async () => {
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
    // The newest release has no file for the visitor's system.
    ["/download", WINDOWS, DMG, others],
    ["/download", LINUX, DMG, others],
  ]) {
    const { status, headers, body } = await worker(releases).ask(path, { "User-Agent": agent });
    assert.deepEqual([status, body], [200, bytesOf(name)], `${path} ${agent}`);
    const { "x-content-type-options": _, ...said } = headers;
    assert.deepEqual(said, {
      "accept-ranges": "bytes",
      // The next release replaces it at the same address.
      "cache-control": "no-cache",
      "content-disposition": `attachment; filename="${name}"`,
      "content-length": String(body.length),
      "content-type": type,
      etag: `"${name}"`,
      "x-robots-tag": "noindex",
      ...(path.length > "/download/".length ? {} : { vary: "User-Agent" }),
    }, `${path} ${agent}`);
  }
  for (const [path, releases] of [
    ["/download/windows", others],
    ["/download/linux", others],
    ["/download", { latest: null }],
  ]) {
    assert.equal((await worker(releases).ask(path)).status, 503, path);
  }
});

test("a release withdrawn since it was looked up", async () => {
  const { ask, github } = worker();
  await ask(FEED, { cached: true });
  github.releases["v0.2.0"] = [];
  github.latest = "v0.1.0";
  const { status, body } = await ask("/download/mac", { cached: true });
  assert.deepEqual([status, body], [200, bytesOf("Glint-0.1.0.dmg")]);
  // Not three times null: tryglint.dev would say that there is no Glint, and now it keeps what it had.
  assert.equal((await ask("/release.json", { cached: true })).status, 503);
});

test("the newest release is looked up once in five minutes and kept a day", async () => {
  const { ask, asked, github, edge, kept, handed } = worker();
  const paths = [FEED, "/release.json", "/changelog.md", "/download/mac?from=hero", "/download/mac?from=menu"];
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
  const looks = () => ["latest.json", "SHA256SUMS", "bytes=0-0", "CHANGELOG.md"].map(times);
  assert.deepEqual(looks(), [1, 1, 3, 1]);
  // The release, what /release.json says and what /changelog.md does, whatever a link's label is.
  assert.equal(kept.size, 3);
  assert.equal(handed.length, 3, "written after the answer, through ctx.waitUntil");
  assert.equal(times("from="), 0);
  edge.time += 6 * 60 * 1000;
  assert.deepEqual(await all(), first);
  assert.deepEqual(looks(), [2, 2, 6, 2]);
  // While GitHub fails, the last answer stands in for a day, and installed copies see no error.
  github.fails = 500;
  edge.time += 23 * 60 * 60 * 1000;
  assert.deepEqual((await all()).slice(0, 3), first.slice(0, 3));
  assert.equal(times("latest.json"), 2 + paths.length, "GitHub is asked again each time");
  edge.time += 60 * 60 * 1000;
  assert.deepEqual((await all()).map(({ status }) => status), [502, 503, 503, 503, 503]);
});

test("/release.json names what /download/<system> serves", async () => {
  const { ask } = worker();
  const { status, headers, body } = await ask("/release.json");
  assert.equal(status, 200);
  assert.equal(headers["content-type"], "application/json; charset=utf-8");
  assert.equal(headers["cache-control"], "public, max-age=300");
  // tryglint.dev's server reads it, and no other site's page.
  assert.equal(headers["access-control-allow-origin"], undefined);
  const files = JSON.parse(body);
  assert.deepEqual(Object.keys(files), ["mac", "windows", "linux"]);
  for (const [system, file] of Object.entries(files)) {
    const served = await ask(`/download/${system}`);
    assert.deepEqual(file, {
      version: "0.2.0",
      file: /filename="(.+)"/.exec(served.headers["content-disposition"])[1],
      bytes: served.body.length,
      sha256: sha256(served.body),
    });
  }
  // A release that does not say its files' digests, and has nothing for a system.
  const few = worker({ without: ["SHA256SUMS", SETUP[0]] });
  assert.deepEqual(JSON.parse((await few.ask("/release.json", { cached: true })).body), {
    mac: { version: "0.2.0", file: DMG[0], bytes: 28, sha256: null },
    windows: null,
    linux: { version: "0.2.0", file: ARCHIVE[0], bytes: 44, sha256: null },
  });
  // Both are added to it.
  few.github.releases["v0.2.0"] = NEWEST;
  few.edge.time += 6 * 60 * 1000;
  assert.equal((await few.ask("/release.json", { cached: true })).body, body);
  const none = await worker({ latest: null }).ask("/release.json");
  assert.deepEqual(JSON.parse(none.body), { mac: null, windows: null, linux: null });
});

test("/changelog.md is the newest release's CHANGELOG.md", async () => {
  const { status, headers, body } = await worker().ask("/changelog.md");
  assert.deepEqual([status, body], [200, NOTES]);
  assert.equal(headers["content-type"], "text/markdown; charset=utf-8");
  assert.equal(headers["cache-control"], "public, max-age=300");
  assert.equal(headers["access-control-allow-origin"], undefined);
  for (const releases of [{ latest: null }, { without: ["CHANGELOG.md"] }]) {
    assert.equal((await worker(releases).ask("/changelog.md")).status, 404);
  }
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
    ["/download", { agent: WINDOWS, releases: { without: [SETUP[0]] } }, ["mac", "0.2.0", "direct", "browser"]],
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
