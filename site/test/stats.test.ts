// The collect proxy: what reaches Umami, with which address, and what never does. test_stats.py
// checks the same through the running server.
import { test } from "node:test";
import assert from "node:assert/strict";

import { collect, statsOf } from "../lib/stats.ts";

const UMAMI = "http://glint-stats:3000";
const KEY = "0123456789abcdef".repeat(4);
const BROWSER = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";
const VISITOR = "203.0.113.7";
// The address Cloudflare puts on the worker's own request: for the app's events, an install's.
const INSTALL = "198.51.100.9";

type Sent = { url: string; headers: Record<string, string>; body: string };

/** A fake Umami: it keeps what it is sent and answers as `answer` says. */
function umami(answer: (signal: AbortSignal | null | undefined) => Promise<Response> = async () =>
  Response.json({ cache: "c", sessionId: "s-1", visitId: "v-1" })) {
  const sent: Sent[] = [];
  const fetchImpl = (async (url: string | URL | Request, init?: RequestInit) => {
    const headers = Object.fromEntries(new Headers(init?.headers));
    sent.push({ url: String(url), headers, body: await new Response(init?.body).text() });
    return answer(init?.signal);
  }) as typeof fetch;
  return { sent, fetchImpl };
}

function event(name?: string, data?: Record<string, string>): string {
  return JSON.stringify({
    type: "event",
    payload: { website: "w-1", hostname: "tryglint.dev", url: "/", ...(name ? { name } : {}), ...(data ? { data } : {}) },
  });
}

function post(body: string, headers: Record<string, string> = {}): Request {
  return new Request("http://127.0.0.1:3000/a/api/send/", {
    method: "POST",
    body,
    headers: { "content-type": "application/json", ...headers },
  });
}

/** What Umami gets of an event: its body, the visitor's agent and address, and no other header. */
const passedOn = (body: string, address: string): Sent[] => [{
  url: `${UMAMI}/api/send`,
  headers: { "content-type": "application/json", "user-agent": BROWSER, "x-glint-client-ip": address },
  body,
}];

test("a page event reaches Umami with the visitor's address and agent, and nothing else", async () => {
  const body = event("look", { part: "accent", value: "violet" });
  for (const [why, headers, address] of [
    ["Cloudflare names the visitor", { "cf-connecting-ip": VISITOR, "x-glint-peer": "10.0.0.5" }, VISITOR],
    // The address of the connection, which server.js sets and no client can.
    ["without Cloudflare", { "x-glint-peer": "10.0.0.5" }, "10.0.0.5"],
  ] as const) {
    const { sent, fetchImpl } = umami();
    const response = await collect(
      post(body, {
        "user-agent": BROWSER,
        "x-forwarded-for": "192.0.2.50",
        "x-umami-cache": "forged",
        cookie: "glint-look=dark.violet.slate.lyra",
        ...headers,
      }),
      { url: UMAMI, key: KEY, fetchImpl },
    );
    assert.equal(response.status, 200, why);
    assert.deepEqual(await response.json(), { cache: "c", sessionId: "s-1", visitId: "v-1" }, "Umami's answer, passed on");
    assert.equal(response.headers.get("cache-control"), "no-store");
    assert.deepEqual(sent, passedOn(body, address), why);
  }
});

test("the worker's events need the key", async () => {
  const visitor = { "x-glint-visitor-ip": VISITOR, "x-glint-visitor-agent": BROWSER };
  for (const name of ["download", "update-check", "update"]) {
    // A name the JSON spells with an escape is the same name.
    const escaped = event(name).replace(`"${name}"`, `"\\u${name.charCodeAt(0).toString(16).padStart(4, "0")}${name.slice(1)}"`);
    for (const [why, body, headers, key] of [
      ["no key", event(name), { "user-agent": BROWSER, "cf-connecting-ip": VISITOR }, KEY],
      ["no key, an escaped name", escaped, { "user-agent": BROWSER, "cf-connecting-ip": VISITOR }, KEY],
      ["a wrong key", event(name), { "x-glint-stats-key": KEY.replace(/.$/, "x"), ...visitor }, KEY],
      ["a shorter key", event(name), { "x-glint-stats-key": KEY.slice(1), ...visitor }, KEY],
      ["a longer key", event(name), { "x-glint-stats-key": `${KEY}0`, ...visitor }, KEY],
      ["the key in capitals", event(name), { "x-glint-stats-key": KEY.toUpperCase(), ...visitor }, KEY],
      ["a key the server does not have", event(name), { "x-glint-stats-key": KEY, ...visitor }, undefined],
      ["an empty key on both sides", event(name), { "x-glint-stats-key": "", ...visitor }, ""],
    ] as const) {
      const { sent, fetchImpl } = umami();
      const response = await collect(post(body, headers), { url: UMAMI, key, fetchImpl });
      assert.equal(response.status, 403, `${name}, ${why}`);
      assert.deepEqual(sent, [], `${name}, ${why}: nothing reaches Umami`);
    }
  }
});

