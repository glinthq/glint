// app/look.css, made from glint-theme's palette.rs and style.rs. The assets step writes it
// (scripts/look.ts), and test/look.test.ts fails when it is stale. A pick is a radio on the landing
// page (`.page:has(#a-violet:checked)`) or, on the other pages, the cookie's `data-*` attributes on
// `.page`; either sets the same custom properties.

export type Scale = { name: string; shades: string[] };
export type StyleInfo = {
  name: string;
  /** xs, sm, md, lg, xl and the islands' radius, in px. */
  radii: number[];
  density: string;
  heights: [number, number, number];
  shadow: string;
};

/** The theme's base radius (`base: px(10.)` in glint-theme). */
export const BASE_RADIUS = 10;
/** Styles whose buttons, chips and menu are pills, as shadcn draws Maia and Luma. */
export const PILL_STYLES = ["Maia", "Luma"];
/** The site's button and row heights for each density (the app's own rows are smaller). */
export const SITE_HEIGHTS: Record<string, { button: number; row: number }> = {
  Compact: { button: 38, row: 52 },
  Default: { button: 40, row: 58 },
  Comfortable: { button: 44, row: 64 },
  Spacious: { button: 48, row: 70 },
};
export const SHADES = [50, 100, 200, 300, 400, 500, 600, 700, 800, 900, 950];

function block(text: string, start: RegExp): string {
  const at = text.search(start);
  if (at < 0) throw new Error(`not found: ${start}`);
  const end = text.indexOf("\n];", at);
  return text.slice(at, end);
}

function scales(text: string, start: RegExp): Scale[] {
  const out: Scale[] = [];
  for (const match of block(text, start).matchAll(/\/\/ ([a-z]+)\s*\[([^\]]+)\]/g)) {
    const shades = [...match[2].matchAll(/0x([0-9A-Fa-f]{6})/g)].map((m) => `#${m[1].toLowerCase()}`);
    if (shades.length !== 11) throw new Error(`${match[1]}: ${shades.length} shades`);
    out.push({ name: match[1], shades });
  }
  return out;
}

/** The gray scales (BASES) and accent scales (ACCENTS) of palette.rs, in its order. */
export function readPalette(text: string): { grays: Scale[]; accents: Scale[] } {
  return { grays: scales(text, /pub const BASES/), accents: scales(text, /pub const ACCENTS/) };
}

/** The arms of the `match` in `fn <name>`: each arm's patterns and its value. */
function arms(text: string, fn: RegExp): [string[], string][] {
  const at = text.search(fn);
  if (at < 0) throw new Error(`not found: ${fn}`);
  const body = text.slice(at, text.indexOf("\n    }\n", at));
  const out: [string[], string][] = [];
  for (const match of body.matchAll(/^\s*((?:\w+::\w+)(?:\s*\|\s*\w+::\w+)*)\s*=>\s*([^\n]+?),?\s*$/gm)) {
    out.push([match[1].split("|").map((p) => p.trim().split("::")[1]), match[2].trim()]);
  }
  return out;
}

function lookup(table: [string[], string][], name: string): string {
  const arm = table.find(([names]) => names.includes(name));
  if (!arm) throw new Error(`no arm for ${name}`);
  return arm[1];
}

const px = (n: number) => `${n}px`;
const round = (n: number) => Math.round(Math.max(0, n));

/** Every style of style.rs, in `Style::ALL`'s order, with what the site takes from it. */
export function readStyles(text: string): StyleInfo[] {
  const all = /pub const ALL: \[Style; \d+\] = \[([^\]]+)\]/.exec(text);
  if (!all) throw new Error("Style::ALL not found");
  const names = [...all[1].matchAll(/Style::(\w+)/g)].map((m) => m[1]);
  const scale = arms(text, /fn scale\(self\)/);
  const density = arms(text, /pub fn density\(self\)/);
  const elevation = arms(text, /fn elevation\(self\) -> Elevation/);
  const heights = arms(text, /fn heights\(self\)/);
  const shadows = shadowArms(text);
  // Nova keeps Glint's own scale: offsets from the base radius.
  const nova = /if style == Style::Nova \{([\s\S]*?)\} else/.exec(text);
  if (!nova) throw new Error("Nova's scale not found");
  const offsets = ["xs", "sm", "md", "lg", "xl", "panel"].map((key) => {
    const m = new RegExp(`radius\\.${key} = round\\(r(?: ([+-]) (\\d+)\\.)?\\)`).exec(nova[1]);
    if (!m) throw new Error(`Nova's ${key} not found`);
    return m[1] ? (m[1] === "-" ? -1 : 1) * Number(m[2]) : 0;
  });
  return names.map((name) => {
    let radii: number[];
    if (name === "Nova") {
      radii = offsets.map((o) => round(BASE_RADIUS + o));
    } else {
      const value = lookup(scale, name);
      const zero = /^\[0\.; 6\]$/.test(value);
      const factors = zero ? [0, 0, 0, 0, 0, 0] : [...value.matchAll(/[\d.]+/g)].map((m) => Number(m[0]));
      if (factors.length !== 6) throw new Error(`${name}: scale ${value}`);
      radii = factors.map((k) => round(BASE_RADIUS * k));
    }
    const dens = lookup(density, name).replace("Density::", "");
    const h = [...lookup(heights, dens).matchAll(/[\d.]+/g)].map((m) => Number(m[0]));
    const elev = lookup(elevation, name).replace("Elevation::", "");
    const shadow = shadowCss(lookup(shadows, elev));
    return { name, radii, density: dens, heights: [h[0], h[1], h[2]], shadow };
  });
}

