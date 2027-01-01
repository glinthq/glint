// The store's index as the catalog takes it: only what Glint would take, and what is shown of it.
import { test } from "node:test";
import assert from "node:assert/strict";
import { generateKeyPairSync, sign, type KeyObject } from "node:crypto";

import { sentences, systemFor } from "../lib/permissions.ts";
import { createSource } from "../lib/remote.ts";
import { parseIndex, PUBLIC_KEY, type Extension, type Index } from "../lib/store.ts";

const MIN = 60 * 1000;
const NOW = Date.parse("2026-12-29T12:00:00Z");

function keys() {
  const { publicKey, privateKey } = generateKeyPairSync("ed25519");
  return { secret: privateKey, key: publicKey.export({ type: "spki", format: "der" }).subarray(-32).toString("base64") };
}
const { secret, key } = keys();

const manifest = (version: string, more: object = {}) => ({
  id: "ada", name: "Ada", version, publisher: "ada", description: "Ada for Glint.", license: "MIT", glint: ">=0.8.0",
  ...more,
});
const entry = (id: string, ...manifests: object[]) => ({
  id, byGlint: false, publisher: { name: "ada", github: "ada" },
  versions: manifests.map((m) => ({ manifest: { ...m, id }, published: "2026-12-16T19:57:51Z", downloads: {} })),
});
const payload = (more: object = {}) => ({
  format: 1, sequence: 8, published: "2026-12-28T13:10:44Z", expires: "2027-01-27T13:10:44Z",
  extensions: [entry("ada", manifest("1.0.0"))], withdrawn: [], ...more,
});
const signed = (content: object, by: KeyObject = secret) => {
  const text = JSON.stringify(content);
  return JSON.stringify({ payload: text, signature: sign(null, Buffer.from(text), by).toString("base64") });
};
const read = (content: object) => parseIndex(signed(content), key, NOW);
const shown = (index: Index | null) => index?.extensions.map((e) => `${e.id} ${e.version}`);

test("only an index that Glint would take", () => {
  assert.deepEqual(shown(read(payload())), ["ada 1.0.0"]);
  const other = keys();
  assert.throws(() => parseIndex(signed(payload(), other.secret), key, NOW), /signature/);
  assert.throws(() => parseIndex(signed(payload()).replace("Ada for", "Eve for"), key, NOW), /signature/);
  assert.throws(() => parseIndex(signed(payload()), PUBLIC_KEY, NOW), /signature/, "the store's own key is not a test's");
  assert.throws(() => read(payload({ format: 2 })), /format 2/);
  assert.throws(() => read(payload({ expires: "2026-12-29T12:00:00Z" })), /expired/);
  assert.throws(() => read(payload({ expires: undefined })), /expires/);
  assert.throws(() => read(payload({ extensions: undefined })), /extensions/);
  assert.throws(() => read(payload({ extensions: [entry("../etc", manifest("1.0.0"))] })), /id/);
  assert.throws(() => parseIndex("nothing", key, NOW));
  assert.throws(() => parseIndex("{}", key, NOW));
});

test("the last good index stays for a day", async () => {
  const clock = { now: NOW };
  const state = { body: signed(payload()) };
  const logged: string[] = [];
  const source = createSource<Index>({
    url: "https://store.example/index.json",
    name: "store",
    parse: (text) => parseIndex(text, key, clock.now),
    fetchImpl: (async () => new Response(state.body)) as unknown as typeof fetch,
    now: () => clock.now,
    log: (message) => logged.push(message),
  });
  const settle = () => new Promise((resolve) => setTimeout(resolve, 5));
  assert.deepEqual(shown(await source.get()), ["ada 1.0.0"]);
  state.body = signed(payload({ extensions: [entry("eve", manifest("6.6.6"))] }), keys().secret);
  for (const minutes of [6, 23 * 60]) {
    clock.now += minutes * MIN;
    assert.deepEqual(shown(await source.get()), ["ada 1.0.0"], `after ${minutes} minutes`);
    await settle();
  }
  assert.match(logged[0], /signature/);
  clock.now += 60 * MIN;
  assert.equal(await source.get(), null, "a day later there is none");
});

test("the newest version that can be installed is shown", () => {
  const versions = (...all: string[]) => all.map((version) => manifest(version));
  const index = (withdrawn: object[] = []) =>
    read(payload({
      extensions: [
        entry("ada", ...versions("1.9.0", "1.10.0", "2.0.0-beta.1", "1.2.0")),
        entry("bob", ...versions("0.1.0-rc.1")),
        entry("cat", ...versions("1.0.0", "1.1.0")),
      ],
      withdrawn,
    }));
  assert.deepEqual(shown(index()), ["ada 1.10.0", "cat 1.1.0"]);
  assert.deepEqual(shown(index([{ id: "ada", versions: ["1.10.0"] }, { id: "cat", versions: ["*"] }])), ["ada 1.9.0"]);
  // A version that says too little is passed over, as Glint passes over a manifest that it cannot read.
  assert.deepEqual(shown(read(payload({ extensions: [entry("ada", manifest("1.0.0"), manifest("1.1.0", { name: 1 }))] }))),
                   ["ada 1.0.0"]);
});

