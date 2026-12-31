// A page that answers one thing people search for: the answer, Glint's window, the sections, the
// questions and the sources. The words are in content/guides/.
import { strings } from "@/lib/content";
import type { Guide, Part, Shot } from "@/lib/guide-texts";
import { pagePath, type Lang } from "@/lib/langs";
import { downloadButton, type System } from "@/lib/os";
import { shot } from "@/lib/shots";
import { rich, type Context } from "@/lib/strings";
import { CopyButton } from "./copy-button";
import { buttonVariants } from "./ui/button";

/** Glint's window in the page's appearance. The browser fetches the one of the two it shows. */
function Picture({ of, system }: { of: Shot; system: System }) {
  const { light, dark } = shot(of.name, system);
  return (
    <figure className="shot">
      <img className="l-only" src={light.src} width={light.width} height={light.height} alt={of.alt} loading="lazy" />
      <img className="d-only" src={dark.src} width={dark.width} height={dark.height} alt={of.alt} loading="lazy" />
      <figcaption className="figl">{of.caption}</figcaption>
    </figure>
  );
}

function Block({ part, ctx }: { part: Part; ctx: Context }) {
  const s = strings(ctx.lang);
  const list = (items: string[]) => items.map((item) => <li key={item}>{rich(item, ctx)}</li>);
  if (part.p) return <p>{rich(part.p, ctx)}</p>;
  if (part.ul) return <ul>{list(part.ul)}</ul>;
  if (part.ol) return <ol>{list(part.ol)}</ol>;
  if (part.shot) return <Picture of={part.shot} system={ctx.system} />;
  if (part.code) {
    return (
      <div className="cmd" dir="ltr">
        <pre>{part.code.text}</pre>
        <CopyButton text={part.code.text} label={s.copy} done={s.copied} command={part.code.name} />
      </div>
    );
  }
  if (!part.table) return null;
  const { head, rows } = part.table;
  return (
    // Wider than a phone, the table scrolls by itself, with the keys as well.
    <div className="scroll" tabIndex={0} role="region" aria-label={head.filter(Boolean).join(", ")}>
      <table className={head.length > 3 ? "wide" : undefined}>
        <thead>
          <tr>
            {head.map((cell, i) => (i ? <th key={cell} scope="col">{cell}</th> : <td key="corner" />))}
          </tr>
        </thead>
        <tbody>
          {rows.map(([name, ...cells]) => (
            <tr key={name}>
              <th scope="row">{name}</th>
              {cells.map((cell, i) => <td key={head[i + 1]}>{cell ? rich(cell, ctx) : "—"}</td>)}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

export function GuidePage({ lang, system, text }: { lang: Lang; system: System; text: Guide }) {
  const ctx: Context = { lang, system, values: {} };
  const { questions, sources } = text;
  return (
    <main className="wrap">
      <div className="inner guide">
        <div className="head">
          <h1 className="serif">{text.h1}</h1>
          <p>{rich(text.lede, ctx)}</p>
          <p className="checked">{text.checked}</p>
        </div>
        {text.shot ? <Picture of={text.shot} system={system} /> : null}
        {text.sections.map(({ h2, parts }) => (
          <section key={h2}>
            <h2 className="serif">{h2}</h2>
            {parts.map((part, i) => <Block key={i} part={part} ctx={ctx} />)}
          </section>
        ))}
        <section>
          <h2 className="serif">{questions.h2}</h2>
          {questions.items.map(({ q, a }) => (
            <div key={q}>
              <h3>{q}</h3>
              <p>{rich(a, ctx)}</p>
            </div>
          ))}
        </section>
        <a className={buttonVariants()} href={pagePath(lang, "/install/")}>
          {downloadButton("other", lang, "other", "install").label}
        </a>
        <section className="sources">
          <h2 className="serif">{sources.h2}</h2>
          <ul>
            {sources.links.map(({ text: name, href }) => (
              <li key={href}>
                <a href={href} rel="nofollow noopener">
                  {name}
                </a>
              </li>
            ))}
          </ul>
        </section>
      </div>
    </main>
  );
}