/** The arms of `fn elevation(elevation: Elevation)`, whose values span lines. */
function shadowArms(text: string): [string[], string][] {
  const at = text.search(/fn elevation\(elevation: Elevation\)/);
  if (at < 0) throw new Error("fn elevation not found");
  const body = text.slice(at, text.indexOf("\n}\n", at));
  return body
    .split(/\n\s*Elevation::/)
    .slice(1)
    .map((arm) => {
      const [name, value] = arm.split("=>");
      return [[name.trim()], value.trim()] as [string[], string];
    });
}

/** `vec![shadow(0., 1., 2., 0., hexa(0x0000000D))]` as CSS. */
function shadowCss(value: string): string {
  const parts = [...value.matchAll(/shadow\(([-\d.]+), ([-\d.]+), ([-\d.]+), ([-\d.]+), hexa\(0x([0-9A-Fa-f]{8})\)\)/g)];
  if (parts.length === 0) return "none";
  return parts
    .map((m) => {
      const [x, y, blur, spread] = m.slice(1, 5).map((v) => Number(v));
      const alpha = Math.round((parseInt(m[5].slice(6), 16) / 255) * 100) / 100;
      const r = parseInt(m[5].slice(0, 2), 16);
      const g = parseInt(m[5].slice(2, 4), 16);
      const b = parseInt(m[5].slice(4, 6), 16);
      const len = (n: number) => (n === 0 ? "0" : `${n}px`);
      return `${len(x)} ${len(y)} ${len(blur)} ${len(spread)} rgba(${r},${g},${b},${alpha})`;
    })
    .join(",");
}

// sRGB ⇄ OKLab, for the one shade the site makes itself (--g450).
const toLinear = (c: number) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
const fromLinear = (c: number) => (c <= 0.0031308 ? 12.92 * c : 1.055 * c ** (1 / 2.4) - 0.055);

function oklab(hex: string): [number, number, number] {
  const [r, g, b] = [1, 3, 5].map((i) => toLinear(parseInt(hex.slice(i, i + 2), 16) / 255));
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  return [
    0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
    1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
    0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
  ];
}

function hexOf([L, A, B]: [number, number, number]): string {
  const l = (L + 0.3963377774 * A + 0.2158037573 * B) ** 3;
  const m = (L - 0.1055613458 * A - 0.0638541728 * B) ** 3;
  const s = (L - 0.0894841775 * A - 1.291485548 * B) ** 3;
  const rgb = [
    4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
    -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
    -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
  ];
  return `#${rgb
    .map((c) => Math.round(Math.min(1, Math.max(0, fromLinear(c))) * 255).toString(16).padStart(2, "0"))
    .join("")}`;
}

/** The OKLab midpoint of a gray's 400 and 500: `--faint` in dark, at 4.5:1. */
export function g450(scale: Scale): string {
  const a = oklab(scale.shades[4]);
  const b = oklab(scale.shades[5]);
  return hexOf([(a[0] + b[0]) / 2, (a[1] + b[1]) / 2, (a[2] + b[2]) / 2]);
}

const vars = (prefix: string, scale: Scale) =>
  scale.shades.map((hex, i) => `--${prefix}${SHADES[i]}:${hex}`).join(";");

function styleVars(style: StyleInfo): string {
  const [xs, sm, md, lg, xl, panel] = style.radii;
  const pill = PILL_STYLES.includes(style.name);
  const site = SITE_HEIGHTS[style.density];
  if (!site) throw new Error(`no site heights for ${style.density}`);
  return [
    `--r-xs:${px(xs)}`,
    `--r-sm:${px(sm)}`,
    `--r-md:${px(md)}`,
    `--r-lg:${px(lg)}`,
    `--r-xl:${px(xl)}`,
    `--r-card:${px(panel)}`,
    `--r-btn:${pill ? "999px" : px(lg)}`,
    `--r-chip:${pill ? "999px" : px(md)}`,
    `--r-bar:${pill ? "999px" : px(xl)}`,
    `--w-row:${px(style.heights[0])}`,
    `--w-tab:${px(style.heights[1])}`,
    `--btn-h:${px(site.button)}`,
    `--row-h:${px(site.row)}`,
    `--elev:${style.shadow}`,
  ].join(";");
}

