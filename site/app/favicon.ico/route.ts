import { readFile } from "node:fs/promises";
import { join } from "node:path";

export const dynamic = "force-static";

export async function GET() {
  return new Response(await readFile(join(process.cwd(), "brand", "favicon.ico")), {
    headers: { "Content-Type": "image/vnd.microsoft.icon", "Cache-Control": "public, max-age=86400" },
  });
}
