import "../../pages.css";

import { installMeta, InstallRoute } from "@/components/routes/install";

export function generateMetadata() {
  return installMeta("en");
}

export default function Page() {
  return <InstallRoute lang="en" />;
}
