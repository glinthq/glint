// /index.md and /ru/index.md: the landing page's text for agents, from the same strings and release
// as the page. macOS keys, absolute links.
import { DL, ORIGIN, REPOSITORY } from "./addresses.ts";
import { INSTALL_ON_LINUX, macChecksum, UNQUARANTINE } from "./commands.ts";
import { ACP_SOON, CARDS, LANGUAGE_FEATURES, LANGUAGES, NUMBERS, STATUS, strings, type Key } from "./content.ts";
import { pagePath, type Lang } from "./langs.ts";
import { frameComparison, openTime } from "./numbers.ts";
import { releaseValues, type Release } from "./release.ts";
import { file, MARKDOWN } from "./respond.ts";
import { release as latest } from "./sources.ts";
import { markdown, type Context } from "./strings.ts";

/** The answer of `lang`'s /index.md. */
export async function landingFile(lang: Lang): Promise<Response> {
  return file(landingMarkdown(lang, await latest()), MARKDOWN);
}

function landingMarkdown(lang: Lang, release: Release | null): string {
  const s = strings(lang);
  const ctx: Context = { lang, system: "mac", values: releaseValues(release) };
  const md = (key: Key) => markdown(s[key], ctx);
  /** The words of a link without the arrow the page draws after them. */
  const plainLink = (key: Key) => md(key).replace(/\s*[→←]$/u, "");
  const page = (path: string) => `${ORIGIN}${pagePath(lang, path)}`;
  const h2 = (a: Key, b: Key) => `## ${md(a)} ${md(b)}`;
  const out: string[] = [];
  const cards = (section: keyof typeof CARDS) => {
    for (const item of CARDS[section]) out.push(`### ${md(`${item}_title`)}`, "", md(`${item}_text`), "");
  };
  out.push(`# ${md("h1_line1")} ${md("h1_line2")}`, "", md("lede"), "");
  out.push(`[${md("nav_install")}](${page("/install/")}) · [${md("nav_changelog")}](${page("/changelog/")}) · [GitHub](${REPOSITORY})`, "");
  out.push(md("footer_license"), "");

  out.push(h2("work_lead", "work_lead2"), "", md("work_caption"), "");
  cards("work");
  out.push(h2("workspace_lead", "workspace_lead2"), "", md("workspace_caption"), "");
  cards("chats");
  out.push(h2("git_lead", "git_lead2"), "", md("git_caption"), "");
  cards("review");

  out.push(h2("agent_lead", "agent_lead2"), "");
  out.push("- Claude Code (`claude`)", "- OpenAI Codex (`codex`)", "- Cursor · Grok Build (macOS, Linux — `cursor-agent`, Windows — `agent.exe`)");
  out.push(`- ${md("f3_soon")}${ACP_SOON ? ` (${md("soon")})` : ""}`, "");
  out.push(`${md("f3_point1")} ${md("f3_point2")} ${md("f3_point3")} ${md("agent_caption")}`, "");
  cards("agents");

  out.push(h2("lsp_lead", "lsp_lead2"), "");
  for (const k of LANGUAGE_FEATURES) {
    out.push(`- **${md(`lsp_${k}`)}:** ${md(`lsp_${k}_text`)}`);
  }
  out.push("");
  out.push(md("lsp_caption"), "");
  out.push(`## ${md("stats_label")}`, "");
  const comparison = frameComparison(NUMBERS, lang, s);
  if (comparison) {
    out.push(`**${comparison.machine}** · ${comparison.text} [${plainLink("stats_how")}](${page("/numbers/")}#keystroke)`, "");
  }
  const open = openTime(NUMBERS.open_100_mb, lang);
  if (open) out.push(`- **${open}** ${md("stat1_text")} ([${plainLink("stats_how")}](${page("/numbers/")}#open-100-mb))`);
  out.push(`- **${md("stat3_value")}** ${md("stat3_text")} ([${plainLink("stats_counted")}](${page("/numbers/")}#languages))`);
  out.push(`- **${md("stat4_value")}** ${md("stat4_text")} ([${md("numbers_themes")}](${page("/numbers/")}#themes))`, "");
  out.push(`${md("langs_fig")}: ${LANGUAGES.highlighted.join(", ")}.`, "");

  out.push(h2("isl_lead", "isl_lead2"), "");
  out.push(`${md("pop_all")} \`⌘P\`, ${md("pop_actions")} \`⇧⌘P\`, ${md("pop_search")} \`⇧⌘F\`. ${md("isl_keys_mac")}`, "");
  out.push(md("popup_caption"), "");
  out.push(h2("keys_lead", "keys_lead2"), "");
  out.push(`1. ${md("keys_step1")}`, `2. ${md("keys_step2")} VS Code, Cursor, Zed, ${md("keys_jetbrains")}, Sublime Text.`, `3. ${md("keys_step3")}`, "");
  out.push(md("keys_caption"), "");
  out.push(h2("look_lead", "look_lead2"), "");
  out.push(md("look_caption"), "");
  out.push(h2("status_lead", "status_lead2"), "");
  for (const [a, b, , c] of STATUS) out.push(`- **${md(a)}** (${md(c)}): ${md(b)}`);
  out.push("");

  out.push(h2("install_lead", "install_lead2"), "");
  out.push("### macOS", "", `[${release?.mac?.file ?? "macOS"}](${DL}/download/mac)`, "", md("install_intro"), "");
  out.push(`1. ${md("install1")}`, `2. ${md("install2")}`, `3. ${md("install3")}`, "");
  out.push(md("install_terminal"), "", "```sh", UNQUARANTINE.text, "```", "");
  if (release?.mac?.sha256) {
    out.push(md("install_checksum"), "", "```sh", macChecksum(release.mac.file).text, "# " + release.mac.sha256, "```", "");
  }
  out.push("### Windows", "", `[${release?.windows?.file ?? "Windows"}](${DL}/download/windows)`, "", md("install_win_intro"), "");
  out.push(`1. ${md("install_win1")}`, `2. ${md("install_win2")}`, "");
  out.push("### Linux", "", `[${s.dl_archive}](${DL}/download/linux)`, "");
  if (release?.linux?.sha256) {
    out.push("SHA-256: " + release.linux.sha256, "", s.dl_compare, "",
      "```sh", "sha256sum " + release.linux.file, "```", "", s.dl_extract, "");
  }
  out.push(md("install_linux_intro"), "", "```sh", INSTALL_ON_LINUX.text, "```", "");
  out.push(md("install_linux_after"), "", md("install_after"), "");
  out.push(`[${plainLink("install_more")}](${page("/install/")})`, "");
  return out.join("\n");
}
