// What an extension may do, said from its manifest in the words and the order of Glint itself
// (crates/glint-extensions/src/glint/permissions.rs). content/permissions.json has the words,
// English to Russian; infra/ci/test_repository.py holds them to Glint's.
import en from "../content/catalog.en.json" with { type: "json" };
import ru from "../content/catalog.ru.json" with { type: "json" };
import languageIds from "../content/language-ids.json" with { type: "json" };
import words from "../content/permissions.json" with { type: "json" };

import type { CatalogLang } from "./catalog.ts";
import type { System } from "./os.ts";
import { isObject, list, object, text, type Extension, type Json } from "./store.ts";

type Words = keyof typeof words;

type Target = { name: string; fill: (template: string) => string };
const target = (name: string, os: string, npmOs: string, cpu: string, arch: string, rust: string): Target => ({
  name,
  fill: (template) => Object.entries({ "npm-os": npmOs, "npm-cpu": cpu, os, arch, "rust-target": rust })
    .reduce((all, [key, value]) => all.replaceAll(`{${key}}`, value), template),
});
const TARGETS = {
  mac: target("macos-aarch64", "macos", "darwin", "arm64", "aarch64", "aarch64-apple-darwin"),
  windows: target("windows-x86_64", "windows", "win32", "x64", "x86_64", "x86_64-pc-windows-msvc"),
  linux: target("linux-x86_64", "linux", "linux", "x64", "x86_64", "x86_64-unknown-linux-gnu"),
};

/** The computer whose downloads are named: the usual one of the visitor's system. A browser does not say its processor. */
export function systemFor(system: Exclude<System, "other">): Target {
  return TARGETS[system];
}

/** Whether what is said depends on the computer. */
export function hasDownloads(extension: Extension): boolean {
  return Object.keys(object(extension.manifest.downloads)).length > 0;
}

// All that a manifest can hold (glint/manifest.rs). Anything else is something this page has no words for.
const MANIFEST = ["id", "name", "version", "publisher", "description", "license", "repository", "glint", "icon", "keywords",
  "standsInFor", "contributes", "downloads", "code", "permissions"];
const SAID = ["languageServers", "themes", "iconThemes", "grammars", "snippets", "tools", "formatters", "mcpServers", "views"];
/** They need code, and what code may do is said. */
const OF_CODE = ["commands", "configuration", "panels"];
const PANEL_ACCESS: Record<string, Words> = {
  chats: "Reads live chat titles, questions and activity in trusted projects",
  tasks: "Reads tasks and pull request status in trusted projects",
  reply: "Lets you answer chat questions from the panel",
  storage: "Keeps panel data on this device",
  notifications: "Shows panel notifications",
};
const TOOLS: Record<string, Words> = {
  prettier: "the formatter of JavaScript, TypeScript, CSS, JSON, Markdown and other files",
  biome: "the formatter and linter of JavaScript, TypeScript, JSON and CSS files",
  ruff: "the formatter and linter of Python files",
};
const REGISTRIES = {
  npm: { host: "registry.npmjs.org", checksum: "SHA-512" },
  github: { host: "github.com", checksum: "SHA-256" },
};

