// "Make it yours": the four rows of the app's "Pick a look", and the cookie that remembers the
// pick. The orders are glint-theme's; test/look.test.ts checks them against it.

export const LOOKS = ["system", "light", "dark"] as const;
export const ACCENTS = [
  "amber", "blue", "cyan", "emerald", "fuchsia", "green", "indigo", "lime", "orange",
  "pink", "purple", "red", "rose", "sky", "teal", "violet", "yellow",
] as const;
export const GRAYS = ["neutral", "stone", "zinc", "gray", "slate"] as const;
export const STYLES = ["vega", "nova", "maia", "lyra", "mira", "luma", "sera", "rhea"] as const;

export type Look = {
  look: (typeof LOOKS)[number];
  accent: (typeof ACCENTS)[number];
  gray: (typeof GRAYS)[number];
  style: (typeof STYLES)[number];
};

/** V2 as drawn: the system's appearance, Emerald on Neutral, Maia. */
export const DEFAULT_LOOK: Look = { look: "system", accent: "emerald", gray: "neutral", style: "maia" };

export const COOKIE = "glint-look";
export const COOKIE_ATTRIBUTES = "Path=/; Max-Age=31536000; SameSite=Lax; Secure";

/** The rows in the app's order and words, with the id prefix of their radios. */
export const ROWS = [
  { key: "look", label: "Look", prefix: "ap", names: LOOKS },
  { key: "accent", label: "Accent", prefix: "a", names: ACCENTS },
  { key: "gray", label: "Grays", prefix: "g", names: GRAYS },
  { key: "style", label: "Style", prefix: "st", names: STYLES },
] as const;

/** A name as the app shows it: `emerald` is Emerald. */
export function title(name: string): string {
  return name.charAt(0).toUpperCase() + name.slice(1);
}

/**
 * The pick a cookie names: four names joined by dots, as in `dark.violet.slate.lyra`. A value
 * the site does not know is ignored, and the defaults stand.
 */
export function parseLook(value: string | null | undefined): Look {
  const parts = (value ?? "").split(".");
  if (parts.length !== 4) return DEFAULT_LOOK;
  const [look, accent, gray, style] = parts;
  const known = <T extends readonly string[]>(list: T, name: string): name is T[number] => list.includes(name);
  if (known(LOOKS, look) && known(ACCENTS, accent) && known(GRAYS, gray) && known(STYLES, style)) {
    return { look, accent, gray, style };
  }
  return DEFAULT_LOOK;
}

export function serializeLook(look: Look): string {
  return [look.look, look.accent, look.gray, look.style].join(".");
}

/** The `document.cookie` assignment that remembers `look` for a year on every page. */
export function lookCookie(look: Look): string {
  return `${COOKIE}=${serializeLook(look)}; ${COOKIE_ATTRIBUTES}`;
}

/**
 * The part a radio of "Make it yours" picks and the name it picks, as the `look` event names them:
 * `ap-dark` is the appearance `dark`, `a-violet` the accent `violet`.
 */
export function pickOf(id: string): { part: "appearance" | "accent" | "gray" | "style"; value: string } | null {
  for (const row of ROWS) {
    if (!id.startsWith(`${row.prefix}-`)) continue;
    const value = id.slice(row.prefix.length + 1);
    if ((row.names as readonly string[]).includes(value)) return { part: row.key === "look" ? "appearance" : row.key, value };
  }
  return null;
}

/** The pick a page's checked radios say, from their ids (`ap-dark`, `a-violet` …). */
export function lookFromIds(ids: string[]): Look {
  const pick = { ...DEFAULT_LOOK } as Record<string, string>;
  for (const row of ROWS) {
    const id = ids.find((i) => i.startsWith(`${row.prefix}-`) && (row.names as readonly string[]).includes(i.slice(row.prefix.length + 1)));
    if (id) pick[row.key] = id.slice(row.prefix.length + 1);
  }
  return pick as Look;
}
