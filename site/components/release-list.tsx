import { byArea, renderBlocks, renderInline, type Entry } from "@/lib/changelog";
import type { System } from "@/lib/os";
import { Lead, Sub } from "./parts";
import { cardVariants } from "./ui/card";

/** Keep the parsed notes in the hydration data instead of a second copy
 * of the expanded tree. Dates come preformatted in the server locale. */
export default function ReleaseList({ notes, system, latest }: {
  notes: Entry[];
  system: System;
  latest: React.ReactNode;
}) {
  return (
    <div>
      {notes.map((entry, i) => (
        <article key={entry.version} className="entry" id={`v${entry.version}`}>
          <div className="ver">
            <Lead a={entry.version} />
            <span className="date">{entry.date}</span>
            {i === 0 ? latest : null}
          </div>
          {/* The notes are written in English: marked so, and left to right on an Arabic page. */}
          <ul className="sum" lang="en" dir="ltr">
            {byArea(entry.summary).map((group, j) => (
              <li key={j}>
                {group.area ? <span className="chip">{group.area}</span> : <span />}
                <ul>
                  {group.lines.map((line, k) => (
                    <li key={k}>{renderInline(line, system)}</li>
                  ))}
                </ul>
              </li>
            ))}
          </ul>
          {entry.intro.length ? <div className="intro" lang="en" dir="ltr">{renderBlocks(entry.intro, system)}</div> : null}
          {entry.details.map((detail) => (
            <section key={detail.title} className={`detail ${cardVariants()}`} lang="en" dir="ltr">
              <Sub as="h3" a={detail.title} />
              {renderBlocks(detail.blocks, system)}
            </section>
          ))}
        </article>
      ))}
    </div>
  );
}
