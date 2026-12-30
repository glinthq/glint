// A stand-in for registry.modelcontextprotocol.io's list API, for the MCP Registry's tests:
// `GET /v0.1/servers` with `limit`, `cursor`, `updated_since` and `version=latest`, records
// `{server, _meta}`, a `name:version` cursor.
import type { FetchLike } from "../src/index.ts";
import type { RegistryRecord } from "../src/mcp/sync.ts";

export const UPSTREAM = "https://registry.test";

/** One version of a server in the stand-in. */
export interface Version {
  name: string;
  version: string;
  status?: "active" | "deprecated" | "deleted";
  isLatest?: boolean;
  updatedAt: string;
  publishedAt?: string;
  title?: string;
  description?: string;
  remote?: string;
  npm?: string;
  packageType?: string;
}

export function record(v: Version): RegistryRecord {
  const server: Record<string, unknown> = {
    name: v.name,
    version: v.version,
    description: v.description ?? `The ${v.name} server.`,
  };
  if (v.title) server.title = v.title;
  if (v.remote) server.remotes = [{ type: "streamable-http", url: v.remote }];
  if (v.npm) server.packages = [{ registryType: "npm", identifier: v.npm, version: v.version }];
  if (v.packageType) server.packages = [{ registryType: v.packageType, identifier: "Acme.Mcp", version: v.version }];
  return {
    server: server as unknown as RegistryRecord["server"],
    _meta: {
      "io.modelcontextprotocol.registry/official": {
        status: v.status ?? "active",
        isLatest: v.isLatest ?? true,
        publishedAt: v.publishedAt ?? v.updatedAt,
        updatedAt: v.updatedAt,
      },
    },
  };
}

export class Registry {
  versions: Version[] = [];
  urls: URL[] = [];
  fail = false;

  fetch: FetchLike = async (input) => {
    const url = new URL(input);
    this.urls.push(url);
    if (this.fail) {
      return new Response("boom", { status: 502 });
    }
    if (url.origin !== UPSTREAM || url.pathname !== "/v0.1/servers") {
      return new Response("Not Found", { status: 404 });
    }
    const since = url.searchParams.get("updated_since");
    let rows = [...this.versions].sort((a, b) =>
      a.name === b.name ? (a.version < b.version ? -1 : 1) : a.name < b.name ? -1 : 1,
    );
    if (since) {
      rows = rows.filter((v) => v.updatedAt >= since);
    } else {
      rows = rows.filter((v) => (v.status ?? "active") !== "deleted");
    }
    if (url.searchParams.get("version") === "latest") {
      rows = rows.filter((v) => v.isLatest ?? true);
    }
    const cursor = url.searchParams.get("cursor");
    if (cursor) {
      rows = rows.filter((v) => `${v.name}:${v.version}` > cursor);
    }
    const limit = Number(url.searchParams.get("limit") ?? "30");
    const page = rows.slice(0, limit);
    const metadata: { count: number; nextCursor?: string } = { count: page.length };
    if (rows.length > limit) {
      const last = page[page.length - 1];
      metadata.nextCursor = `${last.name}:${last.version}`;
    }
    return Response.json({ servers: page.map(record), metadata });
  };
}

/** `n` servers with a remote each, named `com.example/s00000`… */
export function many(n: number, updatedAt = "2026-12-01T00:00:00Z"): Version[] {
  return Array.from({ length: n }, (_, i) => ({
    name: `com.example/s${String(i).padStart(5, "0")}`,
    version: "1.0.0",
    updatedAt,
    remote: `https://s${i}.example.com/mcp`,
  }));
}
