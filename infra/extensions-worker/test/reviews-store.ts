// The store with reviews, for the tests of reviews: a stand-in GitHub (the store's index, one
// archive, and who a token belongs to), a database in memory and a clock.
import { type Edge, type FetchLike, handle } from "../src/index.ts";
import { memoryD1 } from "./d1.ts";

export const ADMIN = "the-teams-token";
export const CLIENT_ID = "Ov23standin";
export const DAY = 86_400_000;

const INDEX = {
  sequence: 1,
  extensions: [
    { id: "typescript", byGlint: true, publisher: { name: "glint", github: "glinthq" } },
    { id: "notes", byGlint: false, publisher: { name: "maker", github: "Maker" } },
  ],
};

/** An account of the stand-in GitHub. */
export interface User {
  id: number;
  login: string;
  created_at: string;
}

export function store() {
  const db = memoryD1();
  const users = new Map<string, { user: User; app: string }>();
  const asked: { url: string; authorization: string | null }[] = [];
  const fetchImpl: FetchLike = async (url, init = {}) => {
    const authorization = new Headers(init.headers).get("Authorization");
    asked.push({ url, authorization });
    if (url.endsWith("/index/index.json")) {
      return Response.json({ payload: JSON.stringify(INDEX), signature: "c2ln" });
    }
    if (url.endsWith(".tar.gz")) {
      return new Response("archive");
    }
    if (url === "https://api.github.com/user") {
      const known = users.get(authorization ?? "");
      return known
        ? Response.json(known.user, { headers: { "X-OAuth-Client-Id": known.app } })
        : Response.json({ message: "Bad credentials" }, { status: 401 });
    }
    return new Response("Not Found", { status: 404 });
  };
  const env = {
    REPO: "glinthq/extensions",
    REVIEWS: db,
    GITHUB_CLIENT_ID: CLIENT_ID,
    SESSION_KEY: "a key for the tests",
    ADMIN_TOKEN: ADMIN,
    TEAM_IDS: "900, 901",
  };
  const clock = { now: new Date("2026-12-25T12:00:00Z") };

  async function send(
    method: string,
    path: string,
    options: { session?: string; body?: unknown; address?: string; edge?: Edge } = {},
  ): Promise<Response> {
    const headers = new Headers();
    if (options.session) {
      headers.set("Authorization", `Bearer ${options.session}`);
    }
    if (options.address) {
      headers.set("CF-Connecting-IP", options.address);
    }
    const body = options.body === undefined ? undefined : JSON.stringify(options.body);
    const request = new Request(`https://extensions.tryglint.dev${path}`, { method, headers, body });
    return handle(request, env, fetchImpl, { now: clock.now, ...options.edge });
  }

  /** GitHub knows `token` as `login`'s, `days` old, made for the app `app`. */
  function known(token: string, id: number, login: string, days = 400, app = CLIENT_ID): void {
    const created_at = new Date(clock.now.getTime() - days * DAY).toISOString();
    users.set(`Bearer ${token}`, { user: { id, login, created_at }, app });
  }

  /** Signs `login` in and gives the session. */
  async function signIn(id: number, login: string, days = 400): Promise<string> {
    known(`gho_${login}`, id, login, days);
    const answer = await send("POST", "/session", { body: { token: `gho_${login}` } });
    return (await answer.json()).session;
  }

  /** Everything the database holds, as text. */
  function everything(): string {
    const tables = db.sqlite.prepare("SELECT name FROM sqlite_master WHERE type = 'table'").all() as { name: string }[];
    return JSON.stringify(tables.map(({ name }) => [name, db.sqlite.prepare(`SELECT * FROM ${name}`).all()]));
  }

  return { db, env, clock, asked, send, known, signIn, everything };
}
