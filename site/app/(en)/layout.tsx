// The English pages: Merriweather without Cyrillic.
import { headings } from "../serif-en";

export default function EnglishLayout({ children }: { children: React.ReactNode }) {
  return <div className={`serif-scope ${headings.variable}`}>{children}</div>;
}
