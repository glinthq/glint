import "../../landing.css";

import { homeMeta, HomeRoute } from "@/components/routes/home";
import { routed } from "./routed";

const { generateMetadata, Page } = routed(homeMeta, HomeRoute);

export { generateMetadata };
export default Page;
