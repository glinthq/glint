import "../../pages.css";

import { numbersMeta, NumbersRoute } from "@/components/routes/numbers";

export function generateMetadata() {
  return numbersMeta("ru");
}

export default function Page() {
  return <NumbersRoute lang="ru" />;
}
