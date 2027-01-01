// The catalog of extensions: the page with every kind, and the page of each. Of shadcn's components as markup: Item, Card,
// Badge, Button, Input Group and Empty. What is tried on is in components/coat.tsx, the script in lib/fitting-room.ts.
import { ChevronLeft, ChevronRight, Search } from "lucide-react";

import { cardsOf, catalogTexts, fill, type Card, type CatalogLang, type Said } from "@/lib/catalog";
import { isLight, roomOf, sheetsOf, windowLabel, wornNames, type Fitting } from "@/lib/fitting";
import { kindsIn, type Kind } from "@/lib/guides";
import { pagePath } from "@/lib/langs";
import type { Logo } from "@/lib/logos";
import type { System } from "@/lib/os";
import { pairOf, type Outfit, type Pack } from "@/lib/packs";
import { CATEGORIES, type Category, type Index } from "@/lib/store";
import { rich } from "@/lib/strings";
import { listed } from "@/lib/words";
import { isLong, samePick, serializePicked, shortLabels } from "@/lib/wear";
import { GlintWindow, PackCard, packHref, Samples, wearing } from "./coat";
import { FittingRoom } from "./fitting-room";
import { PageHead, Sub, Tile } from "./parts";
import { Badge } from "./ui/badge";
import { buttonVariants } from "./ui/button";
import { cardVariants } from "./ui/card";

/** Words in English on a Russian page are marked, so that a reader says them right. */
export const words = ({ text: said, foreign }: Said) => (foreign ? <span lang="en">{said}</span> : said);

/** The project's logo, or the first letter as Glint draws it. The name beside it says whose it is. */
export function Mark({ logo, name }: { logo: Logo | undefined; name: string }) {
  if (!logo) return <Tile>{[...name][0].toUpperCase()}</Tile>;
  const picture = ({ src }: { src: string }, look?: string) =>
    <img className={look} src={src} width={24} height={24} alt="" />;
  return <Tile>{logo.dark ? <>{picture(logo.light, "l-only")}{picture(logo.dark, "d-only")}</> : picture(logo.light)}</Tile>;
}

export function Item({ card, lang }: { card: Card; lang: CatalogLang }) {
  return (
    <a className={`x-item ${cardVariants({ padding: "none" })}`} data-slot="item" data-find={card.find} href={pagePath(lang, `/extensions/${card.id}/`)}>
      <Mark logo={card.logo} name={card.name} />
      <span className="x-text">
        <b>{card.name}</b>
        <small className="note">{words(card.text)}</small>
      </span>
      {card.badge ? <Badge>{card.badge}</Badge> : null}
    </a>
  );
}

function LanguageCard({ card, lang }: { card: Card; lang: CatalogLang }) {
  return (
    <a className={`x-card ${cardVariants({ padding: "none" })}`} data-slot="card" data-find={card.find} href={pagePath(lang, `/extensions/${card.id}/`)}>
      <span className="x-text">
        <Mark logo={card.logo} name={card.name} />
        <b>{card.name}</b>
        <small className="note">{words(card.text)}</small>
      </span>
      {card.files.length ? <span className="x-foot">{card.files.join(" ")}</span> : null}
    </a>
  );
}

/** The connectors, the languages and what is neither, as each is listed. */
function Extensions({ category, cards, lang }: { category: Category; cards: Card[]; lang: CatalogLang }) {
  const Drawn = category === "languages" ? LanguageCard : Item;
  return (
    <div className={category === "languages" ? "x-cards" : "x-rows"}>
      {cards.map((card) => <Drawn key={card.id} card={card} lang={lang} />)}
    </div>
  );
}

/** The sheets of /a/wear/ a page needs. React puts them into the head, after the site's own. */
export const Sheets = ({ of }: { of: string[] }) => of.map((href) => <link key={href} rel="stylesheet" href={href} precedence="wear" />);

type Shown = { lang: CatalogLang; system: System; index: Index; fitting: Fitting };

/** The search, which needs a script, and the kinds. */
function Bar({ lang, index, fitting, kind }: Shown & { kind?: Kind }) {
  const t = catalogTexts(lang);
  const count = (of: Kind) => of === "themes" ? fitting.packs.themes.reduce((sum, { labels }) => sum + labels.length, 0)
    : index.extensions.filter(({ category }) => category === of).length;
  return (
    <>
      <div data-top="" />
      <div className="x-bar">
        <label className="x-find scripted" data-slot="input-group">
          <Search size={18} aria-hidden />
          <input type="search" data-field="" aria-label={t.search} placeholder={t.search} autoComplete="off" spellCheck={false} enterKeyHint="search" />
        </label>
        <nav className="x-kinds scroll" data-kinds="" aria-label={t.kinds}>
          <div className="seg">
            <a href={pagePath(lang, "/extensions/")} aria-current={kind ? undefined : "page"} data-kind="other">{t.all}</a>
            {kindsIn(index).map((name) => (
              <a key={name} href={pagePath(lang, `/extensions/${name}/`)} aria-current={kind === name ? "page" : undefined} data-kind={name}>
                {t[name]} <small>{count(name)}</small>
              </a>
            ))}
          </div>
        </nav>
      </div>
    </>
  );
}