export function sentences(extension: Extension, system: Target, lang: CatalogLang): string[] {
  const { manifest, sizes } = extension;
  const out: string[] = [];
  let unknown = false;

  const say = (key: Words, values: Record<string, string> = {}) =>
    (lang === "ru" ? words[key] : key).replace(/\{(\w+)\}/g, (_, name: string) => values[name] ?? "");
  const strings = (value: unknown) => list(value).map(text).filter(Boolean);
  const and = (items: string[]) =>
    items.length < 2 ? items.join("") : say("{rest} and {last}", { rest: items.slice(0, -1).join(", "), last: items.at(-1)! });
  const languages = (ids: string[]) =>
    and([...new Set(ids.map((id) => (Object.hasOwn(languageIds, id) ? languageIds[id as keyof typeof languageIds] : id)))]);
  const size = (bytes: unknown) => {
    if (typeof bytes !== "number") return "";
    const large = bytes >= 1_000_000;
    const number = large ? (bytes / 1_000_000).toFixed(1) : String(Math.max(1, Math.ceil(bytes / 1000)));
    return ` (${say(large ? "{number} MB" : "{number} KB", { number: lang === "ru" ? number.replace(".", ",") : number })})`;
  };
  const runs = (what: string, role: string) =>
    out.push(say("Runs {what} as {role}, in trusted folders, with your user's rights", { what, role }));

  const contributes = object(manifest.contributes);
  const all = (name: string) => list(contributes[name]).map(object);
  const servers = all("languageServers");
  const formatters = all("formatters");
  const mcpServers = all("mcpServers");
  const serverRole = (server: Json) =>
    say("the language server of {languages} files", { languages: languages(strings(server.languages)) });
  const formatterRole = (formatter: Json) =>
    say("the formatter of {languages} files", { languages: languages(strings(formatter.languages)) });

  for (const [name, value] of Object.entries(object(manifest.downloads))) {
    const download = object(value);
    const byNpm = text(download.npm);
    const repository = text(download.github);
    if (!byNpm && !repository) {
      unknown = true;
      continue;
    }
    const from = byNpm ? REGISTRIES.npm : REGISTRIES.github;
    const asset = object(object(download.assets)[system.name]);
    const short = system.fill(byNpm).split("/").at(-1)!;
    const file = byNpm ? short : system.fill(text(asset.file));
    if (byNpm ? !object(download.integrity)[system.name] : !file) {
      out.push(say("Has no build of {name} for this system ({system})", { name: byNpm ? short : repository, system: system.name }));
      continue;
    }
    const version = text(download.version) || text(download.tag).replace(/^v/, "");
    out.push(say("Downloads {file} {version}{size} from {host}, {checksum} checked",
                 { ...from, file, version, size: size(object(sizes[name])[system.name]) }));
    const node = download.runsWith === "node";
    const it = say(node ? "it with Node.js" : "it");
    for (const server of servers) if (strings(server.hooks).includes("command")) runs(say("it"), serverRole(server));
    for (const server of servers) if (object(server.download).from === name) runs(it, serverRole(server));
    for (const tool of all("tools")) {
      const role = TOOLS[text(tool.id)];
      if (role && tool.download === name) runs(it, say(role));
    }
    for (const formatter of formatters) {
      if (object(formatter.program).download !== name) continue;
      const own = text(formatter.name);
      runs(node ? say("{name} with Node.js", { name: own }) : own, formatterRole(formatter));
    }
    for (const server of mcpServers) {
      if (object(server.local).from !== name) continue;
      const program = system.fill(text(byNpm ? download.program : asset.program)).split("/").at(-1)!.replace(/\.exe$/, "");
      out.push(say("Runs {program}, downloaded from {host} ({checksum} checked), as an MCP server for your agents, with your user's rights.",
                   { ...from, program }));
    }
  }

  for (const server of servers) {
    for (const program of list(server.programs).map(object)) {
      const [name, path, resolve] = [text(program.name), text(program.path), text(program.resolve)];
      const project = ["node", "python"].includes(text(program.project));
      if (name) runs(say(project ? "{name} from the project or PATH" : "{name} from PATH", { name }), serverRole(server));
      else if (path) runs(say("the project's {path}", { path }), serverRole(server));
      else if (resolve) {
        runs(say("the project's {path}, found from its {package} package,", { path: system.fill(resolve), package: text(program.from) }),
             serverRole(server));
      } else unknown = true;
    }
  }
  for (const formatter of formatters) {
    const program = object(formatter.program);
    const name = text(program.name);
    if (name) {
      const project = ["node", "python"].includes(text(program.project));
      runs(project ? say("{name} from the project or PATH", { name }) : name, formatterRole(formatter));
    } else if (!text(program.download)) unknown = true;
  }
  for (const server of mcpServers) {
    const [url, local] = [text(object(server.remote).url), object(server.local)];
    if (URL.canParse(url)) {
      out.push(say("Connects your agents to {host}", { host: new URL(url).hostname }));
      if (isObject(server.signIn)) {
        const token = text(object(server.signIn.token).label);
        if (server.signIn.oauth !== true) out.push(say("Signs in with a {token} kept in your keychain.", { token }));
        else if (!isObject(server.signIn.token)) out.push(say("Signs in through Glint (OAuth), once for every agent."));
        else out.push(say("Signs in through Glint (OAuth), once for every agent, or with a {token} kept in your keychain.", { token }));
      }
    } else if (text(local.npx)) {
      out.push(say("Runs {program} as an MCP server for your agents, with your user's rights. npm fetches the package and its dependencies.",
                   { program: `npx -y ${local.npx}` }));
    } else if (text(local.uvx)) {
      out.push(say("Runs {program} as an MCP server for your agents, with your user's rights. uv fetches the package and its dependencies.",
                   { program: `uvx ${local.uvx}` }));
    } else if (!text(local.from)) unknown = true;
  }
  const code = manifest.code !== undefined;
  const permissions = object(manifest.permissions);
  if (code) {
    out.push(say("Runs code in Glint's sandbox"));
    for (const program of strings(permissions.programs)) out.push(say("May run {program}", { program }));
    if (strings(permissions.files).includes("project")) out.push(say("May read the project's files"));
    for (const panel of all("panels")) {
      const localized = lang === "ru" ? text(object(object(panel.l10n).ru).title) : "";
      out.push(say("Adds the {name} panel", { name: localized || text(panel.title) }));
      for (const right of list(panel.access)) {
        const name = text(right);
        if (Object.hasOwn(PANEL_ACCESS, name)) out.push(say(PANEL_ACCESS[name]));
        else unknown = true;
      }
    }
  }
  // The ending when a pattern is one ("*.excalidraw"), else the pattern: glint/permissions.rs, files_of.
  const files = new Map<string, boolean>();
  for (const view of all("views")) {
    for (const name of strings(view.files)) {
      const pattern = /^\*\.[^*?]*$/.test(name) ? name.slice(1) : name;
      files.set(pattern, view.edits === true || files.get(pattern) === true);
    }
  }
  for (const [pattern, edits] of files) {
    out.push(say(edits ? "Shows and changes {files} files in a view of its own" : "Shows {files} files in a view of its own", { files: pattern }));
  }
  const labels = (name: string) => all(name).map((it) => text(it.label) || text(it.id)).join(", ");
  if (all("themes").length) out.push(say("Color themes: {names}", { names: labels("themes") }));
  if (all("iconThemes").length) out.push(say("File icon themes: {names}", { names: labels("iconThemes") }));
  const grammars = all("grammars").filter((it) => text(it.language)).map((it) => text(it.label));
  if (grammars.length) out.push(say("Syntax highlighting for {languages}", { languages: and(grammars) }));
  if (all("snippets").length) {
    const ids = all("snippets").map((it) => text(it.language));
    out.push(ids.every(Boolean) ? say("Snippets for {languages}", { languages: languages(ids) }) : say("Snippets"));
  }

  unknown ||= Object.keys(manifest).some((name) => !MANIFEST.includes(name))
    || Object.keys(contributes).some((name) => !SAID.includes(name) && !(code && OF_CODE.includes(name)))
    || Object.keys(permissions).some((name) => !["programs", "files"].includes(name))
    || strings(permissions.files).some((name) => name !== "project")
    || all("tools").some((tool) => !Object.hasOwn(TOOLS, text(tool.id)));
  if (unknown) out.push((lang === "ru" ? ru : en).may_more);
  return out;
}
