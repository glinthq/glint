// Proves to IndexNow that the key deploy.sh sends is this site's. The folder's name is the key: the
// protocol looks for the file there. The key is as public as the file.
import { file, TEXT } from "@/lib/respond";
import site from "@/site.json";

export const dynamic = "force-static";

export function GET() {
  return file(site.indexnow_key, TEXT);
}
