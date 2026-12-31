// The language of a page of app/lang/[lang]/, where next.config.ts sends /zh/… and the like.
import { headers } from "next/headers";

import { isLang, ROUTED, type Lang } from "./langs.ts";

export type LangParams = { params: Promise<{ lang: string }> };

/**
 * The `[lang]` of a page's address, or null when the visitor typed /lang/<anything>/ by hand:
 * only next.config.ts's rewrite brings a visitor here with a listed language. The proxy has
 * already marked such a path 404, and the page shows the English 404 page; notFound() would
 * leave that page out of the HTML (see app/(en)/[...missing]/page.tsx).
 */
export async function langParam({ params }: LangParams): Promise<Lang | null> {
  const { lang } = await params;
  const asked = (await headers()).get("x-glint-path") ?? "";
  if (!isLang(lang) || !ROUTED.includes(lang) || !asked.startsWith(`/${lang}/`)) return null;
  return lang;
}
