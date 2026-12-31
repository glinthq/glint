// /numbers/ in any of the languages.
import { NumbersPage } from "@/components/pages";
import { Shell } from "@/components/shell";
import { strings } from "@/lib/content";
import type { Lang } from "@/lib/langs";
import { meta } from "@/lib/meta";
import { visit } from "@/lib/request";

export function numbersMeta(lang: Lang) {
  const s = strings(lang);
  return meta(lang, "/numbers/", s.numbers_title, s.numbers_description);
}

export async function NumbersRoute({ lang }: { lang: Lang }) {
  const { system, look } = await visit(lang);
  return (
    <Shell lang={lang} system={system} look={look} where="other" path="/numbers/">
      <NumbersPage lang={lang} system={system} />
    </Shell>
  );
}