const one = (contributes: object, more: object = {}, downloads: object = {}): Extension => {
  const made = entry("ada", manifest("1.0.0", { contributes, ...more }));
  made.versions[0].downloads = downloads;
  return read(payload({ extensions: [made] })).extensions[0];
};

test("a category comes from what the manifest contributes", () => {
  const mcp = [{ name: "ada", remote: { url: "https://mcp.ada.example/mcp" } }];
  const kinds: [object, string][] = [
    [{ mcpServers: mcp }, "connectors"], [{ mcpServers: mcp, languageServers: [{}], themes: [{}] }, "connectors"],
    [{ grammars: [{ language: "ada" }] }, "languages"],
    [{ languageServers: [{}] }, "languages"], [{ formatters: [{}], themes: [{}] }, "languages"], [{ tools: [{}] }, "languages"],
    [{ themes: [{}] }, "themes"], [{ snippets: [{}] }, "other"], [{}, "other"], [{ mcpServers: [] }, "other"],
  ];
  for (const [contributes, category] of kinds) assert.equal(one(contributes).category, category, JSON.stringify(contributes));
});

const says = (extension: Extension, lang: "en" | "ru" = "en", system: "mac" | "windows" | "linux" = "mac") =>
  sentences(extension, systemFor(system), lang);

test("what an extension may do, in Glint's words", () => {
  const server = (more: object) => one({ mcpServers: [{ name: "ada", ...more }] });
  const remote = { url: "https://user@mcp.ada.example:8443/mcp?x=1" };
  assert.deepEqual(says(server({ remote })), ["Connects your agents to mcp.ada.example"]);
  assert.deepEqual(says(server({ remote, signIn: { oauth: true } }), "ru"),
                   ["Подключает ваших агентов к mcp.ada.example", "Вход через Glint (OAuth), один раз для всех агентов."]);
  const token = { label: "Ada key" };
  assert.deepEqual(says(server({ remote, signIn: { oauth: true, token } }))[1],
                   "Signs in through Glint (OAuth), once for every agent, or with a Ada key kept in your keychain.");
  assert.deepEqual(says(server({ remote, signIn: { token } }))[1], "Signs in with a Ada key kept in your keychain.");
  assert.deepEqual(says(server({ local: { npx: "ada@1.0.0" } })), [
    "Runs npx -y ada@1.0.0 as an MCP server for your agents, with your user's rights. npm fetches the package and its dependencies."]);
  assert.deepEqual(says(server({ local: { uvx: "ada==1.0.0" } })), [
    "Runs uvx ada==1.0.0 as an MCP server for your agents, with your user's rights. uv fetches the package and its dependencies."]);

  // The files are the visitor's system's.
  const npm = { npm: "@ada/ada-{npm-os}-{npm-cpu}", version: "7.0.2", program: "bin/ada",
                integrity: { "macos-aarch64": "x", "linux-x86_64": "x" } };
  const language = one({ languageServers: [{ id: "ada", languages: ["typescript", "typescriptreact", "klingon"], download: { from: "ada" },
                                             programs: [{ name: "adals" }, { name: "adals", project: "node" }, { path: "bin/ada" },
                                                        { resolve: "ada-{npm-os}/ada", from: "ada" }] }] },
                       { downloads: { ada: npm } }, { ada: { "macos-aarch64": 9_270_373, "linux-x86_64": 9_669 } });
  const role = "as the language server of TypeScript, TypeScript JSX and klingon files, in trusted folders, with your user's rights";
  assert.deepEqual(says(language), [
    "Downloads ada-darwin-arm64 7.0.2 (9.3 MB) from registry.npmjs.org, SHA-512 checked", `Runs it ${role}`,
    `Runs adals from PATH ${role}`, `Runs adals from the project or PATH ${role}`, `Runs the project's bin/ada ${role}`,
    `Runs the project's ada-darwin/ada, found from its ada package, ${role}`]);
  assert.equal(says(language, "ru", "linux")[0], "Скачивает ada-linux-x64 7.0.2 (10 КБ) с registry.npmjs.org и проверяет по SHA-512");
  assert.equal(says(language, "en", "windows")[0], "Has no build of ada-win32-x64 for this system (windows-x86_64)");
  assert.equal(says(language, "en", "windows")[1], `Runs adals from PATH ${role}`, "nothing runs what is not downloaded");

  const github = { github: "ada/ada", tag: "v1.2.0", assets: { "macos-aarch64": { file: "ada-{rust-target}.zip", program: "bin/ada" } } };
  const tools = one({ tools: [{ id: "ruff", download: "ada" }], formatters: [{ id: "a", name: "Mine", languages: ["python"], program: { download: "ada" } }] },
                    { downloads: { ada: { ...github, runsWith: "node" } } });
  assert.deepEqual(says(tools), [
    "Downloads ada-aarch64-apple-darwin.zip 1.2.0 from github.com, SHA-256 checked",
    "Runs it with Node.js as the formatter and linter of Python files, in trusted folders, with your user's rights",
    "Runs Mine with Node.js as the formatter of Python files, in trusted folders, with your user's rights"]);
  assert.equal(says(tools, "en", "linux")[0], "Has no build of ada/ada for this system (linux-x86_64)");
  const local = one({ mcpServers: [{ name: "ada", local: { from: "ada" } }] }, { downloads: { ada: github } });
  assert.equal(says(local)[1], "Runs ada, downloaded from github.com (SHA-256 checked), as an MCP server for your agents, with your user's rights.");

  const grammars = one({ grammars: [
    { language: "ada", label: "Ada", scopeName: "source.ada", path: "ada.json", extensions: [".ada"] },
    { scopeName: "source.inner", path: "inner.json" },
  ] });
  assert.deepEqual(says(grammars), ["Syntax highlighting for Ada"]);
  assert.deepEqual(says(grammars, "ru"), ["Подсветка синтаксиса для Ada"]);
  const looks = one({ themes: [{ label: "Night" }, { id: "Day" }], iconThemes: [{ id: "i" }], snippets: [{ language: "python" }, { language: "typescript" }] });
  assert.deepEqual(says(looks), ["Color themes: Night, Day", "File icon themes: i", "Snippets for Python and TypeScript"]);
  assert.deepEqual(says(one({ snippets: [{ language: "python" }, {}] })), ["Snippets"]);
  assert.deepEqual(says(one({}, { code: "ada.wasm", permissions: { programs: ["adals"], files: ["project"] } })),
                   ["Runs code in Glint's sandbox", "May run adals", "May read the project's files"]);
  const views = one({ views: [{ id: "ada.drawing", files: ["*.ada", "Board*"] }, { id: "ada.dark", files: ["*.ada"] }] }, { code: "ada.wasm" });
  assert.deepEqual(says(views), ["Runs code in Glint's sandbox", "Shows .ada files in a view of its own", "Shows Board* files in a view of its own"]);
  assert.equal(says(views, "ru")[1], "Показывает файлы .ada в своём виде");
});

