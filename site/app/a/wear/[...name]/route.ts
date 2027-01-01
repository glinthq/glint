// What dresses the catalog's window and its cards (lib/wardrobe.ts), from the site's own origin:
//   /a/wear/<hash>.css              the colors of the cards, their dots and the sets
//   /a/wear/<hash>/<pack>.css       every variant of one pack, for the cards of a pack's page
//   /a/wear/<hash>/<pack>.<n>.css   one variant, for the window
//   /a/wear/<hash>.json             every color of every variant, for the script
//   /a/wear/<picture>.png           a row of icon samples, named by its own content
import { hashed, refusal } from "@/lib/respond";
import { previews } from "@/lib/sources";
import { packSheet, variantSheet, wardrobeOf, type Wardrobe } from "@/lib/wardrobe";

export const dynamic = "force-dynamic";

const CSS = "text/css; charset=utf-8";

/** The content that the rest of an address names, whatever its hash. */
function named(wardrobe: Wardrobe, rest: string): [body: string | undefined, type: string] {
  if (rest === ".css") return [wardrobe.sheet, CSS];
  if (rest === ".json") return [wardrobe.table, "application/json"];
  const [, id = "", n] = /^\/([a-z0-9_-]+)(?:\.(\d{1,3}))?\.css$/.exec(rest) ?? [];
  return [n === undefined ? packSheet(wardrobe, id) : variantSheet(wardrobe, { id, n: Number(n) }), CSS];
}

export async function GET(_: Request, { params }: { params: Promise<{ name: string[] }> }) {
  const name = (await params).name.join("/");
  const wardrobe = wardrobeOf(await previews());
  const picture = /^([0-9a-f]{16})\.png$/.exec(name)?.[1];
  if (picture) {
    const bytes = wardrobe.pictures.get(picture);
    return bytes ? hashed(new Uint8Array(bytes), "image/png") : refusal(404, "Not found");
  }
  const [, hash, rest = ""] = /^([0-9a-f]{12})(\D.*)$/.exec(name) ?? [];
  const [body, type] = named(wardrobe, rest);
  if (!hash || body === undefined) return refusal(404, "Not found");
  // A page drawn before the store's file changed asks by the old hash. It gets the colors of now, which are nearly
  // always the same, and nobody keeps them under that name.
  return hash === wardrobe.hash ? hashed(body, type)
    : new Response(body, { headers: { "Content-Type": type, "Cache-Control": "no-store" } });
}
