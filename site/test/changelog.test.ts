// The release notes: every version of CHANGELOG.md, and all that the app takes too.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { renderToStaticMarkup } from "react-dom/server";

import { byArea, parseChangelog, renderBlocks, renderInline } from "../lib/changelog.ts";

/** What glint-update's notes.rs takes and no version of ours has yet: a pre-release, and a line like a heading in a fence. */
const NOTES = `# Release notes

## 0.6.0-beta.1 — 2026-12-02

- **Editor:** One
  and its second line.
- **Git:** See [the docs](https://example.com/x) and **\`⇧⌘P\`**.
- **Editor:** Two.

### Detail

A paragraph
of two lines.

- An item

\`\`\`md
## not a heading
\`\`\`

## 0.5.0 — 2026-12-01

- **Editor:** Faster.
`;

test("every version", () => {
  const changelog = readFileSync(join(import.meta.dirname, "..", "..", "CHANGELOG.md"), "utf8");
  const entries = parseChangelog(changelog);
  assert.deepEqual(
    entries.map((e) => [e.version, e.date, e.details.length]),
    changelog.split(/^## /m).slice(1).map((part) => [...part.split("\n")[0].split(" — "), (part.match(/^### /gm) ?? []).length]),
    "every version, newest first, with its date and its detail sections",
  );
  for (const entry of entries) {
    assert.ok(entry.summary.length > 0, `${entry.version} has a summary`);
    for (const item of entry.summary) assert.ok(item.area, `${entry.version}: every line names its area`);
  }
  // The opening paragraph is for the repository.
  assert.doesNotMatch(JSON.stringify(entries), /how a section is written/);

  const made = parseChangelog(NOTES);
  assert.deepEqual(made.map((e) => [e.version, e.details.length]), [["0.6.0-beta.1", 1], ["0.5.0", 0]]);
  assert.deepEqual(
    byArea(made[0].summary).map((group) => [group.area, group.lines.map((line) => renderToStaticMarkup(renderInline(line, "mac")))]),
    [
      ["Editor", ["One and its second line.", "Two."]],
      // The notes may link anywhere, and such a link is marked so.
      ["Git", ['See <a href="https://example.com/x" rel="nofollow noopener">the docs</a> and <b><code>⇧⌘P</code></b>.']],
    ],
    "grouped by area, a line's continuation with it",
  );
  assert.equal(
    renderToStaticMarkup(renderBlocks(made[0].details[0].blocks.slice(0, 2), "mac")),
    '<p>A paragraph of two lines.</p><ul class="dashed"><li>An item</li></ul>',
  );

  // Notes it cannot read stop the build: the page would be without a version.
  assert.throws(() => parseChangelog(NOTES.replace("## 0.5.0 — 2026-12-01", "## 0.5.0 (2026-12-01)")), /0\.5\.0 \(2026-12-01\)/);
  assert.throws(() => parseChangelog("# Release notes\n"), /no versions/);
});
