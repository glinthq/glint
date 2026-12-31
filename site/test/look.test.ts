// "Make it yours" follows glint-theme, and the cookie remembers the pick.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { accentIcon, g450, lookCss, readPalette, readStyles } from "../lib/look-css.ts";
import {
  ACCENTS, DEFAULT_LOOK, GRAYS, ROWS, STYLES, lookCookie, lookFromIds, parseLook, serializeLook,
} from "../lib/look.ts";

const REPO = join(import.meta.dirname, "..", "..");
const read = (path: string) => readFileSync(join(REPO, path), "utf8");
const palette = readPalette(read("crates/glint-theme/src/palette.rs"));
const styleSource = read("crates/glint-theme/src/style.rs");
const styles = readStyles(styleSource);

function luminance(hex: string): number {
  const [r, g, b] = [1, 3, 5].map((i) => {
    const c = parseInt(hex.slice(i, i + 2), 16) / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}
const contrast = (a: string, b: string) => {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
};

test("the look follows glint-theme", () => {
  assert.equal(
    readFileSync(join(import.meta.dirname, "..", "app", "look.css"), "utf8"),
    lookCss(palette, styles),
    "app/look.css is stale: run python3 site/scripts/build_assets.py assets",
  );
  // The rows are the app's, in its words and order.
  assert.deepEqual(palette.accents.map((a) => a.name), [...ACCENTS]);
  assert.deepEqual(palette.grays.map((g) => g.name), [...GRAYS]);
  assert.deepEqual(styles.map((s) => s.name.toLowerCase()), [...STYLES]);
  for (const { name } of styles) assert.match(styleSource, new RegExp(`Style::${name} => "${name}"`));
  const rows = [...read("crates/glint-tools/src/onboarding.rs").matchAll(/look_row\("(\w+)"/g)].map((m) => m[1]);
  assert.deepEqual(rows.slice(-4), ROWS.map((r) => r.label), "Look, Accent, Grays, Style, as the app's last Pick a look");

  // --faint reaches 4.5:1 in both appearances, on the page and on a card, for every gray.
  for (const g of palette.grays) {
    const [g50, , , , , g500, , , , g900, g950] = g.shades;
    assert.ok(contrast(g500, g50) >= 4.5, `${g.name}: light --faint on the page`);
    assert.ok(contrast(g500, "#ffffff") >= 4.5, `${g.name}: light --faint on a card`);
    assert.ok(contrast(g450(g), g950) >= 4.5, `${g.name}: dark --faint on the page`);
    assert.ok(contrast(g450(g), g900) >= 4.5, `${g.name}: dark --faint on a card`);
  }
});

test("the cookie", () => {
  assert.deepEqual(parseLook("dark.violet.slate.lyra"), { look: "dark", accent: "violet", gray: "slate", style: "lyra" });
  for (const bad of ["", "dark", "dark.violet.slate", "dark.violet.slate.lyra.x", "dusk.violet.slate.lyra", "Dark.violet.slate.lyra", "dark.violet.slate.lyra;x"]) {
    assert.deepEqual(parseLook(bad), DEFAULT_LOOK, bad);
  }
  assert.deepEqual(parseLook(undefined), DEFAULT_LOOK);
  assert.equal(serializeLook(DEFAULT_LOOK), "system.emerald.neutral.maia");
  assert.equal(
    lookCookie({ look: "dark", accent: "violet", gray: "slate", style: "lyra" }),
    "glint-look=dark.violet.slate.lyra; Path=/; Max-Age=31536000; SameSite=Lax; Secure",
  );
  assert.deepEqual(lookFromIds(["ap-light", "a-rose", "g-zinc", "st-sera", "pop-goto"]), {
    look: "light", accent: "rose", gray: "zinc", style: "sera",
  });
  assert.deepEqual(lookFromIds(["a-gray"]), DEFAULT_LOOK, "a- names only accents");
});

test("the icons follow glint-theme", () => {
  const brand = join(import.meta.dirname, "..", "brand");
  const template = readFileSync(join(brand, "favicon.svg"), "utf8");
  const emerald = palette.accents.find((a) => a.name === "emerald");
  assert.ok(emerald);
  // Every color of the favicon is a shade of emerald, so no facet keeps emerald in another accent.
  const colors = [...template.matchAll(/#[0-9a-fA-F]{6}\b/g)].map((m) => m[0].toLowerCase());
  assert.ok(colors.length >= 6);
  for (const color of colors) assert.ok(emerald.shades.includes(color), `${color} is not an emerald shade`);
  // A color in another notation would pass through to every accent's icon unchanged.
  const violet = palette.accents.find((a) => a.name === "violet");
  assert.ok(violet);
  for (const extra of ['<rect fill="white"/>', '<rect fill="#fff"/>', '<rect fill="#00996680"/>',
    '<rect fill="rgb(0,153,102)"/>', '<rect stroke="currentColor"/>', '<rect style="fill:#009966"/>',
    '<stop stop-color="teal"/>', '<style>rect{fill:#009966}</style>']) {
    assert.throws(() => accentIcon(template.replace("</svg>", `${extra}</svg>`), emerald, violet), Error, extra);
  }
  assert.deepEqual(
    readdirSync(join(brand, "icons")).sort(),
    [...ACCENTS].map((a) => `${a}.svg`).sort(),
  );
  for (const accent of palette.accents) {
    const made = accentIcon(template, emerald, accent);
    assert.equal(
      readFileSync(join(brand, "icons", `${accent.name}.svg`), "utf8"),
      made,
      `brand/icons/${accent.name}.svg is stale: run python3 site/scripts/build_assets.py assets`,
    );
    // Each emerald shade became the accent's shade of the same number, and nothing else changed.
    const swapped: string[] = colors.map((c): string => accent.shades[emerald.shades.indexOf(c)]);
    assert.deepEqual([...made.matchAll(/#[0-9a-fA-F]{6}\b/g)].map((m) => m[0].toLowerCase()), swapped, accent.name);
    assert.equal(made.replace(/#[0-9a-fA-F]{6}\b/g, "#"), template.replace(/#[0-9a-fA-F]{6}\b/g, "#"), accent.name);
  }
});
