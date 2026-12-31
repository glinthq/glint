import "../../../pages.css";

import { guideMeta, GuideRoute } from "@/components/routes/guide";

export function generateMetadata() {
  return guideMeta("en", "/compare/conductor/");
}

export default function Page() {
  return <GuideRoute lang="en" path="/compare/conductor/" />;
}
