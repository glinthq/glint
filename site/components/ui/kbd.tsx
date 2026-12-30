// shadcn's Kbd and KbdGroup, with Glint's platform-specific key names.
import { cache } from "react";
import { keysFor, type System } from "@/lib/os";

export function Kbd({ children }: { children: string }) {
  return <kbd data-slot="kbd">{children}</kbd>;
}

// The tabs and the palette share shortcuts. Reuse each step in the server
// tree, keeping Ctrl and Shift whole and the plus signs as text.
const step = cache((text: string, index: number) => (
  <span key={index}>
    {text.split(/([⌘⇧⌥⌃+])/u).filter(Boolean).map((key, i) =>
      key === "+" ? key : <Kbd key={i}>{key}</Kbd>
    )}
  </span>
));

/** Keep a two-step shortcut in reading order even inside an Arabic label. */
export function KbdGroup({ chord, system }: { chord: string; system: System }) {
  return (
    <span data-slot="kbd-group" dir="ltr">
      {keysFor(chord, system).split(/( )/).map((part, i) => part === " " ? part : step(part, i))}
    </span>
  );
}
