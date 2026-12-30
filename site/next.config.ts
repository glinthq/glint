import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

import type { NextConfig } from "next";

const SITE = process.cwd();

/**
 * The first 12 hex digits of a SHA-256 over every file `git ls-files site` lists, in that order, so
 * two builds of the same tree are the same bytes. deploy.sh builds outside the repository and hands
 * the list over in GLINT_SITE_FILES.
 */
function buildId(): string {
  const listed = process.env.GLINT_SITE_FILES
    ? readFileSync(process.env.GLINT_SITE_FILES, "utf8")
    : execFileSync("git", ["ls-files", "-z", "."], { cwd: SITE, encoding: "utf8" });
  const hash = createHash("sha256");
  for (const file of listed.split(/\0|\n/).filter(Boolean)) {
    const path = join(SITE, file.replace(/^site\//, ""));
    if (!existsSync(path)) continue;
    hash.update(file.replace(/^site\//, ""));
    hash.update("\0");
    hash.update(readFileSync(path));
  }
  return hash.digest("hex").slice(0, 12);
}

const nextConfig: NextConfig = {
  output: "standalone",
  outputFileTracingRoot: SITE,
  outputFileTracingIncludes: {
    "/install.sh": ["./install.sh"],
    "/mcp/client.json": ["./mcp/client.json"],
    "/favicon.ico": ["./brand/favicon.ico"],
  },
  trailingSlash: true,
  poweredByHeader: false,
  // Compression stays with Caddy (encode zstd gzip) and Cloudflare.
  compress: false,
  images: { unoptimized: true },
  generateBuildId: buildId,
  // The download page became the install page: old links keep working.
  async redirects() {
    return [
      { source: "/download/", destination: "/install/", permanent: true },
      { source: "/:lang(ru|zh|hi|es|ar|fr|bn|pt|id)/download/", destination: "/:lang/install/", permanent: true },
    ];
  },
  // Every language but English and Russian is one set of pages, app/lang/[lang]/: /zh/install/ is
  // answered by /lang/zh/install/, and the address does not change. A dynamic first segment at the
  // root would take every unknown path before the 404 page.
  async rewrites() {
    return {
      beforeFiles: [{ source: "/:lang(zh|hi|es|ar|fr|bn|pt|id)/:path*", destination: "/lang/:lang/:path*" }],
      afterFiles: [],
      fallback: [],
    };
  },
  async headers() {
    return [
      {
        source: "/:path*",
        headers: [
          { key: "X-Content-Type-Options", value: "nosniff" },
          { key: "Referrer-Policy", value: "strict-origin-when-cross-origin" },
          { key: "Permissions-Policy", value: "camera=(), microphone=(), geolocation=()" },
          { key: "Strict-Transport-Security", value: "max-age=31536000" },
        ],
      },
    ];
  },
};

export default nextConfig;
