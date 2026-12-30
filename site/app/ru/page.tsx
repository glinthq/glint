import "../landing.css";

import { Landing } from "@/components/landing";
import { Shell } from "@/components/shell";
import { strings } from "@/lib/content";
import { meta } from "@/lib/meta";
import { visit } from "@/lib/request";
import { release } from "@/lib/sources";

export function generateMetadata() {
  const s = strings("ru");
  return meta("ru", "/", s.title, s.description);
}

export default async function Page() {
  const v = await visit("ru");
  return (
    <Shell lang="ru" system={v.system} look={v.look} where="landing" path="/">
      <Landing lang="ru" system={v.system} look={v.look} release={await release()} nonce={v.nonce} />
    </Shell>
  );
}
