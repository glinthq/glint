import "../../pages.css";

import { changelogMeta, ChangelogRoute } from "@/components/routes/changelog";

export function generateMetadata() {
  return changelogMeta("ru");
}

export default function Page() {
  return <ChangelogRoute lang="ru" />;
}
