import { landingFile } from "@/lib/markdown";

export const dynamic = "force-dynamic";

export function GET() {
  return landingFile("en");
}
