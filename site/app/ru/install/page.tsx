import "../../pages.css";

import { installMeta, InstallRoute } from "@/components/routes/install";

export function generateMetadata() {
  return installMeta("ru");
}

export default function Page() {
  return <InstallRoute lang="ru" />;
}
