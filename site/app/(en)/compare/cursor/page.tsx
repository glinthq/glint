import "../../../pages.css";
import { GuidePage } from "@/components/guide";
import { Shell } from "@/components/shell";
import { guide } from "@/lib/guide-texts";
import { meta } from "@/lib/meta";
import { visit } from "@/lib/request";

export function generateMetadata() {
  const g = guide("/compare/cursor/", "en");
  return meta("en", "/compare/cursor/", g.title, g.description);
}

export default async function Page() {
  const v = await visit("en");
  return (
    <Shell lang="en" system={v.system} look={v.look} where="other" path="/compare/cursor/">
      <GuidePage lang="en" system={v.system} text={guide("/compare/cursor/", "en")} />
    </Shell>
  );
}
