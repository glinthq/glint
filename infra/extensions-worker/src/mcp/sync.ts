// The copy of the MCP Registry: every run asks the registry for what changed since the last
// finished pass, page by page, and applies each record to the D1 database `mcp-registry`. The
// registry's own advice for aggregators: a whole crawl first, then `updated_since` with the same
// timestamp on every page of a pass, the checkpoint advanced only once all pages are applied, a
// small overlap.
//
// A run makes at most MAX_REQUESTS requests (Cloudflare's free plan allows 50
// subrequests a run) and at most D1_QUERIES statements on the database (D1 counts each
// statement of a batch; the free plan allows 50 a run): a page costs PAGE_QUERIES, so
// a run asks for at most PAGES_PER_RUN pages. It keeps its cursor in the database, so
// the next run goes on from there. The cron runs every 10 minutes; a run starts a new pass only when the
// last one finished an hour ago, so a copy that is behind catches up every 10 minutes
// and a copy that is current is refreshed every hour.
//
// It vouches for nothing: the copy is the registry's, unreviewed. Glint checks every
// entry itself before it offers an Install.

import type { FetchLike } from "../index.ts";
import { ensureSchema, readState, writeState, type D1Database, type D1Statement } from "./db.ts";

/** The registry, by default the official one; a test passes a stand-in's address. */
export const UPSTREAM = "https://registry.modelcontextprotocol.io";
/** The most requests one run makes to the registry. */
export const MAX_REQUESTS = 40;
/** The most D1 statements one run makes, under the free plan's 50. */
export const D1_QUERIES = 45;
/** What a run spends on D1 before its first page: the schema (2), the state (1), a new pass (2). */
const RUN_QUERIES = 5;
/** What a failure spends: its error written (1). */
const ERROR_QUERIES = 1;
/** What a page spends on D1: what is kept (1), deletes (1), writes (1), the state (2). */
export const PAGE_QUERIES = 5;
/** The pages one run asks for: within both budgets. */
export const PAGES_PER_RUN = Math.min(
  MAX_REQUESTS,
  Math.floor((D1_QUERIES - RUN_QUERIES - ERROR_QUERIES) / PAGE_QUERIES),
);
/** How many records one page asks for (the registry's largest page). */
export const PAGE = 100;
/** A finished pass is followed by the next after this long. */
export const HOUR_MS = 60 * 60 * 1000;
/** The next pass asks from this long before the last one began, in case of clock skew. */
const OVERLAP_MS = 5 * 60 * 1000;
/** Where the registry keeps its own word about a record. */
export const OFFICIAL = "io.modelcontextprotocol.registry/official";

/** What one run did, for its log and its tests. */
export interface RunResult {
  /** False when the run found nothing to do: the last pass finished less than an hour ago. */
  ran: boolean;
  requests: number;
  /** True when the pass in progress finished in this run. */
  finished: boolean;
  /** Why the run stopped early, if it did; the copy is kept as it was. */
  error?: string;
}

/** A record as the registry's list gives it. */
export interface RegistryRecord {
  server: RegistryServer;
  _meta?: Record<string, unknown>;
}

/** The part of a registry server the copy reads. */
export interface RegistryServer {
  name: string;
  version: string;
  title?: string;
  description?: string;
  remotes?: { type?: string; url?: string }[];
  packages?: { registryType?: string; identifier?: string; version?: string }[];
}

/** The version the copy keeps of a server. */
interface Kept {
  version: string;
  published_at: string;
}

interface Official {
  status?: string;
  isLatest?: boolean;
  publishedAt?: string;
}

