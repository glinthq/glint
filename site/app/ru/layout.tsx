// The Russian pages: Merriweather with Cyrillic, which no other page loads.
import { headings } from "../serif-ru";

export default function RussianLayout({ children }: { children: React.ReactNode }) {
  return <div className={`serif-scope ${headings.variable}`}>{children}</div>;
}
