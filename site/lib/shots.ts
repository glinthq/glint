// Glint's window in the guides: pictures from glint-shot, each in light and in dark. The chats are
// drawn as every system shows them, so a visitor sees their own.
import type { StaticImageData } from "next/image";

import linux_dark from "@/content/guides/shots/chats-linux-dark.webp";
import linux_light from "@/content/guides/shots/chats-linux-light.webp";
import mac_dark from "@/content/guides/shots/chats-mac-dark.webp";
import mac_light from "@/content/guides/shots/chats-mac-light.webp";
import windows_dark from "@/content/guides/shots/chats-windows-dark.webp";
import windows_light from "@/content/guides/shots/chats-windows-light.webp";
import profiles_dark from "@/content/guides/shots/profiles-dark.webp";
import profiles_light from "@/content/guides/shots/profiles-light.webp";
import review_dark from "@/content/guides/shots/review-dark.webp";
import review_light from "@/content/guides/shots/review-light.webp";

import { shownSystem, type System } from "./os.ts";

type Pair = { light: StaticImageData; dark: StaticImageData };

const CHATS: Record<ReturnType<typeof shownSystem>, Pair> = {
  mac: { light: mac_light, dark: mac_dark },
  windows: { light: windows_light, dark: windows_dark },
  linux: { light: linux_light, dark: linux_dark },
};
const SHOTS: Record<string, Pair> = {
  profiles: { light: profiles_light, dark: profiles_dark },
  review: { light: review_light, dark: review_dark },
};

export function shot(name: string, system: System): Pair {
  const pair = name === "chats" ? CHATS[shownSystem(system)] : SHOTS[name];
  if (!pair) throw new Error(`no picture ${name}`);
  return pair;
}
