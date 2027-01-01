// What the server reads from other addresses, where it is not like the release (test/release.test.ts): the store's
// previews. How long they are fresh depends on what they are, the last good ones are kept, and only the first page
// waits for them.
import { test } from "node:test";
import assert from "node:assert/strict";

import { createSource } from "../lib/remote.ts";

const MIN = 60 * 1000;
const DAY = 24 * 60 * MIN;

/** A stand-in for an address, whose answer the test changes, and a clock that the test moves. */
function fake(options: { maxBytes?: number } = {}) {
  const state = { answer: async () => new Response("short"), calls: 0 };
  const clock = { now: 1_000_000 };
  const logged: string[] = [];
  const source = createSource<string>({
    url: "https://store.example/previews.json",
    name: "previews",
    parse: (text) => {
      if (text === "wrong") throw new Error("no previews");
      return text;
    },
    fetchImpl: (() => {
      state.calls++;
      return state.answer();
    }) as unknown as typeof fetch,
    now: () => clock.now,
    // Like the rule of lib/sources.ts: "short" lacks a pack of the index.
    freshMs: (value) => (value === "short" ? 5 * MIN : DAY),
    retryMs: 5 * MIN,
    staleMs: Infinity,
    waitOnce: true,
    firstWaitMs: 40,
    log: (message) => logged.push(message),
    ...options,
  });
  const says = (body: BodyInit, status = 200) => { state.answer = async () => new Response(body, { status }); };
  return { state, clock, source, logged, says };
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 5));

test("how long a value is fresh depends on the value", async () => {
  const { state, clock, source, says } = fake();
  assert.equal(source.peek(), null, "nobody has asked yet");
  assert.equal(await source.get(), "short");
  assert.equal(source.peek(), "short");
  clock.now += 5 * MIN - 1;
  await source.get();
  assert.equal(state.calls, 1);
  says("whole");
  clock.now += 1;
  assert.equal(await source.get(), "short", "used at once, and asked for again in the background");
  await settle();
  assert.equal(await source.get(), "whole");
  assert.equal(state.calls, 2);
  clock.now += DAY - 1;
  await source.get();
  assert.equal(state.calls, 2);
  clock.now += 1;
  await source.get();
  assert.equal(state.calls, 3);
});

test("the last good value stays for as long as the server runs", async () => {
  const { state, clock, source, logged, says } = fake();
  await source.get();
  clock.now += 5 * MIN;
  for (const [answer, why] of [["wrong", "no previews"], ["", "404"]]) {
    says(answer, answer ? 200 : 404);
    const { calls } = state;
    assert.equal(await source.get(), "short");
    await settle();
    assert.match(logged.at(-1)!, new RegExp(`^previews https://store.example/previews.json: .*${why}`));
    clock.now += 5 * MIN - 1;
    await source.get();
    assert.equal(state.calls, calls + 1, "not asked again sooner than in five minutes");
    clock.now += 1;
  }
  clock.now += 100 * DAY;
  assert.equal(await source.get(), "short");
});

test("only the first page waits for an address that gives nothing", async () => {
  const { state, clock, source, says } = fake();
  says("Not Found", 404);
  assert.equal(await source.get(), null);
  assert.equal(await source.get(), null);
  assert.equal(state.calls, 1);
  // Five minutes later it is asked again, and nobody waits, however long the answer takes.
  let arrive = () => {};
  state.answer = () => new Promise((resolve) => { arrive = () => resolve(new Response("whole")); });
  clock.now += 5 * MIN;
  for (let page = 0; page < 3; page++) {
    const answered = await Promise.race([source.get(), settle().then(() => "waited")]);
    assert.equal(answered, null);
  }
  assert.equal(state.calls, 2);
  arrive();
  await settle();
  assert.equal(await source.get(), "whole");
});

test("a page that waited too long is the last that waits", async () => {
  const { state, source } = fake();
  let arrive = () => {};
  state.answer = () => new Promise((resolve) => { arrive = () => resolve(new Response("whole")); });
  // The source's own timer does not keep Node running.
  const running = setTimeout(() => {}, 10_000);
  assert.equal(await source.get(), null);
  clearTimeout(running);
  assert.equal(await Promise.race([source.get(), settle().then(() => "waited")]), null);
  arrive();
  await settle();
  assert.equal(await source.get(), "whole");
});

test("a body that is too large is not read to its end", async () => {
  const { state, source, logged } = fake({ maxBytes: 10 });
  let sent = 0;
  let cancelled = false;
  state.answer = async () => new Response(new ReadableStream({
    pull(controller) {
      sent++;
      controller.enqueue(new TextEncoder().encode("1234"));
    },
    cancel() { cancelled = true; },
  }, { highWaterMark: 0 }));
  assert.equal(await source.get(), null);
  assert.match(logged[0], /more than 10 bytes/);
  assert.equal(cancelled, true);
  assert.equal(sent, 3);

  // A letter that two pieces share is whole.
  const small = fake({ maxBytes: 10 });
  const [one, two] = [Uint8Array.of(0xd1), Uint8Array.of(0x8f)];
  small.state.answer = async () => new Response(new ReadableStream({
    start(controller) { controller.enqueue(one); controller.enqueue(two); controller.close(); },
  }));
  assert.equal(await small.source.get(), "я");
});
