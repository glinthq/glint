import "../../../catalog.css";

import { CatalogRoute, kindMeta } from "@/components/routes/catalog";

export function generateMetadata() {
  return kindMeta("en", "connectors");
}

export default function Page() {
  return <CatalogRoute lang="en" kind="connectors" />;
}
