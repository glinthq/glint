// The landing page's text for agents in every language but English and Russian. /zh/index.md and
// the like skip the proxy (its matcher), so they carry no x-glint-path; /lang/zh/index.md typed by
// hand goes through the proxy, which names the path it was asked.
import { headers } from "next/headers";

import { isLang } from "@/lib/langs";
import { landingMarkdown } from "@/lib/markdown";
import { ROUTED } from "@/lib/route-lang";
import { release } from "@/lib/sources";

export const dynamic = "force-dynamic";

export async function GET(_: Request, { params }: { params: Promise<{ lang: string }> }) {
  const { lang } = await params;
  const asked = (await headers()).get("x-glint-path");
  if (!isLang(lang) || !ROUTED.includes(lang) || (asked !== null && !asked.startsWith(`/${lang}/`))) {
    return new Response("Not found\n", { status: 404, headers: { "Content-Type": "text/plain; charset=utf-8", "Cache-Control": "no-store" } });
  }
  return new Response(landingMarkdown(lang, await release()), {
    headers: { "Content-Type": "text/markdown; charset=utf-8", "Cache-Control": "public, max-age=300" },
  });
}
