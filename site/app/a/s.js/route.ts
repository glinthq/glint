// Umami's tracker, from the site's own origin: the server fetches it from Umami over the Docker
// network and keeps it, and a browser keeps it for a day. With the stats off it is not there.
import { STATS_WEBSITE } from "@/lib/content";
import { statsOf, tracker } from "@/lib/stats";

export const dynamic = "force-dynamic";

export async function GET() {
  const stats = statsOf(STATS_WEBSITE, process.env);
  if (!stats) {
    return new Response("Not found\n", {
      status: 404,
      headers: { "Content-Type": "text/plain; charset=utf-8", "Cache-Control": "no-store" },
    });
  }
  const script = await tracker(stats.url).get();
  if (script === null) {
    // Umami has not answered yet: this page goes without the tracker, and the next one asks again.
    return new Response("", { status: 503, headers: { "Cache-Control": "no-store", "Retry-After": "60" } });
  }
  return new Response(script, {
    headers: { "Content-Type": "text/javascript; charset=utf-8", "Cache-Control": "public, max-age=86400" },
  });
}
