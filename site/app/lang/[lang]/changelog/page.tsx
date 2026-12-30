import "../../../pages.css";

import { headers } from "next/headers";

import { ChangelogPage } from "@/components/pages";
import { Shell } from "@/components/shell";
import { strings } from "@/lib/content";
import { meta } from "@/lib/meta";
import { visit } from "@/lib/request";
import { langParam, type LangParams } from "@/lib/route-lang";
import { changelog } from "@/lib/sources";

import { Missing, missingMeta } from "../missing";

export async function generateMetadata(props: LangParams) {
  const lang = await langParam(props);
  if (!lang) return missingMeta("en");
  const s = strings(lang);
  return meta(lang, "/changelog/", s.notes_title, s.notes_description);
}

// Without notes the proxy has marked this request, and the server answers 503 (server.js). The
// page follows the proxy's word: notes that arrive between the two still wait for the next page.
export default async function Page(props: LangParams) {
  const lang = await langParam(props);
  if (!lang) return <Missing lang="en" />;
  const v = await visit(lang);
  const marked = (await headers()).get("x-glint-status") === "503";
  const notes = marked ? null : await changelog();
  return (
    <Shell lang={lang} system={v.system} look={v.look} where="other" path="/changelog/" current="changelog">
      <ChangelogPage lang={lang} system={v.system} notes={notes?.entries ?? null} />
    </Shell>
  );
}
