import "../../../catalog.css";

import { CatalogRoute, kindMeta } from "@/components/routes/catalog";

export function generateMetadata() {
  return kindMeta("en", "languages");
}

export default function Page() {
  return <CatalogRoute lang="en" kind="languages" />;
}
