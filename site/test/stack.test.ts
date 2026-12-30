// The packages and the Node the site is built with are pinned: `npm ci` holds the lock to
// package.json, and only package.json could let a version move by itself.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const read = (path: string) => readFileSync(join(import.meta.dirname, "..", path), "utf8");

test("dependencies are pinned", () => {
  const { dependencies, devDependencies } = JSON.parse(read("package.json")) as Record<string, Record<string, string>>;
  for (const [name, version] of Object.entries({ ...dependencies, ...devDependencies })) {
    assert.match(version, /^\d+\.\d+\.\d+$/, `${name} ${version} is not an exact version`);
  }
  // The runner builds with this Node, and the container runs the release on it.
  assert.match(read(".nvmrc").trim(), /^\d+\.\d+\.\d+$/);
});
