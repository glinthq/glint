// Every page in each of its languages, with its hreflang alternates, and every kind and extension of
// the store, whose pages answer while the store's index is there.
import { ORIGIN } from "@/lib/addresses";
import { CATALOG, CORE, GUIDE_PATHS, kindsIn, langsOf } from "@/lib/guides";
import { LANG_INFO, pagePath } from "@/lib/langs";
import { file } from "@/lib/respond";
import { store } from "@/lib/sources";

export const dynamic = "force-dynamic";

export async function GET() {
  const index = await store();
  const catalog = index ? [CATALOG, ...[...kindsIn(index), ...index.extensions.map(({ id }) => id)].map((name) => `${CATALOG}${name}/`)] : [];
  const urls = [...CORE, ...GUIDE_PATHS, ...catalog].flatMap((path) => {
    const langs = langsOf(path);
    const alternates =
      langs.map((lang) => `<xhtml:link rel="alternate" hreflang="${LANG_INFO[lang].tag}" href="${ORIGIN}${pagePath(lang, path)}"/>`).join("") +
      `<xhtml:link rel="alternate" hreflang="x-default" href="${ORIGIN}${path}"/>`;
    return langs.map((lang) => `<url><loc>${ORIGIN}${pagePath(lang, path)}</loc>${alternates}</url>`);
  });
  return file(
    '<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9" ' +
      `xmlns:xhtml="http://www.w3.org/1999/xhtml">${urls.join("")}</urlset>\n`,
    "application/xml",
  );
}
