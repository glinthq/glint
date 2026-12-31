// Words with a number or a name in them, for the server and for the script of the catalog's pages alike.
import type { CatalogLang } from "./catalog.ts";

/** `text` with its `{names}` filled in. */
export function fill(text: string, values: Record<string, string | number>): string {
  return text.replace(/\{(\w+)\}/g, (whole, name: string) => String(values[name] ?? whole));
}

const FORMS: Record<CatalogLang, Intl.LDMLPluralRule[]> = { en: ["one", "other"], ru: ["one", "few", "many"] };

/** The form of `forms`, `{count} theme|{count} themes`, that goes with `count`. */
export function plural(lang: CatalogLang, forms: string, count: number): string {
  const all = forms.split("|");
  return fill(all[FORMS[lang].indexOf(new Intl.PluralRules(lang).select(count))] ?? all[all.length - 1], { count });
}

/**
 * How much a list has: "329 themes in 99 packs", "29 packs". `lights` is that of each of its packs, a sign for each
 * theme, and `ground` the sign of the themes that count, when only some do.
 */
export function listed(lang: CatalogLang, say: Record<"count_themes" | "count_packs" | "in_packs", string>, kind: string, lights: string[], ground = ""): string {
  if (!lights.length) return "";
  if (kind === "icons") return plural(lang, say.count_packs, lights.length);
  const themes = [...lights.join("")].filter((light) => !ground || light === ground).length;
  return `${plural(lang, say.count_themes, themes)} ${plural(lang, say.in_packs, lights.length)}`;
}
