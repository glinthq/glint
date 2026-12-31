// A page of app/lang/[lang]/ from the route that English and Russian use too. /lang/<anything>/ typed
// by hand names no language and gets the English 404 page (lib/route-lang.ts).
import type { Metadata } from "next";

import { MissingRoute, missingMeta } from "@/components/routes/missing";
import type { Lang } from "@/lib/langs";
import { langParam, type LangParams } from "@/lib/route-lang";

export function routed(metaOf: (lang: Lang) => Metadata, Route: React.ComponentType<{ lang: Lang }>) {
  return {
    async generateMetadata(props: LangParams): Promise<Metadata> {
      const lang = await langParam(props);
      return lang ? metaOf(lang) : missingMeta("en");
    },
    async Page(props: LangParams) {
      const lang = await langParam(props);
      return lang ? <Route lang={lang} /> : <MissingRoute lang="en" />;
    },
  };
}
