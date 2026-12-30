// The texts of the guides, content/guides/<name>.<lang>.json. Their strings hold the markup of the
// site's other strings (lib/strings.ts).
import guiEn from "@/content/guides/claude-code-gui.en.json";
import guiRu from "@/content/guides/claude-code-gui.ru.json";
import conductorEn from "@/content/guides/compare-conductor.en.json";
import cursorEn from "@/content/guides/compare-cursor.en.json";
import cursorRu from "@/content/guides/compare-cursor.ru.json";
import accountsEn from "@/content/guides/two-accounts.en.json";

import type { GuidePath } from "./guides.ts";
import type { Lang } from "./langs.ts";

export type Shot = { name: string; alt: string; caption: string };
/** One block of a section: whichever of the keys it has. */
export type Part = {
  p?: string;
  ul?: string[];
  ol?: string[];
  /** Commands to copy, a line each; `name` is their key in the stats. */
  code?: { text: string; name: string };
  table?: { head: string[]; rows: string[][] };
  shot?: Shot;
};
export type Guide = {
  title: string;
  description: string;
  /** What the footer calls the page. */
  link: string;
  h1: string;
  lede: string;
  checked: string;
  shot?: Shot;
  sections: { h2: string; parts: Part[] }[];
  questions: { h2: string; items: { q: string; a: string }[] };
  sources: { h2: string; links: { text: string; href: string }[] };
};

const TEXTS: Record<GuidePath, Partial<Record<Lang, Guide>>> = {
  "/claude-code-gui/": { en: guiEn, ru: guiRu },
  "/compare/conductor/": { en: conductorEn },
  "/compare/cursor/": { en: cursorEn, ru: cursorRu },
  "/guides/two-accounts/": { en: accountsEn },
};

export function guide(path: GuidePath, lang: Lang): Guide {
  const text = TEXTS[path][lang];
  if (!text) throw new Error(`${path} is not in ${lang}`);
  return text;
}
