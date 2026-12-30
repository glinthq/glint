// The favicon in each accent. The assets step writes brand/icons/ from brand/favicon.svg and
// glint-theme; importing each file puts it under /_next/static/ with a hash of its content in its
// name, so a browser keeps every accent's icon for a year and a new palette gets new addresses.
import amber from "@/brand/icons/amber.svg";
import blue from "@/brand/icons/blue.svg";
import cyan from "@/brand/icons/cyan.svg";
import emerald from "@/brand/icons/emerald.svg";
import fuchsia from "@/brand/icons/fuchsia.svg";
import green from "@/brand/icons/green.svg";
import indigo from "@/brand/icons/indigo.svg";
import lime from "@/brand/icons/lime.svg";
import orange from "@/brand/icons/orange.svg";
import pink from "@/brand/icons/pink.svg";
import purple from "@/brand/icons/purple.svg";
import red from "@/brand/icons/red.svg";
import rose from "@/brand/icons/rose.svg";
import sky from "@/brand/icons/sky.svg";
import teal from "@/brand/icons/teal.svg";
import violet from "@/brand/icons/violet.svg";
import yellow from "@/brand/icons/yellow.svg";

import type { Look } from "./look.ts";

/** Each accent's favicon address. */
export const ICONS: Record<Look["accent"], string> = {
  amber: amber.src,
  blue: blue.src,
  cyan: cyan.src,
  emerald: emerald.src,
  fuchsia: fuchsia.src,
  green: green.src,
  indigo: indigo.src,
  lime: lime.src,
  orange: orange.src,
  pink: pink.src,
  purple: purple.src,
  red: red.src,
  rose: rose.src,
  sky: sky.src,
  teal: teal.src,
  violet: violet.src,
  yellow: yellow.src,
};