/** One run of the sync, at `now`. */
export async function syncRun(db: D1Database, fetchImpl: FetchLike, now: Date, upstream = UPSTREAM): Promise<RunResult> {
  await ensureSchema(db);
  const state = await readState(db);
  const inPass = state.pass_started !== undefined;
  const due = !state.synced_at || now.getTime() - Date.parse(state.synced_at) >= HOUR_MS;
  if (!inPass && !due) {
    return { ran: false, requests: 0, finished: false };
  }
  let passStarted = state.pass_started;
  let since = state.pass_since ?? "";
  let cursor = state.cursor;
  if (!inPass) {
    passStarted = now.toISOString();
    since = state.checkpoint ?? "";
    cursor = undefined;
    await db.batch(writeState(db, { pass_started: passStarted, pass_since: since, cursor: undefined }));
  }
  let requests = 0;
  while (requests < PAGES_PER_RUN) {
    const url = new URL("/v0.1/servers", upstream);
    url.searchParams.set("limit", String(PAGE));
    if (since) {
      url.searchParams.set("updated_since", since);
    } else {
      // The whole copy needs only each server's latest version; a pass with
      // `updated_since` asks for every version, so that a deprecated older one is seen.
      url.searchParams.set("version", "latest");
    }
    if (cursor) {
      url.searchParams.set("cursor", cursor);
    }
    requests += 1;
    let page: { servers?: RegistryRecord[]; metadata?: { nextCursor?: string } };
    try {
      const response = await fetchImpl(url.toString(), {
        headers: { Accept: "application/json", "User-Agent": "glint-extensions (https://tryglint.dev)" },
      });
      if (!response.ok) {
        throw new Error(`the registry answered ${response.status}`);
      }
      page = (await response.json()) as typeof page;
      if (!page || !Array.isArray(page.servers)) {
        throw new Error("the registry's answer has no servers");
      }
    } catch (error) {
      const why = error instanceof Error ? error.message : String(error);
      await db.batch(writeState(db, { last_error: why }));
      return { ran: true, requests, finished: false, error: why };
    }
    // One statement for each kind of change, whatever the page holds.
    let statements: D1Statement[];
    try {
      statements = await applyPage(db, page.servers);
    } catch (error) {
      const why = error instanceof Error ? error.message : String(error);
      // The database itself failed: its error is written if it can be, the copy stays.
      await db.batch(writeState(db, { last_error: why })).catch(() => undefined);
      return { ran: true, requests, finished: false, error: why };
    }
    const next = page.metadata?.nextCursor;
    if (next && page.servers.length > 0) {
      cursor = next;
      // The page's records and where to go on from are written together, so a run
      // that stops between pages never skips one.
      statements.push(...writeState(db, { cursor: next, last_error: undefined }));
      await db.batch(statements);
      continue;
    }
    const begun = Date.parse(passStarted ?? now.toISOString());
    statements.push(
      ...writeState(db, {
        checkpoint: new Date(begun - OVERLAP_MS).toISOString(),
        synced_at: passStarted,
        complete: "1",
        pass_started: undefined,
        pass_since: undefined,
        cursor: undefined,
        last_error: undefined,
      }),
    );
    await db.batch(statements);
    return { ran: true, requests, finished: true };
  }
  return { ran: true, requests, finished: false };
}

/**
 * The statements that apply a page of the registry to the copy: what is kept of its
 * servers is read in one query, and the deletes and the writes go in one statement
 * each. A later record of the same server on the page is compared with the earlier.
 */
async function applyPage(db: D1Database, records: RegistryRecord[]): Promise<D1Statement[]> {
  const names = [
    ...new Set(records.map((record) => record?.server?.name).filter((name): name is string => typeof name === "string")),
  ];
  const stored = new Map<string, Kept>();
  if (names.length > 0) {
    const { results } = await db
      .prepare("SELECT name, version, published_at FROM mcp_servers WHERE name IN (SELECT value FROM json_each(?))")
      .bind(JSON.stringify(names))
      .all<Kept & { name: string }>();
    for (const row of results) {
      stored.set(row.name, { version: row.version, published_at: row.published_at });
    }
  }
  // Each server's last word on this page: a row to write, or null to delete.
  const outcome = new Map<string, Row | null>();
  for (const record of records) {
    apply(record, stored, outcome);
  }
  const removed = [...outcome].filter(([, row]) => row === null).map(([name]) => name);
  const rows = [...outcome.values()].filter((row): row is Row => row !== null);
  const statements: D1Statement[] = [];
  if (removed.length > 0) {
    statements.push(
      db.prepare("DELETE FROM mcp_servers WHERE name IN (SELECT value FROM json_each(?))").bind(JSON.stringify(removed)),
    );
  }
  if (rows.length > 0) {
    statements.push(
      db
        .prepare(
          `INSERT INTO mcp_servers (name, version, published_at, title, description, has_remote, record)
           SELECT json_extract(value, '$.name'), json_extract(value, '$.version'),
             json_extract(value, '$.published_at'), json_extract(value, '$.title'),
             json_extract(value, '$.description'), json_extract(value, '$.has_remote'),
             json_extract(value, '$.record')
           FROM json_each(?) WHERE true
           ON CONFLICT(name) DO UPDATE SET version = excluded.version, published_at = excluded.published_at,
             title = excluded.title, description = excluded.description, has_remote = excluded.has_remote,
             record = excluded.record`,
        )
        .bind(JSON.stringify(rows)),
    );
  }
  return statements;
}

