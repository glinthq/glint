import "../../pages.css";

import { guideMeta, GuideRoute } from "@/components/routes/guide";

export function generateMetadata() {
  return guideMeta("en", "/claude-code-gui/");
}

export default function Page() {
  return <GuideRoute lang="en" path="/claude-code-gui/" />;
}
