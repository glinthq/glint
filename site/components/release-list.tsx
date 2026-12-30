import { byArea, renderBlocks, renderInline, type Entry } from "@/lib/changelog";
import type { System } from "@/lib/os";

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
            <h2 className="serif">{entry.version}</h2>
            <span className="date">{entry.date}</span>
            {i === 0 ? latest : null}
          </div>
          {/* The notes are written in English: marked so, and left to right on an Arabic page. */}
          <ul className="sum" lang="en" dir="ltr">
            {byArea(entry.summary).map((group, j) => (
              <li key={j}>
                {group.area ? <span className="tag">{group.area}</span> : <span />}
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
            <section key={detail.title} className="detail" lang="en" dir="ltr">
              <h3 className="serif">{detail.title}</h3>
              {renderBlocks(detail.blocks, system)}
            </section>
          ))}
        </article>
      ))}
    </div>
  );
}
