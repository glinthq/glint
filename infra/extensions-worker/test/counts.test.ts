// Install counts: npm test.
import { test } from "node:test";
import assert from "node:assert/strict";

import worker from "../src/index.ts";
import { DAY, store } from "./reviews-store.ts";

const INSTALL = "/a/typescript-1.0.0.tar.gz?reason=install";
const START = Date.parse("2026-12-25T12:00:00Z");

function installs(db: ReturnType<typeof store>["db"], extension = "typescript"): number {
  const row = db.sqlite.prepare("SELECT SUM(count) AS n FROM installs WHERE extension = ?").get(extension);
  return Number(row?.n ?? 0);
}

test("what counts as an install", async () => {
  const s = store();
  // Nothing is written, the tables included.
  for (const [method, path, address] of [
    ["GET", "/a/typescript-1.0.0.tar.gz?reason=update", "203.0.113.7"],
    ["GET", "/a/typescript-1.0.0.tar.gz", "203.0.113.7"],
    ["HEAD", INSTALL, "203.0.113.7"],
    ["GET", "/a/typescript.zip?reason=install", "203.0.113.7"],
  ]) {
    await s.send(method, path, { address });
    assert.equal(s.everything(), "[]", `${method} ${path}`);
  }
  // Once per address, extension and day. A machine usually has the whole /64 of its IPv6 address.
  for (const [day, extension, address, total] of [
    [0, "typescript", "203.0.113.7", 1],
    [0, "typescript", "203.0.113.7", 1],
    [0, "typescript", "::ffff:203.0.113.7", 1],
    [0, "typescript", "203.0.113.8", 2],
    [0, "notes", "203.0.113.7", 1],
    [0, "typescript", "2001:db8:1:2:aaaa::1", 3],
    [0, "typescript", "2001:0DB8:1:2:bbbb:cccc:dddd:2", 3],
    [0, "typescript", "2001:db8:1:3::1", 4],
    [0, "typescript", "2001:db8::1", 5],
    [0, "typescript", "2001:db8:0:0:5::", 5],
    [0, "typescript", "::1", 6],
    [1, "typescript", "203.0.113.7", 7],
  ] as const) {
    s.clock.now = new Date(START + day * DAY);
    const answer = await s.send("GET", `/a/${extension}-1.0.0.tar.gz?reason=install`, { address });
    assert.equal(await answer.text(), "archive");
    assert.equal(installs(s.db, extension), total, `day ${day}, ${extension}, ${address}`);
  }
});

test("no address is stored, and the day's salt and hashes go with the day", async () => {
  const s = store();
  await s.send("GET", INSTALL, { address: "203.0.113.7" });
  await s.send("GET", INSTALL, { address: "2001:db8:1:2:aaaa::1" });
  assert.doesNotMatch(s.everything(), /203\.0\.113|2001:db8/);
  const rows = (table: string) => s.db.sqlite.prepare(`SELECT * FROM ${table}`).all().length;
  assert.equal(rows("salts"), 1);
  assert.equal(rows("counted"), 2);
  const waits: Promise<unknown>[] = [];
  const controller = { scheduledTime: s.clock.now.getTime() + DAY };
  await worker.scheduled(controller, s.env, { waitUntil: (promise) => waits.push(promise) });
  await Promise.all(waits);
  assert.equal(rows("salts"), 0);
  assert.equal(rows("counted"), 0);
  assert.equal(installs(s.db), 2);
});

test("a database that fails costs nobody the archive", async () => {
  const s = store();
  s.db.prepare = () => {
    throw new Error("D1 is down");
  };
  const answer = await s.send("GET", INSTALL, { address: "203.0.113.7" });
  assert.equal(await answer.text(), "archive");
});
