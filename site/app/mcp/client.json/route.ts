// Glint's Client ID Metadata Document: an MCP server's sign-in reads who Glint is from here, so
// Glint needs no registration of its own there. site/mcp/client.json, byte for byte.
import { readFile } from "node:fs/promises";
import { join } from "node:path";

export const dynamic = "force-static";

export async function GET() {
  return new Response(await readFile(join(process.cwd(), "mcp", "client.json")), {
    headers: { "Content-Type": "application/json", "Cache-Control": "public, max-age=3600" },
  });
}
