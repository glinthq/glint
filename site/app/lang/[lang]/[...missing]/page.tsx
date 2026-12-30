// Any other path of this language: its 404 page. The proxy, which knows the site's pages, has
// marked the request, and the server answers 404 (server.js). notFound() would leave the page
// out of the HTML: Next.js renders a not-found thrown by a page only on the client.
import "../../../pages.css";

import { langParam, type LangParams } from "@/lib/route-lang";

import { Missing, missingMeta } from "../missing";

export async function generateMetadata(props: LangParams) {
  return missingMeta((await langParam(props)) ?? "en");
}

export default async function Page(props: LangParams) {
  return <Missing lang={(await langParam(props)) ?? "en"} />;
}
