// The answers of the plain files (app/**/route.ts): their type, and how long a cache keeps them.
import { readFile } from "node:fs/promises";
import { join } from "node:path";

export const TEXT = "text/plain; charset=utf-8";
export const MARKDOWN = "text/markdown; charset=utf-8";

const MINUTE = 60;
/** For what changes with a release or a deploy. */
export const FIVE_MINUTES = 5 * MINUTE;
export const HOUR = 60 * MINUTE;
export const DAY = 24 * HOUR;

/** `body` as a file that any cache may keep for `seconds`. */
export function file(body: BodyInit, type: string, seconds = FIVE_MINUTES): Response {
  return new Response(body, { headers: { "Content-Type": type, "Cache-Control": `public, max-age=${seconds}` } });
}

/** What an address with a hash of its content answers: a browser keeps it for good. */
export function hashed(body: BodyInit, type: string): Response {
  return new Response(body, { headers: { "Content-Type": type, "Cache-Control": "public, max-age=31536000, immutable" } });
}

/**
 * A file of the site, byte for byte. next.config.ts lists it, so that the standalone build has it. The build is told
 * not to look for it itself: it cannot know the path, and would copy the whole of site/ into a release.
 */
export async function siteFile(path: string, type: string, seconds = FIVE_MINUTES): Promise<Response> {
  const at = join(/* turbopackIgnore: true */ process.cwd(), path);
  return file(new Uint8Array(await readFile(/* turbopackIgnore: true */ at)), type, seconds);
}

/** A refusal, which no cache keeps. */
export function refusal(status: number, text: string, headers: Record<string, string> = {}): Response {
  return new Response(`${text}\n`, { status, headers: { ...headers, "Content-Type": TEXT, "Cache-Control": "no-store" } });
}
