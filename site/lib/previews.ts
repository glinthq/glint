// The colors of the store's themes and the samples of its icons: `previews.json`, which the store makes when it
// publishes (crates/glint-previews writes it). Nothing signs it, so only a file of exactly this shape is taken, and any
// other is a failed fetch.
import { isId, isObject, type Json } from "./store.ts";
import { COLORS, SAMPLES } from "./wear.ts";

const FORMAT = 1;
/** The largest file that is read. */
export const MAX_BYTES = 8 * 1024 * 1024;
const PICTURE_BYTES = 100_000;
/** Every picture is a row of SAMPLES, 40 px each. */
const PICTURE_SIZE = [40 * SAMPLES.length, 40];

/** One theme of a pack. `colors` is six hex digits for each of COLORS. */
export type Theme = { label: string; light: boolean; colors: string };
/** One icon theme of a pack: how many icons it has, and the names of its pictures on a dark ground and on a light one. */
export type Icons = { label: string; count: number; dark: string; light: string };
export type Preview = { version: string; themes: Theme[]; icons: Icons[] };
export type Previews = { packs: ReadonlyMap<string, Preview>; pictures: ReadonlyMap<string, Uint8Array<ArrayBuffer>> };

function need(holds: unknown, what: string): asserts holds {
  if (!holds) throw new Error(`previews.json: ${what}`);
}

function entries(value: unknown, what: string): [string, unknown][] {
  need(isObject(value), `${what} is no object`);
  return Object.entries(value);
}

/** The objects of a list that a pack can go without. */
function rows(value: unknown, what: string): Json[] {
  if (value === undefined) return [];
  need(Array.isArray(value) && value.every(isObject), `${what} is no list`);
  return value;
}

const sameNames = (value: unknown, names: readonly string[]) =>
  Array.isArray(value) && value.length === names.length && names.every((name, i) => value[i] === name);

/** A name on one line. The store marks one that Open VSX has too, "Nord (Glint)"; here nothing else has it. */
export const plainLabel = (label: string) => label.replace(/\s+/g, " ").trim().replace(/ \(Glint\)$/, "");

function labelOf({ label }: Json, id: string): string {
  const name = typeof label === "string" ? plainLabel(label) : "";
  need(name, `${id} has a variant without a name`);
  return name;
}

const COLORS_OF = new RegExp(`^[0-9a-f]{${6 * COLORS.length}}$`);

function themeOf(row: Json, id: string): Theme {
  const { light, colors } = row;
  need(typeof light === "boolean", `${id} has a theme that is neither dark nor light`);
  need(typeof colors === "string" && COLORS_OF.test(colors), `${id} has a color that is none`);
  return { label: labelOf(row, id), light, colors };
}

function pictureOf(name: string, value: unknown): Uint8Array<ArrayBuffer> {
  need(/^[0-9a-f]{16}$/.test(name), `"${name}" is not a picture's name`);
  need(typeof value === "string", `${name} is no picture`);
  const bytes = Uint8Array.from(Buffer.from(value, "base64"));
  need(bytes.length <= PICTURE_BYTES, `${name} has ${bytes.length} bytes`);
  // A PNG's signature, then its header with the size.
  const view = new DataView(bytes.buffer);
  need(bytes.length > 24 && view.getUint32(0) === 0x89504e47 && view.getUint32(4) === 0x0d0a1a0a
    && view.getUint32(12) === 0x49484452, `${name} is no PNG`);
  need(PICTURE_SIZE.every((side, i) => view.getUint32(16 + 4 * i) === side), `${name} is not ${PICTURE_SIZE.join(" × ")}`);
  return bytes;
}

/** The file's packs and pictures, checked. */
export function parsePreviews(file: string): Previews {
  const all: unknown = JSON.parse(file);
  need(isObject(all), "no object");
  need(all.format === FORMAT, `format ${all.format}, not ${FORMAT}`);
  need(sameNames(all.colors, COLORS), "other colors than the site knows");
  need(sameNames(all.samples, SAMPLES), "other samples than the site knows");
  const pictures = new Map(entries(all.pictures, "pictures").map(([name, value]) => [name, pictureOf(name, value)]));

  function iconsOf(row: Json, id: string): Icons {
    const { count, dark, light } = row;
    need(Number.isSafeInteger(count) && Number(count) >= 0, `${id} does not say how many icons it has`);
    need(typeof dark === "string" && typeof light === "string" && pictures.has(dark) && pictures.has(light),
         `${id} names a picture that the file lacks`);
    return { label: labelOf(row, id), count: Number(count), dark, light };
  }

  const packs = new Map(entries(all.extensions, "extensions").map(([id, value]): [string, Preview] => {
    need(isId(id) && isObject(value), `"${id}" is no extension`);
    const { version } = value;
    need(typeof version === "string" && version, `${id} has no version`);
    const themes = rows(value.themes, `${id}: themes`).map((row) => themeOf(row, id));
    const icons = rows(value.icons, `${id}: icons`).map((row) => iconsOf(row, id));
    need(themes.length + icons.length > 0, `${id} has nothing`);
    return [id, { version, themes, icons }];
  }));
  return { packs, pictures };
}

/** Where the file comes from: `GLINT_STORE_PREVIEWS` in the tests, else the release of the store's repository. */
export function previewsSource(): string {
  return process.env.GLINT_STORE_PREVIEWS || "https://github.com/glinthq/extensions/releases/download/index/previews.json";
}
