// After `next build`: the standalone server serves /_next/static from beside itself, so the
// hashed files go there (Next.js leaves this step to the deployer).
import { copyFileSync, cpSync, existsSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { SECURITY_HEADERS } from "../lib/security.ts";

const site = join(import.meta.dirname, "..");
const standalone = join(site, ".next", "standalone");
if (!existsSync(join(standalone, "server.js"))) {
  console.error("no .next/standalone/server.js: run next build first");
  process.exit(1);
}
const target = join(standalone, ".next", "static");
rmSync(target, { recursive: true, force: true });
cpSync(join(site, ".next", "static"), target, { recursive: true });

// tryglint.dev's own server goes in front of Next.js's (scripts/server.js says why). `node server.js`
// starts it, as before.
const server = join(standalone, "server.js");
if (!readFileSync(server, "utf8").includes("glint-server")) renameSync(server, join(standalone, "next-server.js"));
copyFileSync(join(import.meta.dirname, "server.js"), server);
writeFileSync(join(standalone, "security-headers.json"), JSON.stringify(SECURITY_HEADERS));
console.log("standalone: .next/static copied beside server.js");