/** What a search says: how many it found, and what to do when it found nothing. */
function Found({ lang }: { lang: CatalogLang }) {
  const t = catalogTexts(lang);
  return (
    <>
      <p className="vh" aria-live="polite" data-said="" />
      <div className="x-empty" data-slot="empty" data-empty="" hidden>
        <b>{t.empty_title}</b>
        <p className="note">{t.empty_text}</p>
        <p className="note" data-elsewhere={t.empty_elsewhere} hidden />
        <button type="button" className={buttonVariants({ size: "sm" })} data-clear="" data-slot="button">{t.empty_clear}</button>
      </div>
    </>
  );
}

/** The outfits beside the window of the first page. The script makes buttons of them; without it each leads to its theme. */
function Outfits({ lang, fitting: { outfits, packs, worn } }: { lang: CatalogLang; fitting: Fitting }) {
  const t = catalogTexts(lang);
  const sets = outfits[0].set !== undefined;
  const theme = (outfit: Outfit): Pack => packs.themes.find(({ id }) => id === outfit.theme.id)!;
  return (
    <div className="x-kits">
      <Sub a={sets ? t.sets_title : t.tries_title} />
      <p className="note">{sets ? t.sets_text : t.tries_text}</p>
      <ul>
        {outfits.map((outfit) => {
          const { name, set } = outfit;
          const pack = theme(outfit);
          const on = samePick(outfit.theme, worn.theme) && samePick(outfit.icons, worn.icons);
          return (
            <li key={name}>
              <a href={packHref(pack, lang)} rel={pack.vsx && "nofollow noopener"} data-on={on ? "" : undefined}
                data-set={serializePicked({ theme: outfit.theme, icons: set === undefined ? null : outfit.icons })}>
                <span className={set === undefined ? `x-swatch ${wearing(pack.id)} ${pack.lights[0] === "1" ? "on-light" : "on-dark"}` : `x-swatch set-${set}`}
                  aria-hidden="true"><i className="ic0" /><i className="ic9" /></span>
                {name}
              </a>
            </li>
          );
        })}
      </ul>
    </div>
  );
}

const SHELF = 6;

/** Every kind: the window with its sets, then a shelf of each. */
export function CatalogPage({ lang, system, index, fitting }: Shown) {
  const t = catalogTexts(lang);
  const cards = cardsOf(index, lang);
  const { packs } = fitting;
  const shelf = (kind: "themes" | "icons") => (
    <section key={kind} className="x-group" data-group={kind}>
      <header>
        <Sub a={`${t[kind]}.`} b={t[`${kind}_lead`]} />
        <a href={pagePath(lang, `/extensions/${kind}/`)} data-more="">
          {fill(t[`all_${kind}`], { count: kind === "icons" ? packs.icons.length : packs.themes.reduce((sum, { labels }) => sum + labels.length, 0) })}
        </a>
      </header>
      {/* The search brings the others from the kind's page. */}
      <ul className={kind === "icons" ? "x-packs coat" : "x-packs"}>
        {packs[kind].slice(0, SHELF).map((pack) => <PackCard key={pack.id} pack={pack} lang={lang} />)}
      </ul>
    </section>
  );
  return (
    <main className="wrap">
      <Sheets of={sheetsOf(fitting, "all")} />
      <div className="inner">
        <FittingRoom room={roomOf(fitting, lang, "all")} light={isLight(fitting)}>
          <PageHead title={t.heading} lede={rich(t.lede, { lang, system, values: {} })} />
          <div className="x-hero">
            <Outfits lang={lang} fitting={fitting} />
            <GlintWindow lang={lang} system={system} label={windowLabel(fitting, lang)} />
          </div>
          <Bar {...{ lang, system, index, fitting }} />
          <div className="x-lists">
            <Found lang={lang} />
            {CATEGORIES.map((category) => {
              if (category === "themes" || category === "icons") return packs[category].length ? shelf(category) : null;
              const own = cards.filter((card) => card.category === category);
              return own.length ? (
                <section key={category} id={category} className="x-group" data-group={category}>
                  <Sub a={`${t[category]}.`} b={t[`${category}_lead`]} />
                  <Extensions category={category} cards={own} lang={lang} />
                </section>
              ) : null;
            })}
          </div>
          <p className="note x-note">{t.owners}</p>
        </FittingRoom>
      </div>
    </main>
  );
}

