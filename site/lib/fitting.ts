// What a page of the catalog tries on: the packs, what the visitor picked, what the window wears, and the sheets of
// /a/wear/ that dress it.
import { cookies } from "next/headers";

import ownDark from "@/brand/samples-dark.png";
import ownLight from "@/brand/samples-light.png";
import { catalogTexts, fill, type CatalogLang } from "./catalog.ts";
import type { Room } from "./fitting-room.ts";
import { outfitsOf, packsOf, pairOf, variantsOf, wornOf, type Outfit, type Pack, type PackKind, type Packs } from "./packs.ts";
import { previews } from "./sources.ts";
import type { Index } from "./store.ts";
import { wardrobeOf } from "./wardrobe.ts";
import { OWN_ICONS, parsePicked, pickKey, WEAR_COOKIE, wearPath, type Pick, type Picked } from "./wear.ts";

export type Fitting = {
  packs: Packs;
  outfits: Outfit[];
  picked: Picked;
  worn: { theme: Pick; icons: Pick };
  hash: string;
};

/** Whether a pack can be tried on. */
export const wearable = (pack: Pack) => variantsOf(pack).length > 0;

/** `own` is the pack that a page is of: the window wears it, in the picked variant if that is one of its. */
export async function fittingOf(index: Index, own?: Pack): Promise<Fitting> {
  const wardrobe = wardrobeOf(await previews());
  const packs = packsOf(index, wardrobe);
  const outfits = outfitsOf(packs, wardrobe);
  const { picked, theme, icons } = wornOf(parsePicked((await cookies()).get(WEAR_COOKIE)?.value), packs, outfits);
  const worn = { theme, icons };
  if (own && wearable(own)) {
    const part = own.kind === "themes" ? "theme" : "icons";
    if (worn[part].id !== own.id) worn[part] = { id: own.id, n: 0 };
  }
  return { packs, outfits, picked, worn, hash: wardrobe.hash };
}

const packWith = ({ packs }: Fitting, id: string) => [...packs.themes, ...packs.icons].find((pack) => pack.id === id);

/** What the page calls the worn theme and icons: the theme by its variant, the icons by their pack. */
export function wornNames(fitting: Fitting, lang: CatalogLang) {
  const { theme, icons } = fitting.worn;
  return {
    theme: packWith(fitting, theme.id)!.labels[theme.n],
    icons: packWith(fitting, icons.id)?.name ?? catalogTexts(lang).own_icons,
  };
}

/** What the window is said to wear: of a pack of icons with several variants, that variant. */
export function windowLabel(fitting: Fitting, lang: CatalogLang): string {
  const { theme, icons } = wornNames(fitting, lang);
  const { id, n } = fitting.worn.icons;
  const labels = packWith(fitting, id)?.labels ?? [];
  return fill(catalogTexts(lang).window, { theme, icons: labels.length > 1 ? labels[n] : icons });
}

export const isLight = (fitting: Fitting) => packWith(fitting, fitting.worn.theme.id)!.themes[fitting.worn.theme.n].light;

const sheet = (hash: string, rest: string) => wearPath(`${hash}${rest}.css`);

/** The sheets of a page: those of its cards first, since what the window wears goes over them. */
export function sheetsOf({ hash, worn }: Fitting, cards: Pack[] | "all"): string[] {
  return [
    ...(cards === "all" ? [sheet(hash, "")] : cards.map(({ id }) => sheet(hash, `/${id}`))),
    ...[worn.theme, worn.icons].filter(({ id }) => id !== OWN_ICONS.id).map((pick) => sheet(hash, `/${pickKey(pick)}`)),
  ];
}

/** What the script of a page has to know that the page does not show. */
export function roomOf(fitting: Fitting, lang: CatalogLang, page: Room["page"], kind: PackKind = "themes"): Room {
  const { packs, outfits, picked, worn, hash } = fitting;
  const t = catalogTexts(lang);
  const pairs = page === "themes" || page === "icons"
    ? packs[kind].flatMap(({ id }) => { const pair = pairOf(id, packs); return pair ? [[id, pair] as const] : []; }) : [];
  const [first] = outfits;
  // The packs that can come on and are not in the page's list.
  const others = [first.icons, worn.icons, picked.icons, ...outfits.map(({ icons }) => icons)].flatMap((pick) => (pick ? [packWith(fitting, pick.id)] : []));
  const names = [...pairs.map(([, pair]) => pair), ...others].flatMap((pack) => (pack ? [[pack.id, pack.name]] : []));
  const ground = (light: boolean): Pick => {
    const pack = packs.themes.find(({ themes }) => themes.some((theme) => theme.light === light));
    return pack ? { id: pack.id, n: pack.themes.findIndex((theme) => theme.light === light) } : first.theme;
  };
  return {
    page,
    part: kind === "themes" ? "theme" : "icons",
    table: wearPath(`${hash}.json`),
    own: [ownDark.src, ownLight.src],
    first: { theme: first.theme, icons: first.icons },
    picked,
    worn,
    grounds: [ground(false), ground(true)],
    pairs: Object.fromEntries(pairs.map(([id, pair]) => [id, pair.id])),
    names: { ...Object.fromEntries(names), [OWN_ICONS.id]: t.own_icons },
    words: {
      window: t.window, found: t.found, all_found: t.all_found, place: t.place, dark: t.dark, light: t.light, put_on: t.put_on,
      count_themes: t.count_themes, count_packs: t.count_packs, in_packs: t.in_packs,
      with: kind === "icons" ? t.worn_theme : t.worn_icons, to_page: t.to_page, to_vsx: t.to_vsx,
    },
  };
}
