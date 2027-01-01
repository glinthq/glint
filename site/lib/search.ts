// How the catalog's search compares: the server writes what each entry is found by, and the script looks in it.

/** Small letters, «ё» as people type it, «е», and Latin letters without their marks: "Rosé Pine" is found by "rose". */
export function searchable(text: string): string {
  return text.normalize("NFC").toLowerCase().replaceAll("ё", "е")
    .replace(/[\u00c0-\u024f]/g, (letter) => letter.normalize("NFD")[0]);
}

/** What the search finds each variant of a pack by: its name, and for a theme whether it is dark or light. `lights` has a
 * digit for each theme, 1 for a light one, and none for icons. */
export const variantWords = (labels: string[], lights: string): string[] =>
  labels.map((label, n) => searchable(`${label} ${lights[n] === "1" ? "light светлая" : lights[n] === "0" ? "dark темная" : ""}`));

/** The names of the variants in an attribute of their card. A name is one line (lib/previews.ts), so a line is a name. */
export const joinNames = (labels: string[]): string => labels.join("\n");
export const splitNames = (names: string): string[] => names.split("\n");

/** The words in the search field. */
export const typedWords = (text: string): string[] => searchable(text).split(/\s+/).filter(Boolean);

/**
 * The variant of an entry that `words` name best, or -1 when they do not find it. Every word has to be in what the
 * entry is found by or in the variant's own name; among those, the variant with the most of them in its name is the
 * one, and `on`, the one that the window wears, before others as good. An entry without variants is its first.
 */
export function foundVariant(words: string[], find: string, names: string[], fits: (n: number) => boolean = () => true, on = -1): number {
  let best = -1;
  let most = -1;
  for (const [n, name] of (names.length ? names : [""]).entries()) {
    if (!fits(n) || !words.every((word) => find.includes(word) || name.includes(word))) continue;
    const named = words.filter((word) => name.includes(word)).length;
    if (named > most || (named === most && n === on)) [best, most] = [n, named];
  }
  return best;
}
