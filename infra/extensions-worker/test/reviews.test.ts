// Reviews: npm test.
import { test } from "node:test";
import assert from "node:assert/strict";

import { store } from "./reviews-store.ts";

test("one review per account and extension, edited and deleted by its author", async () => {
  const s = store();
  const session = await s.signIn(7, "someone");
  const first = await s.send("PUT", "/reviews/notes", { session, body: { stars: 3, text: " Good.\u202e " } });
  assert.equal(first.status, 200);
  const { review } = await first.json();
  assert.deepEqual(review, {
    id: "1",
    login: "someone",
    stars: 3,
    text: "Good.",
    written: "2026-12-25T12:00:00.000Z",
    edited: null,
    hidden: false,
  });
  await s.send("PUT", "/reviews/notes", { session, body: { stars: 5, text: "Better." } });
  const read = await (await s.send("GET", "/reviews/notes", { session })).json();
  assert.deepEqual(read.rating, { average: 5, count: 1 });
  assert.equal(read.reviews.length, 1);
  assert.equal(read.reviews[0].text, "Better.");
  assert.equal(read.reviews[0].edited, "2026-12-25T12:00:00.000Z");
  assert.equal(read.you.review.id, "1");
  // Another account's deletion does nothing to it.
  await s.send("DELETE", "/reviews/notes", { session: await s.signIn(8, "other") });
  assert.equal((await (await s.send("GET", "/reviews/notes")).json()).reviews.length, 1);
  assert.equal((await s.send("DELETE", "/reviews/notes", { session })).status, 200);
  const after = await (await s.send("GET", "/reviews/notes")).json();
  assert.deepEqual(after, { rating: null, reviews: [], next: null });
  // Nothing of the person is left.
  assert.doesNotMatch(s.everything(), /someone/);
});

test("reviews come newest first, a page at a time", async () => {
  const s = store();
  for (let id = 1; id <= 23; id += 1) {
    await s.send("PUT", "/reviews/notes", { session: await s.signIn(id, `person-${id}`), body: { stars: 4 } });
  }
  const page = await (await s.send("GET", "/reviews/notes")).json();
  assert.equal(page.reviews.length, 20);
  assert.equal(page.reviews[0].login, "person-23");
  assert.equal(page.rating.count, 23);
  const rest = await (await s.send("GET", `/reviews/notes?before=${page.next}`)).json();
  assert.deepEqual(
    rest.reviews.map(({ login }: { login: string }) => login),
    ["person-3", "person-2", "person-1"],
  );
  assert.equal(rest.next, null);
});

test("the publisher and a young account are refused, and the store says so", async () => {
  const s = store();
  const refused = async (extension: string, session: string) => {
    const answer = await s.send("PUT", `/reviews/${extension}`, { session, body: { stars: 5 } });
    const said = await answer.json();
    const { you } = await (await s.send("GET", `/reviews/${extension}`, { session })).json();
    assert.deepEqual(you.refused, answer.status === 200 ? null : said);
    return answer.status === 200 ? null : said;
  };
  const maker = await s.signIn(1, "maker");
  assert.deepEqual(await refused("notes", maker), { error: "publisher" });
  assert.equal(await refused("typescript", maker), null);
  // Glint's own are published by an organization: its people are on the team's list.
  const team = await s.signIn(901, "of-the-team");
  assert.deepEqual(await refused("typescript", team), { error: "publisher" });
  assert.equal(await refused("notes", team), null);
  const young = await s.signIn(2, "young", 12);
  assert.deepEqual(await refused("notes", young), { error: "young", days: 12 });
  assert.deepEqual(await refused("notes", await s.signIn(3, "nearly", 29)), { error: "young", days: 29 });
  assert.equal(await refused("notes", await s.signIn(4, "old-enough", 30)), null);
  // The session says it too.
  s.known("gho_a", 2, "young", 12);
  s.known("gho_b", 1, "maker");
  const session = async (token: string) => (await s.send("POST", "/session", { body: { token } })).json();
  const a = await session("gho_a");
  assert.deepEqual([a.mayRate, a.days, a.publishes], [false, 12, []]);
  const b = await session("gho_b");
  assert.deepEqual([b.mayRate, b.publishes], [true, ["notes"]]);
});

test("what is not a review is refused", async () => {
  const s = store();
  const session = await s.signIn(7, "someone");
  const put = async (path: string, body: unknown, who: string | undefined = session) => {
    const answer = await s.send("PUT", path, { session: who, body });
    return [answer.status, (await answer.json()).error];
  };
  assert.deepEqual(await put("/reviews/notes", { stars: 5, text: "x".repeat(1001) }), [400, "too-long"]);
  // Characters are counted, not their bytes.
  assert.deepEqual(await put("/reviews/notes", { stars: 5, text: "🙂".repeat(1000) }), [200, undefined]);
  for (const stars of [0, 6, 2.5, "5", undefined]) {
    assert.deepEqual(await put("/reviews/notes", { stars }), [400, "stars"]);
  }
  assert.deepEqual(await put("/reviews/unknown", { stars: 5 }), [404, "extension"]);
  assert.equal((await s.send("PUT", "/reviews/notes", { body: { stars: 5 } })).status, 401);
  assert.equal((await s.send("POST", "/reviews/notes", { session, body: { stars: 5 } })).status, 404);
});

test("a report counts once per account", async () => {
  const s = store();
  await s.send("PUT", "/reviews/notes", { session: await s.signIn(1, "author"), body: { stars: 1, text: "Buy." } });
  const session = await s.signIn(2, "reader");
  const report = async (review: string, reason: string) =>
    (await s.send("POST", `/reports/${review}`, { session, body: { reason } })).status;
  assert.equal(await report("1", "spam"), 200);
  assert.equal(await report("1", "abuse"), 409);
  assert.equal(await report("99", "spam"), 404);
  assert.equal(await report("1", "other"), 400);
  assert.equal((await s.send("POST", "/reports/1", { body: { reason: "spam" } })).status, 401);
  assert.equal(s.db.sqlite.prepare("SELECT * FROM reports").all().length, 1);
});
