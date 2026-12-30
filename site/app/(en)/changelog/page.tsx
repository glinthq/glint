import "../../pages.css";
import { ChangelogPage } from "@/components/pages";
import { Shell } from "@/components/shell";
import { strings } from "@/lib/content";
import { meta } from "@/lib/meta";
import { visit } from "@/lib/request";
import { headers } from "next/headers";

import { changelog } from "@/lib/sources";

export function generateMetadata() {
  const s = strings("en");
  return meta("en", "/changelog/", s.notes_title, s.notes_description);
}

// Without notes the proxy has marked this request, and the server answers 503 (server.js). The
// page follows the proxy's word: notes that arrive between the two still wait for the next page.
export default async function Page() {
  const v = await visit("en");
  const marked = (await headers()).get("x-glint-status") === "503";
  const notes = marked ? null : await changelog();
  return (
    <Shell lang="en" system={v.system} look={v.look} where="other" path="/changelog/" current="changelog">
      <ChangelogPage lang="en" system={v.system} notes={notes?.entries ?? null} />
    </Shell>
  );
}
