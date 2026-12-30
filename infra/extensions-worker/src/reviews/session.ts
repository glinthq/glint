// Signing in to the store: a GitHub token is exchanged once for a session of the store's own.
//
// The token is used for one request to api.github.com and is stored nowhere. The session is
// signed, not stored: it carries the account's id, login and creation date, so the store
// keeps nothing about a person who signs in and writes nothing.
import type { FetchLike } from "../index.ts";

/** How long a session holds. */
const SESSION_DAYS = 90;
const DAY = 86_400_000;

/** Who is signed in. */
export interface Account {
  /** GitHub's number of the account, which a rename does not change. */
  id: number;
  login: string;
  /** When the GitHub account was made. */
  created: string;
}

/** What a GitHub token came to. */
export type Exchange = Account | "refused" | "unavailable";

/**
 * Whose `token` it is, by GitHub. Only a token of the store's own OAuth app counts: GitHub
 * names the app a token was made for in the answer, and without this check any other app a
 * person signed in to could take their token and write reviews in their name.
 */
export async function accountOf(token: string, clientId: string, fetchImpl: FetchLike): Promise<Exchange> {
  let answer: Response;
  try {
    answer = await fetchImpl("https://api.github.com/user", {
      method: "GET",
      redirect: "manual",
      headers: {
        Accept: "application/vnd.github+json",
        Authorization: `Bearer ${token}`,
        "User-Agent": "glint-extensions",
        "X-GitHub-Api-Version": "2022-11-28",
      },
    });
  } catch {
    // The error is not logged: some runtimes quote a header they refuse, the token's here.
    return "unavailable";
  }
  if (answer.status === 401 || answer.status === 403) {
    await answer.body?.cancel();
    return answer.status === 403 && answer.headers.get("X-RateLimit-Remaining") === "0" ? "unavailable" : "refused";
  }
  if (!answer.ok) {
    await answer.body?.cancel();
    return "unavailable";
  }
  if (answer.headers.get("X-OAuth-Client-Id") !== clientId) {
    await answer.body?.cancel();
    return "refused";
  }
  const user = await answer.json().catch(() => null);
  if (!Number.isSafeInteger(user?.id) || typeof user?.login !== "string" || Number.isNaN(Date.parse(user?.created_at))) {
    return "unavailable";
  }
  return { id: user.id, login: user.login, created: new Date(user.created_at).toISOString() };
}

/** A session for `account`, valid for 90 days from `now`. */
export async function sign(account: Account, key: string, now: Date): Promise<{ session: string; expires: string }> {
  const expires = new Date(now.getTime() + SESSION_DAYS * DAY);
  const body = encode(new TextEncoder().encode(JSON.stringify({ ...account, expires: expires.getTime() })));
  const signature = await crypto.subtle.sign("HMAC", await hmac(key, "sign"), new TextEncoder().encode(body));
  return { session: `${body}.${encode(new Uint8Array(signature))}`, expires: expires.toISOString() };
}

/** Whose session the request carries, or null: none, not the store's, or over. */
export async function signedIn(request: Request, key: string | undefined, now: Date): Promise<Account | null> {
  const session = /^Bearer ([\w-]+)\.([\w-]+)$/.exec(request.headers.get("Authorization") ?? "");
  if (!session || !key) {
    return null;
  }
  try {
    const [, body, signature] = session;
    const holds = await crypto.subtle.verify(
      "HMAC",
      await hmac(key, "verify"),
      decode(signature),
      new TextEncoder().encode(body),
    );
    if (!holds) {
      return null;
    }
    const { id, login, created, expires } = JSON.parse(new TextDecoder().decode(decode(body)));
    return expires > now.getTime() ? { id, login, created } : null;
  } catch {
    return null;
  }
}

/** How many whole days old the GitHub account is. */
export function ageInDays(account: Account, now: Date): number {
  return Math.max(0, Math.floor((now.getTime() - Date.parse(account.created)) / DAY));
}

function hmac(key: string, use: "sign" | "verify"): Promise<CryptoKey> {
  return crypto.subtle.importKey("raw", new TextEncoder().encode(key), { name: "HMAC", hash: "SHA-256" }, false, [use]);
}

function encode(bytes: Uint8Array): string {
  return btoa(String.fromCharCode(...bytes))
    .replaceAll("+", "-")
    .replaceAll("/", "_")
    .replaceAll("=", "");
}

function decode(text: string): Uint8Array<ArrayBuffer> {
  return Uint8Array.from(atob(text.replaceAll("-", "+").replaceAll("_", "/")), (letter) => letter.charCodeAt(0));
}
