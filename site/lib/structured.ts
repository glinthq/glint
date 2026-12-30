// What a home page tells a search engine about Glint, as schema.org data.
import { ORIGIN, SITE_NAME, strings } from "./content.ts";
import { LANG_INFO } from "./langs.ts";
import { pagePath, type Lang } from "./os.ts";
import { versionOf, type Release } from "./release.ts";

const CONTEXT = { "@context": "https://schema.org" };

/** The site's name for Google's results, and the ones to fall back on, the best first. */
const WEBSITE = {
  "@type": "WebSite",
  name: SITE_NAME,
  alternateName: ["Glint", "Glint Editor", "tryglint.dev"],
  url: `${ORIGIN}/`,
};

/** The JSON for the page's `application/ld+json` script. It names no price and no licence:
 * neither has been announced. */
export function structuredData(lang: Lang, release: Release | null): string {
  const s = strings(lang);
  const version = versionOf(release);
  const software = {
    "@type": "SoftwareApplication",
    name: "Glint",
    description: s.description,
    url: ORIGIN + pagePath(lang, "/"),
    inLanguage: LANG_INFO[lang].tag,
    applicationCategory: "DeveloperApplication",
    operatingSystem: "macOS 11, Windows 10, Linux",
    ...(version ? { softwareVersion: version } : {}),
    releaseNotes: ORIGIN + pagePath(lang, "/changelog/"),
    installUrl: ORIGIN + pagePath(lang, "/install/"),
  };
  // Google takes one name for the whole domain, from the domain's own home page alone.
  const data = lang === "en" ? { ...CONTEXT, "@graph": [WEBSITE, software] } : { ...CONTEXT, ...software };
  // A "</script>" inside a string would end the element.
  return JSON.stringify(data).replaceAll("<", "\\u003c");
}
