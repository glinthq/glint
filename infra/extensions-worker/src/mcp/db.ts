// The part of Cloudflare D1's binding the MCP Registry's copy uses. The worker gets the platform's;
// tests pass a stand-in over node:sqlite.

/** A statement with its values bound. */
export interface D1Statement {
  bind(...values: unknown[]): D1Statement;
  first<T = Record<string, unknown>>(): Promise<T | null>;
  all<T = Record<string, unknown>>(): Promise<{ results: T[] }>;
  run(): Promise<unknown>;
}

/** A D1 database. */
export interface D1Database {
  prepare(query: string): D1Statement;
  /** Runs the statements in one transaction: all of them apply, or none. */
  batch(statements: D1Statement[]): Promise<unknown[]>;
}

/** The tables, created when they are missing. */
const SCHEMA = [
  `CREATE TABLE IF NOT EXISTS mcp_servers (
    name TEXT PRIMARY KEY,
    version TEXT NOT NULL,
    published_at TEXT NOT NULL DEFAULT '',
    title TEXT NOT NULL,
    description TEXT NOT NULL,
    has_remote INTEGER NOT NULL,
    record TEXT NOT NULL
  )`,
  `CREATE TABLE IF NOT EXISTS mcp_state (key TEXT PRIMARY KEY, value TEXT NOT NULL)`,
];

/** Creates the tables when they are missing, so a fresh database needs no step by hand. */
export async function ensureSchema(db: D1Database): Promise<void> {
  await db.batch(SCHEMA.map((sql) => db.prepare(sql)));
}

/** The sync's state, as stored. */
export interface State {
  /** The `updated_since` of the next pass: when the last finished pass began, less an overlap. */
  checkpoint?: string;
  /** When the pass in progress began; absent when none is in progress. */
  pass_started?: string;
  /** The `updated_since` the pass in progress asks with ("" for the first, whole copy). */
  pass_since?: string;
  /** Where the pass in progress goes on from. */
  cursor?: string;
  /** When the last finished pass began: the copy's time. */
  synced_at?: string;
  /** "1" once the first whole copy has finished. */
  complete?: string;
  /** Why the last run stopped early, if it did. */
  last_error?: string;
}

/** Reads the sync's state. */
export async function readState(db: D1Database): Promise<State> {
  const { results } = await db.prepare("SELECT key, value FROM mcp_state").all<{ key: string; value: string }>();
  const state: Record<string, string> = {};
  for (const row of results) {
    state[row.key] = row.value;
  }
  return state as State;
}

/**
 * Statements that write `changes` into the state; `undefined` deletes a key. At most
 * two, whatever the number of keys: D1 counts every statement against a run's limit.
 */
export function writeState(db: D1Database, changes: Partial<Record<keyof State, string | undefined>>): D1Statement[] {
  const entries = Object.entries(changes);
  const removed = entries.filter(([, value]) => value === undefined).map(([key]) => key);
  const set = entries.filter(([, value]) => value !== undefined).map(([key, value]) => ({ key, value }));
  const statements: D1Statement[] = [];
  if (removed.length > 0) {
    statements.push(
      db.prepare("DELETE FROM mcp_state WHERE key IN (SELECT value FROM json_each(?))").bind(JSON.stringify(removed)),
    );
  }
  if (set.length > 0) {
    statements.push(
      db
        .prepare(
          `INSERT INTO mcp_state (key, value)
           SELECT json_extract(value, '$.key'), json_extract(value, '$.value') FROM json_each(?) WHERE true
           ON CONFLICT(key) DO UPDATE SET value = excluded.value`,
        )
        .bind(JSON.stringify(set)),
    );
  }
  return statements;
}
