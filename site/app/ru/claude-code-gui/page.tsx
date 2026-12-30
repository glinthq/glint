import "../../pages.css";
import { GuidePage } from "@/components/guide";
import { Shell } from "@/components/shell";
import { guide } from "@/lib/guide-texts";
import { meta } from "@/lib/meta";
import { visit } from "@/lib/request";

export function generateMetadata() {
  const g = guide("/claude-code-gui/", "ru");
  return meta("ru", "/claude-code-gui/", g.title, g.description);
}

export default async function Page() {
  const v = await visit("ru");
  return (
    <Shell lang="ru" system={v.system} look={v.look} where="other" path="/claude-code-gui/">
      <GuidePage lang="ru" system={v.system} text={guide("/claude-code-gui/", "ru")} />
    </Shell>
  );
}
