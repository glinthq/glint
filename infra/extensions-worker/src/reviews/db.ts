// The D1 database `extension-reviews`: install counts, reviews and reports.
import type { D1Database } from "../mcp/db.ts";

/** The tables, created when they are missing. */
const SCHEMA = [
  // The day's salt. It is deleted with the day, and then the day's hashes say nothing.
  `CREATE TABLE IF NOT EXISTS salts (day TEXT PRIMARY KEY, salt TEXT NOT NULL)`,
  // Who was counted today: a salted hash of the address and the extension, never an address.
  `CREATE TABLE IF NOT EXISTS counted (day TEXT NOT NULL, who TEXT NOT NULL, PRIMARY KEY (day, who))`,
  `CREATE TABLE IF NOT EXISTS installs (
    extension TEXT NOT NULL,
    day TEXT NOT NULL,
    count INTEGER NOT NULL,
    PRIMARY KEY (extension, day)
  )`,
  // One row per account and extension. A hidden review its author deletes stays as an empty
  // row (`deleted`), so that they cannot post another in its place. AUTOINCREMENT: the
  // number of a deleted review is never given to another one, which a report could then mean.
  `CREATE TABLE IF NOT EXISTS reviews (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    extension TEXT NOT NULL,
    account INTEGER NOT NULL,
    login TEXT NOT NULL,
    account_created TEXT NOT NULL,
    stars INTEGER NOT NULL,
    text TEXT NOT NULL,
    written TEXT NOT NULL,
    edited TEXT,
    hidden INTEGER NOT NULL DEFAULT 0,
    deleted INTEGER NOT NULL DEFAULT 0,
    UNIQUE (extension, account)
  )`,
  `CREATE TABLE IF NOT EXISTS reports (
    review INTEGER NOT NULL,
    account INTEGER NOT NULL,
    reason TEXT NOT NULL,
    reported TEXT NOT NULL,
    PRIMARY KEY (review, account)
  )`,
];

const ready = new WeakSet<D1Database>();

/** Creates the tables when they are missing, once for each instance of the worker. */
export async function ensureTables(db: D1Database): Promise<void> {
  if (ready.has(db)) {
    return;
  }
  await db.batch(SCHEMA.map((sql) => db.prepare(sql)));
  ready.add(db);
}

/** A day as the tables write it: `2026-12-25`, in UTC. */
export function dayOf(now: Date): string {
  return now.toISOString().slice(0, 10);
}
