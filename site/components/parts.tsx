// The parts every page is made of, as the landing page draws them: the headings, a caption, a switch, steps, a list, facts,
// cards and a logo's tile. Their rules are in app/parts.css. shadcn's own parts are in components/ui/.
import { cardVariants } from "./ui/card";

// Not `cn`: the release notes draw some of these in the browser, and it would come along.
const all = (...names: (string | false | undefined)[]) => names.filter(Boolean).join(" ");

/** A page's title and the line under it. The landing page alone has a larger one, its hero's. */
export function PageHead({ title, lede, mark, children }: {
  title: React.ReactNode;
  lede?: React.ReactNode;
  /** A logo beside the title. */
  mark?: React.ReactNode;
  children?: React.ReactNode;
}) {
  const heading = <h1 className="title">{title}</h1>;
  return (
    <div className="head">
      {mark ? <div className="head-row">{mark}{heading}</div> : heading}
      {lede ? <p className="lede">{lede}</p> : null}
      {children}
    </div>
  );
}

/** A section's lead on the landing page: one two-tone sentence, ink then gray, as its h2. */
export function Lead({ id, a, b }: { id?: string; a: React.ReactNode; b?: React.ReactNode }) {
  return (
    <h2 className="lead" id={id}>
      {a}{b ? <> <span>{b}</span></> : null}
    </h2>
  );
}

/** The heading of a part of a page or of a card, two-tone as the lead where it has a second half. */
export function Sub({ as: Tag = "h2", id, a, b }: { as?: "h2" | "h3" | "p"; id?: string; a: React.ReactNode; b?: React.ReactNode }) {
  return <Tag className="sub" id={id}>{a}{b ? <> <span>{b}</span></> : null}</Tag>;
}

/** "FIG. n" and the caption under a picture. */
export function Fig({ label, children, className, as: Tag = "p" }: {
  label: string;
  children: React.ReactNode;
  className?: string;
  as?: "p" | "figcaption";
}) {
  return (
    <Tag className={all("figl", className)}>
      <b>{label}</b>
      {children}
    </Tag>
  );
}

/** One of a few, in one frame: radio buttons, which need no script. The catalog and the systems' tabs draw the same of
 * links and buttons, by the class `seg`. */
export function Switch({ name, options, ...label }: {
  name: string;
  options: readonly (readonly [id: string, text: React.ReactNode])[];
  "aria-label"?: string;
  "aria-labelledby"?: string;
}) {
  return (
    <div className="seg" role="radiogroup" {...label}>
      {options.map(([id, text], i) => (
        <label key={id}>
          <input type="radio" name={name} id={id} defaultChecked={i === 0} />
          {text}
        </label>
      ))}
    </div>
  );
}

/** What to do, in order: 01, 02, 03. What is left out is not counted. */
export function Steps({ of, className }: { of: React.ReactNode[]; className?: string }) {
  return <ol className={all("numbered", className)}>{of.filter(Boolean).map((step, i) => <li key={i}>{step}</li>)}</ol>;
}

/** What has no order. */
export function Dashes({ of }: { of: React.ReactNode[] }) {
  return <ul className="dashed">{of.map((point, i) => <li key={i}>{point}</li>)}</ul>;
}

/** Names and what they are, side by side, or one over the other in a card. What has no value is left out. */
export function Facts({ of, card = false }: { of: (readonly [name: string, value: React.ReactNode])[]; card?: boolean }) {
  return (
    <dl className={all("facts", card && cardVariants())}>
      {of.filter(([, value]) => value).map(([name, value]) => (
        <div key={name}>
          <dt className="label">{name}</dt>
          <dd>{value}</dd>
        </div>
      ))}
    </dl>
  );
}

/** The points under a section, a card each. */
export function Cards({ of }: { of: { title: string; text: React.ReactNode }[] }) {
  return (
    <div className="bento">
      {of.map(({ title, text }) => (
        <div className={all(cardVariants(), "b")} key={title}>
          <Sub as="p" a={title} />
          <p className="note">{text}</p>
        </div>
      ))}
    </div>
  );
}

/** A logo or a letter in its place. The name beside it says whose it is. */
export function Tile({ children }: { children: React.ReactNode }) {
  return <span className="mk" aria-hidden="true">{children}</span>;
}
