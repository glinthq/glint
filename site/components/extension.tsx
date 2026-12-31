// An extension's page: how to install it, what it may do and whose it is. A pack of themes or icons is also tried on here.
import { Fragment } from "react";
import { Check, ChevronRight, Search } from "lucide-react";

import { cardOf, cardsOf, catalogTexts, fill, othersOf, plural, type CatalogLang } from "@/lib/catalog";
import { formatDate } from "@/lib/changelog";
import { isLight, roomOf, sheetsOf, wearable, windowLabel, type Fitting } from "@/lib/fitting";
import { pagePath } from "@/lib/langs";
import { shownSystem, type System } from "@/lib/os";
import { similarTo, type Pack, type PackKind } from "@/lib/packs";
import { hasDownloads, sentences, systemFor } from "@/lib/permissions";
import { list, needsOf, object, signIn, text, type Category, type Extension, type Index } from "@/lib/store";
import { rich, type Context } from "@/lib/strings";
import { Item, Mark, Sheets, words } from "./catalog";
import { GlintWindow, PackCard, VariantCard } from "./coat";
import { FittingRoom } from "./fitting-room";

const COMPUTERS = { mac: "macOS (Apple silicon)", windows: "Windows (x86-64)", linux: "Linux (x86-64)" };

/** The way back: the catalog, then the extension's kind, on its page if it has one. */
function Path({ lang, category, name }: { lang: CatalogLang; category: Category; name: string }) {
  const t = catalogTexts(lang);
  const home = pagePath(lang, "/extensions/");
  const steps = [
    <a key="all" href={home}>{t.nav}</a>,
    <a key="kind" href={category === "other" ? `${home}#other` : `${home}${category}/`}>{t[category]}</a>,
    <span key="this" aria-current="page">{name}</span>,
  ];
  return (
    <nav className="x-path" aria-label={t.path} data-slot="breadcrumb">
      <ol>
        {steps.map((step, i) => (
          <Fragment key={i}>
            {i ? <li aria-hidden="true"><ChevronRight size={14} /></li> : null}
            <li>{step}</li>
          </Fragment>
        ))}
      </ol>
    </nav>
  );
}

function Facts({ extension, lang, inside }: { extension: Extension; lang: CatalogLang; inside?: string }) {
  const t = catalogTexts(lang);
  const newer = /^>=\s*(\d+\.\d+\.\d+)$/.exec(extension.glint)?.[1];
  const facts = [
    [t.fact_publisher, extension.publisher],
    [t.fact_version, fill(t.fact_version_value, { version: extension.version, date: formatDate(extension.published, lang) })],
    [t.fact_glint, newer ? fill(t.fact_newer, { version: newer }) : extension.glint],
    [t.fact_needs, needsOf(extension).join(", ")],
    [t.fact_license, extension.license],
    [t.fact_inside, inside],
  ].filter(([, value]) => value);
  return (
    <dl className="x-facts">
      {facts.map(([title, value]) => <div key={title}><dt>{title}</dt><dd>{value}</dd></div>)}
    </dl>
  );
}

