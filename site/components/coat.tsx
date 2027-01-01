// What a theme and file icons are tried on: the Glint window, the sheet of samples, and the cards of the packs. Their
// colors and pictures are custom properties from the sheets of /a/wear/ (lib/wardrobe.ts); the rules are in app/coat.css.
import { cache } from "react";

import { catalogTexts, fill, plural, type CatalogLang } from "@/lib/catalog";
import { pagePath } from "@/lib/langs";
import { shownSystem, type System } from "@/lib/os";
import { variantsOf, type Pack } from "@/lib/packs";
import { joinNames } from "@/lib/search";
import { DOTS, SAMPLES, type Pick, type Sample } from "@/lib/wear";
import { Badge } from "./ui/badge";
import { cardVariants } from "./ui/card";
import { inOrder, TitleBar } from "./window";

const KEYWORDS = "import|from|type|export|async|function|const|for|of|return|await";
const TOKENS = new RegExp(
  `(//.*)|("[^"]*"|\`[^\`]*\`)|\\b(${KEYWORDS})\\b|\\b(true|false|\\d+)\\b|\\b([A-Z]\\w*)\\b|(\\w+)(?=\\()|(?<=\\.)(\\w+)`, "g");

/** A line of TypeScript with the parts that a theme colors. */
function colored(line: string) {
  const parts: React.ReactNode[] = [];
  let at = 0;
  for (const match of line.matchAll(TOKENS)) {
    if (match.index > at) parts.push(line.slice(at, match.index));
    parts.push(<i className={"cskntfv"[match.slice(1).findIndex((group) => group !== undefined)]}>{match[0]}</i>);
    at = match.index + match[0].length;
  }
  if (at < line.length) parts.push(line.slice(at));
  return inOrder(parts);
}

const icon = cache((name: Sample) => <i className={`ic${SAMPLES.indexOf(name)}`} />);

/** The code of a card. One drawing serves every card of a page. */
const snippet = cache((lang: CatalogLang) => {
  const t = catalogTexts(lang);
  const code = `// ${t.code_short}
export function next(tasks: Task[]) {
  const ready = tasks.filter(isReady);
  return ready.at(0) ?? "${t.code_done}";
}`;
  return <pre className="x-code" aria-hidden="true" data-picture="">{inOrder(code.split(/(\n)/).map(colored))}</pre>;
});

const ON_CARD: Sample[] = ["src/", "components/", "tests/", "docs/", ".github/", "node_modules/", "App.tsx", "index.ts", "main.py",
  "lib.rs", "main.go", "styles.css", "package.json", "README.md", "Dockerfile", ".gitignore", "photo.png", "LICENSE"];
/** The icons of a card. */
const cells = cache(() => <span className="x-cells cells" aria-hidden="true" data-picture="">{inOrder(ON_CARD.map(icon))}</span>);

/** What a card wears: `wear-<id>`, the colors of the pack's first variant, or `wear-<id>_<n>` on a pack's own page. */
export const wearing = (id: string, n?: number) => `wear-${id}${n === undefined ? "" : `_${n}`}`;

/** The dots of a card, a variant each. They are for the pointer: the keyboard has the chips above the window. */
function Dots({ count, label }: { count: number; label: string }) {
  return (
    <span className="dots" role="img" aria-label={label}>
      {Array.from({ length: Math.min(count, DOTS) }, (_, n) => <i key={n} />)}
      <small className="note">{count > DOTS ? `+${count - DOTS}` : ""}</small>
    </span>
  );
}

/** What a pack has, in a word: how many variants, else whether the theme is dark or how many icons there are. */
function sizeOf({ kind, labels, lights, icons }: Pack, lang: CatalogLang): string {
  const t = catalogTexts(lang);
  if (kind === "themes") return labels.length > 1 ? plural(lang, t.count_themes, labels.length) : lights === "1" ? t.light_theme : t.dark_theme;
  if (labels.length > 1) return plural(lang, t.count_variants, labels.length);
  return icons.length ? plural(lang, t.count_icons, icons[0].count) : "";
}

export const packHref = (pack: Pack, lang: CatalogLang) => pack.vsx ?? pagePath(lang, `/extensions/${pack.id}/`);

/**
 * A pack in a list. It leads to the pack's page; the script puts it on instead (lib/fitting-room.ts), by what the
 * card says of itself. `worn` is the variant that the window wears, of this pack or of another.
 */
export function PackCard({ pack, lang, worn }: { pack: Pack; lang: CatalogLang; worn?: Pick }) {
  const { id, kind, name, word, vsx, find, labels, lights } = pack;
  const bare = !variantsOf(pack).length;
  const on = worn?.id === id;
  return (
    <li className={`x-pack ${cardVariants({ padding: "none" })}${bare ? "" : ` ${wearing(id)}`}${on ? " coat" : ""}`} data-find={find} data-pack={id}
      data-names={joinNames(labels)} data-lights={lights || undefined} data-word={vsx && word} data-bare={bare ? "" : undefined}>
      {bare ? <span className="x-bare" aria-hidden="true">{[...name][0].toUpperCase()}</span>
        : kind === "themes" ? snippet(lang) : cells()}
      <span className="x-cap">
        <a className="hit" href={packHref(pack, lang)} rel={vsx && "nofollow noopener"} aria-current={on ? "true" : undefined}>{name}</a>
        {vsx ? <Badge>{catalogTexts(lang).vsx}</Badge> : null}
        {kind === "themes" && !bare && labels.length > 1 ? <Dots count={labels.length} label={sizeOf(pack, lang)} /> : <small className="note">{sizeOf(pack, lang)}</small>}
      </span>
    </li>
  );
}

