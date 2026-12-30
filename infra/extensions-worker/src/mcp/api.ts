// The copy of the MCP Registry, served with the registry's own list API, as the registry's docs ask
// of a subregistry:
//
//   GET /mcp/v0.1/servers?search=&cursor=&limit=          a page of servers
//   GET /mcp/v0.1/servers/<name>/versions/latest          one server (<name> URL-encoded)
//
// The same JSON shape as the registry's, each record `{server, _meta}`. The answer's
// own `_meta` says how old the copy is and whether the first whole copy is finished.
// It says "from the MCP Registry" and never calls itself the official registry.

import { readState, type D1Database } from "./db.ts";

/** How long an answer may be kept: the copy changes at most every 10 minutes. */
export const LIST_CACHE = "public, max-age=300";
/** The key of this copy's own word in an answer's `_meta`. */
export const COPY = "dev.tryglint/mcp-copy";
/** A page's size when the request names none, and the largest it may name. */
const DEFAULT_LIMIT = 30;
const MAX_LIMIT = 100;

/** Answers a request under `/mcp/`, or null when the path is not one of the API's. */
export async function mcpApi(path: string, url: URL, db: D1Database | undefined): Promise<Response | null> {
  const one = /^\/mcp\/v0\.1\/servers\/([^/]+)\/versions\/latest$/.exec(path);
  if (path !== "/mcp/v0.1/servers" && !one) {
    return null;
  }
  if (!db) {
    return json({ error: "The MCP Registry's copy is not set up here." }, 503, "no-store");
  }
  // Reads only: the sync creates the tables, and until its first run the copy answers
  // 503 below, as when it cannot be read.
  try {
    if (one) {
      let name: string;
      try {
        name = decodeURIComponent(one[1]);
      } catch {
        return json({ error: "Not Found" }, 404, LIST_CACHE);
      }
      const row = await db.prepare("SELECT record FROM mcp_servers WHERE name = ?").bind(name).first<{ record: string }>();
      if (!row) {
        return json({ error: "Not Found" }, 404, LIST_CACHE);
      }
      return json(withCopy(JSON.parse(row.record), await copyMeta(db)), 200, LIST_CACHE);
    }
    return json(await list(db, url.searchParams), 200, LIST_CACHE);
  } catch {
    return json({ error: "The MCP Registry's copy cannot be read right now." }, 503, "no-store");
  }
}

/** A page of servers: search over the name, title and description, remotes first. */
async function list(db: D1Database, query: URLSearchParams): Promise<unknown> {
  const search = (query.get("search") ?? "").trim();
  const asked = Number.parseInt(query.get("limit") ?? "", 10);
  const limit = Number.isFinite(asked) && asked > 0 ? Math.min(asked, MAX_LIMIT) : DEFAULT_LIMIT;
  const from = Number.parseInt(query.get("cursor") ?? "0", 10);
  const offset = Number.isFinite(from) && from > 0 ? from : 0;
  let rows: { record: string }[];
  if (search) {
    const like = `%${search.replace(/[\\%_]/g, (c) => `\\${c}`)}%`;
    // A server whose name or title holds the words comes before one whose
    // description alone does; then remotes, then by title.
    ({ results: rows } = await db
      .prepare(
        `SELECT record FROM mcp_servers
         WHERE name LIKE ?1 ESCAPE '\\' OR title LIKE ?1 ESCAPE '\\' OR description LIKE ?1 ESCAPE '\\'
         ORDER BY (name LIKE ?1 ESCAPE '\\' OR title LIKE ?1 ESCAPE '\\') DESC, has_remote DESC,
           title COLLATE NOCASE, name
         LIMIT ?2 OFFSET ?3`,
      )
      .bind(like, limit + 1, offset)
      .all<{ record: string }>());
  } else {
    ({ results: rows } = await db
      .prepare(
        `SELECT record FROM mcp_servers ORDER BY has_remote DESC, title COLLATE NOCASE, name LIMIT ?1 OFFSET ?2`,
      )
      .bind(limit + 1, offset)
      .all<{ record: string }>());
  }
  const more = rows.length > limit;
  const servers = rows.slice(0, limit).map((row) => JSON.parse(row.record));
  const metadata: { count: number; nextCursor?: string } = { count: servers.length };
  if (more) {
    metadata.nextCursor = String(offset + limit);
  }
  return withCopy({ servers, metadata }, await copyMeta(db));
}

/** What the copy says of itself: when its last pass began, and whether it is whole. */
async function copyMeta(db: D1Database): Promise<{ source: string; syncedAt: string | null; complete: boolean }> {
  const state = await readState(db);
  return {
    source: "From the MCP Registry (registry.modelcontextprotocol.io), copied by Glint, not reviewed.",
    syncedAt: state.synced_at ?? null,
    complete: state.complete === "1",
  };
}

function withCopy(body: Record<string, unknown>, copy: unknown): Record<string, unknown> {
  const meta = (body._meta as Record<string, unknown> | undefined) ?? {};
  return { ...body, _meta: { ...meta, [COPY]: copy } };
}

function json(body: unknown, status: number, cache: string): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json; charset=utf-8", "Cache-Control": cache },
  });
}
