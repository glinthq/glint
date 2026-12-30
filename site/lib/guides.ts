// The site's pages and the languages of each. The first four are in every language. The others
// answer what people search for, each in the languages it was written in; in any other language its
// address is a 404. The proxy, the sitemap, the head, the language menu and the footer read this
// list. The catalog of extensions has a page for each extension of the store: what they are, the
// store's index says (lib/sources.ts).
import { LANGS, type Lang } from "./langs.ts";

export const CORE = ["/", "/install/", "/changelog/", "/numbers/"];

export const GUIDES = {
  "/claude-code-gui/": ["en", "ru"],
  "/compare/conductor/": ["en"],
  "/compare/cursor/": ["en", "ru"],
  "/guides/two-accounts/": ["en"],
} satisfies Record<string, Lang[]>;

export const CATALOG = "/extensions/";
const CATALOG_LANGS: Lang[] = ["en", "ru"];

/** The id in an extension's address, `/extensions/figma/`. */
export function extensionId(path: string): string | undefined {
  return /^\/extensions\/([a-z0-9-]+)\/$/.exec(path)?.[1];
}

export type GuidePath = keyof typeof GUIDES;
export const GUIDE_PATHS = Object.keys(GUIDES) as GuidePath[];

/** The languages of the page at `path`, a path without its language's prefix; none, there is no such page. Whether the
 * store has the extension that a path names is not known here. */
export function langsOf(path: string): readonly Lang[] {
  if (CORE.includes(path)) return LANGS;
  if (path === CATALOG || extensionId(path)) return CATALOG_LANGS;
  return Object.hasOwn(GUIDES, path) ? GUIDES[path as GuidePath] : [];
}

/** The guides written in `lang`, in the order the footer links them. */
export function guidesIn(lang: Lang): GuidePath[] {
  return GUIDE_PATHS.filter((path) => langsOf(path).includes(lang));
}