/** One variant of a pack on a page of a pack: a link to that pack, or a button that puts it on, which needs a script. */
export function VariantCard({ pack, n, lang, name, note, button }: {
  pack: Pack;
  n: number;
  lang: CatalogLang;
  name: string;
  note?: string;
  /** Whether the window wears it now. */
  button?: { on: boolean };
}) {
  return (
    <li className={`x-pack ${cardVariants({ padding: "none" })} ${wearing(pack.id, n)}`}>
      {pack.kind === "themes" ? snippet(lang) : cells()}
      <span className="x-cap">
        {button ? <b>{name}</b> : <a className="hit" href={packHref(pack, lang)}>{name}</a>}
        {note ? <small className="note">{note}</small> : null}
        {button ? (
          <button type="button" className="hit scripted" data-try={n} aria-pressed={button.on}
            aria-label={fill(catalogTexts(lang).try_on, { name })} />
        ) : null}
      </span>
    </li>
  );
}

type Row = [name: Sample, depth?: 1, state?: "open" | "m" | "a"];
const TREE: Row[] = [["docs/"], ["node_modules/"], ["public/"], ["src/", undefined, "open"], ["components/", 1], ["App.tsx", 1],
  ["index.ts", 1, "m"], ["styles.css", 1], ["theme.test.ts", 1, "a"], ["tests/"], [".gitignore"], ["Dockerfile"], ["logo.svg"],
  ["main.py"], ["package.json"], ["README.md"], ["tsconfig.json"]];
const fileName = (name: Sample) => name.replace("/", "");

function treeRow([name, depth, state]: Row) {
  return (
    <span className={["row", depth && "in", state === "m" && "sel m", state === "a" && "a"].filter(Boolean).join(" ")}>
      <s className={name.endsWith("/") ? state === "open" ? "tw open" : "tw" : "tw no"} />
      {icon(name)}
      <u>{fileName(name)}</u>
      {state === "m" || state === "a" ? <b>{state.toUpperCase()}</b> : null}
    </span>
  );
}
const tree = cache(() => inOrder(TREE.map(treeRow)));

const CURRENT = 10;
const scene = cache((lang: CatalogLang) => {
  const code = `import { connect, type Agent } from "./agents";

// ${catalogTexts(lang).code_note}
export async function review(agent: Agent, limit = 24) {
  const linear = await connect("linear");
  const issues = await linear.search("is:open label:bug");

  for (const issue of issues.slice(0, limit)) {
    await agent.start({
      task: issue.title,
      branch: \`fix/\${issue.id}\`,
      autostart: true,
    });
  }

  const reviews = await Promise.all(agent.reviews);
  return reviews.filter((it) => it.ready).length > 0;
}`;
  const row = (line: string, i: number) => {
    const current = i + 1 === CURRENT;
    return <span className={current ? "cl cur" : "cl"}><s>{i + 1}</s>{colored(line)}{current ? <s className="caret" /> : null}</span>;
  };
  return inOrder(code.split("\n").map(row));
});

const tab = (name: React.ReactNode, on = true) => <span className={on ? "tab on" : "tab"}>{name}</span>;

/** The Glint window, in what the visitor tries on: Files, three tabs, code and a terminal. */
export function GlintWindow({ lang, system, label }: { lang: CatalogLang; system: System; label: string }) {
  const t = catalogTexts(lang);
  return (
    <div className={`win x-win coat cells sys-${shownSystem(system)}`} dir="ltr" role="img" aria-label={label} data-picture="" data-window="">
      <TitleBar system={system} name="shop" />
      <div className="isl x-tree"><div className="tabs">{tab(t.files)}</div><div className="rows">{tree()}</div></div>
      <div className="isl x-editor">
        <div className="tabs">
          {inOrder((["index.ts", "App.tsx", "package.json"] as const).map((name, i) => tab(<>{icon(name)}{name}</>, !i)))}
        </div>
        <div className="code">{scene(lang)}</div>
      </div>
      <div className="isl x-term">
        <div className="tabs">{tab(t.terminal)}</div>
        <pre><i className="gn">shop</i> <i className="bl">main</i>{" $ npm test\n"}<i className="gn">✓</i> theme.test.ts <i className="yl">12 tests</i>{"  "}
          <i className="cy">38ms</i>{"\n"}<i className="gn">12 passed</i></pre>
      </div>
    </div>
  );
}

const sample = (name: Sample) => <span>{icon(name)}<u>{fileName(name)}</u></span>;

/** Every sample with its name, on the ground of the panels. */
export function Samples({ lang }: { lang: CatalogLang }) {
  return (
    <div className="x-samples coat cells" dir="ltr" role="img" aria-label={catalogTexts(lang).samples} data-picture="">
      {inOrder(SAMPLES.map(sample))}
    </div>
  );
}
