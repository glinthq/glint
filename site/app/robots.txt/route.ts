export const dynamic = "force-static";

export function GET() {
  return new Response("User-agent: *\nDisallow: /cdn-cgi/\nSitemap: https://tryglint.dev/sitemap.xml\n", {
    headers: { "Content-Type": "text/plain; charset=utf-8", "Cache-Control": "public, max-age=300" },
  });
}
