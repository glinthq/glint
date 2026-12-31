// The landing page's text for agents in every language but English and Russian. /zh/index.md and
// the like skip the proxy (its matcher), so they carry no x-glint-path; /lang/zh/index.md typed by
// hand goes through the proxy, which names the path it was asked.
import { headers } from "next/headers";

import { isLang, ROUTED } from "@/lib/langs";
import { landingFile } from "@/lib/markdown";
import { refusal } from "@/lib/respond";

export const dynamic = "force-dynamic";

export async function GET(_: Request, { params }: { params: Promise<{ lang: string }> }) {
  const { lang } = await params;
  const asked = (await headers()).get("x-glint-path");
  if (!isLang(lang) || !ROUTED.includes(lang) || (asked !== null && !asked.startsWith(`/${lang}/`))) return refusal(404, "Not found");
  return landingFile(lang);
}
