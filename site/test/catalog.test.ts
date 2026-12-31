// What the catalog lists and in which order, what the window wears, which packs are alike, and how the search compares.
import { readFileSync } from "node:fs";
import { test } from "node:test";
import assert from "node:assert/strict";

import { distance, outfitsOf, packsOf, pairOf, similarTo, variantsOf, wornOf, type Pack } from "../lib/packs.ts";
import { parsePreviews, type Previews } from "../lib/previews.ts";
import { foundVariant, searchable, typedWords, variantWords } from "../lib/search.ts";
import type { Category, Extension, Index } from "../lib/store.ts";
import { packSheet, variantSheet, VSX, wardrobeOf } from "../lib/wardrobe.ts";
import { COLORS, OWN_ICONS, parsePicked, serializePicked, shortLabels, type Pick } from "../lib/wear.ts";

const read = (name: string) => readFileSync(new URL(name, import.meta.url), "utf8");
const TEXTS = JSON.parse(read("./packs.json")) as Record<string, { name: string; description: string; license: string }>;
const PREVIEWS = parsePreviews(read("./previews.json"));

const extension = (id: string, category: Category): Extension => ({
  id, category, ...TEXTS[id], keywords: ["theme", "dark"], publisher: "Glint", version: "1.0.0", published: "2027-01-05",
  glint: ">=0.5.0", manifest: { contributes: { [category === "icons" ? "iconThemes" : "themes"]: [{ label: "One (Glint)", uiTheme: "vs-dark" }, { label: "Two", uiTheme: "vs" }] } },
  sizes: {},
});
const index = (ids: string[]): Index => ({
  extensions: ids.map((id) => extension(id, id.startsWith("icons-") ? "icons" : "themes")),
});
const ALL = Object.keys(TEXTS);
const only = (...ids: string[]): Previews => ({ ...PREVIEWS, packs: new Map([...PREVIEWS.packs].filter(([id]) => ids.includes(id))) });
const ids = (packs: Pack[]) => packs.map(({ id }) => id);
const pick = (id: string, n = 0): Pick => ({ id, n });

const wardrobe = wardrobeOf(PREVIEWS);
const packs = packsOf(index(ALL), wardrobe);

test("the picked packs come first, then the others by name", () => {
  assert.equal(packs.themes.length, 94 + 5);
  assert.deepEqual(ids(packs.themes).slice(0, 6),
    ["theme-catppuccin", "theme-solarized-light", "theme-gruvbox", "theme-github-defaults", "theme-tokyo-night", "theme-rose-pine"]);
  assert.deepEqual(ids(packs.icons).slice(0, 3), ["icons-material", "icons-catppuccin", "icons-symbols"]);
  for (const [kind, picked] of [["themes", 26], ["icons", 11]] as const) {
    const names = packs[kind].slice(picked).map(({ name }) => name);
    assert.deepEqual(names, [...names].sort((a, b) => a.localeCompare(b, "en")), kind);
  }
});

test("a theme of Open VSX gives way to the store's own once that can be tried on", () => {
  const left = (list: Pack[]) => list.filter(({ vsx }) => vsx).map(({ name }) => name).sort();
  const five = ["Atom One Light", "Shades of Purple", "SynthWave '84", "Vitesse Light", "Winter is Coming"];
  assert.deepEqual(left(packs.themes), five);
  // Every one of the others names a pack of the store.
  assert.deepEqual(VSX.filter(({ instead }) => instead && !TEXTS[instead]), []);
  assert.deepEqual(VSX.filter(({ instead }) => !instead).map(({ name }) => name).sort(), five);

  // The pack alone, without its colors, takes nobody's place: both are listed, one beside the other.
  const without = packsOf(index(ALL), wardrobeOf(null));
  assert.equal(left(without.themes).length, 24);
  assert.deepEqual(ids(without.themes).slice(0, 3), ["theme-catppuccin", "vsx_catppuccin-mocha", "vsx_catppuccin-latte"]);
  assert.deepEqual([without.themes[0].labels, without.themes[0].lights], [["One", "Two"], "01"]);
  assert.equal(variantsOf(without.themes[0]).length, 0);
  // The colors alone take nobody's place either.
  assert.equal(left(packsOf(index([]), wardrobe).themes).length, 24);
  const one = packsOf(index(ALL), wardrobeOf(only("theme-catppuccin")));
  assert.equal(left(one.themes).length, 22);
  assert.equal(new Set(ids(one.themes)).size, one.themes.length);
});

