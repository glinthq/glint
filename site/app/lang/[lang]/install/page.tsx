import "../../../pages.css";

import { installMeta, InstallRoute } from "@/components/routes/install";
import { routed } from "../routed";

const { generateMetadata, Page } = routed(installMeta, InstallRoute);

export { generateMetadata };
export default Page;
