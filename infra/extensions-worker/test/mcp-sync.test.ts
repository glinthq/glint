// The MCP Registry's copy against a stand-in registry: npm test.
import { test } from "node:test";
import assert from "node:assert/strict";

import { handle } from "../src/index.ts";
import { D1_QUERIES, MAX_REQUESTS, PAGE, PAGES_PER_RUN, syncRun } from "../src/mcp/sync.ts";
import { memoryD1 } from "./d1.ts";
import { many, Registry, UPSTREAM, type Version } from "./registry.ts";

const T0 = new Date("2026-12-16T10:00:00Z");
const later = (minutes: number) => new Date(T0.getTime() + minutes * 60_000);

function kept(db: ReturnType<typeof memoryD1>): Record<string, string> {
  const rows = db.sqlite.prepare("SELECT name, version FROM mcp_servers ORDER BY name").all() as {
    name: string;
    version: string;
  }[];
  return Object.fromEntries(rows.map((r) => [r.name, r.version]));
}

/** What the API says of the copy: whether it is whole, and its time. */
async function copyMeta(db: ReturnType<typeof memoryD1>): Promise<[boolean, string | null]> {
  const answer = await handle(new Request("https://extensions.tryglint.dev/mcp/v0.1/servers"), { MCP_REGISTRY: db }, fetch);
  const body = (await answer.json()) as { _meta: Record<string, { complete: boolean; syncedAt: string | null }> };
  const { complete, syncedAt } = body._meta["dev.tryglint/mcp-copy"];
  return [complete, syncedAt];
}

test("the first pass copies all, the next asks for changes", async () => {
  const registry = new Registry();
  registry.versions = many(250);
  const db = memoryD1();
  assert.deepEqual(await syncRun(db, registry.fetch, T0, UPSTREAM), { ran: true, requests: 3, finished: true });
  assert.equal(Object.keys(kept(db)).length, 250);
  for (const url of registry.urls) {
    assert.equal(url.searchParams.get("updated_since"), null);
    assert.equal(url.searchParams.get("version"), "latest");
  }
  assert.deepEqual(await copyMeta(db), [true, T0.toISOString()]);
  // Then nothing for an hour.
  registry.urls = [];
  assert.equal((await syncRun(db, registry.fetch, later(50), UPSTREAM)).ran, false);
  assert.equal(registry.urls.length, 0);
  // What changed since the last pass began, and a little before that: every page of a pass asks from
  // the same time, and for every version, so that a withdrawn older one is seen.
  registry.versions = many(150, later(30).toISOString());
  assert.deepEqual(await syncRun(db, registry.fetch, later(60), UPSTREAM), { ran: true, requests: 2, finished: true });
  const since = registry.urls.map(({ searchParams }) => searchParams.get("updated_since") ?? "");
  assert.ok(since[0] <= T0.toISOString() && since[0] >= later(-10).toISOString(), since[0]);
  assert.deepEqual(since, [since[0], since[0]]);
  assert.equal(registry.urls[0].searchParams.get("version"), null);
  assert.deepEqual(await copyMeta(db), [true, later(60).toISOString()]);
});

test("a run stays within its requests and queries", async () => {
  // Cloudflare's free plan stops a run at 50 of each, every statement of a batch counted.
  assert.ok(PAGES_PER_RUN <= MAX_REQUESTS && MAX_REQUESTS <= 50);
  const registry = new Registry();
  registry.versions = many(PAGES_PER_RUN * PAGE * 3);
  const db = memoryD1(50);
  for (const run of [1, 2, 3]) {
    db.restart();
    registry.urls = [];
    const result = await syncRun(db, registry.fetch, later(run * 10), UPSTREAM);
    assert.deepEqual(result, { ran: true, requests: PAGES_PER_RUN, finished: run === 3 }, `run ${run}`);
    assert.ok(db.used() <= D1_QUERIES, `run ${run} used ${db.used()}`);
    db.restart();
    // Each goes on where the last one stopped. Until the first copy is whole, the API says so.
    const last = String((run - 1) * PAGES_PER_RUN * PAGE - 1).padStart(5, "0");
    assert.equal(registry.urls[0].searchParams.get("cursor"), run === 1 ? null : `com.example/s${last}:1.0.0`);
    assert.equal(Object.keys(kept(db)).length, run * PAGES_PER_RUN * PAGE);
    // The copy's time is when its pass began.
    assert.deepEqual(await copyMeta(db), run === 3 ? [true, later(10).toISOString()] : [false, null]);
  }
});

