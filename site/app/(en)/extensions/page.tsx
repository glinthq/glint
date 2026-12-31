import "../../catalog.css";
import "../../themes.css";

import { catalogMeta, CatalogRoute } from "@/components/routes/catalog";

export function generateMetadata() {
  return catalogMeta("en");
}

export default function Page() {
  return <CatalogRoute lang="en" />;
}
