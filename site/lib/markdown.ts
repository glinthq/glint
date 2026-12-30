// /index.md and /ru/index.md: the landing page's text for agents, from the same strings and release
// as the page. macOS keys, absolute links.
import { ACP_SOON, CARDS, LANGUAGES, NUMBERS, ORIGIN, strings, type Key } from "./content.ts";
import { frameComparison, openTime } from "./numbers.ts";
import { DL, pagePath, REPOSITORY, type Lang } from "./os.ts";
import { versionOf, type Release } from "./release.ts";
import { markdown, type Context } from "./strings.ts";

export function landingMarkdown(lang: Lang, release: Release | null): string {
  const s = strings(lang);
  const version = versionOf(release);
  const ctx: Context = {
    lang,
    system: "mac",
    values: {
      ...(version ? { version } : {}),
      ...(release?.mac ? { dmg_name: release.mac.file } : {}),
      ...(release?.windows ? { windows_name: release.windows.file } : {}),
      ...(release?.linux ? { linux_name: release.linux.file } : {}),
    },
  };
  const md = (key: Key) => markdown(s[key], ctx);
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
  for (const k of ["completion", "hover", "references", "rename", "quick_fix"] as const) {
    out.push(`- **${md(`lsp_${k}`)}:** ${md(`lsp_${k}_text`)}`);
  }
  out.push("");
  out.push(md("lsp_caption"), "");
  out.push(`## ${md("stats_label")}`, "");
  const comparison = frameComparison(NUMBERS, lang, s);
  if (comparison) {
    out.push(`**${comparison.machine}** · ${comparison.text} [${md("stats_how").replace(/\s*[→←]$/u, "")}](${page("/numbers/")}#keystroke)`, "");
  }
  const open = openTime(NUMBERS.open_100_mb, lang);
  if (open) out.push(`- **${open}** ${md("stat1_text")} ([${md("stats_how").replace(/\s*[→←]$/u, "")}](${page("/numbers/")}#open-100-mb))`);
  out.push(`- **${md("stat3_value")}** ${md("stat3_text")} ([${md("stats_counted").replace(/\s*[→←]$/u, "")}](${page("/numbers/")}#languages))`);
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
  const cells: [Key, Key, Key][] = [
    ["status_mac", "status_mac_text", "state_works"],
    ["status_windows", "status_windows_text", "state_works"],
    ["status_linux", "status_linux_text", "state_works"],
    ["status_media", "status_media_text", "state_mac"],
    ["status_debugger", "status_debugger_text", "state_not_yet"],
    ["status_ssh", "status_ssh_text", "state_not_yet"],
    ["status_language", "status_language_text", "state_languages"],
    ["status_signed", "status_signed_text", "state_not_yet"],
  ];
  for (const [a, b, c] of cells) out.push(`- **${md(a)}** (${md(c)}): ${md(b)}`);
  out.push("");

  out.push(h2("install_lead", "install_lead2"), "");
  out.push("### macOS", "", `[${release?.mac?.file ?? "macOS"}](${DL}/download/mac)`, "", md("install_intro"), "");
  out.push(`1. ${md("install1")}`, `2. ${md("install2")}`, `3. ${md("install3")}`, "");
  out.push(md("install_terminal"), "", "```sh", "xattr -dr com.apple.quarantine /Applications/Glint.app", "```", "");
  if (release?.mac?.sha256) {
    out.push(md("install_checksum"), "", "```sh", `shasum -a 256 ~/Downloads/${release.mac.file}`, "# " + release.mac.sha256, "```", "");
  }
  out.push("### Windows", "", `[${release?.windows?.file ?? "Windows"}](${DL}/download/windows)`, "", md("install_win_intro"), "");
  out.push(`1. ${md("install_win1")}`, `2. ${md("install_win2")}`, "");
  out.push("### Linux", "", `[${s.dl_archive}](${DL}/download/linux)`, "");
  if (release?.linux?.sha256) {
    out.push("SHA-256: " + release.linux.sha256, "", s.dl_compare, "",
      "```sh", "sha256sum " + release.linux.file, "```", "", s.dl_extract, "");
  }
  out.push(md("install_linux_intro"), "", "```sh", "curl -fsSL https://tryglint.dev/install.sh | sh", "```", "");
  out.push(md("install_linux_after"), "", md("install_after"), "");
  out.push(`[${md("install_more").replace(/\s*[→←]$/u, "")}](${page("/install/")})`, "");
  return out.join("\n");
}
