// The pages of every language but English and Russian. Their serif is Merriweather without
// Cyrillic, which covers Spanish, French, Portuguese and Indonesian. Chinese, Hindi, Arabic and
// Bengali fall through it to the browser's own serif for their script, which `<html lang>` selects.
import type { LangParams } from "@/lib/route-lang";
import { headings } from "../../serif-en";

export default function OtherLayout({ children }: { children: React.ReactNode } & LangParams) {
  return <div className={`serif-scope ${headings.variable}`}>{children}</div>;
}
