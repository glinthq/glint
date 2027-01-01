import "../../../fitting.css";

import { CatalogRoute, kindMeta } from "@/components/routes/catalog";

export function generateMetadata() {
  return kindMeta("ru", "themes");
}

export default function Page() {
  return <CatalogRoute lang="ru" kind="themes" />;
}