test("a set is shown when the store has it whole, and with fewer than three there are themes", () => {
  const names = (list: string[], previews: Previews | null) => {
    const worn = wardrobeOf(previews);
    return outfitsOf(packsOf(index(list), worn), worn).map(({ name }) => name);
  };
  const sets = ["Catppuccin", "Flexoki", "IntelliJ", "Retro 98", "Christmas Aurora", "Monospace", "New Year Lanterns"];
  assert.deepEqual(names(ALL, PREVIEWS), sets);
  assert.deepEqual(names(ALL.filter((id) => id !== "icons-flexoki"), PREVIEWS), sets.filter((name) => name !== "Flexoki"));
  const [first] = outfitsOf(packs, wardrobe);
  assert.deepEqual([first.theme, first.icons], [pick("theme-catppuccin"), pick("icons-catppuccin")]);
  assert.deepEqual(outfitsOf(packs, wardrobe)[5].theme, pick("theme-monospace", 1), "the variant that the set names");

  const two = only("theme-catppuccin", "icons-catppuccin", "theme-flexoki", "icons-flexoki");
  assert.deepEqual(names(ALL, two).slice(0, 2), ["Catppuccin", "Solarized Light"]);
  const bare = wardrobeOf(null);
  const themes = outfitsOf(packsOf(index([]), bare), bare);
  assert.equal(themes.length, 7);
  assert.deepEqual(themes[0], { name: "Catppuccin Mocha", theme: pick("vsx_catppuccin-mocha"), icons: OWN_ICONS, set: undefined });
});

test("the window wears what was picked of what there is", () => {
  const outfits = outfitsOf(packs, wardrobe);
  const worn = (cookie: string | undefined) => {
    const { theme, icons } = wornOf(parsePicked(cookie), packs, outfits);
    return serializePicked({ theme, icons });
  };
  const first = "theme-catppuccin.0~icons-catppuccin.0";
  assert.equal(worn("theme-ascii-colors.23~icons-intellij.1"), "theme-ascii-colors.23~icons-intellij.1");
  assert.equal(worn("theme-nord.0~"), "theme-nord.0~icons-catppuccin.0", "each is picked apart");
  assert.equal(worn("~icons-flexoki.0"), "theme-catppuccin.0~icons-flexoki.0");
  assert.equal(worn("vsx_winter-is-coming.0~"), "vsx_winter-is-coming.0~icons-catppuccin.0");
  for (const old of [undefined, "", "~", "nord", "theme-nord.1~icons-gone.0", "vsx_nord.0~own.0", "icons-flexoki.0~theme-nord.0",
                     "theme-nord~x", "theme-nord.0~a~b", "../../x.0~", "__proto__.0~constructor.0"]) {
    assert.equal(worn(old), first, String(old));
  }
});

test("what goes with what", () => {
  assert.equal(pairOf("theme-flexoki", packs)?.id, "icons-flexoki");
  assert.equal(pairOf("icons-flexoki", packs)?.id, "theme-flexoki");
  assert.equal(pairOf("icons-catppuccin", packs)?.id, "theme-catppuccin", "the first of two");
  assert.equal(pairOf("theme-nord", packs), undefined);
  const bare = packsOf(index(ALL), wardrobeOf(only("theme-flexoki")));
  assert.equal(pairOf("theme-flexoki", bare), undefined, "its icons cannot be tried on yet");
});

test("the similar packs are the nearest three", () => {
  // Themes of four colors, the rest black: the distance is what the colors below say.
  const theme = (editor: string, keyword = "000000") => {
    const colors = COLORS.map((name) => (name === "editor" ? editor : name === "keyword" ? keyword : "000000")).join("");
    return { label: editor, light: false, colors };
  };
  assert.equal(distance(theme("000000"), theme("000001")), 3, "the ground counts three times");
  assert.equal(distance(theme("000000"), theme("000000", "030400")), 5);
  const made = (id: string, ...themes: ReturnType<typeof theme>[]): Pack => ({ ...packs.themes[0], id, themes });
  const self = made("self", theme("101010"), theme("ffffff"));
  const list = [made("far", theme("ffffff")), self, made("third", theme("131010")), made("none"), made("second", theme("ff0000"), theme("121010")),
                made("first", theme("101010", "000001")), { ...made("vsx", theme("101010")), vsx: "https://open-vsx.org/" }];
  assert.deepEqual(similarTo(self, { themes: list, icons: [] }).map(({ pack, n }) => `${pack.id}.${n}`), ["first.0", "second.1", "third.0"]);

  // On the real colors: nothing left out is nearer than what is shown.
  const nord = packs.themes.find(({ id }) => id === "theme-nord")!;
  const shown = similarTo(nord, packs);
  const far = (pack: Pack) => Math.min(...pack.themes.map((it) => distance(nord.themes[0], it)));
  const least = shown.map(({ pack }) => far(pack));
  assert.deepEqual(least, [...least].sort((a, b) => a - b));
  const rest = packs.themes.filter((pack) => pack !== nord && !pack.vsx && !shown.some((it) => it.pack === pack));
  assert.ok(rest.every((pack) => far(pack) >= least[2]));

  // Icons have the next in the list, and after the last the first.
  const next = (at: number) => similarTo(packs.icons.at(at)!, packs).map(({ pack }) => pack.id);
  assert.deepEqual(next(0), ids(packs.icons).slice(1, 4));
  assert.deepEqual(next(-2), [ids(packs.icons).at(-1), ...ids(packs.icons).slice(0, 2)]);
});

