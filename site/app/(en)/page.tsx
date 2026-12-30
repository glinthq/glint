import "../landing.css";

import { Landing } from "@/components/landing";
import { Shell } from "@/components/shell";
import { strings } from "@/lib/content";
import { meta } from "@/lib/meta";
import { visit } from "@/lib/request";
import { release } from "@/lib/sources";

export function generateMetadata() {
  const s = strings("en");
  return meta("en", "/", s.title, s.description);
}

export default async function Page() {
  const v = await visit("en");
  return (
    <Shell lang="en" system={v.system} look={v.look} where="landing" path="/">
      <Landing lang="en" system={v.system} look={v.look} release={await release()} nonce={v.nonce} />
    </Shell>
  );
}
