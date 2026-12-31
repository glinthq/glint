// glint-server: tryglint.dev's server. scripts/standalone.ts copies this file into the standalone
// build, where Next.js's own server is next-server.js, and writes security-headers.json beside it.
//
// It does what Next.js gives a page no way to: Vary, which Next.js sets on every page over the
// proxy's, is merged; a request the proxy marks with x-glint-status (a path that is no page, the
// release notes before any have arrived) is answered with that status; the marks a client sends
// itself are dropped before Next.js sees the request; and every response, redirects too, carries the
// security headers. For the stats' collect proxy it also marks the connection's address, and passes
// /a/api/send on as the route's own /a/api/send/.
import http from "node:http";

import SECURITY from "./security-headers.json" with { type: "json" };

// What only the proxy and this server may say. A client's own copy would set any response's
// status, or name the address its stats come from.
const MARKS = ["x-glint-status", "x-glint-lang", "x-glint-path", "x-nonce", "x-glint-peer"];
// Umami's tracker and the update worker post here, without the slash that trailingSlash would
// answer with a 308: a round trip more for every event, and a redirect some clients do not follow.
const COLLECT = "/a/api/send";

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