test("the search finds a pack by its words and by the name of a variant", () => {
  const found = (text: string, list: Pack[] = packs.themes) => list.flatMap(({ id, find, labels, lights }) => {
    const n = foundVariant(typedWords(text), find, variantWords(labels, lights));
    return n < 0 ? [] : [`${id}.${n}`];
  });
  assert.deepEqual(found("latte"), ["theme-catppuccin.3", "theme-catppuccin-alternate.0"]);
  assert.ok(found("  ROSÉ  dawn ").some((it) => it.startsWith("theme-rose-pine.")), "neither the accents nor the case matter");
  assert.ok(found("catppuccin светлая").includes("theme-catppuccin.3"));
  assert.ok(found("flexoki dark").includes("theme-flexoki.1"));
  assert.ok(found("светлая").every((it) => !it.startsWith("theme-nord.")));
  assert.ok(found("темы").length === packs.themes.length);
  assert.deepEqual(found("symbols", packs.icons).sort(), ["icons-intellij.1", "icons-symbols.0"]);
  assert.deepEqual(found("qqqq"), []);
  assert.equal(foundVariant(["mocha", "latte"], "", ["mocha", "latte"]), -1, "both words are of one variant");
  assert.equal(foundVariant(["nord"], "nord", ["nord dark", "nord light"], (n) => n === 1), 1);
  assert.equal(foundVariant([], "", []), 0);
  // What is on stays while no other is named better.
  const two = ["flexoki light светлая", "flexoki dark темная"];
  assert.deepEqual([[], ["flexoki"], ["light"], ["dark"]].map((words) => foundVariant(words, "flexoki", two, undefined, 1)), [1, 1, 0, 1]);
  assert.equal(foundVariant([], "", two, (n) => n === 0, 1), 0, "nor when it does not fit");
  assert.equal(searchable("Тёмный Çay é"), "темный cay e");
  assert.equal(searchable("Синий"), "синий");
});

test("a variant is called by what only it has", () => {
  const short = (id: string) => shortLabels([...packs.themes, ...packs.icons].find((pack) => pack.id === id)!.labels);
  assert.deepEqual(short("theme-catppuccin"), ["Mocha", "Macchiato", "Frappé", "Latte"]);
  assert.deepEqual(short("theme-tokyo-night"), ["Tokyo Night", "Storm", "Light"], "the first has nothing of its own");
  assert.deepEqual(short("theme-ascii-colors").slice(0, 2), ["Coral Sunburst", "Cloud Drift"]);
  assert.deepEqual(short("theme-jinja-colors").slice(0, 2), ["One Dark", "Dracula"], "all of them end so");
  assert.deepEqual(short("icons-unfancy"), ["Octicons", "Lucide"]);
  assert.deepEqual(short("icons-intellij"), ["IntelliJ New UI Icons", "Symbols (from IntelliJ New UI Icons)"]);
  assert.deepEqual(short("theme-nord"), ["Nord"]);
});

test("the sheets name every color and picture once", () => {
  const nord = variantSheet(wardrobe, pick("theme-nord"))!;
  assert.equal(nord.match(/--c-\w+:#[0-9a-f]{6}/g)?.length, COLORS.length);
  assert.match(nord, /^\.coat\{/);
  const { dark, light } = PREVIEWS.packs.get("icons-flexoki")!.icons[0];
  assert.equal(variantSheet(wardrobe, pick("icons-flexoki")), `.coat{--p:url(/a/wear/${dark}.png);--q:url(/a/wear/${light}.png)}\n`);
  assert.equal(packSheet(wardrobe, "theme-ascii-colors")!.trim().split("\n").length, 24);
  for (const gone of [pick("theme-nord", 1), pick("own"), pick("constructor")]) assert.equal(variantSheet(wardrobe, gone), undefined);
  assert.equal(packSheet(wardrobe, "own"), undefined);
  // Another file is another address, and the same one is the same.
  assert.notEqual(wardrobe.hash, wardrobeOf(null).hash);
  assert.equal(wardrobeOf(parsePreviews(read("./previews.json"))).hash, wardrobe.hash);
});
