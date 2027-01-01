// CHANGELOG.md as the release gives it (the worker's /changelog.md), parsed into versions and
// rendered on the server. The Markdown is the subset docs/RELEASING.md uses: headings, lists, bold,
// inline code, links and paragraphs.

import { createElement as h, Fragment, type ReactNode } from "react";

import { LANG_INFO, type Lang } from "./langs.ts";
import { keysFor, type System } from "./os.ts";

export type Inline =
  | { kind: "text"; text: string }
  | { kind: "code"; text: string }
  | { kind: "b"; children: Inline[] }
  | { kind: "a"; href: string; children: Inline[] };
export type Block = { kind: "p"; inline: Inline[] } | { kind: "ul"; items: Inline[][] };
export type Summary = { area: string | null; inline: Inline[] };
export type Entry = {
  version: string;
  date: string;
  summary: Summary[];
  /** Paragraphs between the summary and the first detail section, if any. */
  intro: Block[];
  details: { title: string; blocks: Block[] }[];
};

/** Inline Markdown: `code`, **bold** and [links](url); everything else is text. */
export function inline(text: string): Inline[] {
  const out: Inline[] = [];
  const pattern = /`([^`]+)`|\*\*(.+?)\*\*|\[([^\]]+)\]\(([^)\s]+)\)/g;
  let last = 0;
  for (const match of text.matchAll(pattern)) {
    if (match.index > last) out.push({ kind: "text", text: text.slice(last, match.index) });
    if (match[1] !== undefined) out.push({ kind: "code", text: match[1] });
    else if (match[2] !== undefined) out.push({ kind: "b", children: inline(match[2]) });
    else out.push({ kind: "a", href: match[4], children: inline(match[3]) });
    last = match.index + match[0].length;
  }
  if (last < text.length) out.push({ kind: "text", text: text.slice(last) });
  return out;
}

/** Lines into blocks: list items (with their indented continuation lines) and paragraphs. */
function blocks(lines: string[]): Block[] {
  const out: Block[] = [];
  let paragraph: string[] = [];
  let list: string[] | null = null;
  const flushParagraph = () => {
    if (paragraph.length) out.push({ kind: "p", inline: inline(paragraph.join(" ")) });
    paragraph = [];
  };
  const flushList = () => {
    if (list) out.push({ kind: "ul", items: list.map(inline) });
    list = null;
  };
  for (const raw of lines) {
    const line = raw.trimEnd();
    if (line.trim() === "") {
      flushParagraph();
      flushList();
    } else if (/^[-*] /.test(line)) {
      flushParagraph();
      list ??= [];
      list.push(line.slice(2).trim());
    } else if (list && /^\s+\S/.test(line)) {
      list[list.length - 1] += " " + line.trim();
    } else {
      flushList();
      paragraph.push(line.trim());
    }
  }
  flushParagraph();
  flushList();
  return out;
}

const HEADING = /^## (\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?) [—–-] (\d{4}-\d{2}-\d{2})\s*$/;

/** Every version in the file, newest first as written. The opening paragraph is left out. */
export function parseChangelog(markdown: string): Entry[] {
  const entries: Entry[] = [];
  let lines: string[] | null = null;
  let header: RegExpExecArray | null = null;
  const finish = () => {
    if (!header || !lines) return;
    const sections: { title: string | null; lines: string[] }[] = [{ title: null, lines: [] }];
    for (const line of lines) {
      if (line.startsWith("### ")) sections.push({ title: line.slice(4).trim(), lines: [] });
      else sections[sections.length - 1].lines.push(line);
    }
    const head = blocks(sections[0].lines);
    const list = head.find((b) => b.kind === "ul");
    const summary: Summary[] = (list?.kind === "ul" ? list.items : []).map((item) => {
      const first = item[0];
      if (first?.kind === "b" && first.children.length === 1 && first.children[0].kind === "text") {
        const area = first.children[0].text.replace(/:$/, "");
        const rest = item.slice(1);
        if (rest[0]?.kind === "text") rest[0] = { kind: "text", text: rest[0].text.replace(/^\s+/, "") };
        return { area, inline: rest };
      }
      return { area: null, inline: item };
    });
    entries.push({
      version: header[1],
      date: header[2],
      summary,
      intro: head.filter((b) => b !== list),
      details: sections.slice(1).map((s) => ({ title: s.title as string, blocks: blocks(s.lines) })),
    });
  };
  let fenced = false;
  for (const line of markdown.split(/\r?\n/)) {
    // A fenced block's lines are its own, headings or not (as glint-update reads the notes).
    if (/^\s*(```|~~~)/.test(line)) fenced = !fenced;
    if (!fenced && line.startsWith("## ")) {
      finish();
      header = HEADING.exec(line);
      if (!header) throw new Error(`a version heading the notes do not use: ${line}`);
      lines = [];
    } else if (lines) {
      lines.push(line);
    }
  }
  finish();
  if (entries.length === 0) throw new Error("no versions in the release notes");
  return entries;
}

