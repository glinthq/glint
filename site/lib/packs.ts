// The packs of the catalog: the themes and the file icons that can be tried on, of the store and of Open VSX, in the
// order they are shown; the ready sets; what goes with what; and what is like what.
import catalog from "../content/catalog.json" with { type: "json" };
import { plainLabel, type Icons, type Theme } from "./previews.ts";
import { searchable } from "./search.ts";
import { list, object, text, type Extension, type Index } from "./store.ts";
import { VSX, type Wardrobe } from "./wardrobe.ts";
import { colorOf, OWN_ICONS, type Color, type Pick, type Picked } from "./wear.ts";

export type PackKind = "themes" | "icons";

export type Pack = {
  id: string;
  kind: PackKind;
  name: string;
  /** What to type in Glint to find it. */
  word: string;
  /** Its page on Open VSX, on a theme that is not in the store. */
  vsx: string | undefined;
  /** What the search finds it by, besides its variants. */
  find: string;
  /** The names of its variants. */
  labels: string[];
  /** For each theme 1 when it is light, else 0. Empty for icons. */
  lights: string;
  /** Its variants, one kind of the two. Neither before its picture has arrived: then it cannot be tried on. */
  themes: Theme[];
  icons: Icons[];
};

export type Packs = { themes: Pack[]; icons: Pack[] };

export const variantsOf = (pack: Pack): (Theme | Icons)[] => (pack.kind === "themes" ? pack.themes : pack.icons);

const lightsOf = (lights: boolean[]) => lights.map(Number).join("");

function packOf(extension: Extension, kind: PackKind, wardrobe: Wardrobe): Pack {
  const { id, name, description, keywords, manifest } = extension;
  const themes = (kind === "themes" && wardrobe.themes.get(id)) || [];
  const icons = (kind === "icons" && wardrobe.icons.get(id)) || [];
  const listed = list(object(manifest.contributes)[kind === "themes" ? "themes" : "iconThemes"]).map(object);
  // "dark" and "light" are said of each variant: a pack of both is no answer to either.
  const words = keywords.filter((word) => word !== "dark" && word !== "light");
  return {
    id,
    kind,
    name,
    word: id,
    vsx: undefined,
    find: searchable([id, name, description, ...words, kind === "themes" ? "themes темы" : "icons иконки значки"].join(" ")),
    // Before its picture arrives a pack has the names that its manifest gives.
    labels: themes.length + icons.length ? [...themes, ...icons].map(({ label }) => label)
      : listed.map((it) => plainLabel(text(it.label) || text(it.id))),
    lights: kind === "icons" ? "" : themes.length ? lightsOf(themes.map(({ light }) => light))
      : lightsOf(listed.map(({ uiTheme }) => uiTheme === "vs" || uiTheme === "hc-light")),
    themes,
    icons,
  };
}

const PLACES: Record<PackKind, string[]> = catalog;
const INSTEAD = new Map(VSX.map(({ id, instead }) => [id, instead]));
const VSX_IDS = VSX.map(({ id }) => id);

/** The picked ones first, then by name. A theme of Open VSX stands where the pack that takes its place will. */
function inOrder(packs: Pack[], kind: PackKind): Pack[] {
  const places = PLACES[kind];
  const place = ({ id }: Pack) => {
    const at = places.indexOf(INSTEAD.get(id) ?? id);
    return at < 0 ? places.length : at;
  };
  const inPlace = (a: Pack, b: Pack) => place(a) < places.length ? VSX_IDS.indexOf(a.id) - VSX_IDS.indexOf(b.id) : 0;
  return packs.sort((a, b) => place(a) - place(b) || inPlace(a, b) || a.name.localeCompare(b.name, "en"));
}

/** Every pack that the catalog lists. A theme of Open VSX is left out once the store's own can be tried on. */
export function packsOf(index: Index, wardrobe: Wardrobe): Packs {
  const own = (kind: PackKind) =>
    index.extensions.filter(({ category }) => category === kind).map((extension) => packOf(extension, kind, wardrobe));
  const themes = own("themes");
  const arrived = new Set(themes.filter((pack) => pack.themes.length).map(({ id }) => id));
  const vsx = VSX.filter(({ instead }) => !instead || !arrived.has(instead)).map(({ id, name, search, extension, theme }): Pack => ({
    id,
    kind: "themes",
    name,
    word: search,
    vsx: `https://open-vsx.org/extension/${extension.replace(".", "/")}`,
    find: searchable([name, search, extension, "themes темы open vsx"].join(" ")),
    labels: [name],
    lights: lightsOf([theme.light]),
    themes: [theme],
    icons: [],
  }));
  return { themes: inOrder([...themes, ...vsx], "themes"), icons: inOrder(own("icons"), "icons") };
}

