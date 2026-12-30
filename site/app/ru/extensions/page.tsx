import "../../catalog.css";
import "../../themes.css";
import { catalogMeta, CatalogRoute } from "@/components/catalog-route";

export function generateMetadata() {
  return catalogMeta("ru");
}

export default function Page() {
  return <CatalogRoute lang="ru" />;
}
