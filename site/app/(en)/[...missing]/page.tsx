// Any other path of this language: its 404 page. The proxy, which knows the site's pages, has
// marked the request, and the server answers 404 (server.js). notFound() would leave the page
// out of the HTML: Next.js renders a not-found thrown by a page only on the client.
import "../../pages.css";
import { NotFoundPage } from "@/components/pages";
import { Shell } from "@/components/shell";
import { strings } from "@/lib/content";
import { visit } from "@/lib/request";

export function generateMetadata() {
  return { title: strings("en").nf_title, robots: { index: false } };
}

export default async function Missing() {
  const v = await visit("en");
  return (
    <Shell lang="en" system={v.system} look={v.look} where="other" path="/">
      <NotFoundPage lang="en" />
    </Shell>
  );
}
