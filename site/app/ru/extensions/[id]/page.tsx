import "../../../extension.css";
import { CatalogRoute, extensionMeta } from "@/components/routes/catalog";

type Props = { params: Promise<{ id: string }> };

export async function generateMetadata({ params }: Props) {
  return extensionMeta("ru", (await params).id);
}

export default async function Page({ params }: Props) {
  return <CatalogRoute lang="ru" id={(await params).id} />;
}