test("which servers and versions the copy keeps", async () => {
  const at = "2026-12-01T00:00:00Z";
  const change = { updatedAt: "2026-12-16T10:30:00Z" };
  const npm = "@acme/server";
  const remote = "https://acme.example.com/mcp";
  const rows: { name: string; first: Partial<Version>[]; kept?: string; next?: Partial<Version>[]; then?: string }[] = [
    // What Glint can run, or names what it needs.
    { name: "remote", first: [{ remote }], kept: "1.0.0", then: "1.0.0" },
    { name: "npm", first: [{ npm }], kept: "1.0.0", then: "1.0.0" },
    { name: "nuget", first: [{ packageType: "nuget" }], kept: "1.0.0", then: "1.0.0" },
    { name: "plain-http", first: [{ remote: "http://acme.example.com/mcp" }] },
    { name: "website", first: [{}] },
    // The newest version.
    { name: "newer", first: [{ version: "1.2.0", npm }], kept: "1.2.0",
      next: [{ version: "1.2.0", isLatest: false, npm }, { version: "1.3.0", npm }], then: "1.3.0" },
    // A late or repeated record of an older one that still says that it is the latest.
    { name: "older", first: [{ version: "1.2.0", npm }], kept: "1.2.0",
      next: [{ version: "1.1.0", publishedAt: "2026-11-01T00:00:00Z", npm }], then: "1.2.0" },
    // Withdrawn, whichever version says so.
    { name: "deprecated", first: [{ version: "2.0.0", remote }], kept: "2.0.0",
      next: [{ version: "1.0.0", status: "deprecated", isLatest: false, remote }] },
    { name: "deleted", first: [{ remote }], kept: "1.0.0", next: [{ status: "deleted", remote }] },
  ];
  const registry = new Registry();
  const db = memoryD1();
  registry.versions = rows.flatMap(({ name, first }) =>
    first.map((version) => ({ name, version: "1.0.0", updatedAt: at, ...version })));
  await syncRun(db, registry.fetch, T0, UPSTREAM);
  const expected = (version: "kept" | "then") =>
    Object.fromEntries(rows.filter((row) => row[version]).map((row) => [row.name, row[version]]));
  assert.deepEqual(kept(db), expected("kept"));
  registry.versions = rows.flatMap(({ name, next = [] }) =>
    next.map((version) => ({ name, version: "1.0.0", ...change, ...version })));
  await syncRun(db, registry.fetch, later(60), UPSTREAM);
  assert.deepEqual(kept(db), expected("then"));
});

test("a registry that fails leaves the copy as it was and the next run tries again", async () => {
  const registry = new Registry();
  registry.versions = many(150);
  const db = memoryD1();
  await syncRun(db, registry.fetch, T0, UPSTREAM);
  const before = kept(db);
  registry.fail = true;
  const failed = await syncRun(db, registry.fetch, later(60), UPSTREAM);
  assert.equal(failed.finished, false);
  assert.match(failed.error ?? "", /502/);
  assert.deepEqual(kept(db), before);
  // The copy's time stays that of the last finished pass.
  assert.deepEqual(await copyMeta(db), [true, T0.toISOString()]);
  // A failure mid-way through the first copy, too: the next run goes on from the cursor.
  const fresh = memoryD1();
  const big = new Registry();
  big.versions = many(250);
  let calls = 0;
  const flaky: typeof big.fetch = async (url, init) => {
    calls += 1;
    return calls === 2 ? new Response("boom", { status: 500 }) : big.fetch(url, init);
  };
  const stopped = await syncRun(fresh, flaky, T0, UPSTREAM);
  assert.equal(stopped.finished, false);
  assert.equal(Object.keys(kept(fresh)).length, 100);
  big.urls = [];
  registry.fail = false;
  const resumed = await syncRun(fresh, flaky, later(10), UPSTREAM);
  assert.equal(resumed.finished, true);
  assert.equal(big.urls[0].searchParams.get("cursor"), "com.example/s00099:1.0.0");
  assert.equal(Object.keys(kept(fresh)).length, 250);
});
