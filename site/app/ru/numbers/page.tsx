import "../../pages.css";
import { NumbersPage } from "@/components/pages";
import { Shell } from "@/components/shell";
import { strings } from "@/lib/content";
import { meta } from "@/lib/meta";
import { visit } from "@/lib/request";

export function generateMetadata() {
  const s = strings("ru");
  return meta("ru", "/numbers/", s.numbers_title, s.numbers_description);
}

export default async function Page() {
  const v = await visit("ru");
  return (
    <Shell lang="ru" system={v.system} look={v.look} where="other" path="/numbers/">
      <NumbersPage lang="ru" system={v.system} />
    </Shell>
  );
}
