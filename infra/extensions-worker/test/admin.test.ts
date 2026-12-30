// Moderation: npm test.
import { test } from "node:test";
import assert from "node:assert/strict";

import { ADMIN, store } from "./reviews-store.ts";

test("the team's endpoints need the team's token", async () => {
  const s = store();
  const session = await s.signIn(1, "author");
  await s.send("PUT", "/reviews/notes", { session, body: { stars: 1 } });
  for (const who of [undefined, "wrong", session]) {
    assert.equal((await s.send("GET", "/admin/reports", { session: who })).status, 401);
    assert.equal((await s.send("POST", "/admin/reviews/1/hide", { session: who })).status, 401);
  }
  // Without the secret nothing opens them, an empty token included.
  s.env.ADMIN_TOKEN = "";
  assert.equal((await s.send("GET", "/admin/reports", { session: "" })).status, 401);
  assert.equal((await (await s.send("GET", "/reviews/notes")).json()).reviews.length, 1);
});

test("a hidden review is gone for everyone and its author cannot post another", async () => {
  const s = store();
  const author = await s.signIn(1, "author");
  const write = (text: string) => s.send("PUT", "/reviews/notes", { session: author, body: { stars: 1, text } });
  const read = async (session?: string) => (await s.send("GET", "/reviews/notes", { session })).json();
  await write("Buy my things.");
  for (const [id, reason] of [[2, "spam"], [3, "abuse"]] as const) {
    await s.send("POST", "/reports/1", { session: await s.signIn(id, `reader-${id}`), body: { reason } });
  }
  const { reports } = await (await s.send("GET", "/admin/reports", { session: ADMIN })).json();
  assert.equal(reports.length, 1);
  assert.equal(reports[0].id, 1);
  assert.equal(reports[0].text, "Buy my things.");
  assert.equal(reports[0].reports, 2);
  assert.deepEqual(reports[0].reasons.sort(), ["abuse", "spam"]);

  assert.equal((await s.send("POST", "/admin/reviews/1/hide", { session: ADMIN })).status, 200);
  assert.equal((await s.send("POST", "/admin/reviews/9/hide", { session: ADMIN })).status, 404);
  assert.deepEqual(await read(), { rating: null, reviews: [], next: null });
  assert.deepEqual(await (await s.send("GET", "/admin/reports", { session: ADMIN })).json(), { reports: [] });
  // Its author is told.
  assert.equal((await read(author)).you.review.hidden, true);

  // Edited, it stays hidden.
  assert.equal((await (await write("Buy them now.")).json()).review.hidden, true);
  assert.deepEqual((await read()).reviews, []);

  // Deleted, its text goes, and another cannot take its place.
  await s.send("DELETE", "/reviews/notes", { session: author });
  assert.doesNotMatch(s.everything(), /Buy/);
  const again = await write("Hello.");
  assert.equal(again.status, 403);
  assert.deepEqual(await again.json(), { error: "hidden" });
  const { you } = await read(author);
  assert.deepEqual([you.review, you.refused], [null, { error: "hidden" }]);
  assert.deepEqual((await read()).reviews, []);
});
