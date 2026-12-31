import { DAY, siteFile } from "@/lib/respond";

export const dynamic = "force-static";

export function GET() {
  return siteFile("brand/favicon.ico", "image/vnd.microsoft.icon", DAY);
}
