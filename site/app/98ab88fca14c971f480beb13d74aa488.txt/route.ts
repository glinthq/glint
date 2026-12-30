// Proves to IndexNow that the key deploy.sh sends is this site's. The folder's name is the key: the
// protocol looks for the file there. The key is as public as the file.
import site from "@/site.json";

export const dynamic = "force-static";

export function GET() {
  return new Response(site.indexnow_key, {
    headers: { "Content-Type": "text/plain; charset=utf-8", "Cache-Control": "public, max-age=300" },
  });
}
