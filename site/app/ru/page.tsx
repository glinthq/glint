import "../landing.css";

import { homeMeta, HomeRoute } from "@/components/routes/home";

export function generateMetadata() {
  return homeMeta("ru");
}

export default function Page() {
  return <HomeRoute lang="ru" />;
}
