// The reviews API:
//
//   POST   /session                  {"token": "<GitHub's>"} → a session of the store's own
//   GET    /reviews/<extension>      the rating and the reviews, newest first (?before=<id>)
//   PUT    /reviews/<extension>      {"stars": 1–5, "text": "…"}: writes or edits one's own
//   DELETE /reviews/<extension>      deletes one's own
//   POST   /reports/<review>         {"reason": "spam" | "abuse" | "off-topic"}
//   GET    /admin/reports            the reported reviews (the team's token)
//   POST   /admin/reviews/<id>/hide  hides one (the team's token)
//
// A refusal is JSON, {"error": "<code>"}: Glint has the words for each code.
import type { D1Database } from "../mcp/db.ts";
import type { FetchLike } from "../index.ts";
import { ensureTables } from "./db.ts";
import { type Account, accountOf, ageInDays, sign, signedIn } from "./session.ts";

/** A GitHub account younger than this cannot rate. */
const MIN_AGE_DAYS = 30;
/** The longest text of a review, in characters. */
const MAX_TEXT = 1000;
/** The largest request the API reads: a review's text in any script fits. */
const MAX_BODY = 16_384;
/** How many reviews one answer has. */
const PAGE = 20;
/** What a review may be reported for. */
const REASONS = ["spam", "abuse", "off-topic"];

/** What the reviews API reads from the worker's environment. */
export interface ReviewsEnv {
  /** The D1 database `extension-reviews`. */
  REVIEWS?: D1Database;
  /** The client id of the store's GitHub OAuth app, as Glint has it. */
  GITHUB_CLIENT_ID?: string;
  /** Signs sessions (a secret). */
  SESSION_KEY?: string;
  /** Opens the team's endpoints (a secret). */
  ADMIN_TOKEN?: string;
  /** The GitHub account ids, comma-separated, of who publishes Glint's own extensions (a secret). */
  TEAM_IDS?: string;
}

/** An extension of the store's index, as far as a review needs it. */
export interface Published {
  id: string;
  byGlint?: boolean;
  publisher?: { github?: string };
}

/** What the API works with. */
export interface Around {
  env: ReviewsEnv;
  fetchImpl: FetchLike;
  now: Date;
  /** The extensions of the store's index; null when it cannot be read. */
  published(): Promise<Published[] | null>;
}

interface Row {
  id: number;
  login: string;
  stars: number;
  text: string;
  written: string;
  edited: string | null;
  hidden: number;
  deleted: number;
}

/** Why an account may not rate an extension. */
type Refused = { error: "publisher" } | { error: "young"; days: number } | { error: "hidden" };

/** Answers `path`, or null when it is not the reviews API's. */
export async function reviewsApi(request: Request, path: string, url: URL, around: Around): Promise<Response | null> {
  const { env } = around;
  const [, root, name, action, ...rest] = path.split("/");
  if (!["session", "reviews", "reports", "admin"].includes(root) || rest.length > (root === "admin" ? 1 : 0)) {
    return null;
  }
  const db = env.REVIEWS;
  if (!db) {
    // The database is not there yet: the store has no reviews.
    return null;
  }
  const route = `${request.method === "HEAD" ? "GET" : request.method} ${root}`;
  try {
    if (route === "POST session" && name === undefined) {
      return await startSession(request, around);
    }
    await ensureTables(db);
    if (root === "admin") {
      return await admin(request, name, action, rest, db, env);
    }
    if (!name || action !== undefined) {
      return null;
    }
    const account = await signedIn(request, env.SESSION_KEY, around.now);
    if (route === "GET reviews") {
      return await readReviews(name, url, account, db, around);
    }
    if (!["PUT reviews", "DELETE reviews", "POST reports"].includes(route)) {
      return null;
    }
    if (!account) {
      return json(401, { error: "signed-out" });
    }
    switch (route) {
      case "PUT reviews":
        return await writeReview(name, await body(request), account, db, around);
      case "DELETE reviews":
        return await deleteReview(name, account, db);
      default:
        return await report(name, await body(request), account, db, around.now);
    }
  } catch (error) {
    // What failed, for `wrangler tail`. Tokens, sessions and texts are never in a message here.
    console.error("reviews:", error instanceof Error ? error.message : String(error));
    return json(503, { error: "unavailable" }, { "Retry-After": "60" });
  }
}

