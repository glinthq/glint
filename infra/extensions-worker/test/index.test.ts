// The store's files against a stand-in GitHub: npm test.
import { test } from "node:test";
import assert from "node:assert/strict";

import { type Edge, handle } from "../src/index.ts";

const REPO = "glinthq/extensions";
const TOKEN = "test-token-not-a-real-one";
const API = `https://api.github.com/repos/${REPO}`;
const ARCHIVE = "/a/typescript-1.0.0.tar.gz";

/** The repository's releases: their files' names, asset ids and texts. One has no file yet. */
const RELEASES: Record<string, { id: number; name: string; text: string }[]> = {
  index: [{ id: 7, name: "index.json", text: '{"payload":"{}","signature":"c2ln"}\n' }],
  "typescript-1.0.0": [{ id: 11, name: "typescript-1.0.0.tar.gz", text: "archive bytes of typescript 1.0.0" }],
  "rust-analyzer-2.0.0-beta.1": [
    { id: 12, name: "rust-analyzer-2.0.0-beta.1.tar.gz", text: "archive bytes of rust-analyzer" },
  ],
  "prettier-3.0.0": [],
};

/** A file as GitHub sends it: all of it, or from a byte on. */
function sent(text: string, range: string | null): Response {
  const from = Number(/^bytes=(\d+)-$/.exec(range ?? "")?.[1] ?? 0);
  const headers = new Headers({ "Content-Length": String(text.length - from) });
  if (range) {
    headers.set("Content-Range", `bytes ${from}-${text.length - 1}/${text.length}`);
  }
  return new Response(text.slice(from), { status: range ? 206 : 200, headers });
}

/**
 * The worker with GitHub around it. A public repository has the files at its public addresses. With a
 * token the repository is private: those addresses are 404s, and the API, which wants the token,
 * redirects to a signed address, which must not get it. `wrong` is what the worker may never do.
 */
function store(token?: string) {
  const releases = structuredClone(RELEASES);
  const asked: string[] = [];
  const wrong: string[] = [];
  const github = { answers: undefined as number | undefined, down: false };
  const fetchImpl = async function (this: unknown, url: string, init: RequestInit = {}): Promise<Response> {
    asked.push(`${init.method} ${url}`);
    // Cloudflare's own fetch throws "Illegal invocation" as a method of another object.
    if (this !== undefined && this !== globalThis) {
      wrong.push("fetch was called as a method");
    }
    const headers = new Headers(init.headers);
    const toApi = url.startsWith(`${API}/`);
    if (JSON.stringify([url, ...headers]).includes(TOKEN) && !(toApi && init.redirect === "manual")) {
      wrong.push(`${url} got the token, or could with a redirect`);
    }
    if (github.down) {
      throw new Error(`the network is down for ${token}`);
    }
    if (github.answers) {
      return new Response("failing", { status: github.answers });
    }
    const files = Object.values(releases).flat();
    const signed = /^https:\/\/objects\.example\/(\d+)\?sig=1$/.exec(url);
    const open = new RegExp(`^https://github\\.com/${REPO}/releases/download/([^/]+)/([^/]+)$`).exec(url);
    if (signed) {
      return sent(files.find(({ id }) => id === Number(signed[1]))!.text, headers.get("Range"));
    }
    if (open && !token) {
      const file = releases[open[1]]?.find(({ name }) => name === open[2]);
      return file ? sent(file.text, headers.get("Range")) : new Response("Not Found", { status: 404 });
    }
    if (toApi && token && headers.get("Authorization") === `Bearer ${token}`) {
      const tag = /\/releases\/tags\/([^/]+)$/.exec(url);
      if (tag && releases[tag[1]]) {
        return Response.json({ assets: releases[tag[1]].map(({ id, name }) => ({ id, name })) });
      }
      const asset = /\/releases\/assets\/(\d+)$/.exec(url);
      if (asset && headers.get("Accept") === "application/octet-stream") {
        return new Response(null, { status: 302, headers: { Location: `https://objects.example/${asset[1]}?sig=1` } });
      }
    }
    return new Response("Not Found", { status: 404 });
  };

  async function ask(path: string, method = "GET", headers: Record<string, string> = {}, cache?: Edge["cache"]) {
    const request = new Request(`https://extensions.tryglint.dev${path}`, { method, headers });
    const response = await handle(request, { REPO, GITHUB_TOKEN: token }, fetchImpl, { cache });
    const body = await response.text();
    assert.deepEqual(wrong, []);
    assert.ok(!JSON.stringify([body, ...response.headers]).includes(TOKEN), "the token is in the answer");
    return { status: response.status, body, header: (name: string) => response.headers.get(name) };
  }

  return { releases, asked, github, ask };
}

/** A public repository, with no token and with an empty one, and a private one. */
const STORES = [undefined, "", TOKEN].map((token) => [token ? "private" : `public, token ${token}`, token] as const);

test("the index and the archives, public and with a token", async () => {
  for (const [path, tag, type, kept] of [
    ["/index.json", "index", "application/json", "public, max-age=300"],
    [ARCHIVE, "typescript-1.0.0", "application/gzip", "public, max-age=31536000, immutable"],
    // An id with dashes, and a version before its release.
    ["/a/rust-analyzer-2.0.0-beta.1.tar.gz", "rust-analyzer-2.0.0-beta.1", "application/gzip",
      "public, max-age=31536000, immutable"],
  ]) {
    for (const [name, token] of STORES) {
      const answer = await store(token).ask(path);
      const [file] = RELEASES[tag];
      assert.deepEqual([answer.status, answer.body], [200, file.text], `${path}, ${name}`);
      assert.equal(answer.header("Content-Type"), type);
      assert.equal(answer.header("Cache-Control"), kept);
      assert.equal(answer.header("Content-Length"), String(file.text.length));
      if (path !== "/index.json") {
        assert.equal(answer.header("Content-Disposition"), `attachment; filename="${file.name}"`);
        assert.equal(answer.header("Accept-Ranges"), "bytes");
      }
    }
  }
});

