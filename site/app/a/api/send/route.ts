// The collect proxy: the events of the page's tracker and of the update worker, passed to Umami
// over the server's Docker network. Umami's own endpoint is not public. server.js hands this route
// /a/api/send without the slash trailingSlash would add.
import { STATS_WEBSITE } from "@/lib/content";
import { refusal } from "@/lib/respond";
import { collect, statsOf } from "@/lib/stats";

export const dynamic = "force-dynamic";

export async function POST(request: Request) {
  const stats = statsOf(STATS_WEBSITE, process.env);
  if (!stats) return refusal(404, "Not found");
  return collect(request, { url: stats.url, key: process.env.STATS_KEY });
}

export async function GET() {
  if (!statsOf(STATS_WEBSITE, process.env)) return refusal(404, "Not found");
  return refusal(405, "POST only", { Allow: "POST" });
}
