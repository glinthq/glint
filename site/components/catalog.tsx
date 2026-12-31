// The catalog of extensions and an extension's page, of shadcn's components as markup: Item, Card,
// Badge, Button, Empty and Breadcrumb. Their styles are in app/catalog.css.
import { Check, ChevronRight, Search } from "lucide-react";
import { cache, Fragment } from "react";

import { cardOf, cardsOf, catalogTexts, fill, othersOf, THEMES, type Card, type CatalogLang, type Said } from "@/lib/catalog";
import { formatDate } from "@/lib/changelog";
import { pagePath } from "@/lib/langs";
import type { Logo } from "@/lib/logos";
import { shownSystem, type System } from "@/lib/os";
import { hasDownloads, sentences, systemFor } from "@/lib/permissions";
import { CATEGORIES, list, needsOf, object, signIn, text, type Extension, type Index } from "@/lib/store";
import { rich, type Context } from "@/lib/strings";
import { CatalogSearch } from "./catalog-search";
import { Badge } from "./ui/badge";

const COMPUTERS = { mac: "macOS (Apple silicon)", windows: "Windows (x86-64)", linux: "Linux (x86-64)" };

/** Words in English on a Russian page are marked, so that a reader says them right. */
const words = ({ text: said, foreign }: Said) => (foreign ? <span lang="en">{said}</span> : said);

/** The project's logo, or the first letter as Glint draws it. The name beside it says whose it is. */
function Mark({ logo, name }: { logo: Logo | undefined; name: string }) {
  if (!logo) return <span className="x-letter" aria-hidden="true">{[...name][0].toUpperCase()}</span>;
  const picture = ({ src }: { src: string }, look?: string) =>
    <img className={look} src={src} width={28} height={28} alt="" />;
  return logo.dark ? <>{picture(logo.light, "l-only")}{picture(logo.dark, "d-only")}</> : picture(logo.light);
}

function Item({ card, lang }: { card: Card; lang: CatalogLang }) {
  return (
    <a className="x-item" data-slot="item" data-find={card.find} href={pagePath(lang, `/extensions/${card.id}/`)}>
      <span className="x-media"><Mark logo={card.logo} name={card.name} /></span>
      <span className="x-text">
        <b>{card.name}</b>
        <small>{words(card.text)}</small>
      </span>
      {card.badge ? <Badge>{card.badge}</Badge> : null}
    </a>
  );
}

function LanguageCard({ card, lang }: { card: Card; lang: CatalogLang }) {
  return (
    <a className="x-card" data-slot="card" data-find={card.find} href={pagePath(lang, `/extensions/${card.id}/`)}>
      <span className="x-text">
        <span className="x-media"><Mark logo={card.logo} name={card.name} /></span>
        <b>{card.name}</b>
        <small>{words(card.text)}</small>
      </span>
      {card.files.length ? <span className="x-foot">{card.files.join(" ")}</span> : null}
    </a>
  );
}

const KEYWORDS = "import|from|export|async|function|const|for|of|if|return|await|type|new";
const TOKENS = new RegExp(`(//.*)|("[^"]*")|\\b(${KEYWORDS})\\b|\\b(\\d+)\\b|\\b([A-Z]\\w+)\\b|(\\w+)(?=\\()`, "g");

/** A piece of TypeScript with the parts that a theme colors. One drawing serves every theme of a page. */
const code = cache((source: string) => {
  const out: React.ReactNode[] = [];
  let at = 0;
  for (const match of source.matchAll(TOKENS)) {
    if (match.index > at) out.push(source.slice(at, match.index));
    const kind = "cskntf"[match.slice(1).findIndex((group) => group !== undefined)];
    out.push(<i key={match.index} className={kind}>{match[0]}</i>);
    at = match.index + match[0].length;
  }
  return <>{out}{source.slice(at)}</>;
});

const wide = (comment: string, done: string, yours: string) => `// ${comment}
import { connect, type Agent, type Server } from "glint/connectors"; import { theme } from "./look";

export async function review(agent: Agent, servers: Server[], limit = 24): Promise<Review[]> {
  const issues = await connect(servers).search("is:open label:bug", { limit, sort: "updated" });
  for (const issue of issues) await agent.start({ task: issue.title, branch: branchOf(issue) });
  if (issues.length === 0) return [new Review("${done}", { agent, theme, finished: Date.now() })];

  const reviews = await Promise.all(issues.map((issue) => agent.review(issue, { rounds: 3 })));
  return reviews.filter((review) => review.ready).sort((a, b) => score(b) - score(a)); // ${yours}
}`;
const small = (done: string, yours: string) => `// ${yours}
export function next(tasks: Task[]) {
  const ready = tasks.filter(isReady);
  return ready.at(0) ?? "${done}";
}`;

