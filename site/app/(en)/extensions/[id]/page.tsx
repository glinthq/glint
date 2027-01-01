import "../../../extension.css";
import { CatalogRoute, extensionMeta } from "@/components/routes/catalog";

type Props = { params: Promise<{ id: string }> };

export async function generateMetadata({ params }: Props) {
  return extensionMeta("en", (await params).id);
}

export default async function Page({ params }: Props) {
  return <CatalogRoute lang="en" id={(await params).id} />;
}