/** A row of `mcp_servers`. */
interface Row {
  name: string;
  version: string;
  published_at: string;
  title: string;
  description: string;
  has_remote: number;
  record: string;
}

/** Applies one record to `outcome`, against what the copy keeps and what the page said before. */
function apply(record: RegistryRecord, stored: Map<string, Kept>, outcome: Map<string, Row | null>): void {
  const server = record?.server;
  if (!server || typeof server.name !== "string" || typeof server.version !== "string") {
    return;
  }
  const official = (record._meta?.[OFFICIAL] ?? {}) as Official;
  const status = official.status ?? "active";
  if (status === "deprecated" || status === "deleted") {
    outcome.set(server.name, null);
    return;
  }
  if (status !== "active" || official.isLatest === false) {
    return;
  }
  const kept = outcome.has(server.name) ? outcome.get(server.name) : stored.get(server.name);
  if (kept && isOlder(server.version, official.publishedAt ?? "", kept.version, kept.published_at)) {
    return;
  }
  if (!keeps(server)) {
    // Its latest version names nothing anyone can run: the copy keeps no older one.
    outcome.set(server.name, null);
    return;
  }
  outcome.set(server.name, {
    name: server.name,
    version: server.version,
    published_at: official.publishedAt ?? "",
    title: server.title || server.name,
    description: server.description ?? "",
    has_remote: (server.remotes ?? []).some(runnableRemote) ? 1 : 0,
    record: JSON.stringify({ server, _meta: record._meta ?? {} }),
  });
}

/** A remote Glint connects to: streamable HTTP or SSE, over HTTPS. */
function runnableRemote(remote: { type?: string; url?: string }): boolean {
  return (
    (remote.type === "streamable-http" || remote.type === "sse") &&
    typeof remote.url === "string" &&
    remote.url.startsWith("https://")
  );
}

/** Kinds of package Glint runs, and kinds it lists with what they need. */
const RUNS = new Set(["npm", "pypi", "oci"]);
const LISTED = new Set(["nuget", "cargo", "mcpb"]);

/**
 * Whether the copy keeps a server: one Glint can run (a remote over HTTPS, or an npm,
 * PyPI or OCI package with a pinned version), or one whose package Glint lists with
 * what it needs, so search still finds it.
 */
export function keeps(server: RegistryServer): boolean {
  if ((server.remotes ?? []).some(runnableRemote)) {
    return true;
  }
  return (server.packages ?? []).some((pkg) => {
    const kind = pkg.registryType ?? "";
    if (RUNS.has(kind)) {
      return typeof pkg.identifier === "string" && pinned(pkg.version);
    }
    return LISTED.has(kind);
  });
}

/** A version that names one release: not empty, not `latest`, no range. */
function pinned(version: string | undefined): boolean {
  return typeof version === "string" && /^[0-9A-Za-z][0-9A-Za-z.+_-]*$/.test(version) && version !== "latest";
}

/**
 * Whether the version `a` (published at `aAt`) is older than the kept `b`: by semver
 * when both are, else by when they were published.
 */
export function isOlder(a: string, aAt: string, b: string, bAt: string): boolean {
  const x = semver(a);
  const y = semver(b);
  if (x && y) {
    for (let i = 0; i < 3; i++) {
      if (x.core[i] !== y.core[i]) {
        return x.core[i] < y.core[i];
      }
    }
    // A pre-release is older than its release.
    if (x.pre !== y.pre) {
      if (!x.pre) return false;
      if (!y.pre) return true;
      return olderPre(x.pre, y.pre);
    }
    return false;
  }
  if (aAt && bAt) {
    return aAt < bAt;
  }
  return false;
}

function semver(version: string): { core: number[]; pre: string } | null {
  const match = /^v?(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+.*)?$/.exec(version);
  if (!match) {
    return null;
  }
  return { core: [Number(match[1]), Number(match[2]), Number(match[3])], pre: match[4] ?? "" };
}

/** Whether the pre-release `a` comes before `b`, as semver orders them: by identifier, numbers as numbers. */
function olderPre(a: string, b: string): boolean {
  const x = a.split(".");
  const y = b.split(".");
  for (let i = 0; i < Math.min(x.length, y.length); i++) {
    if (x[i] === y[i]) continue;
    const m = /^\d+$/.test(x[i]);
    const n = /^\d+$/.test(y[i]);
    if (m && n) return Number(x[i]) < Number(y[i]);
    // Numbers come before words.
    if (m !== n) return m;
    return x[i] < y[i];
  }
  return x.length < y.length;
}
