// What the catalog's pages do with a script: the search, trying on, the filters and the keys. The server has drawn every
// pack, and dressed the window in what the visitor picked last; this only hides, marks and dresses what is there. Two
// things are kept apart: what is picked, which the cookie remembers, and what a filter forces on the window.
import type { CatalogLang } from "./catalog.ts";
import { foundVariant, splitNames, typedWords, variantWords } from "./search.ts";
import { fill, listed } from "./words.ts";
import { CARD_COLORS, COLORS, colorOf, dotOf, DOTS, isLong, parsePicked, pickedIn, samePick, shortLabels, wearCookie, wearPath,
  type IconRow, type Pick, type Picked, type Table, type ThemeRow } from "./wear.ts";

type Part = "theme" | "icons";

export type Room = {
  /** "lists" are the connectors and the languages, which nothing tries on. */
  page: "all" | "themes" | "icons" | "lists" | "pack";
  /** What the page tries on: its list, or its one pack. */
  part: Part;
  /** The colors of every variant. */
  table: string;
  /** Glint's own icons, on a dark ground and on a light one. */
  own: [dark: string, light: string];
  /** What the window wears when nothing is picked. */
  first: { theme: Pick; icons: Pick };
  picked: Picked;
  /** What the server drew the window in. */
  worn: { theme: Pick; icons: Pick };
  /** The first dark theme and the first light one. */
  grounds: [dark: Pick, light: Pick];
  /** The pack of the other kind that goes with a pack of this page's. */
  pairs: Record<string, string>;
  /** The names of the packs that can come on and are not in this page's list. */
  names: Record<string, string>;
  words: Record<"window" | "found" | "all_found" | "place" | "dark" | "light" | "put_on" | "with" | "to_page" | "to_vsx"
    | "count_themes" | "count_packs" | "in_packs", string>;
};

/** What a list shows: a pack, a connector, a language. */
type Entry = {
  el: HTMLElement;
  find: string;
  names: string[];
  lights: string;
  /** The variant that its card shows, or -1 while it is not found. */
  n: number;
};
type Card = Entry & { id: string; kind: "themes" | "icons"; link: HTMLAnchorElement; bare: boolean; drawn: number };
/** How many of a kind the page with every kind shows. */
const SHELF = 6;
const NARROW = "(max-width: 860px)";

const url = (path: string) => `url(${path})`;

function entryOf(el: HTMLElement): Entry {
  const { find = "", names, lights = "" } = el.dataset;
  return { el, find, lights, names: names ? variantWords(splitNames(names), lights) : [], n: 0 };
}

function cardOf(el: HTMLElement, kind: string): Entry | Card {
  const id = el.dataset.pack;
  if (id === undefined) return entryOf(el);
  return { ...entryOf(el), id, kind: kind as Card["kind"], link: el.querySelector<HTMLAnchorElement>("a.hit")!, bare: el.dataset.bare !== undefined, drawn: 0 };
}

const isCard = (entry: Entry): entry is Card => "id" in entry;

/** Sets `values` on an element, or takes them off it: then its sheet says them again. */
function dress(el: HTMLElement, values: Record<string, string>, on: boolean) {
  for (const [name, value] of Object.entries(values)) {
    if (on) el.style.setProperty(name, value);
    else el.style.removeProperty(name);
  }
}

const cardColors = ([, , colors]: ThemeRow) => Object.fromEntries(CARD_COLORS.map((name) => [`--c-${name}`, colorOf(colors, name)]));
const dotColors = ([, , colors]: ThemeRow) => { const [ground, accent] = dotOf(colors); return { "--e": ground, "--a": accent }; };
const pictures = ([, dark, light]: IconRow) => ({ "--p": url(wearPath(`${dark}.png`)), "--q": url(wearPath(`${light}.png`)) });

