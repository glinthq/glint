// The root's 404 boundary: Next.js needs it to render a 404 into the HTML rather than only into its
// payload. Each language's own [...missing] page answers its paths, menu and footer included; this
// one answers whatever else reaches it, in the request's language, without a serif of its own, so
// that no page preloads a face it does not use. It carries no menu and no footer: Next.js puts this
// boundary's tree into the payload of every page, and with ten languages in the menu that copy
// alone weighed more than a kilobyte of each page.
import "./fallback.css";
import { NotFoundPage } from "@/components/pages";
import { visit } from "@/lib/request";

export default async function NotFound() {
  const v = await visit();
  return (
    <div className="fallback" data-look={v.look.look}>
      <NotFoundPage lang={v.lang} />
    </div>
  );
}
