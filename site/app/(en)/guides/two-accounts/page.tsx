import "../../../pages.css";

import { guideMeta, GuideRoute } from "@/components/routes/guide";

export function generateMetadata() {
  return guideMeta("en", "/guides/two-accounts/");
}

export default function Page() {
  return <GuideRoute lang="en" path="/guides/two-accounts/" />;
}
