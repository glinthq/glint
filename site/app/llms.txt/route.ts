// The site for a language model: what Glint is, and where its text lives without the markup
// (llmstxt.org).
import { catalogTexts } from "@/lib/catalog";
import { ORIGIN, strings } from "@/lib/content";
import { LANG_INFO, LANGS } from "@/lib/langs";
import { pagePath, REPOSITORY } from "@/lib/os";

export const dynamic = "force-static";

export function GET() {
  const s = strings("en");
  const link = (name: string, path: string, about: string) => `- [${name}](${ORIGIN}${path}): ${about}`;
  const lines = [
    "# Glint",
    "",
    `> ${s.description}`,
    "",
    "## Pages",
    "",
    link(s.nav_features, "/index.md", "the front page as Markdown"),
    link(s.nav_install, "/install/", s.inst_description),
    link(s.nav_changelog, "/changelog/", s.notes_description),
    link(catalogTexts("en").nav, "/extensions/", catalogTexts("en").description),
    link(s.nav_numbers, "/numbers/", s.numbers_description),
    "",
    "## Source code",
    "",
    `- [GitHub](${REPOSITORY}): ${s.footer_license}`,
    "",
    "## Other languages",
    "",
    ...LANGS.filter((lang) => lang !== "en")
      .map((lang) => link(LANG_INFO[lang].name, pagePath(lang, "/index.md"), strings(lang).title)),
    "",
  ];
  return new Response(lines.join("\n"), {
    headers: { "Content-Type": "text/plain; charset=utf-8", "Cache-Control": "public, max-age=300" },
  });
}
