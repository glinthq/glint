// The site's languages: English at the root, every other under its own prefix, `/ru/`, `/zh/` and
// so on. content/langs.json holds what differs between them besides the strings: the tag for `lang`
// and hreflang, the name the menu shows, the writing direction, the locale for dates, and how
// numbers and their units are written. The site's tests read the same file (harness.py).
import table from "../content/langs.json" with { type: "json" };

export type LangInfo = {
  /** The BCP 47 tag of `<html lang>` and hreflang: `zh-CN`, `pt-BR`, `ru`. */
  tag: string;
  /** The language's name in itself, as the menu lists it. */
  name: string;
  dir: "ltr" | "rtl";
  /** The locale `Intl` formats dates in. */
  locale: string;
  decimal: "." | ",";
  s: string;
  ms: string;
  mb: string;
  hz: string;
};

export const LANG_INFO = table as Record<keyof typeof table, LangInfo>;
export type Lang = keyof typeof table;
/** Every language, English first, in the menu's order. */
export const LANGS = Object.keys(table) as Lang[];

/** The languages app/lang/[lang]/ answers: every one but English, at the root, and Russian, which
 * has its own folder for its own serif. */
export const ROUTED: readonly Lang[] = LANGS.filter((lang) => lang !== "en" && lang !== "ru");

export function isLang(value: string | null | undefined): value is Lang {
  return value != null && Object.hasOwn(table, value);
}

/** The language of a path: its first segment when that names one, otherwise English. */
export function langOfPath(path: string): Lang {
  const first = /^\/([a-z]{2})(?:\/|$)/.exec(path)?.[1];
  return first && first !== "en" && isLang(first) ? first : "en";
}

/** The address of a page of the site in `lang`: `/install/`, `/ru/install/`, `/zh/install/`. */
export function pagePath(lang: Lang, path: string): string {
  return lang === "en" ? path : `/${lang}${path}`;
}

/** The path without its language's prefix: `/ru/install/` is `/install/`. */
export function pathInLang(path: string): string {
  const lang = langOfPath(path);
  return lang !== "en" && path.startsWith(`/${lang}/`) ? path.slice(lang.length + 1) : path;
}

/** A decimal number in `lang`'s way: `0.1` or `0,1`. */
export function decimal(text: string, lang: Lang): string {
  return LANG_INFO[lang].decimal === "," ? text.replace(".", ",") : text;
}