/** Each extension's installs and rating, for `/stats.json`. Hidden reviews are left out. */
export async function stats(db: D1Database): Promise<Record<string, { installs: number; rating?: Rating }>> {
  await ensureTables(db);
  const installs = await db
    .prepare("SELECT extension, SUM(count) AS installs FROM installs GROUP BY extension")
    .all<{ extension: string; installs: number }>();
  const ratings = await db
    .prepare("SELECT extension, AVG(stars) AS average, COUNT(*) AS count FROM reviews WHERE hidden = 0 GROUP BY extension")
    .all<{ extension: string } & Rating>();
  const found: Record<string, { installs: number; rating?: Rating }> = {};
  for (const row of installs.results) {
    found[row.extension] = { installs: row.installs };
  }
  for (const { extension, average, count } of ratings.results) {
    found[extension] = { installs: 0, ...found[extension], rating: { average: rounded(average), count } };
  }
  return found;
}

/** An extension's rating. */
interface Rating {
  average: number;
  count: number;
}

async function startSession(request: Request, { env, fetchImpl, now, published }: Around): Promise<Response> {
  if (!env.SESSION_KEY || !env.GITHUB_CLIENT_ID) {
    return json(503, { error: "unavailable" });
  }
  const token = (await body(request))?.token;
  if (typeof token !== "string" || !/^[\x21-\x7e]{1,512}$/.test(token)) {
    return json(400, { error: "token" });
  }
  const account = await accountOf(token, env.GITHUB_CLIENT_ID, fetchImpl);
  if (account === "refused") {
    return json(401, { error: "token" });
  }
  if (account === "unavailable") {
    return json(503, { error: "github" });
  }
  const days = ageInDays(account, now);
  const own = (await published()) ?? [];
  return json(200, {
    ...(await sign(account, env.SESSION_KEY, now)),
    login: account.login,
    // Whether the account may rate, and why not.
    mayRate: days >= MIN_AGE_DAYS,
    days,
    publishes: own.filter((extension) => publishes(account, extension, env)).map(({ id }) => id),
  });
}

async function readReviews(
  extension: string,
  url: URL,
  account: Account | null,
  db: D1Database,
  around: Around,
): Promise<Response> {
  const before = Number(url.searchParams.get("before") ?? Number.MAX_SAFE_INTEGER);
  if (!Number.isSafeInteger(before)) {
    return json(400, { error: "before" });
  }
  const rating = await db
    .prepare("SELECT AVG(stars) AS average, COUNT(*) AS count FROM reviews WHERE extension = ? AND hidden = 0")
    .bind(extension)
    .first<{ average: number | null; count: number }>();
  const { results } = await db
    .prepare("SELECT * FROM reviews WHERE extension = ? AND hidden = 0 AND id < ? ORDER BY id DESC LIMIT ?")
    .bind(extension, before, PAGE + 1)
    .all<Row>();
  const page = results.slice(0, PAGE);
  const answer: Record<string, unknown> = {
    rating: rating?.count ? { average: rounded(rating.average ?? 0), count: rating.count } : null,
    reviews: page.map(shown),
    next: results.length > PAGE ? String(page[page.length - 1].id) : null,
  };
  if (!account) {
    return json(200, answer, { "Cache-Control": "public, max-age=60" });
  }
  const own = await ownReview(extension, account, db);
  const entry = (await around.published())?.find(({ id }) => id === extension);
  answer.you = {
    login: account.login,
    review: own && !own.deleted ? { ...shown(own), hidden: own.hidden === 1 } : null,
    refused: refusal(account, entry, own, around),
  };
  return json(200, answer);
}