export function CatalogPage({ lang, system, index }: { lang: CatalogLang; system: System; index: Index }) {
  const t = catalogTexts(lang);
  const cards = cardsOf(index, lang);
  const groups = CATEGORIES.map((id) => {
    const own = cards.filter((card) => card.category === id);
    return { id, own, count: own.length + (id === "themes" ? THEMES.length : 0) };
  }).filter((group) => group.count);
  const all = groups.reduce((sum, group) => sum + group.count, 0);
  const file = code(wide(t.bands_comment, t.code_done, t.code_yours));
  const piece = code(small(t.code_done, t.code_yours));
  return (
    <main className="wrap">
      <div className="inner">
        <div className="x-head">
          <h1 className="serif">{t.heading}</h1>
          <p>{rich(t.lede, { lang, system, values: {} })}</p>
        </div>
        {/* The words of a picture of code are the theme's, in its own colors. */}
        <div className="x-bands" role="img" aria-label={t.bands_label} data-picture="">
          {THEMES.slice(0, 6).map((theme) => (
            <div key={theme.name} className={`x-code ${theme.colors}`}>
              <pre>{file}</pre>
              <b>{theme.name}</b>
            </div>
          ))}
        </div>
        <CatalogSearch icon={<Search size={20} aria-hidden />} labels={{ search: t.search, categories: t.categories, found: t.found }}
          categories={[["all", t.all, all], ...groups.map(({ id, count }): [string, string, number] => [id, t[id], count])]}>
          {groups.map(({ id, own }) => (
            <section key={id} id={id} className="x-group" data-group={id}>
              <h2 className="lead">{t[id]}. <span>{t[`${id}_lead`]}</span></h2>
              {own.length ? (
                <div className={id === "languages" ? "x-cards" : "x-rows"}>
                  {own.map((card) => id === "languages"
                    ? <LanguageCard key={card.id} card={card} lang={lang} />
                    : <Item key={card.id} card={card} lang={lang} />)}
                </div>
              ) : null}
              {id === "themes" ? (
                <>
                  <div className="x-cards x-themes">
                    {THEMES.map((theme) => (
                      <a key={theme.name} className="x-card" data-slot="card" data-find={theme.find} href={theme.href} rel="nofollow noopener"
                        title={fill(t.themes_open, { name: theme.name })}>
                        <pre className={`x-code ${theme.colors}`} aria-hidden="true" data-picture="">{piece}</pre>
                        <span className="x-foot">
                          <span>
                            <b>{theme.name}</b>
                            <small>{fill(t.themes_find, { word: theme.search })}</small>
                          </span>
                          <Badge>{theme.light ? t.light : t.dark}</Badge>
                        </span>
                      </a>
                    ))}
                  </div>
                  {THEMES.length > 12 ? (
                    <button type="button" className="x-more" data-more="" data-slot="button">{fill(t.show_all, { count: THEMES.length })}</button>
                  ) : null}
                  <p className="x-note">{t.themes_note}</p>
                </>
              ) : null}
            </section>
          ))}
          <div className="x-empty" data-slot="empty" data-empty="" hidden>
            <span><Search size={24} aria-hidden /></span>
            <b>{t.empty_title}</b>
            <p>{t.empty_text}</p>
          </div>
        </CatalogSearch>
        <p className="x-note">{t.owners}</p>
      </div>
    </main>
  );
}

/** Glint's own panel with the extension found: what the steps lead to. The store's words are in English there too. */
function Panel({ extension, lang }: { extension: Extension; lang: CatalogLang }) {
  const t = catalogTexts(lang);
  return (
    <div className="x-panel" role="img" aria-label={fill(t.panel_label, { name: extension.name })}>
      <div>
        <b>{t.panel_title}</b>
        <span className="x-typed"><Search size={16} aria-hidden />{extension.id}</span>
        <small>{t.panel_store}</small>
        <span className="x-found">
          <Mark logo={undefined} name={extension.name} />
          <span className="x-text">
            <b>{extension.name}</b>
            <small lang="en">{extension.description}</small>
          </span>
          <span className="x-install">{t.panel_install}</span>
        </span>
      </div>
    </div>
  );
}

