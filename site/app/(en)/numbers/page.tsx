import "../../pages.css";

import { numbersMeta, NumbersRoute } from "@/components/routes/numbers";

export function generateMetadata() {
  return numbersMeta("en");
}

export default function Page() {
  return <NumbersRoute lang="en" />;
}
