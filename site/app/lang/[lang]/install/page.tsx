import "../../../pages.css";

import { InstallPage } from "@/components/pages";
import { Shell } from "@/components/shell";
import { strings } from "@/lib/content";
import { meta } from "@/lib/meta";
import { visit } from "@/lib/request";
import { langParam, type LangParams } from "@/lib/route-lang";
import { release } from "@/lib/sources";

import { Missing, missingMeta } from "../missing";

export async function generateMetadata(props: LangParams) {
  const lang = await langParam(props);
  if (!lang) return missingMeta("en");
  const s = strings(lang);
  return meta(lang, "/install/", s.inst_title, s.inst_description);
}

export default async function Page(props: LangParams) {
  const lang = await langParam(props);
  if (!lang) return <Missing lang="en" />;
  const v = await visit(lang);
  const r = await release();
  return (
    <Shell lang={lang} system={v.system} look={v.look} where="install" path="/install/" current="install">
      <InstallPage lang={lang} system={v.system} release={r} />
    </Shell>
  );
}