export function ExtensionPage({ lang, system, index, extension }: {
  lang: CatalogLang;
  system: System;
  index: Index;
  extension: Extension;
}) {
  const t = catalogTexts(lang);
  const ctx: Context = { lang, system, values: {} };
  const card = cardOf(extension, lang);
  const { name, category } = card;
  const others = othersOf(card, cardsOf(index, lang));
  const ways = signIn(extension);
  const settings = list(object(extension.manifest.contributes).mcpServers)
    .flatMap((server) => list(object(server).settings).map(object))
    .filter((setting) => setting.required === true).map((setting) => text(setting.label)).filter(Boolean);
  const computer = shownSystem(system);
  const home = pagePath(lang, "/extensions/");
  const newer = /^>=\s*(\d+\.\d+\.\d+)$/.exec(extension.glint)?.[1];
  const facts = [
    [t.fact_publisher, extension.publisher],
    [t.fact_version, fill(t.fact_version_value, { version: extension.version, date: formatDate(extension.published, lang) })],
    [t.fact_glint, newer ? fill(t.fact_newer, { version: newer }) : extension.glint],
    [t.fact_needs, needsOf(extension).join(", ")],
    [t.fact_license, extension.license],
  ].filter(([, value]) => value);
  const crumbs = [
    <a key="all" href={home}>{t.nav}</a>,
    <a key="category" href={`${home}#${category}`}>{t[category]}</a>,
    <span key="this" aria-current="page">{name}</span>,
  ];
  return (
    <main className="wrap">
      <div className="inner">
        <nav className="x-path" aria-label={t.path} data-slot="breadcrumb">
          <ol>
            {crumbs.map((crumb, i) => (
              <Fragment key={i}>
                {i ? <li aria-hidden="true"><ChevronRight size={14} /></li> : null}
                <li>{crumb}</li>
              </Fragment>
            ))}
          </ol>
        </nav>
        <div className="x-top">
          <div>
            <div className="x-name">
              <span className="x-media"><Mark logo={card.logo} name={name} /></span>
              <h1 className="serif">{name}</h1>
            </div>
            <p className="x-about">{words(card.about)}</p>
            <ol className="x-steps">
              <li><span>{rich(t.step_open, ctx)}</span></li>
              <li><span>{rich(fill(t.step_install, { id: extension.id }), ctx)}</span></li>
              {settings.length ? <li><span>{fill(t.step_settings, { settings: settings.join(", ") })}</span></li> : null}
              {ways.oauth ? <li><span>{fill(t.step_oauth, { name })}</span></li>
                : ways.token !== null ? <li><span>{fill(t.step_token, { token: ways.token })}</span></li> : null}
            </ol>
          </div>
          <Panel extension={extension} lang={lang} />
        </div>
        <div className="x-more-about">
          <div>
            {card.tools.length ? (
              <section>
                <h2 className="serif">{t.tools}</h2>
                <ul className="x-tools">
                  {card.tools.map((tool) => (
                    <li key={tool.name}>
                      <code>{tool.name}</code>
                      <span>{words(tool.description)}</span>
                    </li>
                  ))}
                </ul>
              </section>
            ) : null}
            <section>
              <h2 className="serif">{t.may}</h2>
              <ul className="x-may">
                {sentences(extension, systemFor(computer), lang).map((sentence) => (
                  <li key={sentence}><Check size={18} aria-hidden /><span>{sentence}</span></li>
                ))}
              </ul>
              {hasDownloads(extension) ? <p className="x-note">{fill(t.may_system, { system: COMPUTERS[computer] })}</p> : null}
            </section>
          </div>
          <dl className="x-facts">
            {facts.map(([title, value]) => <div key={title}><dt>{title}</dt><dd>{value}</dd></div>)}
          </dl>
        </div>
        {others.length ? (
          <section className="x-group">
            <h2 className="lead">{t[`${category}_others`]}</h2>
            <div className="x-rows">{others.map((other) => <Item key={other.id} card={other} lang={lang} />)}</div>
          </section>
        ) : null}
        {card.logo ? <p className="x-note">{t.owners}</p> : null}
      </div>
    </main>
  );
}

/** Either page while the store's index cannot be had. */
export function NoCatalogPage({ lang, system }: { lang: CatalogLang; system: System }) {
  const t = catalogTexts(lang);
  return (
    <main className="wrap">
      <div className="inner">
        <div className="head">
          <h1 className="serif">{t.heading}</h1>
          <p>{rich(t.unavailable, { lang, system, values: {} })}</p>
        </div>
      </div>
    </main>
  );
}
