// The build's id: deploy.sh takes a build with the live one's id for the same build.
import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

test("the build's id says which files it was made of", async (t) => {
  const site = mkdtempSync(join(tmpdir(), "glint-build-"));
  const here = process.cwd();
  t.after(() => {
    process.chdir(here);
    rmSync(site, { recursive: true, force: true });
  });
  // The configuration takes the folder it is loaded in for the site.
  process.chdir(site);
  const { default: config } = await import("../next.config.ts");
  const id = (listed: string) => {
    writeFileSync("listed", listed);
    process.env.GLINT_SITE_FILES = join(site, "listed");
    return config.generateBuildId?.();
  };
  writeFileSync("page.tsx", "a page");
  writeFileSync("page.css", "its style");
  const first = await id("page.css\0page.tsx\0");
  assert.match(String(first), /^[0-9a-f]{12}$/);
  // As deploy.sh lists them, from the repository's root. A file that is gone counts for nothing.
  assert.equal(await id("site/page.css\nsite/gone.tsx\nsite/page.tsx\n"), first);

  writeFileSync("page.css", "its new style");
  const second = await id("page.css\0page.tsx\0");
  assert.notEqual(second, first, "a file changed");
  renameSync("page.tsx", "renamed.tsx");
  assert.notEqual(await id("page.css\0renamed.tsx\0"), second, "a file has another name");
});
