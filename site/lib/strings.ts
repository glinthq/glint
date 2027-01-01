// The site's strings (content/<lang>.json, one per language of content/langs.json) and the little
// markup they may hold: <kbd>, <code>, <b>, <a href> to our addresses, five entities and the
// release's placeholders. A string is turned into React elements, never inserted as HTML.

import { createElement, Fragment, type ReactNode } from "react";

import { ORIGIN } from "./addresses.ts";
import type { Lang } from "./langs.ts";
import { keycaps } from "./keycaps.ts";
import { keysFor, type System } from "./os.ts";

export type Node =
  | { kind: "text"; text: string }
  | { kind: "placeholder"; name: Placeholder }
  | { kind: "tag"; tag: "kbd" | "code" | "b"; children: Node[] }
  | { kind: "link"; href: string; children: Node[] };

export const PLACEHOLDERS = [
  "version",
  "dmg_name",
  "windows_name",
  "linux_name",
  "recognized",
  "highlighted",
] as const;
export type Placeholder = (typeof PLACEHOLDERS)[number];

const ENTITIES: Record<string, string> = {
  "&amp;": "&",
  "&lt;": "<",
  "&gt;": ">",
  "&quot;": '"',
  "&nbsp;": " ",
};

/** Whether `href` is one of our addresses: a path, an anchor, or tryglint.dev's hosts. */
export function ourHref(href: string): boolean {
  return /^(\/(?!\/)|#|https:\/\/(dl\.)?tryglint\.dev\/)/.test(href);
}

/** The string's markup as a tree. Anything outside the rules above is an error. */
export function parse(text: string): Node[] {
  const tokens = text.split(/(<\/?[a-z]+(?:\s[^>]*)?>|&[a-z]+;|\{\{[a-z_]+\}\})/);
  const root: Node[] = [];
  const stack: { tag: string; children: Node[] }[] = [{ tag: "", children: root }];
  const top = () => stack[stack.length - 1];
  for (const token of tokens) {
    if (token === "") continue;
    if (token.startsWith("</")) {
      const tag = token.slice(2, -1);
      if (stack.length === 1 || top().tag !== tag) throw new Error(`unbalanced ${token} in ${text}`);
      stack.pop();
    } else if (token.startsWith("<")) {
      const match = /^<(kbd|code|b)>$/.exec(token) ?? /^<(a) href="([^"]+)">$/.exec(token);
      if (!match) throw new Error(`unknown markup ${token} in ${text}`);
      const node: Node =
        match[1] === "a"
          ? { kind: "link", href: match[2], children: [] }
          : { kind: "tag", tag: match[1] as "kbd" | "code" | "b", children: [] };
      if (node.kind === "link" && !ourHref(node.href)) throw new Error(`a link out of the site: ${token}`);
      top().children.push(node);
      stack.push({ tag: match[1], children: node.children });
    } else if (token.startsWith("&") && token.endsWith(";")) {
      const value = ENTITIES[token];
      if (value === undefined) throw new Error(`unknown entity ${token} in ${text}`);
      top().children.push({ kind: "text", text: value });
    } else if (token.startsWith("{{")) {
      const name = token.slice(2, -2) as Placeholder;
      if (!PLACEHOLDERS.includes(name)) throw new Error(`unknown placeholder ${token} in ${text}`);
      top().children.push({ kind: "placeholder", name });
    } else {
      if (/[<>]|&[a-z#0-9]+;?|\{\{|\}\}/i.test(token)) throw new Error(`stray markup in ${text}`);
      top().children.push({ kind: "text", text: token });
    }
  }
  if (stack.length !== 1) throw new Error(`unclosed <${top().tag}> in ${text}`);
  return root;
}

/** What fills the placeholders: the release's values, or neutral words without one. */
export type Values = Partial<Record<Placeholder, string>>;

const NEUTRAL: Record<Lang, Partial<Record<Placeholder, string>>> = {
  en: { version: "the newest version", dmg_name: "the disk image", windows_name: "the installer", linux_name: "the archive" },
  ru: { version: "новейшая версия", dmg_name: "образ диска", windows_name: "установщик", linux_name: "архив" },
  zh: { version: "最新版本", dmg_name: "磁盘映像", windows_name: "安装程序", linux_name: "压缩包" },
  hi: { version: "नवीनतम संस्करण", dmg_name: "डिस्क इमेज", windows_name: "इंस्टॉलर", linux_name: "आर्काइव" },
  es: { version: "la versión más reciente", dmg_name: "la imagen de disco", windows_name: "el instalador", linux_name: "el archivo comprimido" },
  ar: { version: "أحدث إصدار", dmg_name: "صورة القرص", windows_name: "برنامج التثبيت", linux_name: "الأرشيف" },
  fr: { version: "la dernière version", dmg_name: "l’image disque", windows_name: "le programme d’installation", linux_name: "l’archive" },
  bn: { version: "সর্বশেষ সংস্করণ", dmg_name: "ডিস্ক ইমেজ", windows_name: "ইনস্টলার", linux_name: "আর্কাইভ" },
  pt: { version: "a versão mais recente", dmg_name: "a imagem de disco", windows_name: "o instalador", linux_name: "o arquivo compactado" },
  id: { version: "versi terbaru", dmg_name: "image disk", windows_name: "penginstal", linux_name: "arsip" },
};

export type Context = { lang: Lang; system: System; values: Values };

function fill(name: Placeholder, ctx: Context): { text: string; known: boolean } {
  const value = ctx.values[name];
  if (value !== undefined) return { text: value, known: true };
  const neutral = NEUTRAL[ctx.lang][name];
  if (neutral === undefined) throw new Error(`no value for {{${name}}}`);
  return { text: neutral, known: false };
}

/** The nodes as React's, for `createElement` to take one by one: so they need no keys. */
function toReact(nodes: Node[], ctx: Context): ReactNode[] {
  const parts = nodes.map((node) => {
    switch (node.kind) {
      case "text":
        return keysFor(node.text, ctx.system);
      case "placeholder":
        return fill(node.name, ctx).text;
      case "link":
        return createElement("a", { href: node.href }, ...toReact(node.children, ctx));
      case "tag": {
        // A file name the release did not give: the neutral words, not set as code.
        const only = node.children.length === 1 ? node.children[0] : null;
        if (node.tag === "code" && only?.kind === "placeholder" && !fill(only.name, ctx).known) {
          return fill(only.name, ctx).text;
        }
        if (node.tag === "kbd" && only?.kind === "text") return keycaps(only.text, ctx.system);
        // Code reads left to right, inside Arabic too: ~/.local/bin.
        const props = node.tag === "b" ? null : { dir: "ltr" };
        return createElement(node.tag, props, ...toReact(node.children, ctx));
      }
    }
  });
  // Words that stand side by side are one text: React sets a comment between two.
  return parts.reduce<ReactNode[]>((all, part) => {
    const last = all.at(-1);
    if (typeof part === "string" && typeof last === "string") all[all.length - 1] = last + part;
    else all.push(part);
    return all;
  }, []);
}

/** The string as React elements, its keys in the visitor's system's. */
export function rich(text: string, ctx: Context): ReactNode {
  return createElement(Fragment, null, ...toReact(parse(text), ctx));
}

function flatten(nodes: Node[], ctx: Context, markdown: boolean): string {
  return nodes
    .map((node) => {
      switch (node.kind) {
        case "text":
          return markdown ? node.text : keysFor(node.text, ctx.system);
        case "placeholder":
          return fill(node.name, ctx).text;
        case "link": {
          const inner = flatten(node.children, ctx, markdown);
          if (!markdown) return inner;
          const href = node.href.startsWith("/") ? `${ORIGIN}${node.href}` : node.href;
          return `[${inner}](${href})`;
        }
        case "tag": {
          const inner = flatten(node.children, ctx, markdown);
          if (!markdown) return inner;
          return node.tag === "b" ? `**${inner}**` : `\`${inner}\``;
        }
      }
    })
    .join("");
}

/** The string as plain text, for `<title>`, `alt` and the like. */
export function plain(text: string, ctx: Context): string {
  return flatten(parse(text), ctx, false);
}

/** The string as Markdown, for /index.md: macOS keys, absolute links. */
export function markdown(text: string, ctx: Context): string {
  return flatten(parse(text), { ...ctx, system: "mac" }, true);
}
