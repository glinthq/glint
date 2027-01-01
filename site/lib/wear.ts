// What the window of the catalog wears: a theme and file icons, each one variant of a pack. The server draws the
// window with it and the script changes it, so this file is for both.

import { COOKIE_ATTRIBUTES } from "./look.ts";

/** The colors of a theme, in the order of `previews.json` (crates/glint-previews). */
export const COLORS = [
  "canvas", "panel", "editor", "text", "muted", "faint", "border", "selection", "accent", "fill", "onFill",
  "lineNumber", "currentLine", "terminal", "terminalText", "green", "blue", "yellow", "red", "cyan", "modified",
  "added", "keyword", "string", "function", "type", "number", "comment", "property",
] as const;
export type Color = (typeof COLORS)[number];

/** The files and folders whose icons a picture of samples has, 40 px each. */
export const SAMPLES = [
  "src/", "components/", "tests/", "public/", "docs/", "assets/", ".github/", "node_modules/", "App.tsx", "index.ts",
  "theme.test.ts", "server.js", "main.py", "lib.rs", "main.go", "styles.css", "index.html", "schema.sql",
  "package.json", "tsconfig.json", "Cargo.toml", "Dockerfile", "deploy.yml", "README.md", ".gitignore", ".env",
  "logo.svg", "photo.png", "teaser.mp4", "LICENSE",
] as const;
export type Sample = (typeof SAMPLES)[number];

/** `colors` is six hex digits for each of COLORS, one after another. */
export function colorOf(colors: string, name: Color): string {
  const at = COLORS.indexOf(name) * 6;
  return `#${colors.slice(at, at + 6)}`;
}

/** The colors of a card's code. */
export const CARD_COLORS = ["editor", "text", "keyword", "string", "function", "type", "number", "comment"] as const satisfies readonly Color[];

/** A dot's two: the ground and the accent, or the keywords where the accent is the ground's own color. */
export function dotOf(colors: string): [string, string] {
  const [ground, accent] = [colorOf(colors, "editor"), colorOf(colors, "accent")];
  return [ground, accent === ground ? colorOf(colors, "keyword") : accent];
}

/** The names of a pack's variants beside the pack's own: without the words that all of them begin with, and without the
 * same words in brackets at the end of all of them. */
export function shortLabels(labels: string[]): string[] {
  if (labels.length < 2) return labels;
  const [, end = ""] = /( \([^()]*\))$/.exec(labels[0]) ?? [];
  const names = labels.map((label) => (end && labels.every((it) => it.endsWith(end)) ? label.slice(0, -end.length) : label));
  const words = names.map((name) => name.split(" "));
  let same = 0;
  while (words[0][same] !== undefined && words.every((it) => it[same] === words[0][same])) same++;
  return words.map((it, i) => it.slice(same).join(" ").replace(/^[·—–-]\s*/, "").replace(/^\((.*)\)$/, "$1") || names[i]);
}

/** Whether a pack's name needs a smaller size above a narrow window. */
export const isLong = (name: string) => name.length > 16;

/** How many dots a card has. The rest are said as a number. */
export const DOTS = 8;

/** The colors of every variant, as the script asks for them: `/a/wear/<hash>.json`. */
export type ThemeRow = [label: string, light: 0 | 1, colors: string];
export type IconRow = [label: string, dark: string, light: string, count: number];
export type Table = { themes: Record<string, ThemeRow[]>; icons: Record<string, IconRow[]> };

export const wearPath = (name: string) => `/a/wear/${name}`;

// ---------------------------------------------------------------- what the visitor picked

export const WEAR_COOKIE = "glint-wear";

/** One variant of a pack: `theme-nord.0`. */
export type Pick = { id: string; n: number };
/** Either is null when the visitor has not picked it, and then it is the first set's. */
export type Picked = { theme: Pick | null; icons: Pick | null };

/** Glint's own icons, which are no pack of the store. */
export const OWN_ICONS: Pick = { id: "own", n: 0 };

export const pickKey = ({ id, n }: Pick) => `${id}.${n}`;
export const samePick = (a: Pick | null, b: Pick | null) => a?.id === b?.id && a?.n === b?.n;

function parsePick(text: string | undefined): Pick | null {
  const parts = /^([a-z0-9][a-z0-9_-]{1,59})\.(\d{1,3})$/.exec(text ?? "");
  return parts && { id: parts[1], n: Number(parts[2]) };
}

/** The pick that a cookie names, `theme-nord.0~icons-flexoki.0`. Whether the store has it is not known here. */
export function parsePicked(value: string | null | undefined): Picked {
  const parts = (value ?? "").split("~");
  if (parts.length !== 2) return { theme: null, icons: null };
  return { theme: parsePick(parts[0]), icons: parsePick(parts[1]) };
}

export function serializePicked({ theme, icons }: Picked): string {
  return `${theme ? pickKey(theme) : ""}~${icons ? pickKey(icons) : ""}`;
}

/** What `document.cookie` says was picked. */
export const pickedIn = (cookies: string): Picked => parsePicked(new RegExp(`(?:^|; )${WEAR_COOKIE}=([^;]*)`).exec(cookies)?.[1]);

/** The `document.cookie` assignment that remembers what was picked for a year on every page. */
export const wearCookie = (picked: Picked) => `${WEAR_COOKIE}=${serializePicked(picked)}; ${COOKIE_ATTRIBUTES}`;
