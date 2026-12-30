// The stats of tryglint.dev: whether the pages carry Umami's tracker, the tracker itself, and the
// collect proxy that passes events to Umami over the server's Docker network. Umami is never
// public: its tracker and its collect endpoint are on the site's own origin, so the CSP stays as it
// is ('self' covers both).
import { createHash, timingSafeEqual } from "node:crypto";

import { createSource, shared } from "./release.ts";

/** The events only the update worker sends, with the key. */
export const KEYED_EVENTS: ReadonlySet<string> = new Set(["download", "update-check", "update"]);
/** The largest body the proxy passes on, in bytes. */
export const MAX_BODY = 4096;
/**
 * How long the proxy waits for Umami. The page's tracker and the worker get an answer within
 * 500 ms whatever Umami does; an event Umami does not take in time is dropped.
 */
export const UPSTREAM_MS = 450;
/** How long the server keeps the tracker before it asks Umami for it again. */
const TRACKER_FRESH_MS = 60 * 60 * 1000;
/** Umami's tracker is a few kilobytes; anything much larger is not it. */
const TRACKER_MAX = 64 * 1024;

export type Stats = { website: string; url: string };
type Env = Record<string, string | undefined>;

/**
 * The stats, when they are on: the website id is site.json's `stats_website` (`website`), and
 * Umami's address is `GLINT_STATS_URL` in the server's environment. Without either they are off:
 * no tracker tag, and `/a/*` is not there. `GLINT_STATS_WEBSITE` stands in for site.json's id,
 * so the tests can turn the tracker on and off with one build; the server never sets it.
 */
export function statsOf(website: string | undefined, env: Env): Stats | null {
  const id = (env.GLINT_STATS_WEBSITE ?? website ?? "").trim();
  const url = (env.GLINT_STATS_URL ?? "").trim().replace(/\/+$/, "");
  return id && url ? { website: id, url } : null;
}

/** Whether `given` is the key, compared in constant time (their digests, so lengths may differ). */
export function sameKey(given: string, expected: string): boolean {
  const digest = (text: string) => createHash("sha256").update(text, "utf8").digest();
  return timingSafeEqual(digest(given), digest(expected));
}

/** Umami's tracker as the server keeps it: fetched over the network, kept an hour, a day at most when Umami is down. */
export function tracker(url: string) {
  const address = `${url}/script.js`;
  return shared<string>(address, () =>
    createSource({
      url: address,
      name: "stats tracker",
      parse: (text) => {
        if (text.length > TRACKER_MAX) throw new Error(`${text.length} characters: not Umami's tracker`);
        return text;
      },
      freshMs: TRACKER_FRESH_MS,
      // A page's deferred script waits for this at most, the first time only.
      firstWaitMs: UPSTREAM_MS,
    }),
  );
}

function answer(status: number, body: string): Response {
  return new Response(body, {
    status,
    headers: { "Content-Type": "application/json", "Cache-Control": "no-store" },
  });
}

/** The request's body when it is at most MAX_BODY bytes, else null. A long body is not read to its end. */
async function readBody(request: Request): Promise<Uint8Array<ArrayBuffer> | null> {
  const declared = Number(request.headers.get("content-length") ?? "0");
  if (!Number.isFinite(declared) || declared > MAX_BODY) return null;
  if (!request.body) return new Uint8Array(0);
  const reader = request.body.getReader();
  const chunks: Uint8Array[] = [];
  let size = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    size += value.byteLength;
    if (size > MAX_BODY) {
      await reader.cancel().catch(() => {});
      return null;
    }
    chunks.push(value);
  }
  const body = new Uint8Array(size);
  let at = 0;
  for (const chunk of chunks) {
    body.set(chunk, at);
    at += chunk.byteLength;
  }
  return body;
}

/** The event's name (none for a page view), or null when the body is not an event as Umami's tracker sends one. */
function eventOf(body: Uint8Array): { name: string | undefined } | null {
  let data: unknown;
  try {
    data = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(body));
  } catch {
    return null;
  }
  const isObject = (value: unknown): value is Record<string, unknown> =>
    typeof value === "object" && value !== null && !Array.isArray(value);
  if (!isObject(data) || !isObject(data.payload)) return null;
  const name = data.payload.name;
  if (name !== undefined && typeof name !== "string") return null;
  return { name };
}

export type CollectOptions = {
  /** Umami's address: `GLINT_STATS_URL`. */
  url: string;
  /** The server's `STATS_KEY`: the worker's events need it. Unset or empty, they are all refused. */
  key: string | undefined;
  fetchImpl?: typeof fetch;
  timeoutMs?: number;
};

/**
 * `POST /a/api/send`. The body goes to Umami as it came, with the visitor's agent and address and
 * no other header of theirs. A page event's address is Cloudflare's `cf-connecting-ip`, else the
 * connection's (`x-glint-peer`, which server.js sets and no client can). A keyed request is the
 * worker's: its visitor is in `x-glint-visitor-ip` and `x-glint-visitor-agent`, and it never falls
 * back to Cloudflare's address, which on the worker's request is the address of whoever reached the
 * worker: for the app's events, an install.
 */
export async function collect(request: Request, options: CollectOptions): Promise<Response> {
  const body = await readBody(request);
  if (body === null) return answer(413, '{"error":"the body is over 4 KB"}');
  const event = eventOf(body);
  if (!event) return answer(400, '{"error":"not an event"}');

  const headers = request.headers;
  const given = headers.get("x-glint-stats-key");
  let address: string | null;
  let agent: string | null;
  if (given !== null) {
    if (!options.key || !sameKey(given, options.key)) return answer(403, '{"error":"a wrong key"}');
    address = headers.get("x-glint-visitor-ip");
    agent = headers.get("x-glint-visitor-agent");
    if (!address || !agent) return answer(400, '{"error":"a keyed event names its visitor"}');
  } else {
    if (event.name !== undefined && KEYED_EVENTS.has(event.name)) return answer(403, '{"error":"this event needs the key"}');
    address = headers.get("cf-connecting-ip") || headers.get("x-glint-peer");
    agent = headers.get("user-agent");
  }

  const forward: Record<string, string> = { "Content-Type": "application/json", "User-Agent": agent ?? "" };
  if (address) forward["X-Glint-Client-IP"] = address;
  try {
    const signal = AbortSignal.timeout(options.timeoutMs ?? UPSTREAM_MS);
    const upstream = await (options.fetchImpl ?? fetch)(`${options.url}/api/send`, {
      method: "POST",
      headers: forward,
      body,
      signal,
      cache: "no-store",
      redirect: "manual",
    });
    // The body comes under the same limit.
    const text = await upstream.text();
    // Umami's answer or its refusal goes back as it is; a server error is Umami down.
    if (upstream.status >= 300 && (upstream.status < 400 || upstream.status >= 500)) return answer(200, "{}");
    return answer(upstream.status, text);
  } catch {
    // Slow or down: the page never waits on stats, and the event is dropped.
    return answer(200, "{}");
  }
}
