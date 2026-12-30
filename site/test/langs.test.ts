// The site's languages: their addresses, and how each writes numbers and dates.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";

import { formatDate } from "../lib/changelog.ts";
import { LANGS, langOfPath, pathInLang } from "../lib/langs.ts";
import { keystrokeTime, openTime, run, type Numbers } from "../lib/numbers.ts";
import { pagePath } from "../lib/os.ts";

test("the language of a path", () => {
  // A path, its language, and the path without the language's prefix.
  for (const [path, lang, rest] of [
    ["/", "en", "/"],
    ["/install/", "en", "/install/"],
    ["/zh/install/", "zh", "/install/"],
    ["/pt/", "pt", "/"],
    // Without its slash, /ru is not a page of Russian: Next.js sends it to /ru/ first.
    ["/ru", "ru", "/ru"],
    // No language's address: the 404 there is English.
    ["/en/", "en", "/en/"],
    ["/xx/", "en", "/xx/"],
    ["/zhx/", "en", "/zhx/"],
    ["/lang/zh/", "en", "/lang/zh/"],
  ]) {
    assert.deepEqual([langOfPath(path), pathInLang(path)], [lang, rest], path);
  }
  // And back: a page's address in each language.
  for (const lang of LANGS) {
    const path = pagePath(lang, "/numbers/");
    assert.deepEqual([langOfPath(path), pathInLang(path)], [lang, "/numbers/"], path);
  }
});

test("numbers and dates in each language's way", () => {
  const timing = (...runs_ms: number[]) => ({ line: "", runs_ms });
  for (const [made, want] of [
    [openTime(timing(210, 190, 205, 230, 199), "en"), "~0.2 s"],
    [openTime(timing(210, 190, 205, 230, 199), "ru"), "~0,2 с"],
    [openTime(timing(1260, 1240, 1250, 1300, 1200), "en"), "~1.3 s"],
    [keystrokeTime(timing(3.9, 4.2, 4.1, 3.6, 9.0), "en"), "~4 ms"],
    [keystrokeTime(timing(3.9, 4.2, 4.1, 3.6, 9.0), "ru"), "~4 мс"],
    // Never ~0 ms, and what was not measured is not shown.
    [keystrokeTime(timing(0.4, 0.4, 0.4), "en"), "~1 ms"],
    [openTime(timing(), "en"), null],
    [keystrokeTime(timing(), "en"), null],
    [run(4.126, "fr"), "4,13 ms"],
    [formatDate("2026-11-26", "en"), "26 Nov 2026"],
    [formatDate("2026-11-26", "en", true), "26 Nov"],
    [formatDate("2026-11-26", "ru"), "26 ноября 2026"],
    [formatDate("2026-11-26", "fr"), "26 novembre 2026"],
    [formatDate("2026-11-26", "zh"), "2026年11月26日"],
  ]) {
    assert.equal(made, want);
  }
  // Arabic, Hindi and Bengali dates keep the digits the rest of the page uses.
  for (const lang of ["ar", "hi", "bn"] as const) assert.match(formatDate("2026-11-26", lang), /26.*2026/u, lang);

  // What the pages read: five runs of each, every one kept, or none.
  const numbers = JSON.parse(readFileSync(join(import.meta.dirname, "..", "content", "numbers.json"), "utf8")) as Numbers;
  for (const { runs_ms } of [numbers.open_100_mb, numbers.keystroke]) {
    assert.ok([0, 5].includes(runs_ms.length) && runs_ms.every((ms) => ms > 0), `runs: ${runs_ms}`);
  }
  assert.match(numbers.date, /^\d{4}-\d{2}-\d{2}$/);
  assert.match(numbers.glint, /^\d+\.\d+\.\d+$/);
  for (const key of ["model", "chip", "memory", "os"] as const) assert.ok(numbers.machine[key], key);
});
