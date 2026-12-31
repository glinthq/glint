import "../../../pages.css";

import { changelogMeta, ChangelogRoute } from "@/components/routes/changelog";
import { routed } from "../routed";

const { generateMetadata, Page } = routed(changelogMeta, ChangelogRoute);

export { generateMetadata };
export default Page;
