// The collect proxy: the events of the page's tracker and of the update worker, passed to Umami
// over the server's Docker network. Umami's own endpoint is not public. server.js hands this route
// /a/api/send without the slash trailingSlash would add.
import { STATS_WEBSITE } from "@/lib/content";
import { collect, statsOf } from "@/lib/stats";

export const dynamic = "force-dynamic";

function off(): Response {
  return new Response("Not found\n", {
    status: 404,
    headers: { "Content-Type": "text/plain; charset=utf-8", "Cache-Control": "no-store" },
  });
}

export async function POST(request: Request) {
  const stats = statsOf(STATS_WEBSITE, process.env);
  if (!stats) return off();
  return collect(request, { url: stats.url, key: process.env.STATS_KEY });
}

export async function GET() {
  if (!statsOf(STATS_WEBSITE, process.env)) return off();
  return new Response("POST only\n", {
    status: 405,
    headers: { Allow: "POST", "Content-Type": "text/plain; charset=utf-8", "Cache-Control": "no-store" },
  });
}
