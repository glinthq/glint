// The release read from the worker: fresh, stale and missing.
import { test } from "node:test";
import assert from "node:assert/strict";

import { parseRelease, versionOf } from "../lib/release.ts";
import { createSource } from "../lib/remote.ts";

const MIN = 60 * 1000;
const sha = (c: string) => c.repeat(64);
const release = (version: string) =>
  JSON.stringify({
    mac: { version, file: `Glint-${version}.dmg`, bytes: 100, sha256: sha("a") },
    windows: { version, file: `Glint-${version}-windows-x86_64-setup.exe`, bytes: 200, sha256: null },
    linux: null,
  });

/** A fake worker whose answer the test changes, and a clock the test moves. */
function fake() {
  const state = { body: release("0.4.1"), down: false, calls: 0 };
  const clock = { now: 1_000_000 };
  const fetchImpl = (async () => {
    state.calls++;
    if (state.down) throw new Error("connection refused");
    return new Response(state.body);
  }) as unknown as typeof fetch;
  const source = createSource({
    url: "https://dl.example/release.json",
    parse: parseRelease,
    fetchImpl,
    now: () => clock.now,
    firstWaitMs: 50,
    log: (message: string) => logged.push(message),
  });
  const logged: string[] = [];
  return { state, clock, source, logged };
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 5));

test("fresh, stale and missing", async () => {
  const { state, clock, source, logged } = fake();
  // Before any value has arrived, there is none. A failed fetch is said in the log and not tried again at once.
  state.down = true;
  assert.equal(await source.get(), null);
  assert.deepEqual(logged, ["release source https://dl.example/release.json: connection refused"]);
  state.down = false;
  clock.now += 14_999;
  assert.equal(await source.get(), null);
  assert.equal(state.calls, 1);
  clock.now += 1;
  assert.equal(versionOf(await source.get()), "0.4.1", "the request waits for the first value");
  assert.equal(state.calls, 2);

  state.body = release("0.5.0");
  clock.now += 4 * MIN;
  assert.equal(versionOf(await source.get()), "0.4.1", "fresh for five minutes: not asked again");
  assert.equal(state.calls, 2);

  clock.now += 2 * MIN;
  assert.equal(versionOf(await source.get()), "0.4.1", "stale: used at once…");
  await settle();
  assert.equal(state.calls, 3, "…while a new one is fetched in the background");
  assert.equal(versionOf(await source.get()), "0.5.0", "the next page names the new release");

  state.down = true;
  clock.now += 6 * MIN;
  assert.equal(versionOf(await source.get()), "0.5.0", "a failed fetch keeps the last good value");
  await settle();
  clock.now += 23 * 60 * MIN;
  assert.equal(versionOf(await source.get()), "0.5.0", "for up to a day");
  await settle();
  clock.now += 60 * MIN;
  assert.equal(await source.get(), null, "older than a day, it is not shown");
});

test("a bad answer is a failed fetch", () => {
  assert.throws(() => parseRelease("{}x"));
  assert.throws(() => parseRelease(JSON.stringify({ mac: { version: "0.4.1", file: "Glint-0.4.0.dmg", bytes: 1, sha256: null } })));
  assert.throws(() => parseRelease(JSON.stringify({ mac: { version: "0.4.1", file: "Glint-0.4.1.dmg", bytes: 0, sha256: null } })));
  assert.throws(() => parseRelease(JSON.stringify({ linux: { version: "0.4.1", file: "Glint-0.4.1-linux-x86_64.tar.gz", bytes: 1, sha256: "XYZ" } })));
  const ok = parseRelease(release("0.4.1"));
  assert.equal(ok.linux, null);
  assert.equal(ok.windows?.sha256, null);
  assert.equal(versionOf(ok), "0.4.1");
});
