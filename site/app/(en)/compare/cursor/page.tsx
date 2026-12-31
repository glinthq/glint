import "../../../pages.css";

import { guideMeta, GuideRoute } from "@/components/routes/guide";

export function generateMetadata() {
  return guideMeta("en", "/compare/cursor/");
}

export default function Page() {
  return <GuideRoute lang="en" path="/compare/cursor/" />;
}
