import "../../pages.css";

import { guideMeta, GuideRoute } from "@/components/routes/guide";

export function generateMetadata() {
  return guideMeta("ru", "/claude-code-gui/");
}

export default function Page() {
  return <GuideRoute lang="ru" path="/claude-code-gui/" />;
}
