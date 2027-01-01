// What the catalog's window can wear, and the files that dress it: the store's previews (lib/previews.ts) and the themes
// of Open VSX that the site knows by itself (content/themes.json). app/a/wear/ serves the files.
import { createHash } from "node:crypto";

import catalog from "../content/catalog.json" with { type: "json" };
import vsx from "../content/themes.json" with { type: "json" };
import type { Icons, Previews, Theme } from "./previews.ts";
import { CARD_COLORS, COLORS, colorOf, dotOf, DOTS, wearPath, type Pick, type Table } from "./wear.ts";

/** A theme of Open VSX picked for the catalog. */
export type VsxTheme = {
  /** Its id among the packs. An extension's id of the store has no `_`. */
  id: string;
  name: string;
  /** What finds it in Glint: its name often does not. */
  search: string;
  /** The pack of the store that takes its place. */
  instead: string | undefined;
  /** Its extension on Open VSX, `publisher.name`. */
  extension: string;
  theme: Theme;
};

export const VSX: VsxTheme[] = vsx.map(({ id, name, search, instead, light, colors }) => ({
  id: `vsx_${name.toLowerCase().normalize("NFD").replace(/[^a-z0-9]+/g, " ").trim().replaceAll(" ", "-")}`,
  name,
  search,
  instead,
  extension: id,
  theme: { label: name, light, colors },
}));

/** A theme and icons of one style, by the names of their variants. Without a name it is the pack's first. */
type SetNames = { name: string; theme: string; themeVariant?: string; icons: string; iconsVariant?: string };
/** `at` is its place in content/catalog.json, which its swatch is colored by. */
export type WearSet = { at: number; name: string; theme: Pick; icons: Pick };

export type Wardrobe = {
  /** Every variant of a pack that can be tried on, by the pack's id. */
  themes: ReadonlyMap<string, Theme[]>;
  icons: ReadonlyMap<string, Icons[]>;
  pictures: Previews["pictures"];
  /** The sets of content/catalog.json whose variants are here. */
  sets: WearSet[];
  /** Changes with anything below, so an address with it is kept for good. */
  hash: string;
  /** The colors of the cards, their dots and the sets. */
  sheet: string;
  /** Every color of every variant, for the script. */
  table: string;
};

/** The place of the variant called `label`, the first one when no name is given, or -1. */
const variantAt = (variants: { label: string }[] | undefined, label: string | undefined) =>
  !variants ? -1 : label === undefined ? 0 : variants.findIndex((variant) => variant.label === label);

const picture = (name: string) => `url(${wearPath(`${name}.png`)})`;
const cardColors = ({ colors }: Theme) => CARD_COLORS.map((name) => `--c-${name}:${colorOf(colors, name)}`).join(";");
const pictures = ({ dark, light }: Icons) => `--p:${picture(dark)};--q:${picture(light)}`;

function sheetOf(themes: Map<string, Theme[]>, icons: Map<string, Icons[]>, sets: WearSet[]): string {
  const rules: string[] = [];
  for (const [id, variants] of themes) {
    rules.push(`.wear-${id}{${cardColors(variants[0])}}`);
    if (variants.length < 2) continue;
    for (const [n, { colors }] of variants.slice(0, DOTS).entries()) {
      const [ground, accent] = dotOf(colors);
      rules.push(`.wear-${id} .dots>:nth-child(${n + 1}){--e:${ground};--a:${accent}}`);
    }
  }
  for (const [id, variants] of icons) rules.push(`.wear-${id}{${pictures(variants[0])}}`);
  for (const { at, theme, icons: worn } of sets) {
    const { colors, light } = themes.get(theme.id)![theme.n];
    const own = icons.get(worn.id)![worn.n];
    rules.push(`.set-${at}{--c-panel:${colorOf(colors, "panel")};--c-border:${colorOf(colors, "border")};--i:${picture(light ? own.light : own.dark)}}`);
  }
  return rules.join("\n") + "\n";
}

function make(previews: Previews | null): Wardrobe {
  const themes = new Map<string, Theme[]>();
  const icons = new Map<string, Icons[]>();
  for (const [id, pack] of previews?.packs ?? []) {
    if (pack.themes.length) themes.set(id, pack.themes);
    if (pack.icons.length) icons.set(id, pack.icons);
  }
  for (const { id, theme } of VSX) themes.set(id, [theme]);
  const sets = (catalog.sets as SetNames[]).map((set, at): WearSet => ({
    at,
    name: set.name,
    theme: { id: set.theme, n: variantAt(themes.get(set.theme), set.themeVariant) },
    icons: { id: set.icons, n: variantAt(icons.get(set.icons), set.iconsVariant) },
  })).filter((set) => set.theme.n >= 0 && set.icons.n >= 0);
  const sheet = sheetOf(themes, icons, sets);
  const table = JSON.stringify({
    themes: Object.fromEntries([...themes].map(([id, all]) => [id, all.map(({ label, light, colors }) => [label, light ? 1 : 0, colors])])),
    icons: Object.fromEntries([...icons].map(([id, all]) => [id, all.map(({ label, dark, light, count }) => [label, dark, light, count])])),
  } satisfies Table);
  const hash = createHash("sha256").update(sheet).update(table).digest("hex").slice(0, 12);
  return { themes, icons, pictures: previews?.pictures ?? new Map(), sets, hash, sheet, table };
}

const made = new WeakMap<Previews, Wardrobe>();
let bare: Wardrobe | undefined;

/** The wardrobe of the store's previews, or of what the site knows without them. One is made for each file. */
export function wardrobeOf(previews: Previews | null): Wardrobe {
  if (!previews) return (bare ??= make(null));
  let wardrobe = made.get(previews);
  if (!wardrobe) made.set(previews, (wardrobe = make(previews)));
  return wardrobe;
}

/** The sheet of one variant: all colors of a theme, or the two pictures of icons. It dresses whatever wears `coat`. */
export function variantSheet({ themes, icons }: Wardrobe, { id, n }: Pick): string | undefined {
  const theme = themes.get(id)?.[n];
  const own = icons.get(id)?.[n];
  const values = theme ? COLORS.map((name) => `--c-${name}:${colorOf(theme.colors, name)}`).join(";") : own && pictures(own);
  return values && `.coat{${values}}\n`;
}

/** The sheet of one pack: its every variant on a card, `.wear-<id>_<n>`, for the page of the pack and of its like. */
export function packSheet({ themes, icons }: Wardrobe, id: string): string | undefined {
  const values = themes.get(id)?.map(cardColors) ?? icons.get(id)?.map(pictures);
  return values && values.map((value, n) => `.wear-${id}_${n}{${value}}`).join("\n") + "\n";
}
