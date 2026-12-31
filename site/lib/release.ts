// The release, as the update worker names it (dl.tryglint.dev/release.json). Without one the pages
// leave it out (lib/remote.ts).
import { DL } from "./addresses.ts";
import type { Values } from "./strings.ts";

export type SystemFile = {
  version: string;
  file: string;
  bytes: number;
  /** GitHub's digest of the uploaded file, or null when GitHub has none. */
  sha256: string | null;
};
export type Release = {
  mac: SystemFile | null;
  windows: SystemFile | null;
  linux: SystemFile | null;
};

const FILES = {
  mac: /^Glint-(\d+\.\d+\.\d+)\.dmg$/,
  windows: /^Glint-(\d+\.\d+\.\d+)-windows-x86_64-setup\.exe$/,
  linux: /^Glint-(\d+\.\d+\.\d+)-linux-x86_64\.tar\.gz$/,
} as const;

/** The worker's `/release.json`, checked; anything else is an error. */
export function parseRelease(text: string): Release {
  const data: unknown = JSON.parse(text);
  if (typeof data !== "object" || data === null) throw new Error("release.json: not an object");
  const out: Partial<Release> = {};
  for (const system of ["mac", "windows", "linux"] as const) {
    const entry = (data as Record<string, unknown>)[system];
    if (entry === null || entry === undefined) {
      out[system] = null;
      continue;
    }
    const { version, file, bytes, sha256 } = entry as Record<string, unknown>;
    const named = typeof file === "string" ? FILES[system].exec(file) : null;
    if (
      !named ||
      named[1] !== version ||
      typeof bytes !== "number" ||
      !Number.isSafeInteger(bytes) ||
      bytes <= 0 ||
      !(sha256 === null || (typeof sha256 === "string" && /^[0-9a-f]{64}$/.test(sha256)))
    ) {
      throw new Error(`release.json: a bad entry for ${system}`);
    }
    out[system] = { version, file: file as string, bytes, sha256 };
  }
  return out as Release;
}

/** The version the release offers: the disk image's, else the first system that has one. */
export function versionOf(release: Release | null): string | null {
  if (!release) return null;
  return (release.mac ?? release.windows ?? release.linux)?.version ?? null;
}

/** Where the release comes from: `GLINT_RELEASE_SOURCE`, else the worker. */
export function releaseSource(): string {
  return (process.env.GLINT_RELEASE_SOURCE || DL).replace(/\/+$/, "");
}

/** What the release gives the strings' placeholders. Without it they say neutral words. */
export function releaseValues(release: Release | null): Values {
  const version = versionOf(release);
  return {
    ...(version ? { version } : {}),
    ...(release?.mac ? { dmg_name: release.mac.file } : {}),
    ...(release?.windows ? { windows_name: release.windows.file } : {}),
    ...(release?.linux ? { linux_name: release.linux.file } : {}),
  };
}
