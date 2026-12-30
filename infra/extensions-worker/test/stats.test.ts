// `/stats.json`: npm test.
import { test } from "node:test";
import assert from "node:assert/strict";

import { type Edge, handle } from "../src/index.ts";
import { ADMIN, store } from "./reviews-store.ts";

test("installs and ratings, kept for an hour", async () => {
  const s = store();
  for (const address of ["203.0.113.1", "203.0.113.2"]) {
    await s.send("GET", "/a/typescript-1.0.0.tar.gz?reason=install", { address });
  }
  for (const [at, stars] of [5, 4, 4, 1].entries()) {
    const session = await s.signIn(at + 1, `person-${at + 1}`);
    await s.send("PUT", "/reviews/notes", { session, body: { stars } });
  }
  // A hidden review has no part in the rating.
  assert.equal((await s.send("POST", "/admin/reviews/4/hide", { session: ADMIN })).status, 200);
  const kept = new Map<string, Response>();
  const edge: Edge = {
    cache: {
      match: async (key) => kept.get(key)?.clone(),
      put: async (key, response) => void kept.set(key, response),
    },
  };
  let used = Infinity;
  // The second time from the edge: the database is not read.
  for (const ask of ["first", "second"]) {
    const before = s.db.used();
    const answer = await s.send("GET", "/stats.json", { edge });
    assert.equal(answer.headers.get("Cache-Control"), "public, max-age=3600", ask);
    assert.deepEqual(await answer.json(), {
      extensions: {
        typescript: { installs: 2 },
        notes: { installs: 0, rating: { average: 4.33, count: 3 } },
      },
    });
    used = s.db.used() - before;
  }
  assert.equal(used, 0);
  assert.equal([...kept.values()][0].headers.get("Cache-Control"), "max-age=3600");
});

test("a store without the database has no counts and no reviews", async () => {
  const ask = (path: string, method = "GET") =>
    handle(new Request(`https://extensions.tryglint.dev${path}`, { method }), {}, async () => new Response("archive"));
  for (const path of ["/stats.json", "/reviews/notes", "/admin/reports"]) {
    assert.equal((await ask(path)).status, 404, path);
  }
  assert.equal((await ask("/session", "POST")).status, 404);
  assert.equal(await (await ask("/a/notes-1.0.0.tar.gz?reason=install")).text(), "archive");
});
