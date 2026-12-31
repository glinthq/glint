// A page that answers what people search for, in a language it is written in (lib/guides.ts).
import { GuidePage } from "@/components/guide";
import { Shell } from "@/components/shell";
import { guide } from "@/lib/guide-texts";
import type { GuidePath } from "@/lib/guides";
import type { Lang } from "@/lib/langs";
import { meta } from "@/lib/meta";
import { visit } from "@/lib/request";

export function guideMeta(lang: Lang, path: GuidePath) {
  const { title, description } = guide(path, lang);
  return meta(lang, path, title, description);
}

export async function GuideRoute({ lang, path }: { lang: Lang; path: GuidePath }) {
  const { system, look } = await visit(lang);
  return (
    <Shell lang={lang} system={system} look={look} where="other" path={path}>
      <GuidePage lang={lang} system={system} text={guide(path, lang)} />
    </Shell>
  );
}
