// The landing page in any of the languages: its head and the page.
import { Landing } from "@/components/landing";
import { Shell } from "@/components/shell";
import { strings } from "@/lib/content";
import type { Lang } from "@/lib/langs";
import { meta } from "@/lib/meta";
import { visit } from "@/lib/request";
import { release } from "@/lib/sources";

export function homeMeta(lang: Lang) {
  const s = strings(lang);
  return meta(lang, "/", s.title, s.description);
}

export async function HomeRoute({ lang }: { lang: Lang }) {
  const { system, look, nonce } = await visit(lang);
  return (
    <Shell lang={lang} system={system} look={look} where="landing" path="/">
      <Landing lang={lang} system={system} look={look} release={await release()} nonce={nonce} />
    </Shell>
  );
}
