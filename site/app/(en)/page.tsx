import "../landing.css";

import { homeMeta, HomeRoute } from "@/components/routes/home";

export function generateMetadata() {
  return homeMeta("en");
}

export default function Page() {
  return <HomeRoute lang="en" />;
}