test("a keyed event carries the visitor's address and agent, never the worker's", async () => {
  const both = { "x-glint-visitor-ip": VISITOR, "x-glint-visitor-agent": BROWSER };
  for (const [why, name, visitor, status] of [
    ["a download", "download", both, 200],
    ["a page's event", "look", both, 200],
    // Without the visitor the event is refused, and the worker's request says why. It never falls back
    // to the addresses of the request, which are an install's.
    ["no address", "update-check", { "x-glint-visitor-agent": BROWSER }, 400],
    ["an empty address", "update-check", { ...both, "x-glint-visitor-ip": "" }, 400],
    ["no agent", "update-check", { "x-glint-visitor-ip": VISITOR }, 400],
  ] as const) {
    const { sent, fetchImpl } = umami();
    const body = event(name, { system: "mac" });
    const response = await collect(
      post(body, {
        "x-glint-stats-key": KEY,
        "user-agent": "glint-updates",
        "cf-connecting-ip": INSTALL,
        "x-glint-peer": INSTALL,
        ...visitor,
      }),
      { url: UMAMI, key: KEY, fetchImpl },
    );
    assert.equal(response.status, status, why);
    assert.deepEqual(sent, status === 200 ? passedOn(body, VISITOR) : [], why);
  }
});

test("only a JSON event of at most 4 KB is passed on", async () => {
  const padded = (size: number) => {
    const base = event("copy", { command: "" });
    return base.replace('"command":""', `"command":"${"x".repeat(size - base.length)}"`);
  };
  for (const [why, body, status] of [
    ["not JSON", "type=event", 400],
    ["empty", "", 400],
    ["an array", "[]", 400],
    ["a string", '"event"', 400],
    ["null", "null", 400],
    ["no payload", '{"type":"event"}', 400],
    ["a name that is not a string", '{"type":"event","payload":{"name":["download"]}}', 400],
    ["over 4 KB", padded(4097), 413],
    // 4,090 characters, 4,190 bytes: the limit is in bytes.
    ["over 4 KB in characters of two bytes", padded(4000).replace("xxxxxxxxxx", "é".repeat(100)), 413],
  ] as const) {
    const { sent, fetchImpl } = umami();
    const response = await collect(post(body, { "user-agent": BROWSER }), { url: UMAMI, key: KEY, fetchImpl });
    assert.equal(response.status, status, why);
    assert.deepEqual(sent, [], `${why}: nothing reaches Umami`);
  }
  const { sent, fetchImpl } = umami();
  assert.equal((await collect(post(padded(4096), { "user-agent": BROWSER }), { url: UMAMI, key: KEY, fetchImpl })).status, 200);
  assert.equal(sent.length, 1, "4 KB exactly is passed on");
});

test("Umami down, failing or slow: 200 {} within the limit, and the event is dropped", async () => {
  const cases: [string, (signal: AbortSignal | null | undefined) => Promise<Response>][] = [
    ["down", async () => {
      throw new TypeError("fetch failed");
    }],
    ["failing", async () => new Response("Bad gateway", { status: 502 })],
    ["sent elsewhere", async () => new Response(null, { status: 302, headers: { location: "/login" } })],
    // It answers in 5 s, long after the limit; the timer keeps the test's event loop alive, as
    // the server's own sockets do (AbortSignal.timeout's timer does not).
    ["holding", (signal) =>
      new Promise((resolve, reject) => {
        const late = setTimeout(() => resolve(Response.json({ late: true })), 5000);
        signal?.addEventListener("abort", () => {
          clearTimeout(late);
          reject(signal.reason);
        });
      })],
  ];
  for (const [why, answer] of cases) {
    const { fetchImpl } = umami(answer);
    const response = await collect(post(event(), { "user-agent": BROWSER }), { url: UMAMI, key: KEY, fetchImpl, timeoutMs: 100 });
    assert.equal(response.status, 200, why);
    assert.equal(await response.text(), "{}", why);
  }
  // Umami's own refusal is passed on as Umami gave it.
  const { fetchImpl } = umami(async () => new Response('{"error":"Bad request"}', { status: 400 }));
  const refused = await collect(post(event(), { "user-agent": BROWSER }), { url: UMAMI, key: KEY, fetchImpl });
  assert.equal(refused.status, 400);
  assert.equal(await refused.text(), '{"error":"Bad request"}');
});

test("stats are on only with a website id and Umami's address", () => {
  assert.deepEqual(statsOf("w-1", { GLINT_STATS_URL: "http://glint-stats:3000/" }), { website: "w-1", url: UMAMI });
  assert.equal(statsOf("", { GLINT_STATS_URL: UMAMI }), null, "no website id");
  assert.equal(statsOf("  ", { GLINT_STATS_URL: UMAMI }), null, "a blank website id");
  assert.equal(statsOf(undefined, { GLINT_STATS_URL: UMAMI }), null);
  assert.equal(statsOf("w-1", {}), null, "no GLINT_STATS_URL");
  assert.equal(statsOf("w-1", { GLINT_STATS_URL: " " }), null);
  // The tests name their own website; an empty one turns stats off whatever site.json says.
  assert.deepEqual(statsOf("w-1", { GLINT_STATS_URL: UMAMI, GLINT_STATS_WEBSITE: "w-test" }), { website: "w-test", url: UMAMI });
  assert.equal(statsOf("w-1", { GLINT_STATS_URL: UMAMI, GLINT_STATS_WEBSITE: "" }), null);
});
