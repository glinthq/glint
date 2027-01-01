// Every page gets a fresh nonce and the strict CSP that names it. Next.js puts the nonce on its own
// scripts; the layout puts it on the beacon and on Umami's tracker.
import { NextResponse, type NextRequest } from "next/server";

import { CATALOG, extensionId, kindOf, kindsIn, langsOf } from "./lib/guides.ts";
import { langOfPath, pagePath, pathInLang } from "./lib/langs.ts";
import { csp, newNonce } from "./lib/security.ts";
import { changelog, store } from "./lib/sources.ts";

export async function proxy(request: NextRequest) {
  const nonce = newNonce();
  const policy = csp(nonce);
  const path = request.nextUrl.pathname;
  const lang = langOfPath(path);
  const headers = new Headers(request.headers);
  headers.set("Content-Security-Policy", policy);
  headers.set("x-nonce", nonce);
  headers.set("x-glint-lang", lang);
  headers.set("x-glint-path", path);
  // A path that is none of the site's pages, or not one in this language, gets its language's 404
  // page, and the release notes and the catalog before any have arrived say so with a 503. A page
  // cannot set its status, so the server sets it from this mark (server.js).
  const page = pathInLang(path);
  if (!langsOf(page).includes(lang)) {
    headers.set("x-glint-status", "404");
  } else if (page === "/changelog/" && !(await changelog())) {
    headers.set("x-glint-status", "503");
  } else if (page.startsWith(CATALOG)) {
    // The extensions are those of the store's index, and a kind without any has no page.
    const index = await store();
    const [id, kind] = [extensionId(page), kindOf(page)];
    if (!index) headers.set("x-glint-status", "503");
    else if (id ? !index.extensions.some((extension) => extension.id === id) : kind && !kindsIn(index).includes(kind)) {
      headers.set("x-glint-status", "404");
    }
  }
  const response = NextResponse.next({ request: { headers } });
  response.headers.set("Content-Security-Policy", policy);
  // No shared cache keeps a nonce, or a label or a look meant for someone else.
  response.headers.set("Vary", "Sec-CH-UA-Platform, User-Agent, Cookie");
  // Asked for again on every visit, and still the visitor's own when they come back with Back.
  // Next.js's `no-store` would forbid that too.
  if (!headers.has("x-glint-status")) response.headers.set("Cache-Control", "private, no-cache");
  if (page === "/") {
    response.headers.set("Link", `<${pagePath(lang, "/index.md")}>; rel="alternate"; type="text/markdown"`);
  }
  return response;
}

export const config = {
  // Pages only: not the hashed files, not what dresses the catalog's window, and not the plain files the route handlers
  // answer, the stats' tracker and collect proxy among them. The languages and the IndexNow key are spelled out:
  // Next.js reads this as a literal. test_pages.py asks for each of them, as content/langs.json and
  // site.json name them.
  matcher: ["/((?!_next/|a/wear/|(?:favicon\\.ico|install\\.sh|mcp/client\\.json|robots\\.txt|llms\\.txt|sitemap\\.xml|98ab88fca14c971f480beb13d74aa488\\.txt|index\\.md|(?:ru|zh|hi|es|ar|fr|bn|pt|id)/index\\.md|a/s\\.js|a/api/send/?)$).*)"],
};
