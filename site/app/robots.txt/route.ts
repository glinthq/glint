import { ORIGIN } from "@/lib/addresses";
import { file, TEXT } from "@/lib/respond";

export const dynamic = "force-static";

export function GET() {
  return file(`User-agent: *\nDisallow: /cdn-cgi/\nSitemap: ${ORIGIN}/sitemap.xml\n`, TEXT);
}
