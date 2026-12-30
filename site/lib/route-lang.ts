// The languages app/lang/[lang]/ answers: every one but English, at the root, and Russian, which
// has its own folder for its own serif. next.config.ts sends /zh/… there.
import { headers } from "next/headers";

import { isLang, LANGS, type Lang } from "./langs.ts";

export const ROUTED: readonly Lang[] = LANGS.filter((lang) => lang !== "en" && lang !== "ru");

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