/** The whole of app/look.css. */
export function lookCss(palette: { grays: Scale[]; accents: Scale[] }, styles: StyleInfo[]): string {
  const lower = (s: string) => s.toLowerCase();
  const gray = (scale: Scale) => `${vars("g", scale)};--g450:${g450(scale)}`;
  const neutral = palette.grays.find((g) => g.name === "neutral");
  const emerald = palette.accents.find((a) => a.name === "emerald");
  const maia = styles.find((s) => s.name === "Maia");
  if (!neutral || !emerald || !maia) throw new Error("the defaults are missing");
  const lines = [
    "/* Generated by site/scripts/look.ts from crates/glint-theme/src/palette.rs and style.rs.",
    "   Do not edit: run `python3 site/scripts/build_assets.py assets`. */",
    `.page{${gray(neutral)};${vars("a", emerald)};${styleVars(maia)}}`,
  ];
  for (const g of palette.grays) {
    lines.push(`.page[data-gray="${g.name}"],.page:has(#g-${g.name}:checked){${gray(g)}}`);
  }
  // The canvas behind the page (what an overscroll shows) takes the page's background, the
  // ends of the picked grays. html cannot read .page's variables, so it gets its own pair.
  const canvas = (scale: Scale) => `--canvas-l:${scale.shades[0]};--canvas-d:${scale.shades[SHADES.length - 1]}`;
  lines.push(`html{${canvas(neutral)}}`);
  for (const g of palette.grays) {
    lines.push(`html:has([data-gray="${g.name}"]),html:has(#g-${g.name}:checked){${canvas(g)}}`);
  }
  for (const a of palette.accents) {
    lines.push(`.page[data-accent="${a.name}"],.page:has(#a-${a.name}:checked){${vars("a", a)}}`);
  }
  for (const s of styles) {
    lines.push(`.page[data-style="${lower(s.name)}"],.page:has(#st-${lower(s.name)}:checked){${styleVars(s)}}`);
  }
  // What each row names as picked, and the swatches: classes, since the CSP allows no style
  // attribute.
  const title = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);
  for (const look of ["system", "light", "dark"]) {
    lines.push(`.page:has(#ap-${look}:checked) .now-ap::after{content:"${title(look)}"}`);
  }
  for (const a of palette.accents) {
    lines.push(`.page:has(#a-${a.name}:checked) .now-a::after{content:"${title(a.name)}"}`);
  }
  for (const g of palette.grays) {
    lines.push(`.page:has(#g-${g.name}:checked) .now-g::after{content:"${title(g.name)}"}`);
  }
  for (const s of styles) {
    lines.push(`.page:has(#st-${lower(s.name)}:checked) .now-st::after{content:"${s.name}"}`);
  }
  for (const a of palette.accents) lines.push(`.sw-${a.name}{background:${a.shades[5]}}`);
  for (const g of palette.grays) {
    lines.push(`.gsw-${g.name}{background:linear-gradient(135deg,${g.shades[1]} 50%,${g.shades[8]} 50%)}`);
  }
  for (const s of styles) {
    const pill = PILL_STYLES.includes(s.name);
    const square = s.radii.every((r) => r === 0);
    const shape = pill ? "width:20px;height:12px;border-radius:999px" : `width:13px;height:13px;border-radius:${square ? 0 : 5}px`;
    lines.push(`.shp-${lower(s.name)}{${shape}}`);
  }
  return lines.join("\n") + "\n";
}

/** An SVG attribute that paints, and its value. */
const PAINT = /\b(fill|stroke|stop-color|flood-color|lighting-color|color)="([^"]*)"/g;

/**
 * The favicon in another accent (brand/icons/<accent>.svg): `template` (brand/favicon.svg) with
 * each of emerald's shades swapped for `accent`'s shade of the same number. Every paint in the
 * template has to be one of emerald's shades, as `#rrggbb`, or `none`; anything else (a named
 * color, `#fff`, `rgb()`, `currentColor`, CSS) is an error, so no part of the icon could keep
 * emerald or another color in every accent by mistake.
 */
export function accentIcon(template: string, emerald: Scale, accent: Scale): string {
  if (/<style\b|\bstyle=/.test(template)) throw new Error("the favicon has CSS, whose colors would not be swapped");
  return template.replace(PAINT, (_, name: string, value: string) => {
    if (value === "none") return `${name}="none"`;
    const at = /^#[0-9a-fA-F]{6}$/.test(value) ? emerald.shades.indexOf(value.toLowerCase()) : -1;
    if (at < 0) throw new Error(`${name}="${value}" in the favicon is no shade of emerald`);
    return `${name}="${accent.shades[at]}"`;
  });
}