/** One entry beside the window of the first page: a set of content/catalog.json, or a theme alone. */
export type Outfit = { name: string; theme: Pick; icons: Pick; set: number | undefined };
const OUTFITS = 7;
const FEWEST_SETS = 3;

/** The ready sets that the store has whole. With fewer than three, themes stand there with Glint's own icons. */
export function outfitsOf(packs: Packs, wardrobe: Wardrobe): Outfit[] {
  const has = (list: Pack[], { id }: Pick) => list.some((pack) => pack.id === id);
  const sets = wardrobe.sets.filter(({ theme, icons }) => has(packs.themes, theme) && has(packs.icons, icons));
  if (sets.length >= FEWEST_SETS) return sets.map(({ at, name, theme, icons }) => ({ name, theme, icons, set: at }));
  return packs.themes.filter((pack) => pack.themes.length).slice(0, OUTFITS)
    .map(({ id, name }) => ({ name, theme: { id, n: 0 }, icons: OWN_ICONS, set: undefined }));
}

/** What the visitor picked of what there is, and what the window wears: the picked, else the first outfit's. */
export function wornOf(picked: Picked, packs: Packs, [first]: Outfit[]): { picked: Picked; theme: Pick; icons: Pick } {
  const here = (list: Pack[], pick: Pick | null) =>
    pick && list.some((pack) => pack.id === pick.id && pick.n < variantsOf(pack).length) ? pick : null;
  const theme = here(packs.themes, picked.theme);
  const icons = here(packs.icons, picked.icons);
  return { picked: { theme, icons }, theme: theme ?? first.theme, icons: icons ?? first.icons };
}

const PAIRS = Object.entries(catalog.pairs);

/** The pack of the other kind that goes with `id`, if it can be tried on. */
export function pairOf(id: string, packs: Packs): Pack | undefined {
  const pair = PAIRS.find(([theme, icons]) => theme === id || icons === id);
  if (!pair) return undefined;
  const [kind, other]: [PackKind, string] = pair[0] === id ? ["icons", pair[1]] : ["themes", pair[0]];
  return packs[kind].find((pack) => pack.id === other && variantsOf(pack).length > 0);
}

// The editor's ground says most of how a theme looks.
const WEIGHTS: [Color, number][] = [["editor", 3], ["keyword", 1], ["string", 1], ["function", 1]];

/** How far two themes are from each other, by the colors above. */
export function distance(a: Theme, b: Theme): number {
  const rgb = (theme: Theme, name: Color) => [1, 3, 5].map((at) => parseInt(colorOf(theme.colors, name).slice(at, at + 2), 16));
  return WEIGHTS.reduce((sum, [name, weight]) => {
    const [one, other] = [rgb(a, name), rgb(b, name)];
    return sum + weight * Math.hypot(...one.map((value, i) => value - other[i]));
  }, 0);
}

const LIKE = 3;

/** Three packs like this one, each with its variant that is: for a theme by its colors, for icons the next in the list. */
export function similarTo(pack: Pack, packs: Packs): { pack: Pack; n: number }[] {
  const others = packs[pack.kind].filter((other) => other.id !== pack.id && !other.vsx);
  const [theme] = pack.themes;
  if (!theme) {
    const at = packs[pack.kind].findIndex((other) => other.id === pack.id);
    const after = packs[pack.kind].slice(at + 1).filter((other) => others.includes(other));
    return [...after, ...others].filter((other, i, all) => all.indexOf(other) === i).slice(0, LIKE).map((other) => ({ pack: other, n: 0 }));
  }
  return others.flatMap((other) => {
    const far = other.themes.map((it) => distance(theme, it));
    const least = Math.min(...far);
    return far.length ? [{ pack: other, n: far.indexOf(least), least }] : [];
  }).sort((a, b) => a.least - b.least).slice(0, LIKE).map(({ pack: other, n }) => ({ pack: other, n }));
}
