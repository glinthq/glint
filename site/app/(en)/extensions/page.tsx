import "../../catalog.css";
import "../../themes.css";
import { catalogMeta, CatalogRoute } from "@/components/catalog-route";

export function generateMetadata() {
  return catalogMeta("en");
}

export default function Page() {
  return <CatalogRoute lang="en" />;
}