/** The window of a kind's page, with what it wears and how to get it. */
function Stage({ lang, system, fitting, kind }: Omit<Shown, "index"> & { kind: "themes" | "icons" }) {
  const t = catalogTexts(lang);
  const { packs, worn } = fitting;
  const names = wornNames(fitting, lang);
  const { id, n } = kind === "themes" ? worn.theme : worn.icons;
  const at = packs[kind].findIndex((it) => it.id === id);
  const pack: Pack | undefined = packs[kind][at];
  const pair = pack && pairOf(id, packs);
  const goes = pair && pair.id !== (kind === "themes" ? worn.icons : worn.theme).id ? pair : undefined;
  const chips = pack ? shortLabels(pack.labels) : [];
  const name = pack?.name ?? names.icons;
  const turn = buttonVariants({ variant: "outline", size: "icon" });
  return (
    <section className={`x-stage x-${kind}`} data-stage="">
      <div className="x-worn">
        <h2 className="sub" data-name="" data-long={isLong(name) ? "" : undefined}>{name}</h2>
        {kind === "themes" ? <Badge data-lightness="">{isLight(fitting) ? t.light : t.dark}</Badge> : null}
        <span className="x-turn scripted">
          <small className="note" data-place="">{pack ? fill(t.place, { at: at + 1, all: packs[kind].length }) : ""}</small>
          <button type="button" className={turn} data-step="-1" aria-label={t.previous}><ChevronLeft size={16} aria-hidden /></button>
          <button type="button" className={turn} data-step="1" aria-label={t.next}><ChevronRight size={16} aria-hidden /></button>
        </span>
      </div>
      <div className={`${pack ? `${wearing(id)} ` : ""}scripted`}>
        <div className="dots x-chips" role="group" aria-label={t.variants} data-chips="" data-of={id}>
          {chips.map((label, i) => (
            <button key={i} type="button" className="chip" data-chip={i} aria-pressed={i === n} title={pack.labels[i]}>
              {kind === "themes" ? <i /> : null}{label}
            </button>
          ))}
        </div>
      </div>
      <GlintWindow lang={lang} system={system} label={windowLabel(fitting, lang)} />
      {kind === "icons" ? <Samples lang={lang} /> : null}
      <div className="note x-below">
        <p data-how="" hidden={!pack}>{rich(fill(t.how, { word: pack?.word ?? "" }), { lang, system, values: {} })}</p>
        <span data-with="" hidden={!!goes}>{fill(kind === "themes" ? t.worn_icons : t.worn_theme, { name: kind === "themes" ? names.icons : names.theme })}</span>
        <button type="button" className={`${buttonVariants({ variant: "outline", size: "sm" })} scripted`} data-put={goes?.id ?? ""} data-slot="button" hidden={!goes}>
          {goes ? fill(t.put_on, { name: goes.name }) : ""}
        </button>
        <a className={buttonVariants({ size: "sm" })} data-to="" data-slot="button" href={pack ? packHref(pack, lang) : pagePath(lang, "/extensions/")}
          rel={pack?.vsx && "nofollow noopener"} hidden={!pack}>{pack?.vsx ? t.to_vsx : t.to_page}</a>
      </div>
    </section>
  );
}

/** The page of one kind. Themes and icons have the window beside their list. */
export function KindPage({ lang, system, index, fitting, kind }: Shown & { kind: Kind }) {
  const t = catalogTexts(lang);
  const shown = { lang, system, index, fitting };
  const packs = kind === "themes" || kind === "icons" ? kind : undefined;
  const light = isLight(fitting);
  const grounds: [ground: string, name: string, on: boolean][] = kind === "themes"
    ? [["", t.filter_all, true], ["0", t.filter_dark, false], ["1", t.filter_light, false]]
    : [["0", t.ground_dark, !light], ["1", t.ground_light, light]];
  return (
    <main className="wrap">
      {packs ? <Sheets of={sheetsOf(fitting, "all")} /> : null}
      <div className="inner">
        <FittingRoom room={roomOf(fitting, lang, packs ?? "lists", packs)} light={light}>
          <PageHead title={t[`heading_${kind}`]} />
          <Bar {...shown} kind={kind} />
          {packs ? (
            <div className="x-split x-lists">
              <section aria-label={t[packs]}>
                <div className="x-grounds scripted">
                  <div className="seg" role="group" aria-label={kind === "themes" ? t.filter : t.ground}>
                    {grounds.map(([ground, name, on]) => (
                      <button key={ground} type="button" data-ground={ground} aria-pressed={on}>{name}</button>
                    ))}
                  </div>
                  <small className="note" data-listed="">{listed(lang, t, packs, fitting.packs[packs].map(({ lights }) => lights))}</small>
                </div>
                <Found lang={lang} />
                <ul className={packs === "icons" ? "x-packs coat" : "x-packs"} data-group={packs}>
                  {fitting.packs[packs].map((pack) => (
                    <PackCard key={pack.id} pack={pack} lang={lang} worn={packs === "themes" ? fitting.worn.theme : fitting.worn.icons} />
                  ))}
                </ul>
              </section>
              <Stage lang={lang} system={system} fitting={fitting} kind={packs} />
            </div>
          ) : (
            <div className="x-lists">
              <Found lang={lang} />
              <section className="x-group" data-group={kind} aria-label={t[kind]}>
                <Extensions category={kind} cards={cardsOf(index, lang).filter((card) => card.category === kind)} lang={lang} />
              </section>
            </div>
          )}
          <p className="note x-note">{t.owners}</p>
        </FittingRoom>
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
        <PageHead title={t.heading} lede={rich(t.unavailable, { lang, system, values: {} })} />
      </div>
    </main>
  );
}
