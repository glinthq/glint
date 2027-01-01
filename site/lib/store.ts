// The extension store's index, as Glint reads it: extensions.tryglint.dev/index.json, a signed
// text. Only an index that Glint would take counts (crates/glint-extensions/src/store/index.rs),
// and any other is a failed fetch.
import { createPublicKey, verify } from "node:crypto";

/** The store's public key: `PUBLIC_KEY` in crates/glint-extensions/src/store.rs. */
export const PUBLIC_KEY = "dSzxyUKMnpCxpF5z63Zku4yk3PawjTDkvVeAuEHju2A=";
const FORMAT = 1;

export type Json = Record<string, unknown>;
/** In the order the catalog shows them. */
export const CATEGORIES = ["themes", "icons", "connectors", "languages", "other"] as const;
export type Category = (typeof CATEGORIES)[number];

/** One extension of the store, by the version that the catalog shows. */
export type Extension = {
  id: string;
  name: string;
  description: string;
  keywords: string[];
  category: Category;
  publisher: string;
  version: string;
  /** The day it was published: `2026-12-16`. */
  published: string;
  /** The versions of Glint it runs in: `>=0.8.0`. */
  glint: string;
  license: string;
  manifest: Json;
  /** The size of each download in each system, in bytes. */
  sizes: Json;
};
export type Index = { extensions: Extension[] };

export const isObject = (value: unknown): value is Json =>
  typeof value === "object" && value !== null && !Array.isArray(value);
export const object = (value: unknown): Json => (isObject(value) ? value : {});
export const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : []);
export const text = (value: unknown): string => (typeof value === "string" ? value : "");

/** What an extension's id can be, which its address is made of. */
export const isId = (id: string) => /^[a-z0-9][a-z0-9-]{1,39}$/.test(id);

const VERSION = /^(\d+)\.(\d+)\.(\d+)(-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$/;

function newer(a: string, b: string): number {
  const [left, right] = [a, b].map((version) => VERSION.exec(version)!.slice(1, 4).map(Number));
  return right[0] - left[0] || right[1] - left[1] || right[2] - left[2];
}

function check(payload: string, signature: string, key: string) {
  // An Ed25519 key as X.509 has it: these twelve bytes, then the key's own.
  const der = Buffer.concat([Buffer.from("302a300506032b6570032100", "hex"), Buffer.from(key, "base64")]);
  const good = verify(null, Buffer.from(payload), createPublicKey({ key: der, format: "der", type: "spki" }),
                      Buffer.from(signature, "base64"));
  if (!good) throw new Error("the signature does not match the store key");
}

function categoryOf(manifest: Json): Category {
  const contributes = object(manifest.contributes);
  const has = (name: string) => list(contributes[name]).length > 0;
  if (has("mcpServers")) return "connectors";
  if (has("languageServers") || has("grammars") || has("formatters") || has("tools")) return "languages";
  if (has("themes")) return "themes";
  return has("iconThemes") ? "icons" : "other";
}

/** The index in the store's file, checked; anything Glint would refuse is an error. */
export function parseIndex(file: string, key: string, now = Date.now()): Index {
  const { payload, signature } = object(JSON.parse(file));
  check(text(payload), text(signature), key);
  const index = object(JSON.parse(text(payload)));
  if (index.format !== FORMAT) throw new Error(`the index has format ${index.format}, not ${FORMAT}`);
  const expires = Date.parse(text(index.expires));
  if (Number.isNaN(expires)) throw new Error("the index does not say when it expires");
  if (now >= expires) throw new Error(`the index expired on ${index.expires}`);
  if (!Array.isArray(index.extensions)) throw new Error("the index has no extensions");

  const withdrawn = list(index.withdrawn).map(object);
  const gone = (id: string, version: string) =>
    withdrawn.some((it) => it.id === id && list(it.versions).some((one) => one === "*" || one === version));
  const extensions: Extension[] = [];
  for (const entry of index.extensions.map(object)) {
    const id = text(entry.id);
    if (!isId(id)) throw new Error(`"${id}" is not an extension's id`);
    const [newest] = list(entry.versions).map(object).flatMap((version) => {
      const manifest = object(version.manifest);
      const number = text(manifest.version);
      const published = /^\d{4}-\d{2}-\d{2}(?=T)/.exec(text(version.published))?.[0];
      const parts = VERSION.exec(number);
      const shown = parts && !parts[4] && !gone(id, number) && text(manifest.name) && published;
      return shown ? [{ manifest, published, version: number, sizes: object(version.downloads) }] : [];
    }).sort((a, b) => newer(a.version, b.version));
    if (!newest) continue;
    const { manifest } = newest;
    extensions.push({
      ...newest,
      id,
      name: text(manifest.name),
      description: text(manifest.description),
      keywords: list(manifest.keywords).map(text).filter(Boolean),
      category: categoryOf(manifest),
      publisher: entry.byGlint === true ? "Glint" : text(object(entry.publisher).name),
      glint: text(manifest.glint),
      license: text(manifest.license),
    });
  }
  return { extensions };
}

/** Where the index comes from: `GLINT_STORE_SOURCE`, else the store. */
export function storeSource(): string {
  return (process.env.GLINT_STORE_SOURCE || "https://extensions.tryglint.dev").replace(/\/+$/, "");
}

/** The key the index is signed with: `GLINT_STORE_KEY` in the tests. */
export function storeKey(): string {
  return process.env.GLINT_STORE_KEY || PUBLIC_KEY;
}

/** How a connector is signed in to. */
export function signIn(extension: Extension): { oauth: boolean; token: string | null } {
  const ways = list(object(extension.manifest.contributes).mcpServers).map((server) => object(object(server).signIn));
  const token = ways.find((way) => isObject(way.token));
  return { oauth: ways.some((way) => way.oauth === true), token: token ? text(object(token.token).label) : null };
}

/** What has to be on the computer for a connector that a package manager starts, as Glint says it. */
export function needsOf(extension: Extension): string[] {
  const local = list(object(extension.manifest.contributes).mcpServers).map((server) => object(object(server).local));
  return [local.some((it) => text(it.npx)) ? "Node.js" : "", local.some((it) => text(it.uvx)) ? "uv" : ""].filter(Boolean);
}

/** The tools a connector gives an agent, as its manifest names them. */
export function toolsOf(extension: Extension): { name: string; description: string }[] {
  return list(object(extension.manifest.contributes).mcpServers)
    .flatMap((server) => list(object(server).tools).map(object))
    .map((tool) => ({ name: text(tool.name), description: text(tool.description) }))
    .filter((tool) => tool.name);
}
