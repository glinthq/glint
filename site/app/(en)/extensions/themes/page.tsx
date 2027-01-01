import "../../../fitting.css";

import { CatalogRoute, kindMeta } from "@/components/routes/catalog";

export function generateMetadata() {
  return kindMeta("en", "themes");
}

export default function Page() {
  return <CatalogRoute lang="en" kind="themes" />;
}
