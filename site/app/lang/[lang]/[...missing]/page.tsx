import "../../../pages.css";

import { missingMeta, MissingRoute } from "@/components/routes/missing";
import { routed } from "../routed";

const { generateMetadata, Page } = routed(missingMeta, MissingRoute);

export { generateMetadata };
export default Page;
