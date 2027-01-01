import "../../../catalog.css";

import { CatalogRoute, kindMeta } from "@/components/routes/catalog";

export function generateMetadata() {
  return kindMeta("ru", "languages");
}

export default function Page() {
  return <CatalogRoute lang="ru" kind="languages" />;
}
