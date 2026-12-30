// Install counts: one install per address, extension and day.
//
// Nothing here stores an address. What tells two installs apart within a day is a hash of
// the address, the extension and a random salt; the salt and the hashes are deleted when the
// day is over, and only the count is kept.
import type { D1Database } from "../mcp/db.ts";
import { dayOf, ensureTables } from "./db.ts";

/**
 * What an address counts as: an IPv4 address by itself, an IPv6 address by its /64, which
 * one machine usually has whole. An IPv4 address written as IPv6 is the IPv4 one.
 */
export function countedAs(address: string): string {
  const mapped = /^::ffff:(\d+\.\d+\.\d+\.\d+)$/i.exec(address);
  if (mapped) {
    return mapped[1];
  }
  if (!address.includes(":")) {
    return address;
  }
  const [head, tail] = address.toLowerCase().split("%")[0].split("::");
  const groups = head ? head.split(":") : [];
  if (tail !== undefined) {
    const after = tail ? tail.split(":") : [];
    // An IPv4 ending is two groups.
    const width = after.length + (after.at(-1)?.includes(".") ? 1 : 0);
    while (groups.length + width < 8) {
      groups.push("0");
    }
    groups.push(...after);
  }
  return `${groups
    .slice(0, 4)
    .map((group) => group.replace(/^0+(?=.)/, ""))
    .join(":")}::/64`;
}

/** Counts an install of `extension` from `address`, unless it was counted today. */
export async function countInstall(db: D1Database, extension: string, address: string, now: Date): Promise<void> {
  await ensureTables(db);
  const day = dayOf(now);
  const salt = await saltOf(db, day, now);
  const bytes = new TextEncoder().encode(`${salt}\n${extension}\n${countedAs(address)}`);
  const who = hex(new Uint8Array(await crypto.subtle.digest("SHA-256", bytes)));
  const first = await db
    .prepare("INSERT INTO counted (day, who) VALUES (?, ?) ON CONFLICT DO NOTHING RETURNING who")
    .bind(day, who)
    .first();
  if (!first) {
    return;
  }
  await db
    .prepare(
      `INSERT INTO installs (extension, day, count) VALUES (?, ?, 1)
       ON CONFLICT (extension, day) DO UPDATE SET count = count + 1`,
    )
    .bind(extension, day)
    .run();
}

/** Deletes the salts and the hashes of the days that are over. The cron runs it. */
export async function forgetDays(db: D1Database, now: Date): Promise<void> {
  await ensureTables(db);
  const day = dayOf(now);
  await db.batch([
    db.prepare("DELETE FROM salts WHERE day < ?").bind(day),
    db.prepare("DELETE FROM counted WHERE day < ?").bind(day),
  ]);
}

/** The salt of `day`, made by the first install of the day. */
async function saltOf(db: D1Database, day: string, now: Date): Promise<string> {
  const kept = () => db.prepare("SELECT salt FROM salts WHERE day = ?").bind(day).first<{ salt: string }>();
  const found = await kept();
  if (found) {
    return found.salt;
  }
  await forgetDays(db, now);
  const salt = hex(crypto.getRandomValues(new Uint8Array(32)));
  // Two first installs at once: the one that comes second uses the salt of the first.
  await db.prepare("INSERT INTO salts (day, salt) VALUES (?, ?) ON CONFLICT DO NOTHING").bind(day, salt).run();
  return (await kept())?.salt ?? salt;
}

function hex(bytes: Uint8Array): string {
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}
