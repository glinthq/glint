// The catalog of extensions: what the store's index says of each, and what the site adds to it, by
// its id, in content/extensions.json. An extension that the site knows nothing of is shown by its
// index alone, in English.
import en from "@/content/catalog.en.json";
import ru from "@/content/catalog.ru.json";
import known from "@/content/extensions.json";
import themes from "@/content/themes.json";

import type { Lang } from "./langs.ts";
import { LOGOS, type Logo } from "./logos.ts";
import { signIn, toolsOf, type Category, type Extension, type Index } from "./store.ts";

/** The languages the catalog is written in. */
export type CatalogLang = "en" | "ru";
export type CatalogTexts = typeof en;
const TEXTS: Record<CatalogLang, CatalogTexts> = { en, ru };

export function catalogTexts(lang: CatalogLang): CatalogTexts {
  return TEXTS[lang];
}

/** What the menu and the footer call the catalog, in a language that has it. */
export function catalogName(lang: Lang): string | undefined {
  return lang === "en" || lang === "ru" ? TEXTS[lang].nav : undefined;
}

/** `text` with its `{names}` filled in. */
export function fill(text: string, values: Record<string, string | number>): string {
  return text.replace(/\{(\w+)\}/g, (whole, name: string) => String(values[name] ?? whole));
}

/** Words, and whether they are in English on a page in another language. */
export type Said = { text: string; foreign: boolean };
type Known = { logo?: string; files?: string[]; ru?: { name?: string; text: string; about: string; tools?: Record<string, string> } };
const KNOWN = known as Record<string, Known>;
const ORDER = Object.keys(KNOWN);

export type Card = {
  id: string;
  category: Category;
  name: string;
  /** A line for a card. */
  text: Said;
  /** What its own page says of it. */
  about: Said;
  logo: Logo | undefined;
  files: string[];
  /** How it is signed in to, on a connector. */
  badge: string | undefined;
  tools: { name: string; description: Said }[];
  /** What the search looks in, in both languages. */
  find: string;
};

/** What the search compares: small letters, and «ё» as people type it, «е». */
export function searchable(words: string[]): string {
  return words.join(" ").toLowerCase().replaceAll("ё", "е");
}

export function cardOf(extension: Extension, lang: CatalogLang): Card {
  const { id, category, name, description, keywords } = extension;
  const { logo, files = [], ru: russian } = (Object.hasOwn(KNOWN, id) ? KNOWN[id] : {}) as Known;
  const own = lang === "ru" ? russian : undefined;
  const say = (translated: string | undefined, english: string): Said =>
    translated ? { text: translated, foreign: false } : { text: english, foreign: lang !== "en" };
  const t = TEXTS[lang];
  const ways = signIn(extension);
  return {
    id,
    category,
    name: own?.name ?? name,
    text: say(own?.text, description),
    about: say(own?.about, description),
    logo: logo ? LOGOS[logo] : undefined,
    files,
    badge: category !== "connectors" ? undefined : ways.oauth ? t.badge_oauth : ways.token !== null ? t.badge_token : t.badge_none,
    tools: toolsOf(extension).map((tool) => ({ name: tool.name, description: say(own?.tools?.[tool.name], tool.description) })),
    find: searchable([id, name, description, ...keywords, ...files, russian?.name ?? "", russian?.text ?? "", russian?.about ?? ""]),
  };
}

/** Every extension as a card: those the site knows in its order, then the others by name. */
export function cardsOf(index: Index, lang: CatalogLang): Card[] {
  const place = (id: string) => (ORDER.includes(id) ? ORDER.indexOf(id) : ORDER.length);
  return index.extensions
    .map((extension) => cardOf(extension, lang))
    .sort((a, b) => place(a.id) - place(b.id) || a.name.localeCompare(b.name, "en"));
}

/** Up to four others of the card's category: those that come after it, then from the first. */
export function othersOf(card: Card, cards: Card[]): Card[] {
  const group = cards.filter((it) => it.category === card.category);
  const at = group.findIndex((it) => it.id === card.id);
  return [...group.slice(at + 1), ...group.slice(0, at)].slice(0, 4);
}

/** The themes of Open VSX picked for the catalog. The one at `i` is colored by `.th-<i + 1>` of app/themes.css. */
export const THEMES = themes.map(({ id, name, search, light }, i) => ({
  name,
  /** What finds it in Glint: its name often does not. */
  search,
  light,
  colors: `th-${i + 1}`,
  href: `https://open-vsx.org/extension/${id.replace(".", "/")}`,
  find: searchable([name, search, id, "theme тема", ...[en, ru].map((t) => (light ? t.light : t.dark))]),
}));
