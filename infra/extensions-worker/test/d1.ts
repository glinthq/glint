// A stand-in for Cloudflare D1 over node:sqlite, for the MCP Registry's tests.
import { DatabaseSync } from "node:sqlite";

import type { D1Database, D1Statement } from "../src/mcp/db.ts";

/** Counts statements as D1 does against a run's limit, and fails past it as D1 does. */
class Meter {
  used = 0;
  limit: number;
  constructor(limit: number) {
    this.limit = limit;
  }
  spend(count: number): void {
    this.used += count;
    if (this.used > this.limit) {
      throw new Error("D1: too many queries in one invocation");
    }
  }
}

class Statement implements D1Statement {
  meter: Meter;
  db: DatabaseSync;
  sql: string;
  values: unknown[];

  constructor(meter: Meter, db: DatabaseSync, sql: string, values: unknown[] = []) {
    this.meter = meter;
    this.db = db;
    this.sql = sql;
    this.values = values;
  }

  bind(...values: unknown[]): D1Statement {
    return new Statement(this.meter, this.db, this.sql, values);
  }

  async first<T>(): Promise<T | null> {
    this.meter.spend(1);
    return (this.db.prepare(this.sql).get(...(this.values as never[])) as T | undefined) ?? null;
  }

  async all<T>(): Promise<{ results: T[] }> {
    this.meter.spend(1);
    return { results: this.db.prepare(this.sql).all(...(this.values as never[])) as T[] };
  }

  async run(): Promise<unknown> {
    this.meter.spend(1);
    return this.db.prepare(this.sql).run(...(this.values as never[]));
  }
}

/**
 * A fresh, empty database in memory. `limit` is how many statements it takes before it
 * fails, counted as D1 counts them in one invocation; `restart()` starts a new count.
 */
export function memoryD1(limit = Infinity): D1Database & { sqlite: DatabaseSync; used(): number; restart(): void } {
  const sqlite = new DatabaseSync(":memory:");
  let meter = new Meter(limit);
  return {
    sqlite,
    used: () => meter.used,
    restart: () => {
      meter = new Meter(limit);
    },
    prepare: (sql) => new Statement(meter, sqlite, sql),
    async batch(statements) {
      meter.spend(statements.length);
      sqlite.exec("BEGIN");
      try {
        const results = [];
        for (const statement of statements) {
          results.push(sqlite.prepare((statement as Statement).sql).run(...((statement as Statement).values as never[])));
        }
        sqlite.exec("COMMIT");
        return results;
      } catch (error) {
        sqlite.exec("ROLLBACK");
        throw error;
      }
    },
  };
}
