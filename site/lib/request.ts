// What a page knows of the request it answers: the language, the visitor's system, the look
// the cookie names and the nonce.
import { cookies, headers } from "next/headers";

import { COOKIE, parseLook, type Look } from "./look.ts";
import { isLang, type Lang } from "./langs.ts";
import { systemOf, type System } from "./os.ts";

/** The language the proxy read from the path; English when it named none. */
function langOfHeader(value: string | null): Lang {
  return isLang(value) ? value : "en";
}

export type Visit = { lang: Lang; path: string; system: System; look: Look; nonce: string | undefined };

export async function visit(lang?: Lang): Promise<Visit> {
  const h = await headers();
  const jar = await cookies();
  return {
    lang: lang ?? langOfHeader(h.get("x-glint-lang")),
    path: h.get("x-glint-path") ?? "/",
    system: systemOf(h.get("sec-ch-ua-platform"), h.get("user-agent")),
    look: parseLook(jar.get(COOKIE)?.value),
    nonce: h.get("x-nonce") ?? undefined,
  };
}
