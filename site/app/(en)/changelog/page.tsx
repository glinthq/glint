import "../../pages.css";

import { changelogMeta, ChangelogRoute } from "@/components/routes/changelog";

export function generateMetadata() {
  return changelogMeta("en");
}

export default function Page() {
  return <ChangelogRoute lang="en" />;
}
