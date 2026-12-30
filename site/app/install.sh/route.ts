// `curl -fsSL https://tryglint.dev/install.sh | sh`: site/install.sh, byte for byte, as text so
// a browser shows it.
import { readFile } from "node:fs/promises";
import { join } from "node:path";

export const dynamic = "force-static";

export async function GET() {
  return new Response(await readFile(join(process.cwd(), "install.sh")), {
    headers: { "Content-Type": "text/plain; charset=utf-8", "Cache-Control": "public, max-age=300" },
  });
}