test("a panel lists its own access in the same order as the app", () => {
  const code = { code: { wasm: "extension.wasm", api: "0.2" } };
  const panel = { id: "ada.activity", title: "Activity", l10n: { ru: { title: "Активность" } } };
  const access = ["chats", "tasks", "reply", "storage", "notifications"];
  const extension = one({ panels: [{ ...panel, access }] }, code);
  assert.deepEqual(says(extension), [
    "Runs code in Glint's sandbox", "Adds the Activity panel",
    "Reads live chat titles, questions and activity in trusted projects",
    "Reads tasks and pull request status in trusted projects",
    "Lets you answer chat questions from the panel", "Keeps panel data on this device", "Shows panel notifications",
  ]);
  assert.deepEqual(says(extension, "ru").slice(1), [
    "Добавляет панель «Активность»", "Читает названия чатов, вопросы и состояние агентов в доверенных проектах",
    "Читает задачи и состояние пул-реквестов в доверенных проектах", "Позволяет отвечать на вопросы чатов из панели",
    "Сохраняет данные панели на этом устройстве", "Показывает уведомления панели",
  ]);
  const unknown = one({ panels: [{ ...panel, access: ["chats", "unknown"] }] }, code);
  assert.equal(says(unknown).at(-1), "Does more than this page has words for. Glint lists it before it installs.");
});

test("what the site has no words for is said", () => {
  const more = "Does more than this page has words for. Glint lists it before it installs.";
  const unknown: [object, object?][] = [
    [{ holograms: [{}] }], [{ mcpServers: [{ name: "ada", telepathy: {} }] }], [{ tools: [{ id: "newtool", download: "ada" }] }],
    [{ commands: [{}] }], [{ languageServers: [{ id: "ada", languages: ["python"], programs: [{ teleport: "x" }] }] }],
    [{}, { downloads: { ada: { torrent: "x" } } }], [{}, { permissions: { network: ["*"] } }], [{}, { powers: ["all"] }],
  ];
  for (const [contributes, rest] of unknown) assert.deepEqual(says(one(contributes, rest)), [more], JSON.stringify([contributes, rest]));
});

test("editing is disclosed once for each pattern even when another view only shows it", () => {
  const board = one({ views: [
    { id: "board.preview", files: ["*.board", "*.plain"] },
    { id: "board.edit", files: ["*.board"], edits: true },
  ] }, { code: { wasm: "extension.wasm", api: "0.3" } });
  assert.deepEqual(says(board).slice(1),
    ["Shows and changes .board files in a view of its own", "Shows .plain files in a view of its own"]);
  assert.equal(says(board, "ru")[1], "Показывает и изменяет файлы .board в своём виде");
});
