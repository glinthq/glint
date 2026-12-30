// Signing in to the store: npm test.
import { test } from "node:test";
import assert from "node:assert/strict";

import { DAY, store } from "./reviews-store.ts";

test("a GitHub token is exchanged for a session and is kept nowhere", async () => {
  const s = store();
  s.known("gho_secret", 7, "someone", 400);
  const answer = await s.send("POST", "/session", { body: { token: "gho_secret" } });
  assert.equal(answer.status, 200);
  assert.equal(answer.headers.get("Cache-Control"), "no-store");
  const text = await answer.text();
  assert.doesNotMatch(text, /gho_secret/);
  const { session, login, expires, mayRate, publishes } = JSON.parse(text);
  assert.equal(login, "someone");
  assert.equal(mayRate, true);
  assert.deepEqual(publishes, []);
  assert.equal(expires, new Date(s.clock.now.getTime() + 90 * DAY).toISOString());
  // GitHub alone was sent it, once.
  const sent = s.asked.filter(({ authorization }) => authorization);
  assert.deepEqual(sent, [{ url: "https://api.github.com/user", authorization: "Bearer gho_secret" }]);
  // Signing in keeps nothing about the person.
  assert.doesNotMatch(s.everything(), /gho_secret|someone/);
  const { you } = await (await s.send("GET", "/reviews/notes", { session })).json();
  assert.equal(you.login, "someone");
});

test("a token GitHub does not know, or that another app was given, is refused", async () => {
  const s = store();
  const bad = await s.send("POST", "/session", { body: { token: "gho_unknown" } });
  assert.equal(bad.status, 401);
  assert.deepEqual(await bad.json(), { error: "token" });
  s.known("gho_other", 7, "someone", 400, "another-app");
  assert.equal((await s.send("POST", "/session", { body: { token: "gho_other" } })).status, 401);
  for (const body of [{}, { token: 5 }, { token: "two words" }, []]) {
    assert.equal((await s.send("POST", "/session", { body })).status, 400);
  }
});

test("a session holds for 90 days, and a changed one not at all", async () => {
  const s = store();
  const session = await s.signIn(7, "someone");
  const status = async (session: string) =>
    (await s.send("PUT", "/reviews/notes", { session, body: { stars: 5 } })).status;
  assert.equal(await status(session), 200);
  const [body, signature] = session.split(".");
  const other = JSON.parse(atob(body.replaceAll("-", "+").replaceAll("_", "/")));
  other.id = 8;
  assert.equal(await status(`${btoa(JSON.stringify(other)).replaceAll("=", "")}.${signature}`), 401);
  assert.equal(await status("nonsense"), 401);
  s.clock.now = new Date(s.clock.now.getTime() + 90 * DAY);
  assert.equal(await status(session), 401);
});
