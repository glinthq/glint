// Each page's head: its title and description, the canonical address and its other language, the
// link previews, and the icons.
import type { Metadata } from "next";

import appleTouch from "@/brand/apple-touch-icon.png";
import og from "@/app/og.png";
import ogRu from "@/app/og-ru.png";

import { ORIGIN } from "./addresses.ts";
import { SITE_NAME, strings } from "./content.ts";
import { langsOf } from "./guides.ts";
import { ICONS } from "./icons.ts";
import { LANG_INFO, pagePath, type Lang } from "./langs.ts";
import type { Look } from "./look.ts";

/**
 * The icons of every page: the favicon in the look's accent, `/favicon.ico` (emerald, for
 * whoever asks without the cookie) and the Apple touch icon. The root layout sets them, so the
 * 404 pages have them too.
 */
export function icons(accent: Look["accent"]): Metadata["icons"] {
  return {
    icon: [
      { url: ICONS[accent], type: "image/svg+xml" },
      // The largest of the file's four. With all four named, Chrome takes it over the accent's.
      { url: "/favicon.ico", sizes: "64x64" },
    ],
    apple: appleTouch.src,
  };
}

export function meta(lang: Lang, path: string, title: string, description: string): Metadata {
  const s = strings(lang);
  const url = (l: Lang) => `${ORIGIN}${pagePath(l, path)}`;
  // The link preview has its words drawn in: Russian has its own, the rest show the English one.
  const image = lang === "ru" ? ogRu : og;
  const languages: Record<string, string> = Object.fromEntries(langsOf(path).map((l) => [LANG_INFO[l].tag, url(l)]));
  languages["x-default"] = url("en");
  return {
    title,
    description,
    alternates: {
      canonical: url(lang),
      languages,
      ...(path === "/" ? { types: { "text/markdown": pagePath(lang, "/index.md") } } : {}),
    },
    openGraph: {
      type: "website",
      siteName: SITE_NAME,
      url: url(lang),
      locale: s.og_locale,
      title: path === "/" ? s.og_title : title,
      description,
      images: [{ url: image.src, width: 1200, height: 630, alt: s.og_alt }],
    },
    twitter: { card: "summary_large_image", images: [image.src] },
  };
}