test("HEAD and a part of an archive, public and with a token", async () => {
  for (const [name, token] of STORES) {
    const { ask, asked } = store(token);
    for (const [path, length] of [["/index.json", "36"], [ARCHIVE, "33"]]) {
      const head = await ask(path, "HEAD");
      assert.deepEqual([head.status, head.body, head.header("Content-Length")], [200, "", length], `${path}, ${name}`);
    }
    assert.match(asked.at(-1)!, /^HEAD /, "the archive itself was fetched");
    const part = await ask(ARCHIVE, "GET", { Range: "bytes=8-" });
    assert.deepEqual([part.status, part.body], [206, "bytes of typescript 1.0.0"], name);
    assert.equal(part.header("Content-Range"), "bytes 8-32/33");
  }
});

test("anything else is a 404, public and with a token", async () => {
  for (const [name, token] of STORES) {
    const { ask, asked } = store(token);
    for (const path of [
      "/",
      "/index",
      "/index.json/x",
      "/a/",
      "/a/typescript.tar.gz",
      "/a/typescript-1.0.tar.gz",
      "/a/TypeScript-1.0.0.tar.gz",
      "/a/typescript-1.0.0.zip",
      "/a/..%2Findex.json",
      "/a/x/typescript-1.0.0.tar.gz",
      "/latest.json",
    ]) {
      assert.equal((await ask(path)).status, 404, `${path}, ${name}`);
    }
    assert.equal((await ask("/index.json", "POST")).status, 404, name);
    assert.deepEqual(asked, [], "GitHub is asked for the store's files alone");
    // A release that is not there, and one without its file: a private repository says no more.
    for (const path of ["/a/prettier-9.9.9.tar.gz", "/a/prettier-3.0.0.tar.gz"]) {
      const { status, body, header } = await ask(path);
      assert.deepEqual([status, body, header("Cache-Control")], [404, "Not Found\n", "no-store"], `${path}, ${name}`);
    }
    assert.ok(!asked.some((url) => url.includes("/releases/assets/")), "a file is asked for once it is found");
  }
});

test("GitHub failing is a 503, public and with a token", async () => {
  for (const [name, token] of STORES) {
    // A refused token among them. No number: no answer at all.
    for (const answers of [500, 401, 403, undefined]) {
      const { ask, github } = store(token);
      Object.assign(github, { answers, down: !answers });
      for (const path of ["/index.json", ARCHIVE]) {
        const { status, header } = await ask(path);
        assert.deepEqual([status, header("Cache-Control"), header("Retry-After")], [503, "no-store", "60"],
          `${path}, ${name}, ${answers}`);
      }
    }
  }
});

test("an archive hours later, when Cloudflare no longer has it", async () => {
  // GitHub redirects to an address that is good for an hour. Cloudflare keeps the redirect and the
  // file apart when it is told to keep them, and here it has room for the redirect alone.
  let hour = 0;
  const redirects = new Map<string, number>();
  const fetchImpl = async (url: string, init: RequestInit & { cf?: any } = {}): Promise<Response> => {
    const signed = redirects.get(url) ?? hour;
    if (init.cf?.cacheTtl) {
      redirects.set(url, signed);
    }
    return signed === hour ? sent("archive bytes", null) : new Response("expired", { status: 403 });
  };
  for (hour of [0, 5]) {
    const request = new Request(`https://extensions.tryglint.dev${ARCHIVE}`);
    assert.equal((await handle(request, { REPO }, fetchImpl, {})).status, 200, `after ${hour} hours`);
  }
});

test("what the edge keeps, and for how long", async () => {
  function edge() {
    const kept = new Map<string, Response>();
    const match = async (key: string) => kept.get(key)?.clone();
    return { kept, cache: { match, put: async (key: string, response: Response) => void kept.set(key, response) } };
  }
  const { ask, asked, releases } = store(TOKEN);
  const { kept, cache } = edge();
  const index = await ask("/index.json", "GET", {}, cache);
  await ask(ARCHIVE, "GET", {}, cache);
  releases.index[0].text = '{"payload":"newer","signature":"c2ln"}\n';
  asked.length = 0;
  const again = await ask("/index.json", "GET", {}, cache);
  assert.equal(again.body, index.body);
  for (const name of ["Cache-Control", "Content-Length"]) {
    assert.equal(again.header(name), index.header(name));
  }
  assert.equal((await ask(ARCHIVE, "GET", { Range: "bytes=8-" }, cache)).body, "bytes of typescript 1.0.0");
  // The index not at all, and of the archive not its release, which is looked up once a day.
  assert.deepEqual(asked, [`GET ${API}/releases/assets/11`, "GET https://objects.example/11?sig=1"]);
  // A release that is not there may be in a minute.
  await ask("/a/prettier-9.9.9.tar.gz", "GET", {}, cache);
  assert.deepEqual([...kept.values()].map(({ headers }) => headers.get("Cache-Control")),
    ["max-age=300", "max-age=86400"]);
  for (const [key, response] of kept) {
    assert.ok(!`${key}${await response.clone().text()}`.includes(TOKEN), key);
  }
  kept.clear();
  assert.equal((await ask("/index.json", "GET", {}, cache)).body, releases.index[0].text);
  // Without a token Cloudflare's fetch keeps the public files by itself.
  const open = edge();
  await store().ask("/index.json", "GET", {}, open.cache);
  assert.equal(open.kept.size, 0);
});