async function writeReview(
  extension: string,
  sent: Record<string, unknown> | null,
  account: Account,
  db: D1Database,
  around: Around,
): Promise<Response> {
  const stars = sent?.stars;
  if (typeof stars !== "number" || !Number.isInteger(stars) || stars < 1 || stars > 5) {
    return json(400, { error: "stars" });
  }
  if (sent?.text !== undefined && typeof sent.text !== "string") {
    return json(400, { error: "text" });
  }
  const text = plain((sent?.text as string | undefined) ?? "");
  if ([...text].length > MAX_TEXT) {
    return json(400, { error: "too-long" });
  }
  const published = await around.published();
  if (!published) {
    return json(503, { error: "unavailable" });
  }
  const entry = published.find(({ id }) => id === extension);
  if (!entry) {
    return json(404, { error: "extension" });
  }
  const own = await ownReview(extension, account, db);
  const refused = refusal(account, entry, own, around);
  if (refused) {
    return json(403, refused);
  }
  const now = around.now.toISOString();
  // `hidden` is not touched: an edited review stays hidden. The last line holds against a
  // deletion that came between the check above and this write.
  const row = await db
    .prepare(
      `INSERT INTO reviews (extension, account, login, account_created, stars, text, written)
       VALUES (?, ?, ?, ?, ?, ?, ?)
       ON CONFLICT (extension, account) DO UPDATE
       SET login = excluded.login, stars = excluded.stars, text = excluded.text, edited = excluded.written
       WHERE deleted = 0
       RETURNING *`,
    )
    .bind(extension, account.id, account.login, account.created, stars, text, now)
    .first<Row>();
  return row ? json(200, { review: { ...shown(row), hidden: row.hidden === 1 } }) : json(403, { error: "hidden" });
}

async function deleteReview(extension: string, account: Account, db: D1Database): Promise<Response> {
  await db.batch([
    db
      .prepare(
        `DELETE FROM reports WHERE review IN
         (SELECT id FROM reviews WHERE extension = ? AND account = ? AND hidden = 0)`,
      )
      .bind(extension, account.id),
    db.prepare("DELETE FROM reviews WHERE extension = ? AND account = ? AND hidden = 0").bind(extension, account.id),
    db
      .prepare("UPDATE reviews SET deleted = 1, stars = 0, text = '' WHERE extension = ? AND account = ? AND hidden = 1")
      .bind(extension, account.id),
  ]);
  return json(200, {});
}

async function report(
  review: string,
  sent: Record<string, unknown> | null,
  account: Account,
  db: D1Database,
  now: Date,
): Promise<Response> {
  const reason = sent?.reason;
  if (typeof reason !== "string" || !REASONS.includes(reason)) {
    return json(400, { error: "reason" });
  }
  const id = /^\d{1,15}$/.test(review) ? Number(review) : -1;
  const found = await db.prepare("SELECT id FROM reviews WHERE id = ? AND hidden = 0").bind(id).first();
  if (!found) {
    return json(404, { error: "review" });
  }
  const added = await db
    .prepare("INSERT INTO reports (review, account, reason, reported) VALUES (?, ?, ?, ?) ON CONFLICT DO NOTHING RETURNING review")
    .bind(id, account.id, reason, now.toISOString())
    .first();
  return added ? json(200, {}) : json(409, { error: "reported" });
}