/** The summary grouped by area, in the order the areas first appear. */
export function byArea(summary: Summary[]): { area: string | null; lines: Inline[][] }[] {
  const groups: { area: string | null; lines: Inline[][] }[] = [];
  for (const item of summary) {
    let group = groups.find((g) => g.area === item.area && item.area !== null);
    if (!group) {
      group = { area: item.area, lines: [] };
      groups.push(group);
    }
    group.lines.push(item.inline);
  }
  return groups;
}

const MONTHS: Record<"en" | "ru", string[]> = {
  en: ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"],
  ru: ["января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября", "ноября", "декабря"],
};

/**
 * `2026-11-26` as `26 Nov 2026` or «26 ноября 2026»; `short` leaves the year out. The other
 * languages take their locale's own date from `Intl`, always in Latin digits.
 */
export function formatDate(iso: string, lang: Lang, short = false): string {
  const [year, month, day] = iso.split("-").map(Number);
  if (lang !== "en" && lang !== "ru") {
    const options: Intl.DateTimeFormatOptions = short
      ? { day: "numeric", month: "short", timeZone: "UTC", numberingSystem: "latn" }
      : { day: "numeric", month: "long", year: "numeric", timeZone: "UTC", numberingSystem: "latn" };
    return new Intl.DateTimeFormat(LANG_INFO[lang].locale, options).format(Date.UTC(year, month - 1, day));
  }
  const name = MONTHS[lang][month - 1];
  const shortName = lang === "ru" ? name.slice(0, name.length > 4 ? 3 : name.length) : name;
  return short ? `${day} ${shortName}` : `${day} ${name} ${year}`;
}

/** Inline Markdown as React elements, keys in the visitor's system's. */
export function renderInline(nodes: Inline[], system: System): ReactNode {
  return h(
    Fragment,
    null,
    ...nodes.map((node, i) => {
      switch (node.kind) {
        case "text":
          return keysFor(node.text, system);
        case "code":
          return h("code", { key: i }, keysFor(node.text, system));
        case "b":
          return h("b", { key: i }, renderInline(node.children, system));
        case "a":
          // The notes may link anywhere; such a link is not ours to vouch for.
          return h("a", { key: i, href: node.href, rel: "nofollow noopener" }, renderInline(node.children, system));
      }
    }),
  );
}

/** Blocks as React elements. */
export function renderBlocks(list: Block[], system: System): ReactNode {
  return h(
    Fragment,
    null,
    ...list.map((block, i) =>
      block.kind === "p"
        ? h("p", { key: i }, renderInline(block.inline, system))
        : h("ul", { key: i, className: "dashed" }, ...block.items.map((item, j) => h("li", { key: j }, renderInline(item, system)))),
    ),
  );
}

/** Plain text of inline Markdown, for the Markdown copy and tests. */
export function textOf(nodes: Inline[]): string {
  return nodes
    .map((n) => (n.kind === "text" || n.kind === "code" ? n.text : textOf(n.children)))
    .join("");
}
