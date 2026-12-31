// The catalog's addresses in either of its languages: every kind, one kind, an extension, the head, and what stands in for
// them.
import type { Metadata } from "next";
import { headers } from "next/headers";

import { CatalogPage, KindPage, NoCatalogPage } from "@/components/catalog";
import { ExtensionPage, packLine, PackPage } from "@/components/extension";
import { NotFoundPage } from "@/components/pages";
import { Shell } from "@/components/shell";
import { cardOf, catalogTexts, fill, type CatalogLang } from "@/lib/catalog";
import { fittingOf } from "@/lib/fitting";
import { kindsIn, type Kind } from "@/lib/guides";
import { meta } from "@/lib/meta";
import { packsOf, type Pack } from "@/lib/packs";
import { visit } from "@/lib/request";
import { previews, store } from "@/lib/sources";
import type { Index } from "@/lib/store";
import { wardrobeOf } from "@/lib/wardrobe";
import { missingMeta } from "./missing";

type At = { kind?: Kind; id?: string };

// The proxy has asked for the index first, and the server answers with its mark (server.js). The page follows the
// proxy's word: an index that arrives between the two waits for the next page.
async function asked({ kind, id }: At = {}) {
  const mark = (await headers()).get("x-glint-status");
  const index = mark ? null : await store();
  const extension = index?.extensions.find((it) => it.id === id);
  return { missing: mark === "404" || (index !== null && kind !== undefined && !kindsIn(index).includes(kind)), index, extension };
}

/** The theme or icon pack called `id`. Any other extension has a page of its own sort. */
async function packIn(index: Index, id: string): Promise<Pack | undefined> {
  const packs = packsOf(index, wardrobeOf(await previews()));
  return [...packs.themes, ...packs.icons].find((pack) => pack.id === id);
}

// The words of the search can be in the address of these pages. The next page's tracker sends where its visitor came
// from, so it is told the site and no more.
const quiet = (page: Metadata): Metadata => ({ ...page, referrer: "strict-origin" });

export async function catalogMeta(lang: CatalogLang): Promise<Metadata> {
  const t = catalogTexts(lang);
  return quiet(meta(lang, "/extensions/", t.title, t.description));
}

export async function kindMeta(lang: CatalogLang, kind: Kind): Promise<Metadata> {
  if ((await asked({ kind })).missing) return missingMeta(lang);
  const t = catalogTexts(lang);
  return quiet(meta(lang, `/extensions/${kind}/`, t[`title_${kind}`], t[`description_${kind}`]));
}

export async function extensionMeta(lang: CatalogLang, id: string): Promise<Metadata> {
  const { missing, index, extension } = await asked({ id });
  if (missing) return missingMeta(lang);
  const t = catalogTexts(lang);
  if (!index || !extension) return { title: t.title };
  const path = `/extensions/${id}/`;
  const pack = await packIn(index, id);
  if (pack) {
    return meta(lang, path, fill(t[`pack_title_${pack.kind}`], { name: pack.name }),
                fill(t.pack_description, { text: `${pack.name}: ${packLine(pack, lang)}` }));
  }
  const { name, about, category } = cardOf(extension, lang);
  const connector = category === "connectors";
  return meta(lang, path, fill(connector ? t.page_title_connectors : t.page_title, { name }),
              fill(connector ? t.page_description_connectors : t.page_description, { text: about.text }));
}

export async function CatalogRoute({ lang, kind, id }: { lang: CatalogLang } & At) {
  const v = await visit(lang);
  const { missing, index, extension } = await asked({ kind, id });
  const page = { lang, system: v.system };
  const at = kind ?? id;

  async function shown() {
    if (missing) return <NotFoundPage lang={lang} />;
    if (!index || (id && !extension)) return <NoCatalogPage {...page} />;
    if (!extension) {
      const fitting = await fittingOf(index);
      return kind ? <KindPage {...page} index={index} fitting={fitting} kind={kind} /> : <CatalogPage {...page} index={index} fitting={fitting} />;
    }
    const pack = await packIn(index, extension.id);
    return pack ? <PackPage {...page} extension={extension} pack={pack} fitting={await fittingOf(index, pack)} />
      : <ExtensionPage {...page} index={index} extension={extension} />;
  }

  return (
    <Shell {...page} look={v.look} where="other" path={missing ? "/" : at ? `/extensions/${at}/` : "/extensions/"}
      current={missing ? undefined : at ? "extension" : "extensions"}>
      {await shown()}
    </Shell>
  );
}
