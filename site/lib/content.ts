// What the site is built with: the strings of every language, the measured numbers, the features' state, the
// languages glint-syntax highlights, the analytics token and the stats' website ids.
import ar from "@/content/ar.json";
import bn from "@/content/bn.json";
import en from "@/content/en.json";
import es from "@/content/es.json";
import features from "@/content/features.json";
import fr from "@/content/fr.json";
import hi from "@/content/hi.json";
import id from "@/content/id.json";
import languages from "@/content/languages.json";
import numbers from "@/content/numbers.json";
import pt from "@/content/pt.json";
import ru from "@/content/ru.json";
import zh from "@/content/zh.json";
import site from "@/site.json";

import type { Lang } from "./langs.ts";
import type { Numbers } from "./numbers.ts";

export type Key = keyof typeof en;
export type Strings = Record<Key, string>;

/** The short points under the landing page's sections, on the page and in its Markdown copy. */
export const CARDS = {
  work: ["text", "roles", "schedule"],
  chats: ["branch", "preview", "continue"],
  review: ["message", "issues", "checks"],
  agents: ["accounts", "machine", "connectors"],
} as const;

/** "What works today", on the page and in its Markdown copy: the name, the text, how far it is, and the words for that. */
export const STATUS: [Key, Key, "ok" | "mac" | "no", Key][] = [
  ["status_mac", "status_mac_text", "ok", "state_works"],
  ["status_windows", "status_windows_text", "ok", "state_works"],
  ["status_linux", "status_linux_text", "ok", "state_works"],
  ["status_media", "status_media_text", "mac", "state_mac"],
  ["status_debugger", "status_debugger_text", "no", "state_not_yet"],
  ["status_ssh", "status_ssh_text", "no", "state_not_yet"],
  ["status_language", "status_language_text", "ok", "state_languages"],
  ["status_signed", "status_signed_text", "no", "state_not_yet"],
];
/** The tricks of the language servers, in the same two places. */
export const LANGUAGE_FEATURES = ["completion", "hover", "references", "rename", "quick_fix"] as const;

// Every language has every key: test_pages.py checks it, and the types do here.
const STRINGS: Record<Lang, Strings> = { en, ru, zh, hi, es, ar, fr, bn, pt, id };

export function strings(lang: Lang): Strings {
  return STRINGS[lang];
}

export const NUMBERS = numbers as Numbers;
export const LANGUAGES = languages as { recognized: number; highlighted: string[] };
/** Whether "Any agent from the ACP registry" carries the Soon badge. */
export const ACP_SOON = (features as { acp_registry: string }).acp_registry === "soon";
export const ANALYTICS_TOKEN = (site as { analytics_token?: string }).analytics_token?.trim() ?? "";
/** Umami's website id of tryglint.dev; empty, the pages have no tracker. */
export const STATS_WEBSITE = (site as { stats_website?: string }).stats_website?.trim() ?? "";
/** What the site is called where a search engine asks: other products are called Glint too. The
 * product's own name stays Glint. */
export const SITE_NAME = "Glint Code Editor";
