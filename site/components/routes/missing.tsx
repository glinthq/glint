// A language's 404 page, for any path that is none of the site's. The proxy, which knows the site's
// pages, has marked the request, and the server answers 404 (server.js). notFound() would leave the
// page out of the HTML: Next.js renders a not-found thrown by a page only on the client.
import { NotFoundPage } from "@/components/pages";
import { Shell } from "@/components/shell";
import { strings } from "@/lib/content";
import type { Lang } from "@/lib/langs";
import { visit } from "@/lib/request";

export function missingMeta(lang: Lang) {
  return { title: strings(lang).nf_title, robots: { index: false } };
}

export async function MissingRoute({ lang }: { lang: Lang }) {
  const { system, look } = await visit(lang);
  return (
    <Shell lang={lang} system={system} look={look} where="other" path="/">
      <NotFoundPage lang={lang} />
    </Shell>
  );
}
