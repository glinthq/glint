// Glint's Client ID Metadata Document: an MCP server's sign-in reads who Glint is from here, so
// Glint needs no registration of its own there. client.json beside this file, byte for byte.
import { HOUR, siteFile } from "@/lib/respond";

export const dynamic = "force-static";

export function GET() {
  return siteFile("app/mcp/client.json/client.json", "application/json", HOUR);
}
