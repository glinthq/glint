// `curl -fsSL https://tryglint.dev/install.sh | sh`: install.sh beside this file, byte for byte, as
// text so a browser shows it.
import { siteFile, TEXT } from "@/lib/respond";

export const dynamic = "force-static";

export function GET() {
  return siteFile("app/install.sh/install.sh", TEXT);
}
