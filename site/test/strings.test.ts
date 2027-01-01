// The strings hold only known markup and become elements, never raw HTML.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";
import { renderToStaticMarkup } from "react-dom/server";

import { markdown, parse, plain, rich, type Context } from "../lib/strings.ts";

const SITE = join(import.meta.dirname, "..");
const load = (lang: string) =>
  JSON.parse(readFileSync(join(SITE, "content", `${lang}.json`), "utf8")) as Record<string, string>;

test("only known markup", () => {
  const en = load("en");
  const ru = load("ru");
  assert.deepEqual(Object.keys(en).sort(), Object.keys(ru).sort(), "the same keys in both");
  for (const [lang, strings] of [["en", en], ["ru", ru]] as const) {
    for (const [key, text] of Object.entries(strings)) {
      assert.doesNotThrow(() => parse(text), `${lang}.${key}`);
    }
  }
  for (const bad of [
    "<script>x</script>",
    "<i>x</i>",
    '<a href="https://example.com/">x</a>',
    '<a href="//example.com/">x</a>',
    '<b onclick="x">y</b>',
    "&copy;",
    "&#60;",
    "{{token}}",
    "<b>open",
    "close</b>",
    "<b><code>x</b></code>",
    "a < b",
  ]) {
    assert.throws(() => parse(bad), bad);
  }
});

const ctx: Context = { lang: "en", system: "windows", values: { dmg_name: "Glint-0.4.1.dmg" } };
const html = (text: string, c: Context = ctx) => renderToStaticMarkup(rich(text, c));

test("rendered as elements", () => {
  // Keys and code read left to right on an Arabic page too.
  assert.equal(html("Open <code>{{dmg_name}}</code> &amp; go"), 'Open <code dir="ltr">Glint-0.4.1.dmg</code> &amp; go');
  assert.equal(html('<b>Done</b> and <a href="/ru/">back</a>'), '<b>Done</b> and <a href="/ru/">back</a>');
  const keys = (...steps: string[]) => `<span class="keys" dir="ltr">${steps.map((step) => `<span>${step}</span>`).join(" ")}</span>`;
  const mac: Context = { ...ctx, system: "mac" };
  assert.equal(html("<kbd>⇧⌘P</kbd>"), keys("<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd>"), "keys in the visitor's system");
  assert.equal(html("<kbd>⇧⌘P</kbd>", mac), keys("<kbd>⇧</kbd><kbd>⌘</kbd><kbd>P</kbd>"), "a cap for each key");
  assert.equal(html("<kbd>⌘K ⌘T</kbd>", mac), keys("<kbd>⌘</kbd><kbd>K</kbd>", "<kbd>⌘</kbd><kbd>T</kbd>"));
  assert.equal(html("<kbd>Ctrl</kbd>"), '<kbd dir="ltr">Ctrl</kbd>');
  // Entities are decoded to text, and React escapes them again: never markup.
  assert.equal(html("&lt;b&gt;x&lt;/b&gt;"), "&lt;b&gt;x&lt;/b&gt;");
  // Without a release, a file name is neutral words, not code.
  const none: Context = { lang: "ru", system: "mac", values: {} };
  assert.equal(html("Откройте <code>{{dmg_name}}</code>.", none), "Откройте образ диска.");
  assert.equal(html("Run <code>{{windows_name}}</code>.", { ...none, lang: "en" }), "Run the installer.");
  assert.equal(plain("<b>Install.</b> &nbsp;Now", ctx), "Install.  Now");
  assert.equal(
    markdown('<kbd>⌘L</kbd> opens <a href="/download/">it</a>', ctx),
    "`⌘L` opens [it](https://tryglint.dev/download/)",
    "Markdown keeps the macOS keys and makes links absolute",
  );
});

test("the one raw-HTML exception is the footer's mail link", () => {
  const found: string[] = [];
  const walk = (dir: string) => {
    for (const name of readdirSync(dir)) {
      if (["node_modules", ".next", ".cache", "test"].includes(name)) continue;
      const path = join(dir, name);
      if (statSync(path).isDirectory()) walk(path);
      else if (/\.(ts|tsx)$/.test(name) && readFileSync(path, "utf8").includes("dangerouslySetInnerHTML")) {
        found.push(path.slice(SITE.length + 1));
      }
    }
  };
  walk(SITE);
  assert.deepEqual(found, ["components/footer.tsx"]);
  const footer = readFileSync(join(SITE, "components/footer.tsx"), "utf8");
  assert.equal(footer.match(/dangerouslySetInnerHTML/g)?.length, 1);
  assert.match(footer, /const MAIL\s*=\s*\n?\s*'<!--email_off-->/, "a constant, not a string from content");
});
