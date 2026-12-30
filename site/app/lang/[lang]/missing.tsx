// The 404 page of app/lang/[lang]/: for its languages' unknown paths, and in English for
// /lang/… typed by hand (lib/route-lang.ts).
import { NotFoundPage } from "@/components/pages";
import { Shell } from "@/components/shell";
import { strings } from "@/lib/content";
import type { Lang } from "@/lib/langs";
import { visit } from "@/lib/request";

export function missingMeta(lang: Lang) {
  return { title: strings(lang).nf_title, robots: { index: false } };
}

export async function Missing({ lang }: { lang: Lang }) {
  const v = await visit(lang);
  return (
    <Shell lang={lang} system={v.system} look={v.look} where="other" path="/">
      <NotFoundPage lang={lang} />
    </Shell>
  );
}
