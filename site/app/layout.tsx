import type { Metadata } from "next";

import { mono, sans } from "./fonts";
import { ORIGIN } from "@/lib/addresses";
import { ANALYTICS_TOKEN, STATS_WEBSITE } from "@/lib/content";
import { CATALOG } from "@/lib/guides";
import { LANG_INFO, pathInLang } from "@/lib/langs";
import { icons } from "@/lib/meta";
import { visit } from "@/lib/request";
import { statsOf } from "@/lib/stats";

// The favicon is the cookie's accent's on every page, 404 included.
export async function generateMetadata(): Promise<Metadata> {
  const { look } = await visit();
  return { metadataBase: new URL(ORIGIN), icons: icons(look.accent) };
}

export default async function RootLayout({ children }: Readonly<{ children: React.ReactNode }>) {
  const { lang, path, nonce } = await visit();
  // Umami's tracker, from this origin, when the stats are on.
  const stats = statsOf(STATS_WEBSITE, process.env);
  return (
    <html lang={LANG_INFO[lang].tag} dir={LANG_INFO[lang].dir} className={`${mono.variable} ${sans.variable}`}>
      <body>
        {children}
        {stats ? (
          <script
            defer
            src="/a/s.js"
            data-website-id={stats.website}
            data-host-url="/a"
            // What is typed in the catalog's search goes along to another kind in the address, and to no statistic.
            data-exclude-search={pathInLang(path).startsWith(CATALOG) ? "true" : undefined}
            nonce={nonce}
            suppressHydrationWarning
          />
        ) : null}
        {ANALYTICS_TOKEN ? (
          <script
            defer
            src="https://static.cloudflareinsights.com/beacon.min.js"
            data-cf-beacon={`{"token": "${ANALYTICS_TOKEN}"}`}
            nonce={nonce}
            suppressHydrationWarning
          />
        ) : null}
      </body>
    </html>
  );
}