async function admin(
  request: Request,
  name: string | undefined,
  action: string | undefined,
  rest: string[],
  db: D1Database,
  env: ReviewsEnv,
): Promise<Response | null> {
  if (!(await isTeam(request, env.ADMIN_TOKEN))) {
    return json(401, { error: "token" });
  }
  if (request.method === "GET" && name === "reports" && action === undefined) {
    const { results } = await db
      .prepare(
        `SELECT reviews.id, extension, login, stars, text, written, edited,
           COUNT(*) AS reports, GROUP_CONCAT(DISTINCT reason) AS reasons, MAX(reported) AS last
         FROM reports JOIN reviews ON reviews.id = reports.review
         WHERE hidden = 0 GROUP BY reviews.id ORDER BY reports DESC, last DESC LIMIT 200`,
      )
      .all<Record<string, unknown> & { reasons: string }>();
    return json(200, { reports: results.map((row) => ({ ...row, reasons: row.reasons.split(",") })) });
  }
  const id = action && /^\d{1,15}$/.test(action) ? Number(action) : null;
  if (request.method === "POST" && name === "reviews" && id !== null && rest[0] === "hide") {
    const hidden = await db.prepare("UPDATE reviews SET hidden = 1 WHERE id = ? RETURNING id").bind(id).first();
    return hidden ? json(200, {}) : json(404, { error: "review" });
  }
  return null;
}

/** Whether the request has the team's token. The digests are compared, so its timing tells nothing. */
async function isTeam(request: Request, token: string | undefined): Promise<boolean> {
  if (!token) {
    return false;
  }
  const digest = async (text: string) =>
    new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text)));
  const [given, right] = await Promise.all([
    digest(request.headers.get("Authorization") ?? ""),
    digest(`Bearer ${token}`),
  ]);
  return given.reduce((different, byte, at) => different | (byte ^ right[at]), 0) === 0;
}

function ownReview(extension: string, account: Account, db: D1Database): Promise<Row | null> {
  return db.prepare("SELECT * FROM reviews WHERE extension = ? AND account = ?").bind(extension, account.id).first<Row>();
}

/** Whether `account` publishes `extension`: by its login, or, for Glint's own, by the team's list. */
function publishes(account: Account, extension: Published, env: ReviewsEnv): boolean {
  const team = (env.TEAM_IDS ?? "").split(",").map((id) => id.trim());
  return (
    extension.publisher?.github?.toLowerCase() === account.login.toLowerCase() ||
    (extension.byGlint === true && team.includes(String(account.id)))
  );
}

function refusal(account: Account, extension: Published | undefined, own: Row | null, around: Around): Refused | null {
  if (extension && publishes(account, extension, around.env)) {
    return { error: "publisher" };
  }
  const days = ageInDays(account, around.now);
  if (days < MIN_AGE_DAYS) {
    return { error: "young", days };
  }
  return own?.deleted ? { error: "hidden" } : null;
}

/** A review as everyone sees it. */
function shown(row: Row) {
  return {
    id: String(row.id),
    login: row.login,
    stars: row.stars,
    text: row.text,
    written: row.written,
    edited: row.edited,
  };
}

/**
 * The text without the characters that draw nothing and can mislead: controls other than a
 * new line, and the marks that turn the direction of the text around them.
 */
function plain(text: string): string {
  return text
    .replace(/\r\n?/g, "\n")
    .replace(/[\u0000-\u0009\u000b-\u001f\u007f-\u009f\u202a-\u202e\u2066-\u2069]/g, " ")
    .trim();
}

function rounded(average: number): number {
  return Math.round(average * 100) / 100;
}

/** The request's JSON object; null when it is not one, or is too large. */
async function body(request: Request): Promise<Record<string, unknown> | null> {
  if (Number(request.headers.get("Content-Length") ?? 0) > MAX_BODY) {
    return null;
  }
  const text = await request.text();
  if (text.length > MAX_BODY) {
    return null;
  }
  try {
    const value = JSON.parse(text);
    return value && typeof value === "object" && !Array.isArray(value) ? value : null;
  } catch {
    return null;
  }
}

function json(status: number, value: unknown, headers: Record<string, string> = {}): Response {
  return new Response(JSON.stringify(value), {
    status,
    headers: {
      "Content-Type": "application/json",
      "Cache-Control": "no-store",
      "X-Content-Type-Options": "nosniff",
      ...headers,
    },
  });
}
