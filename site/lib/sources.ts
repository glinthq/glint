// The release, its notes and the extension store, shared by every page and route of the server.
import { parseChangelog, type Entry } from "./changelog.ts";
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
  const url = `${storeSource()}/index.json`;
  const parse = (text: string) => parseIndex(text, storeKey());
  return shared<Index>(url, () => createSource({ url, parse, freshMs: freshMs(), name: "store" })).get();
}
