// After `next build`: the standalone server serves /_next/static from beside itself, so the
// hashed files go there (Next.js leaves this step to the deployer).
import { cpSync, existsSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const site = join(import.meta.dirname, "..");
const standalone = join(site, ".next", "standalone");
if (!existsSync(join(standalone, "server.js"))) {
  console.error("no .next/standalone/server.js: run next build first");
  process.exit(1);
}
const target = join(standalone, ".next", "static");
rmSync(target, { recursive: true, force: true });
cpSync(join(site, ".next", "static"), target, { recursive: true });
if (existsSync(join(site, "public"))) cpSync(join(site, "public"), join(standalone, "public"), { recursive: true });

// Next.js's server, with changes for what Next.js gives a page no way to say: Vary, which it sets
// on every page over the proxy's, is merged; a request the proxy marks with x-glint-status (a path
// that is no page, the release notes before any have arrived) is answered with that status; the
// marks a client sends itself are dropped before Next.js sees the request; and every response,
// redirects too, carries the security headers. For the stats' collect proxy it also marks the
// connection's address, and passes /a/api/send on as the route's own /a/api/send/. `node server.js`
// starts it, as before.
const server = join(standalone, "server.js");
if (!readFileSync(server, "utf8").includes("glint-server")) {
  renameSync(server, join(standalone, "next-server.js"));
  writeFileSync(
    server,
    `// glint-server: tryglint.dev's server. Next.js's own is next-server.js (scripts/standalone.ts).
import http from "node:http";

// What only the proxy and this server may say. A client's own copy would set any response's
// status, or name the address its stats come from.
const MARKS = ["x-glint-status", "x-glint-lang", "x-glint-path", "x-nonce", "x-glint-peer"];
// Umami's tracker and the update worker post here, without the slash that trailingSlash would
// answer with a 308: a round trip more for every event, and a redirect some clients do not follow.
const COLLECT = "/a/api/send";
const SECURITY = {
  "X-Content-Type-Options": "nosniff",
  "Referrer-Policy": "strict-origin-when-cross-origin",
  "Permissions-Policy": "camera=(), microphone=(), geolocation=()",
  "Strict-Transport-Security": "max-age=31536000",
};

const { emit } = http.Server.prototype;
http.Server.prototype.emit = function (event, request, ...rest) {
  if (event === "request") {
    for (const name of MARKS) delete request.headers[name];
    // The address the request came from: the collect proxy's when Cloudflare names none.
    const peer = request.socket?.remoteAddress;
    if (peer) request.headers["x-glint-peer"] = peer;
    if (request.url === COLLECT || request.url?.startsWith(COLLECT + "?")) {
      request.url = COLLECT + "/" + request.url.slice(COLLECT.length);
    }
  }
  return emit.call(this, event, request, ...rest);
};

const { setHeader, writeHead } = http.ServerResponse.prototype;
http.ServerResponse.prototype.setHeader = function (name, value) {
  if (typeof name === "string" && name.toLowerCase() === "vary" && this.getHeader("vary") !== undefined) {
    const all = [...String(this.getHeader("vary")).split(","), ...String(value).split(",")]
      .map((v) => v.trim())
      .filter(Boolean);
    value = [...new Map(all.map((v) => [v.toLowerCase(), v])).values()].join(", ");
  }
  return setHeader.call(this, name, value);
};
http.ServerResponse.prototype.writeHead = function (status, ...rest) {
  for (const [name, value] of Object.entries(SECURITY)) {
    if (!this.hasHeader(name)) setHeader.call(this, name, value);
  }
  const wanted = Number(this.req?.headers?.["x-glint-status"]);
  return writeHead.call(this, status === 200 && wanted >= 400 && wanted < 600 ? wanted : status, ...rest);
};

await import("./next-server.js");
`,
  );
}
console.log("standalone: .next/static copied beside server.js");
