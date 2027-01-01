// The store's previews.json: only a file of exactly the shape that crates/glint-previews writes is taken.
import { readFileSync } from "node:fs";
import { test } from "node:test";
import assert from "node:assert/strict";

import { parsePreviews } from "../lib/previews.ts";
import { COLORS } from "../lib/wear.ts";

const FILE = readFileSync(new URL("./previews.json", import.meta.url), "utf8");
type Any = Record<string, any>; // eslint-disable-line @typescript-eslint/no-explicit-any

/** The fixture with one thing changed in it. */
function changed(change: (file: Any) => void): string {
  const file = JSON.parse(FILE) as Any;
  change(file);
  return JSON.stringify(file);
}

/** A PNG's first bytes, as long as they say it is. */
function png(width: number, height: number, bytes = 100): string {
  const data = Buffer.alloc(bytes);
  Buffer.from("89504e470d0a1a0a0000000d49484452", "hex").copy(data);
  data.writeUInt32BE(width, 16);
  data.writeUInt32BE(height, 20);
  return data.toString("base64");
}

test("the packs and the pictures of the file", () => {
  const { packs, pictures } = parsePreviews(FILE);
  assert.equal([...packs.values()].filter((pack) => pack.themes.length).length, 94);
  assert.equal([...packs.values()].filter((pack) => pack.icons.length).length, 29);
  const nord = packs.get("theme-nord")!;
  assert.equal(nord.version, "1.0.0");
  assert.deepEqual(nord.themes.map(({ label, light }) => [label, light]), [["Nord", false]], "without the store's mark");
  assert.equal(nord.themes[0].colors.length, 6 * COLORS.length);
  const flexoki = packs.get("icons-flexoki")!;
  assert.deepEqual(flexoki.icons.map(({ label, count }) => [label, count]), [["Flexoki Icons", 154]]);
  for (const name of [flexoki.icons[0].dark, flexoki.icons[0].light]) {
    assert.equal(Buffer.from(pictures.get(name)!.subarray(1, 4)).toString(), "PNG");
  }
});

test("a file of any other shape is refused", () => {
  const theme = (file: Any) => file.extensions["theme-nord"];
  const icons = (file: Any) => file.extensions["icons-flexoki"];
  const picture = (file: Any) => icons(file).icons[0].dark as string;
  const wrong: [string, (file: Any) => void][] = [
    ["another format", (file) => { file.format = 2; }],
    ["a color more", (file) => { file.colors.push("caret"); }],
    ["the colors in another order", (file) => { file.colors.reverse(); }],
    ["a sample less", (file) => { file.samples.pop(); }],
    ["no extensions", (file) => { delete file.extensions; }],
    ["no pictures", (file) => { delete file.pictures; }],
    ["an id that is no address", (file) => { file.extensions["../nord"] = theme(file); }],
    ["a pack of nothing", (file) => { file.extensions["theme-nord"] = { version: "1.0.0" }; }],
    ["a pack with no version", (file) => { delete theme(file).version; }],
    ["a color that is none", (file) => { theme(file).themes[0].colors = "red".padEnd(174, "0"); }],
    ["a color short", (file) => { theme(file).themes[0].colors = theme(file).themes[0].colors.slice(6); }],
    ["a theme with no name", (file) => { theme(file).themes[0].label = ""; }],
    ["a theme with an empty name", (file) => { theme(file).themes[0].label = " \n"; }],
    ["a theme that is neither dark nor light", (file) => { delete theme(file).themes[0].light; }],
    ["icons without a number", (file) => { icons(file).icons[0].count = "many"; }],
    ["a picture that the file lacks", (file) => { delete file.pictures[picture(file)]; }],
    ["a picture with a name that is no address", (file) => { icons(file).icons[0].dark = "../../x"; file.pictures["../../x"] = png(1200, 40); }],
    ["a picture that is no PNG", (file) => { file.pictures[picture(file)] = Buffer.from("<svg/>".padEnd(100)).toString("base64"); }],
    ["a picture of another width", (file) => { file.pictures[picture(file)] = png(1160, 40); }],
    ["a picture of another height", (file) => { file.pictures[picture(file)] = png(1200, 80); }],
    ["a picture that is too large", (file) => { file.pictures[picture(file)] = png(1200, 40, 100_001); }],
  ];
  for (const [what, change] of wrong) assert.throws(() => parsePreviews(changed(change)), what);
  assert.throws(() => parsePreviews("<!doctype html>"));
  assert.throws(() => parsePreviews("[]"));
  // The largest picture there can be, and a name that a page has to escape.
  const good = parsePreviews(changed((file) => {
    file.pictures[picture(file)] = png(1200, 40, 100_000);
    theme(file).themes[0].label = " <b>Nord</b>\n| Blue (Glint)";
  }));
  assert.equal(good.packs.get("theme-nord")!.themes[0].label, "<b>Nord</b> | Blue", "on one line");
});