/** What the extension may do, in Glint's words. */
function May({ extension, system, lang }: { extension: Extension; system: System; lang: CatalogLang }) {
  const t = catalogTexts(lang);
  const computer = shownSystem(system);
  return (
    <section>
      <h2 className="serif">{t.may}</h2>
      <ul className="x-may">
        {sentences(extension, systemFor(computer), lang).map((sentence) => (
          <li key={sentence}><Check size={18} aria-hidden /><span>{sentence}</span></li>
        ))}
      </ul>
      {hasDownloads(extension) ? <p className="x-note">{fill(t.may_system, { system: COMPUTERS[computer] })}</p> : null}
    </section>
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
  return (
    <main className="wrap">
      <div className="inner">
        <Path lang={lang} category={category} name={name} />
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
            <May extension={extension} system={system} lang={lang} />
          </div>
          <Facts extension={extension} lang={lang} />
        </div>
        {others.length ? (
          <section className="x-group">
            <h2 className="lead">{t[`${category as Exclude<Category, PackKind>}_others`]}</h2>
            <div className="x-rows">{others.map((other) => <Item key={other.id} card={other} lang={lang} />)}</div>
          </section>
        ) : null}
        {card.logo ? <p className="x-note">{t.owners}</p> : null}
      </div>
    </main>
  );
}

/** What a pack is, in one line: how many themes or icons, and what for. */
export function packLine({ kind, labels, lights, icons }: Pack, lang: CatalogLang): string {
  const t = catalogTexts(lang);
  if (kind === "icons" && !icons.length) return t.pack_bare_icons;
  if (kind === "icons") return icons.length > 1 ? plural(lang, t.pack_icon_sets, icons.length) : plural(lang, t.pack_icons, icons[0].count);
  if (!labels.length) return t.pack_bare_themes;
  return labels.length > 1 ? plural(lang, t.pack_themes, labels.length) : lights === "1" ? t.pack_themes_light : t.pack_themes_one;
}

/** The page of a pack of themes or icons: the window that wears it, its variants, how to install it and what is like it. */
export function PackPage({ lang, system, extension, pack, fitting }: {
  lang: CatalogLang;
  system: System;
  extension: Extension;
  pack: Pack;
  fitting: Fitting;
}) {
  const t = catalogTexts(lang);
  const ctx: Context = { lang, system, values: {} };
  const { kind, name, id, labels, lights } = pack;
  const worn = kind === "themes" ? fitting.worn.theme : fitting.worn.icons;
  const like = similarTo(pack, fitting.packs);
  const seen = wearable(pack);
  // A pack is its themes and nothing else, which is one sentence. One that does more says what, as any other page does.
  const may = sentences(extension, systemFor(shownSystem(system)), lang);
  const plain = may.length === 1;
  const ground = kind === "icons" ? "x-packs coat" : "x-packs";
  return (
    <main className="wrap">
      {seen || like.length ? <Sheets of={sheetsOf(fitting, [pack, ...like.map((it) => it.pack)].filter(wearable))} /> : null}
      <div className="inner">
        <FittingRoom room={roomOf(fitting, lang, "pack", kind)} light={isLight(fitting)}>
          <Path lang={lang} category={kind} name={name} />
          <div className="x-pack-head">
            <h1 className="serif">{name}</h1>
            <p className="x-about">{packLine(pack, lang)}</p>
          </div>
          {seen ? <GlintWindow lang={lang} system={system} label={windowLabel(fitting, lang)} /> : null}
          <div className="x-more-about x-of-pack">
            <div>
              {seen ? (
                <section>
                  <h2 className="serif">{t.pack_variants}</h2>
                  <ul className={ground}>
                    {labels.map((label, n) => (
                      <VariantCard key={n} pack={pack} n={n} lang={lang} name={label} button={{ on: n === worn.n }}
                        note={kind === "themes" ? lights[n] === "1" ? t.light : t.dark : plural(lang, t.count_icons, pack.icons[n].count)} />
                    ))}
                  </ul>
                </section>
              ) : null}
              {plain ? null : <May extension={extension} system={system} lang={lang} />}
            </div>
            <aside>
              <section>
                <h2 className="serif">{t.pack_how}</h2>
                <ol className="x-steps">
                  <li><span>{rich(t.step_open, ctx)}</span></li>
                  <li><span>{rich(fill(t.step_install, { id }), ctx)}</span></li>
                  <li><span>{rich(kind === "themes" ? t.step_theme : t.step_icons, ctx)}</span></li>
                </ol>
              </section>
              <Facts extension={extension} lang={lang} inside={plain ? kind === "themes" ? t.fact_colors : t.fact_pictures : undefined} />
              <p className="x-note" lang={lang === "en" ? undefined : "en"}>{extension.description}</p>
            </aside>
            {like.length ? (
              <section>
                <h2 className="serif">{t.pack_like}</h2>
                <ul className={ground}>
                  {like.map((it) => wearable(it.pack)
                    ? <VariantCard key={it.pack.id} pack={it.pack} n={it.n} lang={lang} name={it.pack.name} />
                    : <PackCard key={it.pack.id} pack={it.pack} lang={lang} />)}
                </ul>
              </section>
            ) : null}
          </div>
          <p className="x-note">{t.owners}</p>
        </FittingRoom>
      </div>
    </main>
  );
}
