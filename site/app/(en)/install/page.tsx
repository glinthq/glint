import "../../pages.css";
import { InstallPage } from "@/components/pages";
import { Shell } from "@/components/shell";
import { strings } from "@/lib/content";
import { meta } from "@/lib/meta";
import { visit } from "@/lib/request";
import { release } from "@/lib/sources";

export function generateMetadata() {
  const s = strings("en");
  return meta("en", "/install/", s.inst_title, s.inst_description);
}

export default async function Page() {
  const v = await visit("en");
  const r = await release();
  return (
    <Shell lang="en" system={v.system} look={v.look} where="install" path="/install/" current="install">
      <InstallPage lang="en" system={v.system} release={r} />
    </Shell>
  );
}
