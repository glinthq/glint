// The landing page's text for agents, made from the same strings and release as the page.
import { landingMarkdown } from "@/lib/markdown";
import { release } from "@/lib/sources";

export const dynamic = "force-dynamic";

export async function GET() {
  return new Response(landingMarkdown("ru", await release()), {
    headers: { "Content-Type": "text/markdown; charset=utf-8", "Cache-Control": "public, max-age=300" },
  });
}
