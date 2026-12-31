import "../../pages.css";

import { missingMeta, MissingRoute } from "@/components/routes/missing";

export function generateMetadata() {
  return missingMeta("en");
}

export default function Page() {
  return <MissingRoute lang="en" />;
}
