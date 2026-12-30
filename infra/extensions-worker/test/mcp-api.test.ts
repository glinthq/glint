// The MCP Registry's copy served with the registry's list API: npm test.
import { test } from "node:test";
import assert from "node:assert/strict";

import { handle } from "../src/index.ts";
import { syncRun } from "../src/mcp/sync.ts";
import { memoryD1 } from "./d1.ts";
import { many, Registry, UPSTREAM, type Version } from "./registry.ts";

const T0 = new Date("2026-12-16T10:00:00Z");
const at = "2026-12-01T00:00:00Z";

async function copyOf(versions: Version[]): Promise<ReturnType<typeof memoryD1>> {
  const registry = new Registry();
  registry.versions = versions;
  const db = memoryD1();
  await syncRun(db, registry.fetch, T0, UPSTREAM);
  return db;
}

interface Page {
  servers: { server: { name: string; title?: string }; _meta: Record<string, unknown> }[];
  metadata: { count: number; nextCursor?: string };
  _meta: Record<string, { syncedAt: string; complete: boolean; source: string }>;
}

async function get(db: ReturnType<typeof memoryD1>, path: string, method = "GET"): Promise<Response> {
  return handle(new Request(`https://extensions.tryglint.dev${path}`, { method }), { MCP_REGISTRY: db }, fetch);
}

const names = (page: Page) => page.servers.map((s) => s.server.name);

const SAMPLE: Version[] = [
  { name: "io.github.acme/weather", title: "Weather", version: "1.2.0", updatedAt: at, npm: "@acme/weather" },
  { name: "com.example/zeta", title: "Zeta", version: "1.0.0", updatedAt: at, remote: "https://zeta.example.com/mcp" },
  { name: "com.example/alpha", title: "Alpha", version: "1.0.0", updatedAt: at, remote: "https://alpha.example.com/mcp" },
  { name: "com.example/notes", title: "Notes", version: "1.0.0", updatedAt: at, npm: "@example/notes", description: "Forecasts for your notes." },
];

test("the list answers the registry's shape, remotes first with nothing typed, cached 5 minutes", async () => {
  const db = await copyOf(SAMPLE);
  const answer = await get(db, "/mcp/v0.1/servers");
  assert.equal(answer.status, 200);
  assert.equal(answer.headers.get("Cache-Control"), "public, max-age=300");
  const page = (await answer.json()) as Page;
  assert.deepEqual(names(page), ["com.example/alpha", "com.example/zeta", "com.example/notes", "io.github.acme/weather"]);
  assert.equal(page.metadata.count, 4);
  assert.equal(page.metadata.nextCursor, undefined);
  // Each record is the registry's own, `_meta` beside `server`.
  assert.equal(page.servers[0].server.title, "Alpha");
  assert.ok("io.modelcontextprotocol.registry/official" in page.servers[0]._meta);
  const copy = page._meta["dev.tryglint/mcp-copy"];
  assert.equal(copy.syncedAt, T0.toISOString());
  assert.equal(copy.complete, true);
  assert.match(copy.source, /From the MCP Registry/);
  assert.doesNotMatch(copy.source, /official registry|partner/i);
});

test("search covers the name, title and description, name and title matches first", async () => {
  const db = await copyOf(SAMPLE);
  const page = (await (await get(db, "/mcp/v0.1/servers?search=weather")).json()) as Page;
  assert.deepEqual(names(page), ["io.github.acme/weather"]);
  const byTitle = (await (await get(db, "/mcp/v0.1/servers?search=ZETA")).json()) as Page;
  assert.deepEqual(names(byTitle), ["com.example/zeta"]);
  const byWords = (await (await get(db, "/mcp/v0.1/servers?search=forecast")).json()) as Page;
  assert.deepEqual(names(byWords), ["com.example/notes"]);
  const notes = (await (await get(db, "/mcp/v0.1/servers?search=notes")).json()) as Page;
  assert.deepEqual(names(notes), ["com.example/notes"]);
  // A `%` is a character searched for, not a wildcard.
  const percent = (await (await get(db, "/mcp/v0.1/servers?search=%25")).json()) as Page;
  assert.deepEqual(names(percent), []);
});

test("pages follow the cursor", async () => {
  const db = await copyOf(many(75));
  const seen: string[] = [];
  let cursor = "";
  for (let i = 0; i < 5; i++) {
    const page = (await (await get(db, `/mcp/v0.1/servers?limit=30${cursor ? `&cursor=${cursor}` : ""}`)).json()) as Page;
    seen.push(...names(page));
    if (!page.metadata.nextCursor) break;
    cursor = encodeURIComponent(page.metadata.nextCursor);
  }
  assert.equal(seen.length, 75);
  assert.equal(new Set(seen).size, 75);
  // A page is 30 when the request names none, 100 at most.
  const plain = (await (await get(db, "/mcp/v0.1/servers")).json()) as Page;
  assert.equal(plain.servers.length, 30);
  const huge = await copyOf(many(150));
  const capped = (await (await get(huge, "/mcp/v0.1/servers?limit=1000")).json()) as Page;
  assert.equal(capped.servers.length, 100);
});

test("one server, HEAD, and the paths that are not there", async () => {
  const db = await copyOf(SAMPLE);
  const latest = (name: string) => `/mcp/v0.1/servers/${encodeURIComponent(name)}/versions/latest`;
  const answer = await get(db, latest("io.github.acme/weather"));
  assert.equal(answer.status, 200);
  assert.equal(answer.headers.get("Cache-Control"), "public, max-age=300");
  const body = (await answer.json()) as { server: { name: string; version: string }; _meta: Record<string, unknown> };
  assert.deepEqual([body.server.name, body.server.version], ["io.github.acme/weather", "1.2.0"]);
  assert.ok("dev.tryglint/mcp-copy" in body._meta);
  const head = await get(db, "/mcp/v0.1/servers", "HEAD");
  assert.deepEqual([head.status, await head.text()], [200, ""]);
  for (const [method, path] of [
    ["GET", latest("com.example/none")],
    ["GET", "/mcp/v0.2/servers"],
    ["POST", "/mcp/v0.1/servers"],
  ]) {
    assert.equal((await get(db, path, method)).status, 404, `${method} ${path}`);
  }
  // No list is not an empty one.
  const none = await handle(new Request("https://extensions.tryglint.dev/mcp/v0.1/servers"), {}, fetch);
  assert.equal(none.status, 503);
});
