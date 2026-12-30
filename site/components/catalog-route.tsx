// The catalog's two addresses in either of its languages: the list, the head, and what stands in
// for them.
import type { Metadata } from "next";
import { headers } from "next/headers";

import { cardOf, catalogTexts, fill, type CatalogLang } from "@/lib/catalog";
import { strings } from "@/lib/content";
import { meta } from "@/lib/meta";
import { visit } from "@/lib/request";
import { store } from "@/lib/sources";
import { CatalogPage, ExtensionPage, NoCatalogPage } from "./catalog";
import { NotFoundPage } from "./pages";
import { Shell } from "./shell";

// The proxy has asked for the index first, and the server answers with its mark (server.js). The page follows the
// proxy's word: an index that arrives between the two waits for the next page.
async function asked(id?: string) {
  const mark = (await headers()).get("x-glint-status");
  const index = mark ? null : await store();
  return { missing: mark === "404", index, extension: index?.extensions.find((it) => it.id === id) };
}

export async function catalogMeta(lang: CatalogLang): Promise<Metadata> {
  const t = catalogTexts(lang);
  return meta(lang, "/extensions/", t.title, t.description);
}

export async function extensionMeta(lang: CatalogLang, id: string): Promise<Metadata> {
  const { missing, extension } = await asked(id);
  if (missing) return { title: strings(lang).nf_title, robots: { index: false } };
  const t = catalogTexts(lang);
  if (!extension) return { title: t.title };
  const { name, about, category } = cardOf(extension, lang);
  const connector = category === "connectors";
  return meta(lang, `/extensions/${id}/`, fill(connector ? t.page_title_connectors : t.page_title, { name }),
              fill(connector ? t.page_description_connectors : t.page_description, { text: about.text }));
}

export async function CatalogRoute({ lang, id }: { lang: CatalogLang; id?: string }) {
  const v = await visit(lang);
  const { missing, index, extension } = await asked(id);
  const page = { lang, system: v.system };
  return (
    <Shell {...page} look={v.look} where="other" path={missing ? "/" : id ? `/extensions/${id}/` : "/extensions/"}
      current={missing ? undefined : id ? "extension" : "extensions"}>
      {missing ? <NotFoundPage lang={lang} />
        : index && extension ? <ExtensionPage {...page} index={index} extension={extension} />
          : index && !id ? <CatalogPage {...page} index={index} /> : <NoCatalogPage {...page} />}
    </Shell>
  );
}