/** Starts the page's room, until `closed` ends it. */
export function open(root: HTMLElement, room: Room, closed: AbortSignal): void {
  const { page, words: say } = room;
  const one = <T extends HTMLElement = HTMLElement>(name: string) => root.querySelector<T>(`[data-${name}]`);
  const all = <T extends HTMLElement = HTMLElement>(name: string) => [...root.querySelectorAll<T>(`[data-${name}]`)];
  const on = (type: string, listener: (event: Event) => void) => root.addEventListener(type, listener, { signal: closed });
  const narrow = matchMedia(NARROW);

  const field = one<HTMLInputElement>("field");
  const said = one("said");
  const empty = one("empty");
  const groups = all("group").map((el) => ({
    el,
    kind: el.dataset.group!,
    entries: [...el.querySelectorAll<HTMLElement>("[data-find]")].map((item) => cardOf(item, el.dataset.group!)),
    more: el.querySelector<HTMLAnchorElement>("[data-more]"),
    shown: [] as Entry[],
  }));
  const cards = groups.flatMap(({ entries }) => entries.filter(isCard));
  const byElement = new Map(cards.map((card) => [card.el, card]));
  const mine = room.part;
  const kindOf = { theme: "themes", icons: "icons" } as const;
  const partOf = ({ kind }: Card): Part => (kind === "themes" ? "theme" : "icons");

  // ------------------------------------------------------------------ what is worn

  const picked: Picked = { ...room.picked };
  const forced: Picked = { theme: null, icons: null };
  const base = (part: Part): Pick => picked[part] ?? room.first[part];
  const worn = (part: Part): Pick => forced[part] ?? base(part);
  /** The variant of an entry that the window wears, or -1. The page with every kind marks no card. */
  function variantOn(entry: Entry): number {
    if (page === "all" || !isCard(entry)) return -1;
    const { id, n } = worn(partOf(entry));
    return id === entry.id ? n : -1;
  }
  /** Where the pack that is worn stands among the cards, whichever variant its card shows, or -1. */
  const standsAt = (shown: Card[]) => shown.findIndex((card) => variantOn(card) >= 0);
  // A pack's own page wears that pack, picked or not.
  for (const part of ["theme", "icons"] as const) if (!samePick(room.worn[part], base(part))) forced[part] = room.worn[part];
  /** What the filter of the themes asks for: "0" dark, "1" light, as in `lights`. */
  let ground = "";
  /** Whether something was looked for since the last pick. */
  let sought = false;

  let table: Table | null = null;
  let loading: Promise<boolean> | null = null;
  /** The colors of every variant, asked for once the page is drawn, and again after a failure. */
  function load(): Promise<boolean> {
    return (loading ??= fetch(room.table)
      .then((answer) => (answer.ok ? answer.json() : Promise.reject(new Error(`${answer.status}`))))
      .then((colors: Table) => {
        if (closed.aborted) return false;
        table = colors;
        render();
        return true;
      })
      .catch(() => {
        loading = null;
        return false;
      }));
  }
  const themeRow = ({ id, n }: Pick): ThemeRow | undefined => table?.themes[id]?.[n];
  const iconRow = ({ id, n }: Pick): IconRow | undefined => table?.icons[id]?.[n];

  function pick(what: Partial<Record<Part, Pick | null>>) {
    for (const [part, value] of Object.entries(what) as [Part, Pick | null][]) [picked[part], forced[part]] = [value, null];
    // The other part stays as the cookie has it, also when the store could not show it as the page was drawn.
    document.cookie = wearCookie({ ...pickedIn(document.cookie), ...what });
    sought = false;
    // The menu reloads a page that Back restores when the cookie is not the one it was drawn with: this one knows.
    dispatchEvent(new Event("change"));
  }

  /** Puts on a theme of `light`, "0" or "1", when what is worn is not; without it, the picked one again. */
  function force(light: string) {
    forced.theme = null;
    const own = base("theme");
    const fits = (row: ThemeRow | undefined) => !light || row?.[1] === Number(light);
    if (fits(themeRow(own))) return;
    const n = table!.themes[own.id].findIndex(fits);
    const first = page === "themes" ? shownCards().find((card) => !card.bare) : undefined;
    forced.theme = n >= 0 ? { id: own.id, n } : first ? { id: first.id, n: first.n } : room.grounds[Number(light)];
  }

  // ------------------------------------------------------------------ the lists

  const pages = new Map<string, Promise<Document>>();
  /** Another page of the catalog, asked for once. */
  function pageAt(path: string): Promise<Document> {
    const known = pages.get(path);
    if (known) return known;
    const asked = fetch(path).then((answer) => (answer.ok ? answer.text() : Promise.reject(new Error(`${answer.status}`))))
      .then((html) => new DOMParser().parseFromString(html, "text/html"));
    asked.catch(() => pages.delete(path));
    pages.set(path, asked);
    return asked;
  }

  /** Whether every pack is here to be searched. The page with every kind has six of each until something is typed. */
  let whole = !groups.some(({ more }) => more);
  let gathering: Promise<void> | null = null;
  /** Brings the packs that a shelf does not show from the page of their kind. */
  function gather(): Promise<void> {
    if (whole) return Promise.resolve();
    return (gathering ??= Promise.all(groups.map(async ({ el, kind, entries, more }) => {
      if (!more) return;
      const { body } = await pageAt(more.pathname);
      if (closed.aborted) return;
      const here = new Set(entries.map((entry) => entry.el.dataset.pack));
      for (const item of body.querySelectorAll<HTMLElement>(`[data-group="${kind}"] > [data-pack]`)) {
        if (here.has(item.dataset.pack)) continue;
        item.hidden = true;
        el.querySelector("ul")!.append(item);
        const card = cardOf(item, kind) as Card;
        entries.push(card);
        cards.push(card);
        byElement.set(item, card);
      }
    })).then(() => { whole = true; }).catch(() => { gathering = null; }));
  }

  const typed = () => typedWords(field?.value ?? "");
  const shownCards = () => groups.flatMap(({ shown }) => shown.filter(isCard));

  /** Shows what the words and the filter leave. */
  function list() {
    const words = typed();
    let count = 0;
    for (const { el, entries, more, shown } of groups) {
      const found = entries.filter((entry) => {
        entry.n = foundVariant(words, entry.find, entry.names, (n) => !ground || entry.lights[n] === ground, variantOn(entry));
        return entry.n >= 0;
      });
      shown.splice(0, Infinity, ...(more ? found.slice(0, SHELF) : found));
      const visible = new Set(shown);
      for (const entry of entries) entry.el.hidden = !visible.has(entry);
      // A shelf that does not know all of its kind yet keeps the link to them.
      el.hidden = !found.length && (whole || !more);
      count += found.length;
      if (more) {
        more.dataset.text ??= more.textContent;
        more.textContent = words.length && whole ? fill(say.all_found, { count: found.length }) : more.dataset.text;
      }
    }
    if (empty) empty.hidden = count > 0 || !whole;
    // The words go along to another kind.
    const query = words.length ? `?q=${encodeURIComponent(field!.value.trim())}` : "";
    for (const link of [...all<HTMLAnchorElement>("kind"), ...groups.flatMap(({ more }) => more ?? [])]) link.href = link.pathname + query;
    const much = one("listed");
    if (much) much.textContent = listed(document.documentElement.lang as CatalogLang, say, page, shownCards().map(({ lights }) => lights), ground);
  }

  function drawCard(card: Card) {
    const { n } = card;
    // The search can have found another variant of the pack that is worn: its card is not what the window shows.
    const isWorn = n === variantOn(card);
    const rows = card.kind === "themes" ? table!.themes[card.id] : table!.icons[card.id];
    if (card.bare || !rows) return;
    card.el.classList.toggle("coat", isWorn);
    if (isWorn) card.link.setAttribute("aria-current", "true");
    else card.link.removeAttribute("aria-current");
    // The worn card has the colors of the window, and one with its first variant those of its sheet.
    const at = isWorn ? 0 : n;
    if (card.drawn !== at) {
      card.drawn = at;
      dress(card.el, card.kind === "themes" ? cardColors(rows[at] as ThemeRow) : pictures(rows[at] as IconRow), at > 0);
    }
    const dots = card.el.querySelector(".dots");
    if (!dots) return;
    const fitting = rows.map((_, i) => i).filter((i) => !ground || card.lights[i] === ground);
    for (const [i, dot] of [...dots.querySelectorAll("i")].entries()) {
      const variant = fitting[i];
      dot.hidden = variant === undefined;
      if (dot.hidden) continue;
      dot.dataset.n = `${variant}`;
      dot.title = rows[variant][0];
      dot.toggleAttribute("data-on", isWorn && variant === n);
      dress(dot, dotColors(rows[variant] as ThemeRow), variant !== i);
    }
    dots.lastElementChild!.textContent = fitting.length > DOTS ? `+${fitting.length - DOTS}` : "";
  }

  // ------------------------------------------------------------------ the window and what is beside it

  const coat = new CSSStyleSheet();
  document.adoptedStyleSheets.push(coat);
  closed.addEventListener("abort", () => { document.adoptedStyleSheets = document.adoptedStyleSheets.filter((sheet) => sheet !== coat); });

  function chips(strip: HTMLElement, { id, n }: Pick) {
    const rows: (ThemeRow | IconRow)[] = table![kindOf[mine]][id] ?? [];
    if (strip.dataset.of !== id) {
      strip.dataset.of = id;
      const names = shortLabels(rows.map(([label]) => label));
      strip.replaceChildren(...names.map((name, i) => {
        const chip = document.createElement("button");
        Object.assign(chip, { type: "button", className: "chip", textContent: name, title: rows[i][0] });
        if (mine === "theme") chip.prepend(document.createElement("i"));
        return chip;
      }));
    }
    for (const [i, chip] of [...strip.querySelectorAll("button")].entries()) {
      chip.dataset.chip = `${i}`;
      chip.hidden = ground !== "" && `${rows[i][1]}` !== ground;
      chip.ariaPressed = `${i === n}`;
      if (mine === "theme") dress(chip, dotColors(rows[i] as ThemeRow), true);
      if (i !== n) continue;
      const [left, right] = [chip.offsetLeft - strip.offsetLeft, chip.offsetLeft - strip.offsetLeft + chip.offsetWidth];
      if (left < strip.scrollLeft || right > strip.scrollLeft + strip.clientWidth) strip.scrollTo({ left: left - 24, behavior: "instant" });
    }
  }

  const nameOf = (id: string) => room.names[id] ?? cards.find((card) => card.id === id)?.link.textContent ?? "";
  const place = () => {
    const shown = shownCards();
    const at = standsAt(shown);
    return at < 0 ? "" : fill(say.place, { at: at + 1, all: shown.length });
  };

  function drawStage(themeName: string, light: boolean) {
    const { id } = worn(mine);
    const card = cards.find((it) => it.id === id);
    const name = one("name")!;
    name.textContent = nameOf(id);
    name.toggleAttribute("data-long", isLong(name.textContent));
    const mark = one("lightness");
    if (mark) mark.textContent = light ? say.light : say.dark;
    one("place")!.textContent = place();
    chips(one("chips")!, worn(mine));
    const to = one<HTMLAnchorElement>("to")!;
    one("how")!.hidden = to.hidden = !card;
    if (card) {
      const { word } = card.el.dataset;
      one("how")!.querySelector("code")!.textContent = word ?? id;
      to.textContent = word === undefined ? say.to_page : say.to_vsx;
      to.href = card.link.href;
      to.rel = card.link.rel;
    }
    const pair = room.pairs[id];
    const other = worn(mine === "theme" ? "icons" : "theme");
    const [put, rest] = [one("put")!, one("with")!];
    const goes = pair !== undefined && pair !== other.id;
    const focused = document.activeElement === put;
    put.hidden = !goes;
    rest.hidden = goes;
    if (goes) {
      put.dataset.put = pair;
      put.textContent = fill(say.put_on, { name: nameOf(pair) });
    }
    rest.textContent = fill(say.with, { name: mine === "theme" ? nameOf(other.id) : themeName });
    // The button has done its work and is gone; the keyboard stays beside it.
    if (focused && !goes) to.focus({ preventScroll: true });
  }

  function render() {
    list();
    const theme = themeRow(worn("theme"));
    if (!table || !theme) return;
    const [label, light, colors] = theme;
    const icons = iconRow(worn("icons"));
    const looks = icons ? pictures(icons) : { "--p": url(room.own[0]), "--q": url(room.own[1]) };
    const values = { ...Object.fromEntries(COLORS.map((name) => [`--c-${name}`, colorOf(colors, name)])), ...looks };
    coat.replaceSync(`.coat{${Object.entries(values).map(([name, value]) => `${name}:${value}`).join(";")}}`);
    root.toggleAttribute("data-light", light === 1);
    const { id } = worn("icons");
    // Of a pack with several variants of its icons the name says which.
    one("window")!.ariaLabel = fill(say.window, { theme: label, icons: icons && table.icons[id].length > 1 ? icons[0] : nameOf(id) });
    // One that the words do not find is not seen, and shows no variant until it is.
    for (const card of cards) if (card.n >= 0) drawCard(card);
    if (page === "themes" || page === "icons") {
      drawStage(label, light === 1);
      for (const button of all("ground")) {
        button.ariaPressed = `${button.dataset.ground === (page === "themes" ? ground : `${light}`)}`;
      }
      tabStop();
    }
    for (const link of all("set")) {
      const set = parsePicked(link.dataset.set);
      const isOn = samePick(set.theme, worn("theme")) && samePick(set.icons ?? room.first.icons, worn("icons"));
      link.ariaPressed = `${isOn}`;
    }
    for (const button of all("try")) button.ariaPressed = `${Number(button.dataset.try) === worn(mine).n}`;
  }

  /** The list is one stop of the Tab key: what is worn, else the first. */
  function tabStop() {
    const shown = shownCards();
    const stop = shown[Math.max(standsAt(shown), 0)];
    for (const card of shown) card.link.tabIndex = card === stop ? 0 : -1;
  }

  // ------------------------------------------------------------------ picking

  /** Changes the page and keeps `el` where it is on the screen, but never under the window. */
  function still(el: Element, change: () => void) {
    const before = el.getBoundingClientRect().top;
    change();
    scrollBy({ top: el.getBoundingClientRect().top - before, behavior: "instant" });
    const stage = narrow.matches ? one("stage") : null;
    const covered = stage ? stage.getBoundingClientRect().bottom + 8 - el.getBoundingClientRect().top : 0;
    if (covered > 0) scrollBy({ top: -covered, behavior: "instant" });
  }

  const tell = (text: string) => { if (said) said.textContent = text; };
  const searching = (is: boolean) => root.toggleAttribute("data-searching", is);

  /** What a click on a card puts on: the variant of the dot, or the one that the card shows. */
  async function wear(card: Card, dot: HTMLElement | null) {
    const at = dot ? Number(dot.dataset.n ?? [...dot.parentElement!.children].indexOf(dot)) : undefined;
    if (!(await load()) || !table![card.kind][card.id]) return location.assign(card.link.href);
    const put = () => {
      pick({ [partOf(card)]: { id: card.id, n: at ?? card.n } });
      render();
    };
    if (page === "all") {
      // The window is dressed before the browser leaves: Back can bring this very page.
      put();
      return location.assign(groups.find(({ entries }) => entries.includes(card))!.more!.href);
    }
    still(card.el, () => {
      searching(false);
      put();
    });
  }

  /** Puts on a card that the keys or the buttons went to, and brings it into view. */
  function goTo(card: Card) {
    pick({ [mine]: { id: card.id, n: card.n } });
    render();
    card.el.scrollIntoView({ block: "nearest", behavior: "instant" });
  }

  function step(by: number) {
    const shown = shownCards().filter(({ bare }) => !bare);
    if (!shown.length) return;
    const at = standsAt(shown);
    const own = shown[at];
    // What the words found of the pack that is worn comes before the packs beside it.
    if (own && sought && own.n !== variantOn(own)) goTo(own);
    else goTo(shown[at < 0 ? (by > 0 ? 0 : shown.length - 1) : (at + by + shown.length) % shown.length]);
    tell(`${nameOf(worn(mine).id)}, ${place()}`);
  }

  /** The buttons, by the attribute that names each. */
  const buttons: Record<string, (value: string) => void> = {
    step: (value) => step(Number(value)),
    try: (value) => buttons.chip(value),
    chip: (value) => { pick({ [mine]: { id: worn(mine).id, n: Number(value) } }); render(); },
    put: (value) => { pick({ [mine === "theme" ? "icons" : "theme"]: { id: value, n: 0 } }); render(); tell(one("window")!.ariaLabel ?? ""); },
    set: (value) => { pick(parsePicked(value)); render(); },
    ground: (value) => {
      if (page === "themes") ground = value;
      list();
      force(value);
      render();
      if (typed().length) nothing();
    },
    clear: () => {
      field!.value = "";
      ground = "";
      if (table && page === "themes") force("");
      search();
      field!.focus();
      // Nothing is looked for any more, and the window is back.
      searching(false);
    },
  };

  on("click", (event) => {
    const { target, button, metaKey, ctrlKey, shiftKey, altKey, detail } = event as MouseEvent;
    if (!(target instanceof Element) || button !== 0 || metaKey || ctrlKey || shiftKey || altKey) return;
    const pressed = target.closest<HTMLElement>(Object.keys(buttons).map((name) => `[data-${name}]:is(button, [role="button"])`).join());
    if (pressed) {
      event.preventDefault();
      const name = Object.keys(buttons).find((it) => pressed.dataset[it] !== undefined)!;
      const press = () => buttons[name](pressed.dataset[name]!);
      if (name === "clear") press();
      // Without the colors a set is the link that it was, and a button has nothing to show.
      else void load().then((ready) => { if (ready) press(); else if (pressed instanceof HTMLAnchorElement) location.assign(pressed.href); });
      return;
    }
    // Enter on a card follows its link: a click by a key counts no presses.
    const card = byElement.get(target.closest<HTMLElement>("[data-pack]")!);
    const dot = target.closest<HTMLElement>(".dots i");
    if (!card || card.bare || !detail || !(dot || target.closest("a.hit"))) return;
    event.preventDefault();
    void wear(card, dot);
  });

  on("keydown", (event) => {
    const { target, key, metaKey, ctrlKey, shiftKey, altKey } = event as KeyboardEvent;
    if (!(target instanceof HTMLElement) || metaKey || ctrlKey || shiftKey || altKey) return;
    if (key === " " && target.getAttribute("role") === "button") {
      event.preventDefault();
      return target.click();
    }
    const card = page === "themes" || page === "icons" ? cards.find(({ link }) => link === target) : undefined;
    if (!card) return;
    const shown = shownCards();
    const at = shown.indexOf(card);
    const columns = shown.filter(({ el }) => el.offsetTop === shown[0].el.offsetTop).length;
    const moves: Record<string, [from: number, by: number]> = {
      ArrowRight: [at + 1, 1], ArrowLeft: [at - 1, -1], ArrowDown: [at + columns, columns], ArrowUp: [at - columns, -columns],
      Home: [0, 1], End: [shown.length - 1, -1],
    };
    if (!Object.hasOwn(moves, key)) return;
    event.preventDefault();
    let [to] = moves[key];
    while (shown[to]?.bare) to += moves[key][1];
    const next = shown[to];
    if (!next) return;
    next.link.focus({ preventScroll: true });
    void load().then((ready) => { if (ready && document.activeElement === next.link) goTo(next); });
  });

  // ------------------------------------------------------------------ the search

  /** When this kind has nothing, the kinds that have it, each from its page; "Other" is on the page with every kind. */
  async function nothing() {
    const line = one("elsewhere")!;
    line.hidden = true;
    if (page === "all" || one("empty")!.hidden) return;
    const words = typed();
    const kinds = all<HTMLAnchorElement>("kind").filter((link) => !link.ariaCurrent);
    const counts = await Promise.all(kinds.map(async (link) => {
      const there = await pageAt(link.pathname).catch(() => null);
      const entries = [...there?.querySelectorAll<HTMLElement>(`[data-group="${link.dataset.kind}"] [data-find]`) ?? []].map(entryOf);
      return entries.filter(({ find, names }) => foundVariant(words, find, names) >= 0).length;
    }));
    if (typed().join(" ") !== words.join(" ")) return;
    const links = kinds.flatMap((link, i) => {
      if (!counts[i]) return [];
      const to = document.createElement("a");
      to.href = link.href;
      to.textContent = `${link.firstChild!.textContent!.trim()} ${counts[i]}`;
      return [" ", to];
    });
    line.replaceChildren(line.dataset.elsewhere!, ...links);
    line.hidden = !links.length;
  }

  function search() {
    const words = typed();
    const top = one("top")!;
    root.toggleAttribute("data-words", words.length > 0);
    render();
    if (!words.length) return tell("");
    // What was found is right under the bar.
    if (page === "all" || narrow.matches || top.getBoundingClientRect().top < 0) top.scrollIntoView({ block: "start", behavior: "instant" });
    sought = true;
    if (!whole) return void gather().then(() => { if (whole && typed().length) search(); });
    const count = groups.reduce((sum, { entries }) => sum + entries.filter(({ n }) => n >= 0).length, 0);
    tell(`${say.found} ${count}`);
    void nothing();
  }

  /** What a finger or the mouse is on, from the press to the release. */
  let press: Element | null = null;
  addEventListener("mousedown", ({ target }) => { press = target instanceof Element ? target : null; }, { capture: true, signal: closed });
  addEventListener("mouseup", () => { press = null; }, { signal: closed });

  /** Shows the window again after a press on `at`, if nothing is looked for. */
  function endSearch(at: Element) {
    if (!root.hasAttribute("data-searching") || typed().length || document.activeElement === field) return;
    if (at.closest("[data-pack], [data-ground]")) still(at, () => searching(false));
    else searching(false);
  }

  if (field) {
    const hear = (type: string, listener: () => void) => field.addEventListener(type, listener, { signal: closed });
    // On a phone the window makes room for what is found, until something is picked.
    hear("focus", () => { searching(true); void gather(); });
    hear("blur", () => {
      if (typed().length) return;
      // A press takes the focus away before it is a click. The window waits for that, or what was pressed would go down
      // from under the finger, and the click with it.
      const at = press;
      if (at) addEventListener("mouseup", () => setTimeout(() => endSearch(at)), { once: true, signal: closed });
      else searching(false);
    });
    hear("input", () => { searching(typed().length > 0); search(); });
    // Coming back, a browser can have kept what was typed; another kind sends its words in the address.
    if (!field.value) field.value = new URLSearchParams(location.search).get("q") ?? "";
    if (field.value) search();
  }
  // On a phone the kinds are one row that slides: this page's own is in sight.
  const kinds = one("kinds");
  const here = kinds?.querySelector<HTMLElement>("[aria-current]");
  if (kinds && here) kinds.scrollLeft = here.offsetLeft + here.offsetWidth / 2 - kinds.clientWidth / 2;
  for (const link of all("set")) link.setAttribute("role", "button");
  root.dataset.ready = "";
  if (page !== "lists") void load();
}
