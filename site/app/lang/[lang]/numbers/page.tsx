import "../../../pages.css";

import { numbersMeta, NumbersRoute } from "@/components/routes/numbers";
import { routed } from "../routed";

const { generateMetadata, Page } = routed(numbersMeta, NumbersRoute);

export { generateMetadata };
export default Page;
