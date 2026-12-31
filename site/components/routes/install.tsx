// /install/ in any of the languages.
import { InstallPage } from "@/components/pages";
import { Shell } from "@/components/shell";
import { strings } from "@/lib/content";
import type { Lang } from "@/lib/langs";
import { meta } from "@/lib/meta";
import { visit } from "@/lib/request";
import { release } from "@/lib/sources";

export function installMeta(lang: Lang) {
  const s = strings(lang);
  return meta(lang, "/install/", s.inst_title, s.inst_description);
}

export async function InstallRoute({ lang }: { lang: Lang }) {
  const { system, look } = await visit(lang);
  return (
    <Shell lang={lang} system={system} look={look} where="install" path="/install/" current="install">
      <InstallPage lang={lang} system={system} release={await release()} />
    </Shell>
  );
}
