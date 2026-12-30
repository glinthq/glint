// Writes app/look.css and brand/icons/<accent>.svg from glint-theme. Run by the assets step:
//   node scripts/look.ts [path to the repository]
import { mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { accentIcon, lookCss, readPalette, readStyles } from "../lib/look-css.ts";

const repo = process.argv[2] ?? join(import.meta.dirname, "..", "..");
const site = join(import.meta.dirname, "..");
const theme = join(repo, "crates", "glint-theme", "src");
const palette = readPalette(readFileSync(join(theme, "palette.rs"), "utf8"));
const css = lookCss(palette, readStyles(readFileSync(join(theme, "style.rs"), "utf8")));
writeFileSync(join(site, "app", "look.css"), css);
console.log(`app/look.css: ${css.length} bytes`);

const emerald = palette.accents.find((a) => a.name === "emerald");
if (!emerald) throw new Error("palette.rs has no emerald");
const template = readFileSync(join(site, "brand", "favicon.svg"), "utf8");
const icons = join(site, "brand", "icons");
mkdirSync(icons, { recursive: true });
for (const name of readdirSync(icons)) rmSync(join(icons, name));
for (const accent of palette.accents) {
  writeFileSync(join(icons, `${accent.name}.svg`), accentIcon(template, emerald, accent));
}
console.log(`brand/icons: ${palette.accents.length} icons`);
