import "../../../pages.css";
import { GuidePage } from "@/components/guide";
import { Shell } from "@/components/shell";
import { guide } from "@/lib/guide-texts";
import { meta } from "@/lib/meta";
import { visit } from "@/lib/request";

export function generateMetadata() {
  const g = guide("/guides/two-accounts/", "en");
  return meta("en", "/guides/two-accounts/", g.title, g.description);
}

export default async function Page() {
  const v = await visit("en");
  return (
    <Shell lang="en" system={v.system} look={v.look} where="other" path="/guides/two-accounts/">
      <GuidePage lang="en" system={v.system} text={guide("/guides/two-accounts/", "en")} />
    </Shell>
  );
}
