import "../../landing.css";

import { Landing } from "@/components/landing";
import { Shell } from "@/components/shell";
import { strings } from "@/lib/content";
import { meta } from "@/lib/meta";
import { visit } from "@/lib/request";
import { langParam, type LangParams } from "@/lib/route-lang";
import { release } from "@/lib/sources";

import { Missing, missingMeta } from "./missing";

export async function generateMetadata(props: LangParams) {
  const lang = await langParam(props);
  if (!lang) return missingMeta("en");
  const s = strings(lang);
  return meta(lang, "/", s.title, s.description);
}

export default async function Page(props: LangParams) {
  const lang = await langParam(props);
  if (!lang) return <Missing lang="en" />;
  const v = await visit(lang);
  return (
    <Shell lang={lang} system={v.system} look={v.look} where="landing" path="/">
      <Landing lang={lang} system={v.system} look={v.look} release={await release()} nonce={v.nonce} />
    </Shell>
  );
}
