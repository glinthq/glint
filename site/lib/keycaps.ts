// A chord as it is pressed, in the words and in the switches: each key is in a cap of its own.

import { cache, createElement, type ReactNode } from "react";

import { keysFor, type System } from "./os.ts";

const keys = (text: string) => text.split(/([⌘⇧⌥⌃+])/u).filter(Boolean);
const cap = (key: string) => createElement("kbd", { key }, key);

// Chords repeat on a page. Reuse each step in the server tree, keeping Ctrl and Shift whole and the plus signs as text.
const step = cache((text: string, index: number) =>
  createElement("span", { key: index }, ...keys(text).map((key) => (key === "+" ? key : cap(key)))));

/** The caps of `chord` in `system`'s keys: ⌘K ⌘T is four of them. They keep their order inside an Arabic text too. */
export function keycaps(chord: string, system: System): ReactNode {
  const shown = keysFor(chord, system);
  if (!shown.includes(" ") && keys(shown).length === 1) return createElement("kbd", { dir: "ltr" }, shown);
  return createElement("span", { className: "keys", dir: "ltr" },
    ...shown.split(/( )/).map((part, i) => (part === " " ? part : step(part, i))));
}
