import "../../../pages.css";

import { guideMeta, GuideRoute } from "@/components/routes/guide";

export function generateMetadata() {
  return guideMeta("ru", "/compare/cursor/");
}

export default function Page() {
  return <GuideRoute lang="ru" path="/compare/cursor/" />;
}
