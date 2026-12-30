// The system the server picks, and the button, links and keys it gives.
import { test } from "node:test";
import assert from "node:assert/strict";

import { downloadButton, keysFor, otherSystems, systemOf } from "../lib/os.ts";

const UA = {
  windows: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/131 Safari/537.36",
  mac: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 Version/18.1 Safari/605.1.15",
  linux: "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Chrome/131 Safari/537.36",
  x11: "Mozilla/5.0 (X11; FreeBSD amd64; rv:132.0) Gecko/20100101 Firefox/132.0",
  iphone: "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 Mobile/15E148",
  ipad: "Mozilla/5.0 (iPad; CPU OS 18_1 like Mac OS X) AppleWebKit/605.1.15 Mobile/15E148",
  android: "Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 Chrome/131 Mobile Safari/537.36",
  chromeos: "Mozilla/5.0 (X11; CrOS x86_64 14541.0.0) AppleWebKit/537.36 Chrome/131 Safari/537.36",
  curl: "curl/8.7.1",
};

test("the table", () => {
  // The hint decides when there is one, whatever the User-Agent says.
  assert.equal(systemOf('"macOS"', UA.windows), "mac");
  assert.equal(systemOf('"Windows"', UA.mac), "windows");
  assert.equal(systemOf('"Linux"', UA.mac), "linux");
  assert.equal(systemOf('"Android"', UA.linux), "other");
  assert.equal(systemOf('"Chrome OS"', UA.linux), "other");
  assert.equal(systemOf('"Unknown"', UA.mac), "other");
  // Without a hint, the User-Agent, top to bottom.
  assert.equal(systemOf(null, UA.windows), "windows");
  assert.equal(systemOf(null, UA.iphone), "other");
  assert.equal(systemOf(null, UA.ipad), "other");
  assert.equal(systemOf(null, UA.android), "other", "Android names Linux, and is other");
  assert.equal(systemOf(null, UA.chromeos), "other", "ChromeOS names X11, and is other");
  assert.equal(systemOf(null, UA.mac), "mac");
  assert.equal(systemOf(null, UA.linux), "linux");
  assert.equal(systemOf(null, UA.x11), "linux");
  assert.equal(systemOf(null, UA.curl), "other");
  assert.equal(systemOf(null, null), "other");
  assert.equal(systemOf("", UA.mac), "mac", "an empty hint is no hint");

  const dl = "https://dl.tryglint.dev/download";
  // A link to a file says where it was clicked; the others go to a page of the site, which needs no
  // label.
  const rows: [Parameters<typeof downloadButton>, string, string][] = [
    [["mac", "en", "landing", "hero"], "Download for macOS", `${dl}/mac?from=hero`],
    [["mac", "en", "landing", "menu"], "Download for macOS", `${dl}/mac?from=menu`],
    [["mac", "ru", "other", "menu"], "Скачать для macOS", `${dl}/mac?from=menu`],
    [["windows", "en", "install", "install"], "Download for Windows", `${dl}/windows?from=install`],
    [["windows", "ru", "landing", "hero"], "Скачать для Windows", `${dl}/windows?from=hero`],
    [["linux", "en", "landing", "hero"], "Install on Linux", "#install-linux"],
    [["linux", "ru", "landing", "menu"], "Установить на Linux", "#install-linux"],
    [["linux", "en", "install", "install"], "Install on Linux", "#linux"],
    [["linux", "ru", "install", "menu"], "Установить на Linux", "#linux"],
    [["linux", "en", "other", "menu"], "Install on Linux", "/install/#linux"],
    [["linux", "ru", "other", "menu"], "Установить на Linux", "/ru/install/#linux"],
    [["other", "en", "landing", "hero"], "Download Glint", "/install/"],
    [["other", "ru", "landing", "menu"], "Скачать Glint", "/ru/install/"],
    [["other", "ru", "other", "menu"], "Скачать Glint", "/ru/install/"],
  ];
  for (const [args, label, href] of rows) {
    const button = downloadButton(...args);
    assert.equal(button.label, label, args.join(" "));
    assert.equal(button.href, href, args.join(" "));
    assert.equal(button.external, href.startsWith("https://"), args.join(" "));
  }

  const names = (system: Parameters<typeof otherSystems>[0]) =>
    otherSystems(system, "en", "landing").map((l) => `${l.label} ${l.href}`);
  assert.deepEqual(names("mac"), [`Windows ${dl}/windows?from=others`, "Linux #install-linux"]);
  assert.deepEqual(names("windows"), [`macOS ${dl}/mac?from=others`, "Linux #install-linux"]);
  assert.deepEqual(names("linux"), [`macOS ${dl}/mac?from=others`, `Windows ${dl}/windows?from=others`]);
  assert.deepEqual(names("other"), [`macOS ${dl}/mac?from=others`, `Windows ${dl}/windows?from=others`, "Linux #install-linux"]);
});

test("keys per system", () => {
  for (const system of ["windows", "linux"] as const) {
    assert.equal(keysFor("⇧⌘V shows it", system), "Ctrl+Shift+V shows it");
    assert.equal(keysFor("⌘K V beside", system), "Ctrl+K V beside");
    assert.equal(keysFor("and `⌥⌘B`.", system), "and `Ctrl+Alt+B`.");
    assert.equal(keysFor("⌘K ⌘T", system), "Ctrl+K Ctrl+T");
    assert.equal(keysFor("`⌘+` and `⌘−`", system), "`Ctrl++` and `Ctrl+−`");
    assert.equal(keysFor("`⌘`-click opens links", system), "`Ctrl`-click opens links");
    assert.equal(keysFor("⌃⌘Q", system), "Ctrl+Q", "⌃ and ⌘ are both Ctrl");
    assert.equal(keysFor("⌘⇧P", system), "Ctrl+Shift+P", "VS Code's order whatever the source's");
    assert.doesNotMatch(keysFor("⌘L ⇧⌘P ⇧⌘F ⌥⌘B ⌃Tab", system), /[⌘⇧⌥⌃]/u);
  }
  for (const system of ["mac", "other"] as const) {
    assert.equal(keysFor("⇧⌘V and ⌘K V", system), "⇧⌘V and ⌘K V", "macOS reads the notes as written");
  }
});
