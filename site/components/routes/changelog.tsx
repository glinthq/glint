// /changelog/ in any of the languages.
import { headers } from "next/headers";

import { ChangelogPage } from "@/components/pages";
import { Shell } from "@/components/shell";
import { strings } from "@/lib/content";
import type { Lang } from "@/lib/langs";
import { meta } from "@/lib/meta";
import { visit } from "@/lib/request";
import { changelog } from "@/lib/sources";

export function changelogMeta(lang: Lang) {
  const s = strings(lang);
  return meta(lang, "/changelog/", s.notes_title, s.notes_description);
}

// Without notes the proxy has marked this request, and the server answers 503 (server.js). The
// page follows the proxy's word: notes that arrive between the two still wait for the next page.
export async function ChangelogRoute({ lang }: { lang: Lang }) {
  const { system, look } = await visit(lang);
  const marked = (await headers()).get("x-glint-status") === "503";
  const notes = marked ? null : await changelog();
  return (
    <Shell lang={lang} system={system} look={look} where="other" path="/changelog/" current="changelog">
      <ChangelogPage lang={lang} system={system} notes={notes?.entries ?? null} />
    </Shell>
  );
}
