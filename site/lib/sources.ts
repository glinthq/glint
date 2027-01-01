// The release, its notes and the extension store, shared by every page and route of the server.
import { parseChangelog, type Entry } from "./changelog.ts";
import { MAX_BYTES, parsePreviews, previewsSource, type Previews } from "./previews.ts";
import { parseRelease, releaseSource, type Release } from "./release.ts";
import { createSource, freshMs, shared } from "./remote.ts";
import { parseIndex, storeKey, storeSource, type Index } from "./store.ts";

export function release(): Promise<Release | null> {
  const url = `${releaseSource()}/release.json`;
  return shared<Release>(url, () => createSource({ url, parse: parseRelease, freshMs: freshMs() })).get();
}

export function changelog(): Promise<{ text: string; entries: Entry[] } | null> {
  const url = `${releaseSource()}/changelog.md`;
  return shared<{ text: string; entries: Entry[] }>(url, () =>
    createSource({ url, parse: (text) => ({ text, entries: parseChangelog(text) }), freshMs: freshMs() }),
  ).get();
}

/** The extensions of the store that Glint itself reads. */
export function store(): Promise<Index | null> {
  return storeIndex().get();
}

function storeIndex() {
  const url = `${storeSource()}/index.json`;
  const parse = (text: string) => parseIndex(text, storeKey());
  return shared<Index>(url, () => createSource({ url, parse, freshMs: freshMs(), name: "store" }));
}

const HOUR_MS = 60 * 60 * 1000;

/**
 * The colors and the icon samples of the store's packs. The store makes them after the index, so while one of the
 * index's packs has none they are asked for as often as the index, and then once an hour: the store can make them again
 * for the same versions, and the index does not tell. An older picture is better than none: the last good file stays,
 * and a page goes without one that does not come.
 */
export function previews(): Promise<Previews | null> {
  const url = previewsSource();
  const whole = ({ packs }: Previews) => {
    const index = storeIndex().peek();
    return index !== null && index.extensions.every(({ id, version, category }) =>
      (category !== "themes" && category !== "icons") || packs.get(id)?.version === version);
  };
  return shared<Previews>(url, () => createSource({
    url,
    parse: parsePreviews,
    name: "previews",
    maxBytes: MAX_BYTES,
    freshMs: (value) => (whole(value) ? HOUR_MS : freshMs()),
    retryMs: freshMs(),
    staleMs: Infinity,
    waitOnce: true,
  })).get();
}
