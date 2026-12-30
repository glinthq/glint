// The visitor's system, as the server reads it from the request, and what follows from it: the
// download button, the other systems and the keys.

import type { Lang } from "./langs.ts";

export type { Lang } from "./langs.ts";
export type System = "mac" | "windows" | "linux" | "other";
/** Where a link is drawn: the landing page, the install page or any other page. */
export type Where = "landing" | "install" | "other";

export const DL = "https://dl.tryglint.dev";
/** Glint's code: the menu, the footer, the copies for agents and the structured data link it. */
export const REPOSITORY = "https://github.com/glinthq/glint";

/**
 * The system named by `Sec-CH-UA-Platform` when the request has it (Chrome and Edge send it
 * unasked), otherwise by the `User-Agent`. The rows are tried top to bottom.
 */
export function systemOf(hint: string | null | undefined, userAgent: string | null | undefined): System {
  if (hint != null && hint.trim() !== "") {
    switch (hint.trim().replace(/^"|"$/g, "")) {
      case "macOS":
        return "mac";
      case "Windows":
        return "windows";
      case "Linux":
        return "linux";
      default:
        return "other";
    }
  }
  const agent = userAgent ?? "";
  if (agent.includes("Windows NT")) return "windows";
  if (/iPhone|iPad|Android|CrOS/.test(agent)) return "other";
  if (agent.includes("Macintosh")) return "mac";
  if (/Linux|X11/.test(agent)) return "linux";
  return "other";
}

/** The address of a page of the site in `lang`: `/install/`, `/ru/install/`, `/zh/install/`. */
export function pagePath(lang: Lang, path: string): string {
  return lang === "en" ? path : `/${lang}${path}`;
}

/** The download button's label for each system, in each language. */
const LABELS: Record<System, Record<Lang, string>> = {
  mac: {
    en: "Download for macOS",
    ru: "Скачать для macOS",
    zh: "下载 macOS 版",
    hi: "macOS के लिए डाउनलोड करें",
    es: "Descargar para macOS",
    ar: "تنزيل لنظام macOS",
    fr: "Télécharger pour macOS",
    bn: "macOS-এর জন্য ডাউনলোড করুন",
    pt: "Baixar para macOS",
    id: "Unduh untuk macOS",
  },
  windows: {
    en: "Download for Windows",
    ru: "Скачать для Windows",
    zh: "下载 Windows 版",
    hi: "Windows के लिए डाउनलोड करें",
    es: "Descargar para Windows",
    ar: "تنزيل لنظام Windows",
    fr: "Télécharger pour Windows",
    bn: "Windows-এর জন্য ডাউনলোড করুন",
    pt: "Baixar para Windows",
    id: "Unduh untuk Windows",
  },
  linux: {
    en: "Install on Linux",
    ru: "Установить на Linux",
    zh: "在 Linux 上安装",
    hi: "Linux पर इंस्टॉल करें",
    es: "Instalar en Linux",
    ar: "تثبيت على Linux",
    fr: "Installer sur Linux",
    bn: "Linux-এ ইনস্টল করুন",
    pt: "Instalar no Linux",
    id: "Pasang di Linux",
  },
  other: {
    en: "Download Glint",
    ru: "Скачать Glint",
    zh: "下载 Glint",
    hi: "Glint डाउनलोड करें",
    es: "Descargar Glint",
    ar: "تنزيل Glint",
    fr: "Télécharger Glint",
    bn: "Glint ডাউনলোড করুন",
    pt: "Baixar Glint",
    id: "Unduh Glint",
  },
};

export type Link = { label: string; href: string; external: boolean };

/**
 * Where on a page a link to a file is: the landing page's main button, the menu's button, the
 * landing page's "other systems" and the install page's buttons. The link says it as `?from=`, and
 * the update worker records it with the download.
 */
export type Place = "hero" | "menu" | "others" | "install";

function fileLink(system: "mac" | "windows", from: Place): string {
  return `${DL}/download/${system}?from=${from}`;
}

/** Where the Linux install command is, seen from a page. */
function linuxCommand(lang: Lang, where: Where): string {
  if (where === "landing") return "#install-linux";
  if (where === "install") return "#linux";
  return `${pagePath(lang, "/install/")}#linux`;
}

/** The download button for `system` at `from` on the page: its label and where it leads. */
export function downloadButton(system: System, lang: Lang, where: Where, from: Place): Link {
  const label = LABELS[system][lang];
  switch (system) {
    case "mac":
    case "windows":
      return { label, href: fileLink(system, from), external: true };
    case "linux":
      return { label, href: linuxCommand(lang, where), external: false };
    default:
      return { label, href: pagePath(lang, "/install/"), external: false };
  }
}

const NAMES: Record<Exclude<System, "other">, string> = {
  mac: "macOS",
  windows: "Windows",
  linux: "Linux",
};

/**
 * "Another system:": the two systems that are not the visitor's, or all three when the
 * system is other. macOS and Windows link their file, Linux its install command.
 */
export function otherSystems(system: System, lang: Lang, where: Where): Link[] {
  return (["mac", "windows", "linux"] as const)
    .filter((s) => s !== system)
    .map((s) =>
      s === "linux"
        ? { label: NAMES[s], href: linuxCommand(lang, where), external: false }
        : { label: NAMES[s], href: fileLink(s, "others"), external: true },
    );
}

/** The system whose keys and window controls a page shows: macOS for other. */
export function shownSystem(system: System): "mac" | "windows" | "linux" {
  return system === "other" ? "mac" : system;
}

const MODIFIERS: Record<string, string> = { "⌃": "Ctrl", "⌘": "Ctrl", "⇧": "Shift", "⌥": "Alt" };
const ORDER = ["Ctrl", "Shift", "Alt"];
/** A chord: one or more macOS modifiers, then the key, if one follows. */
const CHORD =
  /([⌃⌥⇧⌘]+)(Enter|Return|Tab|Escape|Esc|Space|Backspace|Delete|PageUp|PageDown|Home|End|F\d{1,2}|[A-Z0-9]|[+\-−=,./[\]\\;'↑↓←→])?/gu;

/**
 * Text with its key chords in `system`'s keys. macOS keeps ⌘ and ⇧; Windows and Linux read
 * them in VS Code's order: `⇧⌘V` is Ctrl+Shift+V, `⌘K V` is Ctrl+K V, `⌥⌘B` is Ctrl+Alt+B.
 */
export function keysFor(text: string, system: System): string {
  if (shownSystem(system) === "mac") return text;
  return text.replace(CHORD, (_, modifiers: string, key: string | undefined) => {
    const names = new Set([...modifiers].map((m) => MODIFIERS[m]));
    const parts = ORDER.filter((name) => names.has(name));
    return key ? [...parts, key].join("+") : parts.join("+");
  });
}
